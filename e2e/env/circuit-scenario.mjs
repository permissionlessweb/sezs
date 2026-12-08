/**
 * Circuit scenario against a running env that was brought up with
 * SEZS_E2E_CIRCUIT=1.
 *
 * Issues real tickets: Poseidon commitments of secrets kept in the env
 * (mode 0600, never printed), paid as shielded regtest transfers. circuit-e2e
 * then proves them, publishes the guest root with a real frost-ed25519
 * signature, and submits ConsumeTicket so the chain verifies sezs_consume_v2.
 * Track A calls ragu_verify. Track B stores the Flock footer and calls
 * proof_instance_verify. A missing dependency is a failure, not a skip.
 */
import { spawnSync } from 'node:child_process'
import { chmodSync, existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { homedir } from 'node:os'
import { payInvoice } from './real.mjs'

const manifestPath = process.env.SEZS_E2E_MANIFEST
if (!manifestPath) throw new Error('SEZS_E2E_MANIFEST is required')
if (process.env.SEZS_E2E_CIRCUIT !== '1') throw new Error('SEZS_E2E_CIRCUIT=1 is required')

const M = JSON.parse(readFileSync(manifestPath, 'utf8'))
const circuits = process.env.SEZS_CIRCUITS_SRC || join(homedir(), 'abstract/_worktrees/sezs-circuits')
const bin = process.env.SEZS_CIRCUIT_E2E_BIN || join(circuits, 'circuits/target/release/circuit-e2e')
const repo = process.env.SEZS_E2E_REPO || join(homedir(), 'abstract/_worktrees/sezs-e2e-circuits')
process.env.SEZS_PQ_HOST_WASM = process.env.SEZS_PQ_HOST_WASM || join(repo, 'contracts/artifacts/pq_host_meter.wasm')
if (!existsSync(process.env.SEZS_PQ_HOST_WASM)) {
  throw new Error(`missing meter wasm at ${process.env.SEZS_PQ_HOST_WASM}`)
}
const log = (...a) => console.log('[circuit]', ...a)

const runBin = (args) => {
  const r = spawnSync(bin, args, {
    encoding: 'utf8',
    env: {
      ...process.env,
      SEZS_E2E_FROST_KEYS: join(M.root, 'keys/guest-root-frost.bin'),
      // Host terpd ValidateBasic reads this. 256MiB covers the 178082816-byte
      // Ligerito verifying-key body. The chain container sets the same value.
      MAX_CIRCUIT_SIZE: process.env.MAX_CIRCUIT_SIZE || '268435456',
    },
  })
  if (r.error) throw new Error(`circuit-e2e (${bin}): ${r.error.message}`)
  if (r.stdout) process.stdout.write(r.stdout)
  if (r.status !== 0) throw new Error(`circuit-e2e ${args[0]} exited ${r.status}: ${(r.stderr || '').slice(0, 800)}`)
}

const dir = join(M.root, 'circuit')
mkdirSync(dir, { recursive: true, mode: 0o700 })
chmodSync(dir, 0o700)
const guests = process.env.SEZS_E2E_CIRCUIT_GUESTS || '3'
runBin(['prepare', '--out', dir, '--event', M.event.id, '--sku', M.event.tier, '--n', guests])
const { commitments } = JSON.parse(readFileSync(join(dir, 'commitments.json'), 'utf8'))

const post = async (path, body) => {
  const res = await fetch(M.urls.backend + path, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(body),
  })
  const json = await res.json().catch(() => null)
  if (res.status !== 200 || !json || json.ok === false) {
    throw new Error(`POST ${path}: HTTP ${res.status} ${JSON.stringify(json).slice(0, 240)}`)
  }
  return json
}

const paid = []
for (let i = 0; i < commitments.length; i++) {
  const c = commitments[i]
  const inv = await post('/sezs/v2/invoice', { rail: 'zec', commitment: c, sku: M.event.tier, eventId: M.event.id })
  const invoice = inv.invoice
  if (!invoice) throw new Error('invoice response has no invoice')
  if (String(invoice.commitment).toLowerCase() !== c.toLowerCase()) throw new Error('server rewrote the ticket commitment')
  const r = await payInvoice(invoice)
  paid.push({ commitment: c, txid: r.txid, detectedMs: r.detectedMs, status: r.status })
  log(`ticket ${i} paid in ${r.detectedMs}ms`)
}
writeFileSync(join(dir, 'paid.json'), JSON.stringify({ tickets: paid }, null, 2))

const leavesRes = await fetch(`${M.urls.backend}/sezs/v2/leaves`)
const leaves = await leavesRes.json()
if (!leavesRes.ok || !leaves.ok) throw new Error(`leaves HTTP ${leavesRes.status}`)
writeFileSync(join(dir, 'leaves.json'), JSON.stringify(leaves))
log(`guest list has ${leaves.leafCount} leaves`)

runBin([
  'run', '--manifest', manifestPath,
  '--secrets', join(dir, 'secrets.json'),
  '--paid', join(dir, 'paid.json'),
  '--leaves', join(dir, 'leaves.json'),
])

const report = JSON.parse(readFileSync(join(M.root, 'circuit-report.json'), 'utf8'))
const gaps = []
for (const id of ['tachyon-pcd', 'ligerito-tree']) {
  const on = report.variants?.[id]?.onChain
  if (on?.status !== 'pass') gaps.push(`${id}: ${on?.reason || on?.status || 'no on-chain gas'}`)
}
M.scenarios = M.scenarios || {}
M.scenarios['circuit-consume'] = {
  status: report.ok ? 'ready' : (report.status || 'failed'),
  walkthrough: ['circuit-consume'],
  data: {
    zkid: report.zkid, leafCount: report.leafCount, root: report.root,
    tickets: report.tickets, variants: report.variants,
  },
  gaps,
}
writeFileSync(manifestPath, JSON.stringify(M, null, 2))
if (gaps.length) throw new Error(`pq host gas: ${gaps.join(' | ')}`)
if (!report.ok) throw new Error(`circuit scenario ${report.status || 'failed'}: ${report.reason || report.error || 'see circuit-report.json'}`)
log('pass')
