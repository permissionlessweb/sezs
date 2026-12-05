/**
 * Live checks of the seeded walkthrough scenarios against a running e2e env.
 * Run by scripts/e2e/env-test.sh (SEZS_E2E_MANIFEST must be set).
 * Asserts the state a recording would show is really there, so a recording
 * cannot drift from the backend and chain it claims to demonstrate.
 */
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { test } from 'node:test'

const M = JSON.parse(readFileSync(process.env.SEZS_E2E_MANIFEST, 'utf8'))
const API = M.urls.backend
const S = M.scenarios
const getJ = async (url, headers = {}) => {
  const r = await fetch(url, { headers })
  return { status: r.status, body: await r.json().catch(() => null) }
}

test('manifest names every walkthrough scenario with a status', () => {
  for (const id of ['event-created', 'artist-registration', 'artist-payout', 'tickets-purchased', 'ticket-transfer', 'cancel-refund', 'email-signin']) {
    assert.ok(S[id], `missing scenario ${id}`)
    assert.match(S[id].status, /^(ready|prepared|partial)$/)
    assert.ok(Array.isArray(S[id].gaps))
  }
})

test('event-created: the contract is on the ict-rs chain', async () => {
  const r = await getJ(`${M.urls.lcd}/cosmwasm/wasm/v1/contract/${M.contracts.event}`)
  assert.equal(r.status, 200)
  assert.equal(String(r.body.contract_info.code_id), String(S['event-created'].data.codeId))
})

test('tickets-purchased: every seeded ticket is paid and in the leaf set', async () => {
  const leaves = await getJ(`${API}/sezs/v2/leaves`)
  assert.equal(leaves.body.ok, true)
  for (const t of S['tickets-purchased'].data.tickets) {
    const st = await getJ(`${API}/sezs/v2/paid?commitment=${t.commitment}`)
    assert.equal(st.body.status, 'paid')
    assert.ok(leaves.body.leaves.includes(t.commitment))
  }
  assert.ok(leaves.body.leafCount >= 3)
})

const zrpc = async (method, params = []) => {
  const r = await fetch(M.zec.rpc, { method: 'POST', headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ jsonrpc: '1.0', id: 1, method, params }) })
  return (await r.json()).result
}

test('payments are real regtest transactions, confirmed, to the event address', async () => {
  assert.ok(M.payments.length >= 5, `only ${M.payments.length} payments`)
  const tip = await zrpc('getblockcount')
  for (const p of M.payments) {
    assert.match(p.txid, /^[0-9a-f]{64}$/)
    const tx = await zrpc('getrawtransaction', [p.txid, 1])
    assert.ok(tx, `tx ${p.txid} not on the regtest chain`)
    const conf = tx.confirmations ?? (tx.height > 0 ? tip - tx.height + 1 : 0)
    assert.ok(conf >= 2, `tx ${p.txid} has ${conf} confirmations`)
    // Shielded: the payment has an Orchard bundle and no transparent outputs.
    assert.equal((tx.vout || []).length, 0, 'payment leaked a transparent output')
    assert.equal(p.dest, M.zec.eventUa)
    assert.match(p.memo, /^sezs1:[0-9a-f]{64}$/)
    const st = await getJ(`${API}/sezs/v2/paid?commitment=${p.commitment}`)
    if (p.label !== 'refund') assert.equal(st.body.status, 'paid')
  }
})

test('email-signin: the code travelled usher MTA -> guest MX over SMTP', () => {
  const d = S['email-signin'].data
  assert.match(d.verifiedEmail, /^[a-z0-9-]+@[a-z0-9-]+\.guest\.e2e\.local$/)
  assert.ok(d.delivery.hops >= 2, `only ${d.delivery.hops} Received hops`)
  assert.ok(d.delivery.received.some((h) => /mail\.usher\.e2e\.local/.test(h)), 'no usher MTA hop')
  assert.ok(d.delivery.received.some((h) => /mx\.guest\.e2e\.local/.test(h)), 'no guest MX hop')
})

test('ticket-transfer: the ticket to send is paid', async () => {
  const st = await getJ(`${API}/sezs/v2/paid?commitment=${S['ticket-transfer'].data.commitment}`)
  assert.equal(st.body.status, 'paid')
})

test('cancel-refund: refunded at 80/20 and the refund is not "paid" any more', async () => {
  const d = S['cancel-refund'].data
  assert.equal(d.refunded.refundCents, 1600)
  assert.equal(d.refunded.feeCents, 400)
  const st = await getJ(`${API}/sezs/v2/paid?commitment=${d.refunded.commitment}`)
  assert.notEqual(st.body.status, 'paid')
})

test('artist-payout: a proposed batch awaits admin approval', () => {
  const d = S['artist-payout'].data
  assert.equal(d.pendingBatch.status, 'proposed')
  for (const a of S['artist-registration'].data.artists) assert.match(a.zecPayout, /^uregtest1/)
  assert.equal(S['artist-registration'].data.oneTimeKeyEnforced, true)
})

test('payroll stays closed to anonymous callers in the env', async () => {
  const r = await getJ(`${API}/sezs/payroll/state`)
  assert.equal(r.status, 403)
})

test('the watcher channel is closed without the watcher token', async () => {
  const r = await fetch(`${API}/sezs/v2/paid`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ commitment: '00'.repeat(32), txid: 'x', rail: 'zec', height: 1, amountCents: 1 }),
  })
  assert.notEqual(r.status, 200)
})

test('web and docs answer on loopback', async () => {
  assert.equal((await fetch(M.urls.web + '/')).status, 200)
  if (M.urls.docs) assert.equal((await fetch(M.urls.docs + '/')).status, 200)
  for (const u of Object.values(M.urls)) if (u) assert.match(u, /^https?:\/\/127\.0\.0\.1:/)
})
