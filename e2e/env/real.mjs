/**
 * Real-flow helpers for the e2e env (scripts/e2e/env.sh). No shortcuts:
 *
 *  payInvoice(invoice)  pays a ZEC invoice from the env's buyer wallet: a real
 *      shielded Orchard transfer (sezs-zec-regtest-wallet, real proofs) to the
 *      invoice's destination with its `sezs1:` memo, broadcast to the regtest
 *      chain. It then waits for the real sezs-zec-watcher to see it confirmed
 *      and report it, i.e. for the server to say "paid".
 *  guestAddress(name)   <name>@<name>.guest.e2e.local (own subdomain per guest)
 *  readSignInCode(addr) reads the newest SEZS sign-in code from that guest's
 *      Maildir on the guest MX, which received it over SMTP from the usher MTA.
 *
 * Both read the env manifest (SEZS_E2E_MANIFEST). Key material stays in the
 * wallet directories; nothing here prints it.
 */
import { execFile } from 'node:child_process'
import { existsSync, mkdirSync, readdirSync, readFileSync, rmSync, statSync } from 'node:fs'
import { join } from 'node:path'
import { promisify } from 'node:util'

const run = promisify(execFile)
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

export const manifest = () => {
  const p = process.env.SEZS_E2E_MANIFEST
  if (!p || !existsSync(p)) return null
  return JSON.parse(readFileSync(p, 'utf8'))
}

const repo = new URL('../..', import.meta.url).pathname
const walletBin = () =>
  process.env.SEZS_ZEC_REGTEST_WALLET ||
  join(repo, 'crates/sezs-zec-watcher/target/release/sezs-zec-regtest-wallet')

const wallet = async (M, args, dir = M.zec.buyer.dir) => {
  const { stdout } = await run(walletBin(), [args[0], '--dir', dir, ...args.slice(1)], {
    env: { ...process.env, SEZS_ZEC_LIGHTWALLETD: M.zec.lightwalletd },
    maxBuffer: 1 << 20,
  })
  const line = stdout.trim().split('\n').pop()
  return JSON.parse(line)
}

// One spender at a time: the buyer wallet is one sqlite DB and its notes.
const withLock = async (M, fn) => {
  const lock = join(M.root, 'zec', 'buyer.lock')
  for (let i = 0; ; i++) {
    try { mkdirSync(lock); break } catch {
      // A crashed holder must not wedge the suite forever.
      try { if (Date.now() - statSync(lock).mtimeMs > 120_000) rmSync(lock, { recursive: true }) } catch {}
      if (i > 600) throw new Error('buyer wallet lock timeout')
      await sleep(200)
    }
  }
  try { return await fn() } finally { rmSync(lock, { recursive: true, force: true }) }
}

/** New throwaway regtest wallet (e.g. an artist payout address). Returns its UA. */
export const newRegtestAddress = async (label) => {
  const M = manifest()
  const dir = join(M.root, 'zec', `wallet-${label.replace(/[^a-z0-9-]/gi, '-').toLowerCase()}-${Date.now()}`)
  const k = await wallet(M, ['keygen'], dir)
  return { ua: k.ua, taddr: k.taddr, dir }
}

/**
 * Pay `invoice` (the server's public invoice: dest, memo, amountZat, commitment)
 * for real; resolves after the watcher-reported payment flips it to "paid".
 */
export const payInvoice = async (invoice, { timeoutMs = 120_000 } = {}) => {
  const M = manifest()
  if (!M?.zec) throw new Error('no zec section in the env manifest')
  if (!invoice?.dest || !invoice?.memo || !invoice?.amountZat) {
    throw new Error(`invoice is not payable: ${JSON.stringify({ dest: !!invoice?.dest, memo: invoice?.memo, amountZat: invoice?.amountZat })}`)
  }
  const t0 = Date.now()
  const txid = await withLock(M, async () => {
    let last = ''
    // Change from the previous payment needs a block (~2s) to become spendable.
    for (let i = 0; i < 60; i++) {
      try {
        await wallet(M, ['sync'])
        const r = await wallet(M, ['send', '--to', invoice.dest, '--zat', String(invoice.amountZat), '--memo', invoice.memo])
        return r.txids[0]
      } catch (e) {
        last = String(e.stderr || e.message || e).slice(-300)
        if (!/insufficient|Insufficient|balance|not enough|anchor|spendable/i.test(last)) throw new Error(`regtest send failed: ${last}`)
        await sleep(1000)
      }
    }
    throw new Error(`regtest send never found spendable funds: ${last}`)
  })
  const sentMs = Date.now() - t0
  const api = M.urls.backend
  for (;;) {
    const r = await fetch(`${api}/sezs/v2/paid?commitment=${invoice.commitment}`)
    const j = await r.json().catch(() => ({}))
    if (j.status === 'paid') {
      return { txid, status: 'paid', sentMs, detectedMs: Date.now() - t0 }
    }
    if (Date.now() - t0 > timeoutMs) throw new Error(`tx ${txid} not reported paid within ${timeoutMs}ms (status ${j.status})`)
    await sleep(500)
  }
}

export const guestAddress = (name) => {
  const M = manifest()
  const dom = M?.mail?.guestDomain || 'guest.e2e.local'
  const n = name.toLowerCase().replace(/[^a-z0-9-]/g, '-')
  return `${n}@${n}.${dom}`
}

const decodeBody = (raw) => {
  const [head, ...rest] = raw.split(/\r?\n\r?\n/)
  let body = rest.join('\n\n')
  const enc = /^content-transfer-encoding:\s*(\S+)/im.exec(head)?.[1]?.toLowerCase()
  if (enc === 'base64') body = Buffer.from(body.replace(/\s+/g, ''), 'base64').toString('utf8')
  if (enc === 'quoted-printable') {
    body = body.replace(/=\r?\n/g, '').replace(/=([0-9A-F]{2})/gi, (_, h) => String.fromCharCode(parseInt(h, 16)))
  }
  return { head, body }
}

/** Messages in a guest's Maildir (new/ and cur/), newest first. */
export const guestMessages = (addr) => {
  const M = manifest()
  const [local, domain] = addr.split('@')
  const base = join(M.mail.guestMaildir, domain, local)
  const out = []
  for (const sub of ['new', 'cur']) {
    const d = join(base, sub)
    if (!existsSync(d)) continue
    for (const f of readdirSync(d)) {
      const p = join(d, f)
      const raw = readFileSync(p, 'utf8')
      out.push({ file: p, mtime: statSync(p).mtimeMs, raw, ...decodeBody(raw) })
    }
  }
  return out.sort((a, b) => b.mtime - a.mtime)
}

export const readSignInCode = async (addr, { timeoutMs = 30_000, after = 0 } = {}) => {
  const t0 = Date.now()
  while (Date.now() - t0 < timeoutMs) {
    for (const m of guestMessages(addr)) {
      if (m.mtime < after) continue
      const code = /sign-in code is (\d{6})/.exec(m.body)?.[1]
      if (code) {
        const received = (m.head.match(/^Received:.*(?:\r?\n[ \t].*)*/gim) || []).map((h) => h.replace(/\s+/g, ' ').trim())
        return { code, file: m.file, hops: received.length, received }
      }
    }
    await sleep(200)
  }
  throw new Error(`no sign-in code reached ${addr}'s mailbox within ${timeoutMs}ms`)
}
