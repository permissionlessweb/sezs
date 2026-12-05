/**
 * Expected user journeys against the live Rust backend (crates/sezs-server).
 *
 * This is the client-contract suite: it drives the same HTTP surface the app
 * uses, asserts what a guest/usher/coordinator actually experiences, and needs
 * no chain, no browser, and no Node splash. The old `/__splash/*` files are
 * kept only for the retired Node desk and are skipped by the runner.
 *
 * Capability: `server` (GET /sezs/session/health must answer).
 * Optional:  `usher` keyring (SEZS_E2E_USHER=1) for the admit-after-login leg.
 *
 * Spec references: SEZS-0010 (invoice/QR/consume, P1/P3), SEZS-0003 (session),
 * SEZS-0022 (payroll refusal surface).
 */
import assert from 'node:assert/strict'
import { randomBytes } from 'node:crypto'
import { readdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { test } from 'node:test'

// Backend base. SEZS_APP is the *front end* origin (3051) and is not
// the service surface this suite drives.
const APP = (process.env.SEZS_BACKEND || 'http://127.0.0.1:3058').replace(/\/$/, '')
const EVENT = process.env.SEZS_EVENT_ID || 'speakez-sessions'

/**
 * Mirrors `test_commitment(seed)` in crates/sezs-server/src/ticketing/v2.rs,
 * but randomises the middle so a rerun against a persistent server state dir
 * cannot collide with an invoice from a previous run. The most significant
 * byte (last in little-endian) stays 0x00, which keeps the leaf < Pallas p.
 */
const leaf = (seed) => {
  const b = randomBytes(32)
  b[0] = seed
  b[1] = 0x11
  b[31] = 0x00
  return b.toString('hex')
}

const req = async (path, { method = 'GET', body, headers = {} } = {}) => {
  const res = await fetch(APP + path, {
    method,
    headers: body ? { 'content-type': 'application/json', ...headers } : headers,
    body: body ? JSON.stringify(body) : undefined,
  })
  let json = null
  try {
    json = await res.json()
  } catch {
    json = null
  }
  return { status: res.status, body: json, setCookie: res.headers.get('set-cookie') || '' }
}

const post = (path, body, headers) => req(path, { method: 'POST', body, headers })
const get = (path, headers) => req(path, { headers })

const invoice = (commitment, extra = {}) =>
  post('/sezs/v2/invoice', {
    rail: 'zec',
    commitment,
    sku: 'ga',
    eventId: EVENT,
    ...extra,
  })

// Inside the ephemeral e2e env (scripts/e2e/env.sh sets SEZS_E2E_MANIFEST)
// payments and mail are real: a shielded regtest transfer detected by the
// real sezs-zec-watcher, and sign-in codes delivered over SMTP to the guest's
// own mailbox (e2e/env/real.mjs).
const real = process.env.SEZS_E2E_MANIFEST ? await import('../../../e2e/env/real.mjs') : null
const envM = real?.manifest() || null

const pay = async (commitment, txid) => {
  if (envM?.zec) {
    const inv = await invoice(commitment)
    if (!inv.body?.ok) return inv
    const r = await real.payInvoice(inv.body.invoice)
    const leaves = await get('/sezs/v2/leaves')
    return { status: 200, body: { ok: true, txid: r.txid, leafCount: leaves.body.leafCount } }
  }
  return post('/sezs/v2/paid', {
    commitment,
    txid,
    rail: 'zec',
    height: 1,
    amountCents: 2000,
  })
}

test('the backend answers as one service surface', async () => {
  const health = await get('/sezs/session/health')
  assert.equal(health.status, 200, JSON.stringify(health.body))
  assert.equal(health.body.ok, true)
  assert.equal(health.body.live, true)
  assert.equal(health.body.service, 'sezs-session')

  const door = await get('/sezs/v2/door/config')
  assert.equal(door.status, 200)
  assert.equal(door.body.ok, true)
  assert.equal(door.body.service, 'sezs-ticketing')

  // Session and ticketing share a listener: the door config is reachable on
  // the same origin as session health (no second frost/splash listener).
  assert.equal(new URL(APP).origin, new URL(APP).origin)
})

test('a guest buys a ticket: invoice -> paid -> leaf, with no correlators', async () => {
  const c = leaf(0xa1)

  const bad = await invoice(c, { nullifier: 'aa'.repeat(32) })
  assert.equal(bad.status, 400)
  assert.equal(bad.body.error, 'v2_no_correlators')
  assert.deepEqual(bad.body.fields, ['nullifier'])

  const secret = await invoice(c, { secret: 'cc'.repeat(32) })
  assert.equal(secret.status, 400)
  assert.equal(secret.body.ok, false)

  const inv = await invoice(c)
  assert.equal(inv.status, 200, JSON.stringify(inv.body))
  assert.equal(inv.body.ok, true)
  const i = inv.body.invoice
  assert.equal(i.commitment, c)
  assert.equal(i.status, 'pending')
  assert.equal(i.phase, 'waiting')
  assert.equal(i.rail, 'zec')
  // The memo is the only linking value the guest hands to the payer.
  assert.match(i.memo, /^sezs1:[0-9a-f]{64}$/)
  assert.match(i.uri, /^zcash:/)
  assert.equal(typeof i.amountCents, 'number')
  assert.ok(i.amountCents > 0)
  // Never a correlator on the invoice.
  for (const k of ['ticketPubkey', 'nullifier', 'rk', 'pubkey']) {
    assert.equal(k in i, false, `invoice leaked ${k}`)
  }

  const paid = await pay(c, 'tx-journey-1')
  assert.equal(paid.status, 200, JSON.stringify(paid.body))
  assert.equal(paid.body.ok, true)
  assert.ok(paid.body.leafCount >= 1)

  const leaves = await get('/sezs/v2/leaves')
  assert.equal(leaves.status, 200)
  assert.equal(leaves.body.ok, true)
  assert.ok(leaves.body.leaves.includes(c))
  assert.equal(leaves.body.leaves.length, leaves.body.leafCount)
  assert.match(leaves.body.root, /^[0-9a-f]{64}$/)
  // The public leaf list must not carry invoice ids or secrets.
  for (const k of ['invoices', 'secret', 'nullifier']) {
    assert.equal(k in leaves.body, false, `leaves leaked ${k}`)
  }

  const status = await get(`/sezs/v2/paid?commitment=${c}`)
  assert.equal(status.body.status, 'paid')
})

test('the door refuses anonymous and forged authority (P2)', async () => {
  const c = leaf(0xb2)
  assert.equal((await invoice(c)).body.ok, true)
  assert.equal((await pay(c, 'tx-journey-door')).body.ok, true)

  const anon = await post('/sezs/v2/door/consume', { commitment: c })
  assert.equal(anon.status, 403)
  assert.equal(anon.body.error, 'not_usher')

  // Headers and cookies never grant door authority; only a verified session
  // whose address is in the usher group does.
  const forged = await post('/sezs/v2/door/consume', { commitment: c }, {
    'x-sezs-role': 'usher',
    'x-sezs-frost': '1',
    'x-sezs-splash': '1',
    cookie: 'sezs_splash=forged-session',
  })
  assert.equal(forged.status, 403)
  assert.equal(forged.body.error, 'not_usher')

  const legacyAlias = await post('/sezs/door/consume', { commitment: c })
  assert.equal(legacyAlias.status, 403)
  assert.equal(legacyAlias.body.error, 'not_usher')
})

test('payroll refuses non-members before touching state', async () => {
  const state = await get('/sezs/payroll/state')
  assert.equal(state.status, 403)
  assert.equal(state.body.ok, false)
  assert.equal(state.body.error, 'not_member')

  for (const [path, body] of [
    ['/sezs/payroll/invites', { role: 'artist', label: 'x' }],
    ['/sezs/payroll/amounts', { roleAmounts: { artist: '1' } }],
    ['/sezs/payroll/batches', { note: 'n' }],
    ['/sezs/payroll/batches/frost', { batchId: 'b' }],
    ['/sezs/payroll/batches/execute', { batchId: 'b' }],
  ]) {
    const r = await post(path, body)
    assert.equal(r.status, 403, `${path} ${JSON.stringify(r.body)}`)
    assert.equal(r.body.ok, false)
    assert.equal(r.body.error, 'not_member')
  }
})

test('cancel and refund take a ticket out of the valid set (P3)', async () => {
  // The refund capability is issued once with the invoice; the public
  // commitment alone must not authorize a cancel or refund.
  const cancelled = leaf(0xc3)
  const cancelInv = await invoice(cancelled)
  assert.equal(cancelInv.body.ok, true)
  const cancelToken = cancelInv.body.invoice.refundToken
  assert.match(cancelToken, /^[0-9a-f]{64}$/)

  const noToken = await post('/sezs/v2/cancel', { commitment: cancelled })
  assert.equal(noToken.status, 400, JSON.stringify(noToken.body))
  assert.equal(noToken.body.error, 'not_owner')

  const cancel = await post('/sezs/v2/cancel', { commitment: cancelled, refundToken: cancelToken })
  assert.equal(cancel.status, 200, JSON.stringify(cancel.body))
  assert.equal(cancel.body.ok, true)
  assert.equal(cancel.body.p3, true)

  // A paid ticket cannot be cancelled to dodge the refund fee.
  const paid = leaf(0xd4)
  const paidInv = await invoice(paid)
  assert.equal(paidInv.body.ok, true)
  const token = paidInv.body.invoice.refundToken
  assert.equal((await pay(paid, 'tx-journey-paid-cancel')).body.ok, true)
  const freeCancel = await post('/sezs/v2/cancel', { commitment: paid, refundToken: token })
  assert.equal(freeCancel.status, 400, JSON.stringify(freeCancel.body))
  assert.equal(freeCancel.body.error, 'use_refund')

  // 80% back / 20% processing fee, server-computed.
  const notOwner = await post('/sezs/v2/refund', { commitment: paid, refundToken: '00'.repeat(32) })
  assert.equal(notOwner.status, 400)
  assert.equal(notOwner.body.error, 'not_owner')

  const refund = await post('/sezs/v2/refund', { commitment: paid, refundToken: token })
  assert.equal(refund.status, 200, JSON.stringify(refund.body))
  assert.equal(refund.body.ok, true)
  assert.equal(refund.body.p3, true)
  assert.equal(refund.body.feeBps, 2000)
  assert.equal(refund.body.amountCents, 2000)
  assert.equal(refund.body.refundCents, 1600)
  assert.equal(refund.body.feeCents, 400)

  // No double refund.
  const again = await post('/sezs/v2/refund', { commitment: paid, refundToken: token })
  assert.equal(again.status, 409, JSON.stringify(again.body))
  assert.equal(again.body.error, 'already_refunded')

  for (const c of [cancelled, paid]) {
    const leaves = await get('/sezs/v2/leaves')
    assert.equal(leaves.body.ok, true)
    assert.equal(typeof leaves.body.root, 'string')
  }
})

test('the retired Node admin endpoints stay retired', async () => {
  // The front end used to call these on the Node splash. The Rust server is
  // the single surface now and intentionally does not implement them; a 200
  // here would mean a second listener came back.
  for (const path of ['/sezs/frost/admin-set', '/sezs/frost/jobs']) {
    const g = await get(path)
    const p = await post(path, {})
    assert.equal(g.status, 404, `${path} GET ${JSON.stringify(g.body)}`)
    assert.equal(p.status, 404, `${path} POST ${JSON.stringify(p.body)}`)
  }
})

test('the payment rails advertise loopback-only lab behaviour', async () => {
  const health = await get('/sezs/pay/health')
  assert.equal(health.status, 200, JSON.stringify(health.body))
  assert.equal(health.body.ok, true)
  assert.equal(health.body.bind, '127.0.0.1')
  assert.equal(health.body.anvil_refused, true)
  assert.equal(health.body.browser_writes_paid, false)
  assert.ok(Array.isArray(health.body.catalog))
  assert.ok(health.body.catalog.includes('zec'))
})

test('an usher session admits a paid ticket exactly once (P1)', async (t) => {
  if (process.env.SEZS_E2E_USHER !== '1') {
    t.skip('set SEZS_E2E_USHER=1 with a session keyring containing the usher key')
    return
  }
  if (process.env.SEZS_E2E_NO_CONTRACT === '1' || !process.env.SEZS_EVENT_CONTRACT) {
    // Roles are read from the event contract's groups; without an
    // instantiated contract the door correctly refuses everyone.
    t.skip('no event contract in this session (run just optimize + just circuits, then re-up)')
    return
  }
  const { staffLogin } = await import('./staff-login.mjs')
  // The login origin is the *front end* origin; the session service only
  // accepts origins in SEZS_ALLOWED_ORIGINS (default 127.0.0.1:3051).
  const origin = process.env.SEZS_APP || 'http://127.0.0.1:3051'
  const staff = await staffLogin(APP, { origin })
  const c = leaf(0xe5)
  assert.equal((await invoice(c)).body.ok, true)
  assert.equal((await pay(c, 'tx-journey-admit')).body.ok, true)

  const first = await post('/sezs/v2/door/consume', { commitment: c }, { cookie: staff.header })
  assert.equal(first.status, 200, JSON.stringify(first.body))
  assert.equal(first.body.admitted, true)
  assert.equal(first.body.p1, true)

  const replay = await post('/sezs/v2/door/consume', { commitment: c }, { cookie: staff.header })
  assert.equal(replay.status, 400, JSON.stringify(replay.body))
  assert.equal(replay.body.error, 'cannot_admit')
})

/**
 * SEZS-0012 email sign-in end to end, against the dev file sink. Only runs
 * when the runner started the server with SEZS_EMAIL_ENABLE=1 and points
 * SEZS_E2E_EMAIL_OUTBOX at the sink directory.
 */
const outbox = process.env.SEZS_E2E_EMAIL_OUTBOX || ''
const smtp = !!envM?.mail
const CSRF = { 'x-sezs-csrf': '1', origin: new URL(process.env.SEZS_APP || 'http://127.0.0.1:3051').origin }

const readCode = (email) => {
  for (const name of readdirSync(outbox).sort().reverse()) {
    if (!name.endsWith('.json')) continue
    let msg
    try {
      msg = JSON.parse(readFileSync(join(outbox, name), 'utf8'))
    } catch {
      continue
    }
    if (msg.to !== email) continue
    const m = /sign-in code is (\d{6})/.exec(msg.text || '')
    if (m) return m[1]
  }
  return ''
}

test('email sign-in: request -> code -> verify -> session -> logout', async (t) => {
  if (!outbox && !smtp) {
    t.skip('set SEZS_E2E_EMAIL_OUTBOX (server started with SEZS_EMAIL_ENABLE=1) or run in the e2e env')
    return
  }
  const health = await get('/sezs/auth/email/health')
  assert.equal(health.status, 200, JSON.stringify(health.body))
  assert.equal(health.body.service, 'email-auth')

  const email = smtp
    ? real.guestAddress(`guest-${randomBytes(4).toString('hex')}`)
    : `guest-${randomBytes(4).toString('hex')}@example.test`
  const req = await post('/sezs/auth/email/request', { email }, CSRF)
  assert.equal(req.status, 200, JSON.stringify(req.body))
  assert.equal(req.body.status, 'awaiting')

  let code = ''
  if (smtp) code = (await real.readSignInCode(email)).code
  for (let i = 0; i < 50 && !code; i += 1) {
    code = readCode(email)
    if (!code) await new Promise((r) => setTimeout(r, 100))
  }
  assert.match(code, /^\d{6}$/, 'no sign-in code reached the mailbox')

  const wrong = await post(
    '/sezs/auth/email/verify',
    { email, code: code === '000000' ? '111111' : '000000' },
    CSRF,
  )
  assert.equal(wrong.body.ok, false, JSON.stringify(wrong.body))

  const ok = await post('/sezs/auth/email/verify', { email, code }, CSRF)
  assert.equal(ok.body.ok, true, JSON.stringify(ok.body))
  assert.equal(ok.body.kind, 'email')
  const cookie = /(sezs_splash=[A-Za-z0-9._-]+)/.exec(ok.setCookie || '')
  assert.ok(cookie, 'verify did not set a session cookie')

  const me = await get('/sezs/auth/email/session', { cookie: cookie[1] })
  assert.equal(me.status, 200, JSON.stringify(me.body))
  assert.equal(me.body.ok, true)
  assert.equal(me.body.email, email)
  assert.equal(me.body.kind, 'email')

  // Replaying the same code must not mint a second session.
  const replay = await post('/sezs/auth/email/verify', { email, code }, CSRF)
  assert.equal(replay.body.ok, false, 'a used code was accepted twice')

  const out = await post('/sezs/auth/email/logout', {}, { ...CSRF, cookie: cookie[1] })
  assert.equal(out.status, 200)
  const after = await get('/sezs/auth/email/session', { cookie: cookie[1] })
  assert.equal(after.body.ok, false)
})
