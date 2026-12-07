/**
 * Seed the walkthrough scenarios into a running e2e env (scripts/e2e/env.sh up).
 *
 * Everything goes through the real surfaces, nothing is mocked: the sezs-server
 * HTTP API; the session ADR-36 login whose role is read live from the event
 * contract on the ict-rs chain; ZEC payments as shielded regtest transfers
 * from the buyer wallet, detected by the real sezs-zec-watcher (real-flow
 * helpers in ./real.mjs); sign-in mail over SMTP (usher MTA -> guest MX), read
 * from the guest's Maildir.
 *
 * Writes manifest.scenarios.<id> = { status, walkthrough, data, gaps }.
 * Never prints key material or refund tokens.
 */
import { randomBytes } from 'node:crypto'
import { readFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { guestAddress, newRegtestAddress, payInvoice, readSignInCode } from './real.mjs'

const manifestPath = process.env.SEZS_E2E_MANIFEST
if (!manifestPath) throw new Error('SEZS_E2E_MANIFEST is required')
const M = JSON.parse(readFileSync(manifestPath, 'utf8'))
const API = M.urls.backend
const ORIGIN = M.urls.web
const EVENT = M.event.id

// staff-login reads the keyring from these.
process.env.SEZS_V2_KEYRING_HOME = M.keyring.home
process.env.SEZS_SESSION_ROOT = M.root
const { staffLogin } = await import('../../apps/sezs/e2e/staff-login.mjs')

const log = (...a) => console.log('[seed]', ...a)

const req = async (path, { method = 'GET', body, headers = {} } = {}) => {
  const res = await fetch(API + path, {
    method,
    headers: body !== undefined ? { 'content-type': 'application/json', ...headers } : headers,
    body: body !== undefined ? JSON.stringify(body) : undefined,
  })
  let json = null
  try { json = await res.json() } catch { json = null }
  return { status: res.status, body: json, setCookie: res.headers.get('set-cookie') || '' }
}
const post = (p, b, h) => req(p, { method: 'POST', body: b, headers: h })
const get = (p, h) => req(p, { headers: h })
const must = (r, what) => {
  if (r.status !== 200 || !r.body || r.body.ok === false) {
    throw new Error(`${what}: HTTP ${r.status} ${JSON.stringify(r.body).slice(0, 300)}`)
  }
  return r.body
}

// Pallas-safe random leaf (top byte 0), same shape as user-journeys.e2e.mjs.
const leaf = () => { const b = randomBytes(32); b[31] = 0; return b.toString('hex') }

const invoice = (c) => post('/sezs/v2/invoice', { rail: 'zec', commitment: c, sku: M.event.tier, eventId: EVENT })
const payments = []
const pay = async (inv, label) => {
  const r = await payInvoice(inv)
  payments.push({ label, commitment: inv.commitment, amountZat: inv.amountZat, dest: inv.dest, memo: inv.memo, ...r })
  return r
}

// bech32m (BIP-350) encoder for a well-formed Penumbra-style test address.
const CHARSET = 'qpzry9x8gf2tvdw0s3jn54khce6mua7l'
const GEN = [0x3b6a57b2, 0x26508e6d, 0x1ea119fa, 0x3d4233dd, 0x2a1462b3]
const polymod = (v) => { let c = 1; for (const x of v) { const t = c >>> 25; c = ((c & 0x1ffffff) << 5) ^ x; for (let i = 0; i < 5; i++) if ((t >>> i) & 1) c ^= GEN[i] } return c >>> 0 }
const hrpExp = (h) => [...[...h].map((c) => c.charCodeAt(0) >> 5), 0, ...[...h].map((c) => c.charCodeAt(0) & 31)]
const toWords = (bytes) => { let acc = 0, bits = 0; const out = []; for (const b of bytes) { acc = (acc << 8) | b; bits += 8; while (bits >= 5) { bits -= 5; out.push((acc >> bits) & 31) } } if (bits) out.push((acc << (5 - bits)) & 31); return out }
const bech32m = (hrp, bytes) => {
  const data = toWords(bytes)
  const pm = polymod([...hrpExp(hrp), ...data, 0, 0, 0, 0, 0, 0]) ^ 0x2bc830a3
  const chk = [0, 1, 2, 3, 4, 5].map((i) => (pm >>> (5 * (5 - i))) & 31)
  return hrp + '1' + [...data, ...chk].map((d) => CHARSET[d]).join('')
}
const testUm = () => bech32m('penumbra', randomBytes(80))

const scenarios = {}
const put = (id, s) => { scenarios[id] = s; log(id, s.status) }

// --- event-created: the contract exists on the ict-rs chain --------------
{
  const r = await fetch(`${M.urls.lcd}/cosmwasm/wasm/v1/contract/${M.contracts.event}`)
  const j = await r.json()
  if (!r.ok || !j.contract_info) throw new Error(`event contract not on chain: ${r.status}`)
  put('event-created', {
    status: 'ready',
    walkthrough: ['create-event'],
    data: { contract: M.contracts.event, codeId: j.contract_info.code_id, admin: j.contract_info.admin,
      creator: j.contract_info.creator, eventId: EVENT, route: '/night' },
    gaps: ['Event is created by sezs-orch-deploy (CLI), not through an admin UI flow; there is no in-app create-event screen to record yet.'],
  })
}

// --- coordinator session (role read live from the contract) --------------
const coord = await staffLogin(API, { origin: ORIGIN, key: 'coord' })
if (!['coordinator', 'admin', 'frost_admin'].includes(coord.role)) {
  throw new Error(`coord session role is ${coord.role}, expected a coordinator role`)
}
const C = { cookie: coord.header, origin: ORIGIN }
const payroll = (p) => `${p}?contract=${M.contracts.event}`

// --- artist one-time key -> registered -> payout set -> batch proposed -----
// Payout addresses are real regtest wallets created in the env. The batch is
// left "proposed": approval is the multi-admin Zigner QR flow (SZ-17), not the
// server's in-process signing, which the env no longer calls.
const artists = []
const registerArtist = async (label) => {
  const inv = must(await post(payroll('/sezs/payroll/invites'), { role: 'artist', label, eventId: EVENT }, C), 'create invite')
  const key = inv.key
  const w = await newRegtestAddress(label)
  if (!w.taddr) throw new Error(`regtest wallet for ${label} has no transparent address`)
  const reg = must(await post('/sezs/payroll/register', { registrationKey: key, zec: w.ua, zecTransparent: w.taddr, um: testUm(), displayName: label }), 'register artist')
  const again = await post('/sezs/payroll/register', { registrationKey: key, zec: w.ua, zecTransparent: w.taddr, um: testUm(), displayName: label })
  if (again.body?.error !== 'key_consumed') throw new Error(`one-time key reused: ${JSON.stringify(again.body)}`)
  const a = { label, inviteId: inv.invite?.id, participantId: reg.participant?.id || reg.id, zecPayout: w.ua, shareUrls: inv.share }
  artists.push(a)
  return a
}
const a1 = await registerArtist('E2E Artist One')
const a2 = await registerArtist('E2E Artist Two')
must(await post(payroll('/sezs/payroll/amounts'), { amounts: [{ id: a1.participantId, amount: '50' }, { id: a2.participantId, amount: '75' }] }, C), 'set payout amounts')
const batch1 = must(await post(payroll('/sezs/payroll/batches'), { note: 'e2e batch awaiting admin approval' }, C), 'propose batch')
const b1 = batch1.batch || batch1
const state = must(await get(payroll('/sezs/payroll/state'), C), 'payroll state')
const statusOf = (id) => state.batches.find((b) => b.id === id)?.status
if (statusOf(b1.id) !== 'proposed') throw new Error(`batch status ${statusOf(b1.id)}, expected proposed`)
put('artist-registration', {
  status: 'ready',
  walkthrough: ['artist-registration', 'admin-one-time-key'],
  data: { artists: artists.map(({ label, inviteId, participantId, zecPayout }) => ({ label, inviteId, participantId, zecPayout })),
    oneTimeKeyEnforced: true, coordinator: coord.address, coordinatorRole: coord.role,
    freshInviteForRecording: 'create one in the admin UI as coord; seeded keys are already consumed' },
  gaps: ['The Penumbra (UM) payout address is a well-formed generated address: there is no Penumbra chain in the env.'],
})
put('artist-payout', {
  status: 'prepared',
  walkthrough: ['artist-payout', 'admin-approve-payout'],
  data: { pendingBatch: { id: b1.id, status: statusOf(b1.id), digest: b1.digest } },
  gaps: ['Approval must be multi-admin Zigner QR signing (SZ-17); see manifest.zigner for its status. The server-side in-process ceremony is not used.',
    'Batch execution (an actual ZEC/UM spend) fails closed in sezs-server (chain_unavailable): payouts are not sent.'],
})

// --- multiple tickets purchased -----------------------------------------
const tickets = []
for (let i = 0; i < 3; i++) {
  const c = leaf()
  const inv = must(await invoice(c), 'invoice')
  const r = await pay(inv.invoice, `ticket-${i}`)
  const st = await get(`/sezs/v2/paid?commitment=${c}`)
  tickets.push({ commitment: c, memo: inv.invoice.memo, amountZat: inv.invoice.amountZat, txid: r.txid,
    detectedMs: r.detectedMs, status: st.body?.status })
}
const leaves = must(await get('/sezs/v2/leaves'), 'leaves')
put('tickets-purchased', {
  status: tickets.every((t) => t.status === 'paid') ? 'ready' : 'partial',
  walkthrough: ['registration-ticket-purchase'],
  data: { tickets, leafCount: leaves.leafCount, root: leaves.root, rail: 'zec regtest', dest: M.zec.eventUa,
    price: 'SEZS_ZEC_PRICE_SOURCE=fixed:40 (regtest coins have no market price)' },
  gaps: [],
})

// --- ticket transfer (prepared; the transfer itself is browser-only) -----
{
  const c = leaf()
  const inv = must(await invoice(c), 'invoice (transfer)')
  await pay(inv.invoice, 'transfer')
  put('ticket-transfer', {
    status: 'prepared',
    walkthrough: ['ticket-transfer'],
    data: { commitment: c, recipient: M.accounts.guest.address, route: '/ticket' },
    gaps: ['Transfer is a client-side sealed copy (passkey + friend ZID pubkey, /ticket). The browser-held ticket secret and passkey prompt need a Playwright virtual authenticator flow; not recorded yet.'],
  })
}

// --- cancel + refund ------------------------------------------------------
{
  const c = leaf()
  const inv = must(await invoice(c), 'invoice (refund)')
  await pay(inv.invoice, 'refund')
  const refund = must(await post('/sezs/v2/refund', { commitment: c, refundToken: inv.invoice.refundToken }), 'refund')
  const c2 = leaf()
  const inv2 = must(await invoice(c2), 'invoice (cancel)')
  const cancel = must(await post('/sezs/v2/cancel', { commitment: c2, refundToken: inv2.invoice.refundToken }), 'cancel')
  put('cancel-refund', {
    status: 'ready',
    walkthrough: ['cancel-refund-ticket'],
    data: { refunded: { commitment: c, refundCents: refund.refundCents, feeCents: refund.feeCents, feeBps: refund.feeBps },
      cancelled: { commitment: c2, p3: cancel.p3 } },
    gaps: ['GAP (not faked): the app has no "ticket refund pending" message; the refund is recorded server-side only.',
      'sezs-server does not send refund funds yet (no refund spender in the design); no regtest refund tx exists to run.'],
  })
}

// --- email sign-in (SMTP: sezs-server -> usher MTA -> guest MX) -----------
{
  const CSRF = { 'x-sezs-csrf': '1', origin: ORIGIN }
  const name = `guest-${randomBytes(3).toString('hex')}`
  const email = guestAddress(name)
  const t0 = Date.now() - 1000
  must(await post('/sezs/auth/email/request', { email }, CSRF), 'email request')
  const got = await readSignInCode(email, { after: t0 })
  const ok = must(await post('/sezs/auth/email/verify', { email, code: got.code }, CSRF), 'email verify')
  const rec = guestAddress(`recorder-${randomBytes(3).toString('hex')}`)
  put('email-signin', {
    status: 'ready',
    walkthrough: ['sign-in-with-email'],
    data: { verifiedEmail: email, kind: ok.kind, delivery: { hops: got.hops, received: got.received },
      mailbox: got.file.replace(M.root + '/', ''), recorderEmail: rec },
    gaps: [],
  })
}

M.payments = payments
M.scenarios = scenarios
writeFileSync(manifestPath, JSON.stringify(M, null, 2))
// A copy without paths to secrets, safe to keep with recordings.
const pub = { ...M, keyring: undefined }
writeFileSync(join(M.root, 'manifest.public.json'), JSON.stringify(pub, null, 2))
log('done')
