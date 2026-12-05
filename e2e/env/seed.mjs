/**
 * Seed the walkthrough scenarios into a running e2e env (scripts/e2e/env.sh up).
 *
 * Everything goes through the real surfaces: the sezs-server HTTP API, the
 * session ADR-36 login whose role is read live from the event contract on the
 * ict-rs chain, the payroll in-process FROST ceremony, and the email file
 * sink. Payments are the one mocked rail: the env's watcher token reports an
 * invoice paid on the loopback channel, which is what the real watcher does
 * after a viewing-key scan. No funds move.
 *
 * Writes manifest.scenarios.<id> = { status, walkthrough, data, gaps }.
 * Never prints key material, refund tokens, or the watcher token.
 */
import { randomBytes } from 'node:crypto'
import { readdirSync, readFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'

const manifestPath = process.env.SEZS_E2E_MANIFEST
if (!manifestPath) throw new Error('SEZS_E2E_MANIFEST is required')
const M = JSON.parse(readFileSync(manifestPath, 'utf8'))
const API = M.urls.backend
const ORIGIN = M.urls.web
const EVENT = M.event.id
const watcherToken = readFileSync(M.secrets.watcherTokenFile, 'utf8').trim()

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
const watcherPaid = (c, txid) =>
  post('/sezs/v2/paid', { commitment: c, txid, rail: 'zec', height: 1, amountCents: M.event.listCents },
    { authorization: `Bearer ${watcherToken}` })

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
const testZec = () => 'uregtest1' + [...randomBytes(60)].map((b) => CHARSET[b & 31]).join('')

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

// --- artist one-time key -> registered -> payout set -> approved ----------
const artists = []
// A batch covers every registered participant, so artist one is registered,
// priced, batched and FROST-approved (status "signed") before artist two
// registers; batch two (both artists) is then left "proposed" = pending.
const registerArtist = async (label) => {
  const inv = must(await post(payroll('/sezs/payroll/invites'), { role: 'artist', label }, C), 'create invite')
  const key = inv.key
  const reg = must(await post('/sezs/payroll/register', { registrationKey: key, zec: testZec(), um: testUm(), displayName: label }), 'register artist')
  const again = await post('/sezs/payroll/register', { registrationKey: key, zec: testZec(), um: testUm(), displayName: label })
  if (again.body?.error !== 'key_consumed') throw new Error(`one-time key reused: ${JSON.stringify(again.body)}`)
  const a = { label, inviteId: inv.invite?.id, participantId: reg.participant?.id || reg.id, shareUrls: inv.share }
  artists.push(a)
  return a
}
const a1 = await registerArtist('E2E Artist One')
must(await post(payroll('/sezs/payroll/amounts'), { amounts: [{ id: a1.participantId, amount: '50' }] }, C), 'set payout amount')
const batch1 = must(await post(payroll('/sezs/payroll/batches'), { note: 'e2e approved batch' }, C), 'propose batch')
const b1 = batch1.batch || batch1
const approved = must(await post(payroll('/sezs/payroll/batches/frost'), { batchId: b1.id }, C), 'frost approve batch')
const a2 = await registerArtist('E2E Artist Two')
must(await post(payroll('/sezs/payroll/amounts'), { amounts: [{ id: a2.participantId, amount: '75' }] }, C), 'set payout amount 2')
const batch2 = must(await post(payroll('/sezs/payroll/batches'), { note: 'e2e pending batch' }, C), 'propose batch 2')
const b2 = batch2.batch || batch2
const state = must(await get(payroll('/sezs/payroll/state'), C), 'payroll state')
const statusOf = (id) => state.batches.find((b) => b.id === id)?.status
if (statusOf(b1.id) !== 'signed') throw new Error(`batch1 status ${statusOf(b1.id)}, expected signed`)
if (statusOf(b2.id) !== 'proposed') throw new Error(`batch2 status ${statusOf(b2.id)}, expected proposed`)
put('artist-registration', {
  status: 'ready',
  walkthrough: ['artist-registration', 'admin-one-time-key'],
  data: { artists: artists.map(({ label, inviteId, participantId }) => ({ label, inviteId, participantId })),
    oneTimeKeyEnforced: true, coordinator: coord.address, coordinatorRole: coord.role,
    freshInviteForRecording: 'create one in the admin UI as coord; seeded keys are already consumed' },
  gaps: [],
})
put('artist-payout', {
  status: 'ready',
  walkthrough: ['artist-payout', 'admin-approve-payout'],
  data: { approvedBatch: { id: b1.id, status: statusOf(b1.id), via: approved.via, rosterCommit: approved.rosterCommit },
    pendingBatch: { id: b2.id, status: statusOf(b2.id) } },
  gaps: ['Approval runs the in-process FROST ceremony (2-of-3 simulated signers in sezs-server); Zigner QR authorization by ushers is not built (kanban SZ-12).',
    'Batch execution (an actual ZEC/UM spend) is not run: payments go-live is on hold.'],
})

// --- multiple tickets purchased -----------------------------------------
const tickets = []
for (let i = 0; i < 3; i++) {
  const c = leaf()
  const inv = must(await invoice(c), 'invoice')
  must(await watcherPaid(c, `e2e-mock-tx-${i}`), 'mock watcher paid')
  const st = await get(`/sezs/v2/paid?commitment=${c}`)
  tickets.push({ commitment: c, memo: inv.invoice.memo, status: st.body?.status })
}
const leaves = must(await get('/sezs/v2/leaves'), 'leaves')
put('tickets-purchased', {
  status: tickets.every((t) => t.status === 'paid') ? 'ready' : 'partial',
  walkthrough: ['registration-ticket-purchase'],
  data: { tickets, leafCount: leaves.leafCount, root: leaves.root },
  gaps: ['Payment is reported by the env mock watcher (bearer token on loopback), not by a real ZEC transfer + viewing-key scan.'],
})

// --- ticket transfer (prepared; the transfer itself is browser-only) -----
{
  const c = leaf()
  must(await invoice(c), 'invoice (transfer)')
  must(await watcherPaid(c, 'e2e-mock-tx-transfer'), 'mock watcher paid (transfer)')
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
  must(await watcherPaid(c, 'e2e-mock-tx-refund'), 'mock watcher paid (refund)')
  const refund = must(await post('/sezs/v2/refund', { commitment: c, refundToken: inv.invoice.refundToken }), 'refund')
  const c2 = leaf()
  const inv2 = must(await invoice(c2), 'invoice (cancel)')
  const cancel = must(await post('/sezs/v2/cancel', { commitment: c2, refundToken: inv2.invoice.refundToken }), 'cancel')
  put('cancel-refund', {
    status: 'ready',
    walkthrough: ['cancel-refund-ticket'],
    data: { refunded: { commitment: c, refundCents: refund.refundCents, feeCents: refund.feeCents, feeBps: refund.feeBps },
      cancelled: { commitment: c2, p3: cancel.p3 } },
    gaps: ['GAP (not faked): the app has no "ticket refund pending" message; the refund is recorded server-side only. Payout of the refund is not executed (go-live on hold).'],
  })
}

// --- email sign-in --------------------------------------------------------
{
  const CSRF = { 'x-sezs-csrf': '1', origin: ORIGIN }
  const email = `guest-${randomBytes(4).toString('hex')}@example.test`
  must(await post('/sezs/auth/email/request', { email }, CSRF), 'email request')
  let code = ''
  for (let i = 0; i < 50 && !code; i++) {
    for (const name of readdirSync(M.mailOutbox).sort().reverse()) {
      if (!name.endsWith('.json')) continue
      try {
        const msg = JSON.parse(readFileSync(join(M.mailOutbox, name), 'utf8'))
        const m = msg.to === email && /sign-in code is (\d{6})/.exec(msg.text || '')
        if (m) { code = m[1]; break }
      } catch { /* partial write */ }
    }
    if (!code) await new Promise((r) => setTimeout(r, 100))
  }
  if (!code) throw new Error('no sign-in code reached the outbox')
  const ok = must(await post('/sezs/auth/email/verify', { email, code }, CSRF), 'email verify')
  put('email-signin', {
    status: 'ready',
    walkthrough: ['sign-in-with-email'],
    data: { verifiedEmail: email, kind: ok.kind, outbox: M.mailOutbox,
      recorderEmail: `recorder-${randomBytes(4).toString('hex')}@example.test` },
    gaps: ['Mail transport is the sezs-server file sink (outbox dir); the SMTP provider path is not exercised.'],
  })
}

M.scenarios = scenarios
writeFileSync(manifestPath, JSON.stringify(M, null, 2))
// A copy without paths to secrets, safe to keep with recordings.
const pub = { ...M, keyring: undefined, secrets: undefined }
writeFileSync(join(M.root, 'manifest.public.json'), JSON.stringify(pub, null, 2))
log('done')
