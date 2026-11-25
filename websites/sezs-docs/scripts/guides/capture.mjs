// Guide capture: drive the production app build headlessly and save one still per step.
//
// Reads a JSON plan on stdin (written by guides.py from docs/guides/capture.yaml).
// Serves the production static export on 127.0.0.1 under its base path, opens each
// step in a fresh headless Chromium over CDP, performs the listed actions, and writes
// WebP stills plus a manifest. Nothing here signs, pays, or stores a key: steps that
// need a wallet, a camera, or a signed-in role are listed as manual in the plan.
import { spawn } from 'node:child_process'
import { createReadStream, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs'
import { createServer, request as httpRequest } from 'node:http'
import { tmpdir } from 'node:os'
import { extname, join, normalize } from 'node:path'
import { setTimeout as delay } from 'node:timers/promises'

const plan = JSON.parse(readFileSync(0, 'utf8'))
const HOST = '127.0.0.1'
const PORT = Number(plan.port || 3079)
const CDP_PORT = Number(plan.cdp_port || 9252)
const BASE = String(plan.base_path || '/alpha/sezs').replace(/\/$/, '')
const OUT = plan.out_dir
const APP = plan.app_out
const API = String(plan.api_upstream || '').trim()
const FORBID = (plan.forbid || []).map((s) => new RegExp(s, 'i'))
const SIZES = { mobile: [390, 844, 2, true], desktop: [1280, 860, 1, false] }

if (!APP || !existsSync(join(APP, 'index.html'))) {
  console.error(`guides: no production app build at ${APP} (run \`just build\` or set SEZS_GUIDES_APP_OUT)`)
  process.exit(2)
}
if (API) {
  const u = new URL(API)
  if (u.hostname !== '127.0.0.1') {
    console.error('guides: SEZS_GUIDES_API must be a 127.0.0.1 upstream')
    process.exit(2)
  }
}

const TYPES = {
  '.html': 'text/html; charset=utf-8', '.js': 'text/javascript', '.mjs': 'text/javascript', '.css': 'text/css',
  '.json': 'application/json', '.svg': 'image/svg+xml', '.png': 'image/png', '.jpg': 'image/jpeg', '.webp': 'image/webp',
  '.woff2': 'font/woff2', '.woff': 'font/woff', '.wasm': 'application/wasm', '.ico': 'image/x-icon', '.txt': 'text/plain',
}

const resolveStatic = (rel) => {
  const clean = normalize(decodeURIComponent(rel)).replace(/^(\.\.[/\\])+/, '')
  const p = join(APP, clean)
  if (!p.startsWith(APP)) return null
  const tries = [p, `${p}.html`, join(p, 'index.html')]
  for (const t of tries) if (existsSync(t) && statSync(t).isFile()) return t
  return null
}

const server = createServer((req, res) => {
  const url = new URL(req.url, `http://${HOST}:${PORT}`)
  if (url.pathname.startsWith(`${BASE}/api/`)) {
    if (!API) {
      res.writeHead(503, { 'content-type': 'application/json' })
      res.end(JSON.stringify({ ok: false, error: 'api_unavailable' }))
      return
    }
    const up = new URL(API)
    const fwd = httpRequest(
      { host: up.hostname, port: up.port, method: req.method, path: url.pathname.slice(`${BASE}/api`.length) + url.search, headers: { ...req.headers, host: `${up.hostname}:${up.port}` } },
      (r) => { res.writeHead(r.statusCode || 502, r.headers); r.pipe(res) }
    )
    fwd.on('error', () => { res.writeHead(502); res.end() })
    req.pipe(fwd)
    return
  }
  if (!url.pathname.startsWith(`${BASE}/`) && url.pathname !== BASE) {
    res.writeHead(404); res.end(); return
  }
  const file = resolveStatic(url.pathname.slice(BASE.length) || '/')
  if (!file) {
    const nf = join(APP, '404.html')
    res.writeHead(404, { 'content-type': TYPES['.html'] })
    if (existsSync(nf)) createReadStream(nf).pipe(res)
    else res.end()
    return
  }
  res.writeHead(200, { 'content-type': TYPES[extname(file)] || 'application/octet-stream' })
  createReadStream(file).pipe(res)
})
await new Promise((r) => server.listen(PORT, HOST, r))

const findChrome = () => {
  if (process.env.CHROME) return process.env.CHROME
  const roots = [join(process.env.HOME || '', 'Library/Caches/ms-playwright'), join(process.env.HOME || '', '.cache/ms-playwright')]
  for (const root of roots) {
    if (!existsSync(root)) continue
    const dir = readdirSync(root).filter((d) => d.startsWith('chromium_headless_shell-')).sort().pop()
    if (!dir) continue
    for (const sub of ['chrome-headless-shell-mac-arm64/chrome-headless-shell', 'chrome-headless-shell-linux64/chrome-headless-shell', 'chrome-linux/headless_shell']) {
      const p = join(root, dir, sub)
      if (existsSync(p)) return p
    }
  }
  return null
}
const CHROME = findChrome()
if (!CHROME) {
  console.error('guides: no headless Chromium found (install Playwright browsers or set CHROME)')
  server.close()
  process.exit(2)
}

const profile = mkdtempSync(join(tmpdir(), 'sezs-guides-chrome-'))
const proc = spawn(CHROME, ['--headless=new', '--disable-gpu', '--no-first-run', `--remote-debugging-address=${HOST}`, `--remote-debugging-port=${CDP_PORT}`, `--user-data-dir=${profile}`, '--remote-allow-origins=*', 'about:blank'], { stdio: 'ignore' })

const cdpJson = async (path) => {
  for (let i = 0; i < 40; i++) {
    try { return await (await fetch(`http://${HOST}:${CDP_PORT}${path}`)).json() } catch { await delay(250) }
  }
  throw new Error('guides: Chromium did not open its debugging port')
}

const connect = async () => {
  const list = (await cdpJson('/json/list')).filter((t) => t.type === 'page')
  if (!list.length) throw new Error('guides: Chromium has no page target')
  const ws = new WebSocket(list[0].webSocketDebuggerUrl)
  await new Promise((r, j) => { ws.addEventListener('open', r); ws.addEventListener('error', j) })
  let id = 0
  const pend = new Map()
  ws.addEventListener('message', (e) => {
    const m = JSON.parse(e.data)
    if (m.id && pend.has(m.id)) { pend.get(m.id)(m); pend.delete(m.id) }
  })
  const send = (method, params = {}) => new Promise((r) => { const n = ++id; pend.set(n, r); ws.send(JSON.stringify({ id: n, method, params })) })
  return { ws, send }
}

const evaluate = async (send, expression) => {
  const r = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true })
  return r.result?.result?.value
}

const waitText = async (send, text, ms = 15000) => {
  const want = text ? JSON.stringify(String(text)) : 'null'
  const end = Date.now() + ms
  while (Date.now() < end) {
    const ok = await evaluate(send, `(() => { const t = document.body ? document.body.innerText : ''; const w = ${want}; return w ? t.toLowerCase().includes(w.toLowerCase()) : t.length > 120 })()`)
    if (ok) return true
    await delay(300)
  }
  return false
}

const clickText = (text) => `(() => {
  const want = ${JSON.stringify(String(text))}.toLowerCase()
  const els = [...document.querySelectorAll('button, a, [role="button"], [role="tab"], [role="option"], summary, label')]
  const el = els.find((e) => (e.innerText || e.getAttribute('aria-label') || '').trim().toLowerCase() === want)
    || els.find((e) => (e.innerText || '').trim().toLowerCase().startsWith(want))
  if (!el) return false
  el.scrollIntoView({ block: 'center' }); el.click(); return true
})()`

const clickSel = (sel) => `(() => { const el = document.querySelector(${JSON.stringify(sel)}); if (!el) return false; el.scrollIntoView({ block: 'center' }); el.click(); return true })()`

const scrollTo = (what) => `(() => {
  const w = ${JSON.stringify(String(what))}
  let el = null
  try { el = document.querySelector(w) } catch {}
  if (!el) {
    const all = [...document.querySelectorAll('h1, h2, h3, h4, legend, label, p, button')]
    el = all.find((e) => (e.innerText || '').trim().toLowerCase().startsWith(w.toLowerCase()))
  }
  if (!el) return false
  el.scrollIntoView({ block: 'start' }); window.scrollBy(0, -24); return true
})()`

mkdirSync(OUT, { recursive: true })
const results = []
try {
  const { send, ws } = await connect()
  await send('Page.enable')
  await send('Runtime.enable')
  await send('Network.enable')
  const origin = `http://${HOST}:${PORT}`
  for (const step of plan.steps) {
    const key = `${step.guide}/${step.id}`
    const [w, h, dpr, mobile] = SIZES[step.viewport || 'mobile'] || SIZES.mobile
    const rec = { key, route: step.route, viewport: step.viewport || 'mobile', ok: false, note: '' }
    try {
      // Every step starts signed out, with no ticket, key, or session in storage.
      await send('Page.navigate', { url: 'about:blank' })
      await send('Network.clearBrowserCookies')
      await send('Storage.clearDataForOrigin', { origin, storageTypes: 'all' })
      await send('Emulation.setDeviceMetricsOverride', { width: w, height: h, deviceScaleFactor: dpr, mobile })
      await send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-reduced-motion', value: 'reduce' }] })
      await send('Page.navigate', { url: `http://${HOST}:${PORT}${BASE}${step.route}` })
      if (!(await waitText(send, step.wait_text, step.timeout_ms || 20000))) throw new Error(`timed out waiting for ${JSON.stringify(step.wait_text || 'page text')}`)
      await delay(step.settle_ms ?? 1500)
      for (const a of step.actions || []) {
        if (a.click_text && !(await evaluate(send, clickText(a.click_text)))) throw new Error(`no control labelled ${JSON.stringify(a.click_text)}`)
        if (a.click && !(await evaluate(send, clickSel(a.click)))) throw new Error(`no element ${a.click}`)
        if (a.scroll_to && !(await evaluate(send, scrollTo(a.scroll_to)))) throw new Error(`nothing to scroll to: ${a.scroll_to}`)
        if (a.wait_text && !(await waitText(send, a.wait_text, a.timeout_ms || 15000))) throw new Error(`timed out waiting for ${JSON.stringify(a.wait_text)}`)
        await delay(a.settle_ms ?? 900)
      }
      const text = String(await evaluate(send, 'document.body ? document.body.innerText : ""'))
      const hit = FORBID.find((re) => re.test(text))
      if (hit) throw new Error(`page text matched a publish guard (${hit.source}); still not saved`)
      const shot = await send('Page.captureScreenshot', { format: 'webp', quality: 82, captureBeyondViewport: false })
      if (!shot.result?.data) throw new Error('screenshot failed')
      const dir = join(OUT, step.guide)
      mkdirSync(dir, { recursive: true })
      const file = join(dir, `${step.id}.webp`)
      writeFileSync(file, Buffer.from(shot.result.data, 'base64'))
      Object.assign(rec, { ok: true, file: `${step.guide}/${step.id}.webp`, width: w, height: h })
    } catch (e) {
      rec.note = String(e.message || e)
      if (process.env.SEZS_GUIDES_DEBUG === '1') {
        const t = String(await evaluate(send, 'document.body ? document.body.innerText : ""').catch(() => ''))
        rec.note += ` | page text: ${t.replace(/\s+/g, ' ').slice(0, 400)}`
      }
    }
    console.error(`${rec.ok ? 'captured' : 'skipped '} ${key}${rec.note ? ` — ${rec.note}` : ''}`)
    results.push(rec)
  }
  ws.close()
} finally {
  proc.kill()
  await new Promise((r) => (proc.exitCode !== null ? r() : proc.once('exit', r)))
  server.close()
  try {
    rmSync(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 })
  } catch {
    /* a temp profile left behind is harmless */
  }
}
process.stdout.write(JSON.stringify(results))
