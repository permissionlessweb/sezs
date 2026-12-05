/**
 * Record walkthrough scenarios from the ephemeral e2e env (desktop + mobile).
 *
 *   SEZS_E2E_MANIFEST=<root>/manifest.json node e2e/recorder/record.mjs [scenario ...]
 *
 * Each scenario drives the real webapp (same-origin /sezs proxy to the env's
 * sezs-server, chain reads from the env's ict-rs chain) and asserts what it
 * shows. Output per scenario and viewport: <viewport>.webm (video sized to
 * the viewport, so poster and playback share one aspect ratio), step
 * screenshots, and steps.json with timings and pass/fail. A scenario that
 * cannot complete is reported as failed, never papered over.
 */
import { mkdirSync, readFileSync, renameSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { chromium } from 'playwright-core'
import { guestAddress, payInvoice, readSignInCode } from '../env/real.mjs'

const M = JSON.parse(readFileSync(process.env.SEZS_E2E_MANIFEST, 'utf8'))
const WEB = M.urls.web
const wanted = process.argv.slice(2).length ? process.argv.slice(2) : ['zec-purchase', 'email-signin', 'tickets-page']

const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

// Open the sign-in surface and select the Email method.
const openEmailSignIn = async (page, step) => {
  await step('open-app', async () => {
    await page.goto(WEB + '/', { waitUntil: 'networkidle' })
  })
  await step('open-sign-in', async () => {
    const email = page.locator('[data-sezs="email-signin-email"]')
    if (await email.isVisible().catch(() => false)) return
    // Header control (src/auth/WalletControl.tsx) opens the shared SignInModal.
    await page.locator('button.rail-wallet').first().click({ timeout: 15000 })
    await page.getByRole('dialog', { name: /sign in/i }).waitFor({ state: 'visible', timeout: 15000 })
  })
  await step('choose-email', async () => {
    const email = page.locator('[data-sezs="email-signin-email"]')
    if (await email.isVisible().catch(() => false)) return
    // Adapter list in SignInShell: data-sezs="signin-<adapter id>".
    await page.locator('[data-sezs="signin-email"]').click({ timeout: 15000 })
    await email.waitFor({ state: 'visible', timeout: 15000 })
  })
}

const SCENARIOS = {
  'email-signin': async (page, step, vp) => {
    // A guest on their own mail domain; the code arrives over SMTP
    // (sezs-server -> usher MTA -> guest MX) and is read from that Maildir.
    const email = guestAddress(`rec-${vp}-${Date.now().toString(36)}`)
    const t0 = Date.now() - 1000
    await openEmailSignIn(page, step)
    await step('enter-email', async () => {
      await page.locator('[data-sezs="email-signin-email"]').fill(email)
      await page.locator('[data-sezs="email-signin-submit"]').click()
      await page.locator('[data-sezs="email-signin-code"]').waitFor({ state: 'visible', timeout: 15000 })
    })
    let code = ''
    await step('code-in-guest-mailbox', async () => {
      const got = await readSignInCode(email, { after: t0 })
      code = got.code
      return { to: email, hops: got.hops, received: got.received }
    })
    await step('enter-code', async () => {
      await page.locator('[data-sezs="email-signin-code"]').fill(code)
      await page.locator('[data-sezs="email-signin-submit"]').click()
    })
    await step('signed-in', async () => {
      // Verified: the code form goes away and the session answers for this email.
      await page.locator('[data-sezs="email-signin-code"]').waitFor({ state: 'detached', timeout: 20000 })
      const s = await page.evaluate(async () => {
        const r = await fetch('/sezs/auth/email/session', { credentials: 'include' })
        return r.json()
      })
      if (!s?.ok || s.email !== email || s.kind !== 'email') throw new Error(`session not established: ${JSON.stringify(s)}`)
    })
  },
  // Buy a ticket in the webapp and pay its ZIP-321 request from a real regtest
  // wallet; the page flips to paid only after sezs-zec-watcher reports it.
  'zec-purchase': async (page, step) => {
    let commitment = ''
    await step('open-tickets', async () => {
      await page.goto(WEB + '/tickets/', { waitUntil: 'networkidle' })
    })
    await step('choose-zec', async () => {
      await page.locator('[data-sezs="tickets-rail-zec"]').click({ timeout: 20000 })
      await page.locator('[data-sezs="checkout-open"]').click({ timeout: 15000 })
    })
    await step('request-invoice', async () => {
      await page.locator('[data-sezs="checkout-start"]').click({ timeout: 15000 })
      const block = page.locator('[data-pay-commitment]').first()
      await block.waitFor({ state: 'visible', timeout: 30000 })
      commitment = await block.getAttribute('data-pay-commitment')
      await page.locator('[data-sezs="pay-details-toggle"]').first().click().catch(() => {})
      return { commitment }
    })
    await step('pay-from-regtest-wallet', async () => {
      // The same invoice the page shows (re-request by commitment returns it).
      const r = await fetch(M.urls.backend + '/sezs/v2/invoice', {
        method: 'POST', headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ rail: 'zec', commitment, sku: M.event.tier, eventId: M.event.id }),
      })
      const j = await r.json()
      if (!j.ok || !j.reused) throw new Error(`invoice lookup: ${JSON.stringify(j).slice(0, 200)}`)
      const paid = await payInvoice(j.invoice)
      return { txid: paid.txid, amountZat: j.invoice.amountZat, memo: j.invoice.memo, dest: j.invoice.dest, detectedMs: paid.detectedMs }
    })
    await step('payment-confirmed-in-app', async () => {
      await page.getByText('Payment is on the guest list', { exact: false }).waitFor({ state: 'visible', timeout: 30000 })
      await sleep(1500)
    })
  },
  'tickets-page': async (page, step) => {
    await step('open-tickets', async () => {
      await page.goto(WEB + '/tickets/', { waitUntil: 'networkidle' })
    })
  },
}

const outRoot = join(M.root, 'recordings')
const browser = await chromium.launch({ headless: true })
const summary = []
let failed = 0
for (const id of wanted) {
  const fn = SCENARIOS[id]
  if (!fn) { console.error(`[rec] unknown scenario ${id} (have: ${Object.keys(SCENARIOS).join(', ')})`); failed++; continue }
  for (const [vp, v] of Object.entries(M.viewports)) {
    const dir = join(outRoot, id, vp)
    mkdirSync(dir, { recursive: true })
    const size = { width: v.width, height: v.height }
    const ctx = await browser.newContext({
      viewport: size, deviceScaleFactor: v.deviceScaleFactor || 1, isMobile: !!v.isMobile, hasTouch: !!v.hasTouch,
      recordVideo: { dir, size },
    })
    const page = await ctx.newPage()
    const steps = []
    const t0 = Date.now()
    let n = 0
    const step = async (name, f) => {
      const s = { step: name, startMs: Date.now() - t0 }
      try {
        const data = await f()
        if (data) s.data = data
        s.ok = true
      } catch (e) {
        s.ok = false
        s.error = String(e?.message || e).split('\n')[0]
        throw e
      } finally {
        s.endMs = Date.now() - t0
        n += 1
        await page.screenshot({ path: join(dir, `${String(n).padStart(2, '0')}-${name}.png`) }).catch(() => {})
        steps.push(s)
        console.log(`[rec] ${id}/${vp} ${s.ok ? 'ok  ' : 'FAIL'} ${name}${s.error ? ' — ' + s.error : ''}`)
      }
    }
    let ok = true
    try { await fn(page, step, vp) } catch { ok = false }
    const video = page.video()
    await ctx.close()
    if (video) { try { renameSync(await video.path(), join(dir, `${vp}.webm`)) } catch { /* keep generated name */ } }
    writeFileSync(join(dir, 'steps.json'), JSON.stringify({ scenario: id, viewport: vp, size, ok, steps, web: WEB, envId: M.id }, null, 2))
    summary.push({ scenario: id, viewport: vp, ok, dir })
    if (!ok) failed++
  }
}
await browser.close()
writeFileSync(join(outRoot, 'summary.json'), JSON.stringify(summary, null, 2))
console.log(`[rec] ${summary.filter((s) => s.ok).length}/${summary.length} recordings ok -> ${outRoot}`)
process.exit(failed ? 1 : 0)
