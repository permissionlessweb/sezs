#!/usr/bin/env node
/**
 * Replay a guide trail against the app over the Chrome DevTools Protocol.
 *
 * A trail is a small, deterministic recipe: the same steps a person takes,
 * expressed as selectors and waits. It drives the real app, so the stills and
 * frames it produces show real UI state, not a mock-up.
 *
 *   node scripts/guides/trail-run.mjs \
 *     --trail trails/guides/registration-and-purchase/trail.yaml \
 *     --app http://127.0.0.1:3051 \
 *     --viewport desktop --shots /tmp/trail-shots --trace /tmp/trace.json
 *
 * Actions (all optional except the step id):
 *   goto: /path | url             navigate and wait for hydration
 *   click: css-selector           scroll into view, click
 *   fill: {selector, value}       set a field and fire input/change
 *   press: Key                    dispatch a key press
 *   waitFor: css-selector         wait until visible
 *   waitText: string              wait until body text contains it
 *   waitMs: milliseconds
 *   scroll: top | bottom | selector
 *   upload: {selector, content, name}   set a file input (e.g. a ticket text)
 *   pay: {rail}                   mark the on-screen invoice paid (see below)
 *   eval: expression              evaluate, record the value in the trace
 *   shot: name                    capture a still now
 *
 * `pay` reads `data-pay-commitment` / `data-pay-panel` from the page, then
 * POSTs to the backend `/sezs/v2/paid` sink that the e2e suite uses. Set
 * `SEZS_TRAIL_PAY_CMD` to a command to use a real chain payer instead; it
 * receives SEZS_PAY_COMMITMENT/RAIL/TXID in the environment. The trace records
 * which path ran, so a render never claims a chain payment it did not make.
 *
 * A step may carry `requires: [server|splash|chain|contract|usher]`; the
 * runner skips it (recording why) when SEZS_TRAIL_CAPS does not list that
 * capability. Skips are explicit, never silent passes.
 */
import { execFileSync, spawn } from 'node:child_process'
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs'
import { homedir, tmpdir } from 'node:os'
import { basename, dirname, isAbsolute, join, resolve } from 'node:path'

// ---------------------------------------------------------------- arguments

function arg(name, fallback = undefined) {
  const prefix = `--${name}=`
  const hit = process.argv.find((a) => a.startsWith(prefix))
  if (hit) return hit.slice(prefix.length)
  const ix = process.argv.indexOf(`--${name}`)
  return ix === -1 ? fallback : process.argv[ix + 1] ?? true
}

const ROOT = resolve(import.meta.dirname, '../..')
const trailArg = arg('trail')
if (!trailArg) {
  console.error('usage: trail-run.mjs --trail <file> [--app url] [--viewport desktop|mobile]')
  process.exit(2)
}
const TRAIL = isAbsolute(trailArg) ? trailArg : resolve(ROOT, trailArg)
const APP = String(arg('app', process.env.SEZS_APP || 'http://127.0.0.1:3051')).replace(/\/$/, '')
const BACKEND = String(arg('backend', process.env.SEZS_BACKEND || 'http://127.0.0.1:3058')).replace(/\/$/, '')
const VIEWPORT = String(arg('viewport', 'desktop'))
const DEVICES = VIEWPORT === 'both' ? ['desktop', 'mobile'] : [VIEWPORT]
const PRIMARY_DEVICE = DEVICES[0]
const SHOTS = arg('shots', null)
const TRACE = arg('trace', null)
const VIDEO = arg('video', null)
const ROM = arg('from', null)
const TO = arg('to', null)
const DWELL_MS = Number(arg('dwell', process.env.SEZS_TRAIL_DWELL_MS || 1200))
const FPS = Number(arg('fps', 10))
const CAPS = new Set(String(process.env.SEZS_TRAIL_CAPS || 'server').split(',').map((s) => s.trim()).filter(Boolean))
const PAY_CMD = process.env.SEZS_TRAIL_PAY_CMD || ''
const PROFILE_DIR = process.env.SEZS_TRAIL_PROFILE || ''
const EXTENSION_DIR = process.env.SEZS_TRAIL_EXTENSION || ''
const CHROME_OVERRIDE = process.env.SEZS_TRAIL_CHROME || process.env.SEZS_CHROME || ''

const sizeOf = (device) => device === 'mobile' ? [390, 844] : device === 'tablet' ? [834, 1112] : [1440, 900]
const SIZE = sizeOf(PRIMARY_DEVICE)

// ---------------------------------------------------------------- yaml

function loadTrail(file) {
  const raw = readFileSync(file)
  if (file.endsWith('.json')) return JSON.parse(raw.toString())
  // YAML is parsed by the guide pipeline's Python (PyYAML), so the runner and
  // the orchestrator can never disagree about what a trail says.
  const json = execFileSync('python3', ['-c', 'import sys,yaml,json; json.dump(yaml.safe_load(sys.stdin), sys.stdout)'], {
    input: raw,
    maxBuffer: 8 * 1024 * 1024,
  })
  return JSON.parse(json.toString())
}

const trail = loadTrail(TRAIL)
if (!trail || !Array.isArray(trail.steps)) {
  console.error(`trail-run: ${TRAIL} has no steps list`)
  process.exit(2)
}
if (arg('dump')) {
  console.log(JSON.stringify(trail, null, 2))
  process.exit(0)
}

// ---------------------------------------------------------------- cdp

const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

function findBrowser() {
  const roots = [join(homedir(), 'Library/Caches/ms-playwright'), join(homedir(), '.cache/ms-playwright')]
  for (const root of roots) {
    if (!existsSync(root)) continue
    const dirs = readdirSync(root).filter((d) => d.startsWith('chromium_headless_shell-')).sort().reverse()
    for (const d of dirs) {
      for (const arch of ['mac-arm64', 'mac-x64', 'linux']) {
        const p = join(root, d, `chrome-headless-shell-${arch}`, 'chrome-headless-shell')
        if (existsSync(p)) return p
      }
    }
  }
  return CHROME_OVERRIDE && existsSync(CHROME_OVERRIDE) ? CHROME_OVERRIDE : null
}

function findFfmpeg() {
  try {
    execFileSync('ffmpeg', ['-version'], { stdio: 'ignore' })
    return 'ffmpeg'
  } catch {
    return null
  }
}

async function connect(wsUrl) {
  const ws = new WebSocket(wsUrl)
  await new Promise((res, rej) => {
    ws.addEventListener('open', res, { once: true })
    ws.addEventListener('error', rej, { once: true })
  })
  let id = 0
  const pending = new Map()
  ws.addEventListener('message', (ev) => {
    const msg = JSON.parse(ev.data)
    if (msg.id === undefined) return
    const p = pending.get(msg.id)
    if (!p) return
    pending.delete(msg.id)
    msg.error ? p.reject(new Error(msg.error.message)) : p.resolve(msg.result)
  })
  const send = (method, params = {}) =>
    new Promise((res, rej) => {
      const mid = ++id
      pending.set(mid, { resolve: res, reject: rej })
      ws.send(JSON.stringify({ id: mid, method, params }))
    })
  return { ws, send }
}

const browser = findBrowser()
if (!browser) {
  console.error('trail-run: no headless Chromium found (ms-playwright cache)')
  process.exit(2)
}

const profile = PROFILE_DIR ? resolve(PROFILE_DIR) : mkdtempSync(join(tmpdir(), 'sezs-trail-'))
if (PROFILE_DIR) mkdirSync(profile, { recursive: true })
const framesDir = VIDEO ? mkdtempSync(join(tmpdir(), 'sezs-trail-frames-')) : null
const port = 9100 + Math.floor(Math.random() * 800)
const proc = spawn(browser, [
  '--headless=new', '--disable-gpu', '--hide-scrollbars', '--no-first-run', '--no-default-browser-check',
  '--autoplay-policy=no-user-gesture-required',
  ...(EXTENSION_DIR
    ? [`--load-extension=${resolve(EXTENSION_DIR)}`, `--disable-extensions-except=${resolve(EXTENSION_DIR)}`]
    : []),
  `--remote-debugging-port=${port}`, `--user-data-dir=${profile}`, 'about:blank',
], { stdio: 'ignore' })

const cleanup = () => {
  try { proc.kill('SIGKILL') } catch {}
  if (!PROFILE_DIR) {
    try { rmSync(profile, { recursive: true, force: true }) } catch {}
  }
  try { if (framesDir) rmSync(framesDir, { recursive: true, force: true }) } catch {}
}

const trace = {
  guide: trail.guide || basename(dirname(TRAIL)),
  trail: TRAIL.replace(`${ROOT}/`, ''),
  app: APP,
  profile: PROFILE_DIR || null,
  extension: EXTENSION_DIR || null,
  viewport: VIEWPORT,
  devices: DEVICES,
  caps: [...CAPS],
  startedAt: new Date().toISOString(),
  steps: [],
}
let frameNo = 0
let videoFrames = 0

function note(caption) {
  // Frame captions double as the raw-video spine: the text is not burned in,
  // but each run's trace records which step produced which frames.
  return caption
}

async function shoot(send, name) {
  if (!SHOTS) {
    // Still take the shot so a `shot` action fails loudly if capture is off?
    // No: callers only need the file when SHOTS is set.
    return null
  }
  mkdirSync(SHOTS, { recursive: true })
  const base = String(name).replace(/[^a-zA-Z0-9_.-]/g, '_')
  const files = []
  for (const device of DEVICES) {
    const [w, h] = sizeOf(device)
    await send('Emulation.setDeviceMetricsOverride', {
      width: w, height: h, deviceScaleFactor: 1, mobile: w < 600,
    })
    await sleep(200)
    const shot = await send('Page.captureScreenshot', { format: 'png', captureBeyondViewport: false })
    const file = join(SHOTS, `${base}-${device}.png`)
    writeFileSync(file, Buffer.from(shot.data, 'base64'))
    files.push(file)
  }
  // Leave the primary metrics in place for the next action and for video.
  await send('Emulation.setDeviceMetricsOverride', {
    width: SIZE[0], height: SIZE[1], deviceScaleFactor: 1, mobile: SIZE[0] < 600,
  })
  return files[0]
}

async function holdAndRecord(send, ms) {
  if (!VIDEO) return
  const count = Math.max(1, Math.round((ms / 1000) * FPS))
  for (let n = 0; n < count; n += 1) {
    const shot = await send('Page.captureScreenshot', { format: 'png', captureBeyondViewport: false })
    writeFileSync(join(framesDir, `frame-${String(frameNo).padStart(5, '0')}.png`), Buffer.from(shot.data, 'base64'))
    frameNo += 1
    await sleep(1000 / FPS)
  }
  videoFrames = frameNo
}

async function waitReady(send, timeout = 25_000) {
  const deadline = Date.now() + timeout
  while (Date.now() < deadline) {
    const { result } = await send('Runtime.evaluate', {
      expression: "!!document.body && getComputedStyle(document.body).display !== 'none' && document.body.innerText.trim().length > 12",
      returnByValue: true,
    })
    if (result?.value) return true
    await sleep(200)
  }
  return false
}

async function evaluate(send, expression) {
  const { result, exceptionDetails } = await send('Runtime.evaluate', {
    expression,
    returnByValue: true,
    awaitPromise: true,
  })
  if (exceptionDetails) throw new Error(exceptionDetails.text || 'eval failed')
  return result?.value
}

const visibleExpr = (sel) =>
  `(() => { const el = document.querySelector(${JSON.stringify(sel)}); if (!el) return false;
    const r = el.getBoundingClientRect(); const s = getComputedStyle(el);
    return r.width > 0 && r.height > 0 && s.visibility !== 'hidden' && s.display !== 'none'; })()`

async function waitForSelector(send, sel, timeout = 20_000) {
  const deadline = Date.now() + timeout
  while (Date.now() < deadline) {
    if (await evaluate(send, visibleExpr(sel))) return true
    await sleep(150)
  }
  throw new Error(`timeout waiting for ${sel}`)
}

async function waitForText(send, text, timeout = 25_000) {
  const deadline = Date.now() + timeout
  while (Date.now() < deadline) {
    const body = await evaluate(send, 'document.body ? document.body.innerText : ""')
    if (String(body).includes(text)) return true
    await sleep(200)
  }
  throw new Error(`timeout waiting for text ${JSON.stringify(text)}`)
}

async function click(send, sel) {
  await waitForSelector(send, sel)
  const ok = await evaluate(
    send,
    `(() => { const el = document.querySelector(${JSON.stringify(sel)});
      if (!el) return false; el.scrollIntoView({block: 'center'});
      if (el.disabled) return 'disabled';
      el.click(); return true; })()`,
  )
  if (ok !== true) throw new Error(`click ${sel} -> ${ok}`)
  await sleep(120)
}

async function fill(send, sel, value) {
  await waitForSelector(send, sel)
  await evaluate(
    send,
    `(() => { const el = document.querySelector(${JSON.stringify(sel)});
      if (!el) return false; const proto = el instanceof HTMLTextAreaElement ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype;
      const set = Object.getOwnPropertyDescriptor(proto, 'value').set;
      set.call(el, ${JSON.stringify(String(value))});
      el.dispatchEvent(new Event('input', {bubbles: true}));
      el.dispatchEvent(new Event('change', {bubbles: true})); return true; })()`,
  )
  await sleep(80)
}

async function upload(send, sel, content, name) {
  const file = join(tmpdir(), `sezs-trail-${process.pid}-${Date.now()}-${name || 'payload.txt'}`)
  writeFileSync(file, content)
  const { root } = await send('DOM.getDocument', { depth: -1 })
  const { nodeId } = await send('DOM.querySelector', { nodeId: root.nodeId, selector: sel })
  if (!nodeId) throw new Error(`no file input at ${sel}`)
  await send('DOM.setFileInputFiles', { nodeId, files: [file] })
  await sleep(120)
}

async function scroll(send, where) {
  if (where === 'top') await evaluate(send, 'window.scrollTo(0, 0)')
  else if (where === 'bottom') await evaluate(send, 'window.scrollTo(0, document.documentElement.scrollHeight)')
  else if (where) await evaluate(send, `document.querySelector(${JSON.stringify(where)})?.scrollIntoView({block: 'center'})`)
  await sleep(150)
}

const vars = {}

const subst = (value) => {
  if (typeof value !== 'string') return value
  return value
    .replace(/\{\{var\.([A-Za-z0-9_]+)\}\}/g, (_, name) => {
      if (vars[name] == null) throw new Error(`missing trail variable ${name}`)
      return String(vars[name])
    })
    .replace(/\{\{env\.([A-Z0-9_]+)\}\}/g, (_, name) => {
      const v = process.env[name]
      if (v == null || v === '') throw new Error(`missing environment variable ${name}`)
      return v
    })
}

async function runAction(send, action) {
  const [kind, raw0] = Object.entries(action)[0] || []
  const raw = typeof raw0 === 'string'
    ? subst(raw0)
    : raw0 && typeof raw0 === 'object'
      ? Object.fromEntries(Object.entries(raw0).map(([k, v]) => [k, subst(v)]))
      : raw0
  switch (kind) {
    case 'goto': {
      const url = String(raw).startsWith('http') ? String(raw) : `${APP}${String(raw).startsWith('/') ? '' : '/'}${raw}`
      await send('Page.navigate', { url })
      if (!(await waitReady(send))) throw new Error(`page never became visible: ${url}`)
      // Fonts and first paint.
      await sleep(500)
      return { url }
    }
    case 'click':
      await click(send, raw)
      return null
    case 'fill':
      await fill(send, raw.selector, raw.value)
      return null
    case 'press':
      await evaluate(send, `document.activeElement?.dispatchEvent(new KeyboardEvent('keydown', {key: ${JSON.stringify(raw)}, bubbles: true}))`)
      await sleep(80)
      return null
    case 'waitFor':
      await waitForSelector(send, raw)
      return null
    case 'waitText':
      await waitForText(send, String(raw))
      return null
    case 'waitMs':
      await sleep(Number(raw))
      return null
    case 'scroll':
      await scroll(send, raw)
      return null
    case 'upload':
      await upload(send, raw.selector, raw.content, raw.name)
      return null
    case 'eval': {
      const value = await evaluate(send, String(raw))
      return { value }
    }
    case 'extract': {
      const value = await evaluate(send, String(raw.expr))
      if (value == null || value === '') throw new Error(`extract ${raw.name}: empty`)
      vars[raw.name] = value
      return { variable: raw.name }
    }
    case 'shot':
      return { shot: await shoot(send, raw) }
    case 'pay': {
      const info = await evaluate(
        send,
        `(() => { const el = document.querySelector('[data-pay-panel]');
          if (!el) return null;
          const field = (k) => document.querySelector('[data-pay-field="' + k + '"]')?.textContent || '';
          return { rail: el.getAttribute('data-pay-panel'), commitment: el.getAttribute('data-pay-commitment'),
                   uri: field('uri'), memo: field('memo'), dest: field('dest') }; })()`,
      )
      if (!info?.commitment) throw new Error('pay: no on-screen invoice (data-pay-panel missing)')
      const txid = `trail-${Date.now().toString(36)}`
      if (PAY_CMD) {
        execFileSync('sh', ['-c', PAY_CMD], {
          env: {
            ...process.env,
            SEZS_PAY_COMMITMENT: info.commitment,
            SEZS_PAY_RAIL: info.rail,
            SEZS_PAY_URI: info.uri,
            SEZS_PAY_MEMO: info.memo,
            SEZS_PAY_DEST: info.dest,
            SEZS_PAY_TXID: txid,
          },
          stdio: 'inherit',
          timeout: 15 * 60 * 1000,
        })
        return { path: 'payer-command', rail: info.rail, txid }
      }
      const res = await fetch(`${BACKEND}/sezs/v2/paid`, {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({
          commitment: info.commitment,
          txid,
          rail: info.rail,
          height: 1,
          amountCents: 2000,
        }),
      })
      const body = await res.json().catch(() => ({}))
      if (!res.ok || body.ok === false) throw new Error(`pay sink refused: ${res.status} ${JSON.stringify(body).slice(0, 160)}`)
      return { path: 'dev-paid-sink', rail: info.rail, txid }
    }
    default:
      throw new Error(`unknown action ${kind}`)
  }
}

async function main() {
  let up = false
  for (let i = 0; i < 100; i += 1) {
    try {
      if ((await fetch(`http://127.0.0.1:${port}/json/version`)).ok) { up = true; break }
    } catch {}
    await sleep(100)
  }
  if (!up) throw new Error('browser did not expose the debugging port')

  const target = await (await fetch(`http://127.0.0.1:${port}/json/new?about:blank`, { method: 'PUT' })).json()
  const { ws, send } = await connect(target.webSocketDebuggerUrl)
  await send('Page.enable')
  await send('Runtime.enable')
  await send('DOM.enable')
  await send('Emulation.setDeviceMetricsOverride', {
    width: SIZE[0], height: SIZE[1], deviceScaleFactor: 1, mobile: SIZE[0] < 600,
  })
  // A local staff session: cookie + a browser session record seeded before
  // any app script runs. Both come from `scripts/guides/staff-session.mjs`,
  // which signs the ADR-36 challenge with the session keyring.
  if (process.env.SEZS_TRAIL_SESSION) {
    const raw = process.env.SEZS_TRAIL_SESSION
    await send('Page.addScriptToEvaluateOnNewDocument', {
      source: `try { sessionStorage.setItem('sezs-auth-v1-device', ${JSON.stringify(raw)}) } catch (e) {}`,
    })
  }
  // A signed-in usher session is supplied as `name=value` (cookie), never
  // invented by the runner.
  if (process.env.SEZS_TRAIL_COOKIE) {
    await send('Network.enable')
    const raw = process.env.SEZS_TRAIL_COOKIE
    const at = raw.indexOf('=')
    const name = at === -1 ? 'sezs_splash' : raw.slice(0, at)
    const value = at === -1 ? raw : raw.slice(at + 1)
    await send('Network.setCookie', { name, value, url: APP, path: '/', httpOnly: false })
  }

  let started = !ROM
  for (const step of trail.steps) {
    if (!started) { started = step.id === ROM; if (!started) continue }
    const requires = Array.isArray(step.requires) ? step.requires : []
    const missing = requires.filter((c) => !CAPS.has(c))
    const record = { id: step.id, ok: false, skipped: false, ms: 0, results: [] }
    const t0 = Date.now()
    if (missing.length) {
      record.skipped = true
      record.reason = `missing capabilities: ${missing.join(', ')}`
    } else {
      try {
        for (const action of step.actions || []) {
          const out = await runAction(send, action)
          if (out) record.results.push({ action: note(Object.keys(action)[0]), ...out })
        }
        if (step.expect) await waitForText(send, subst(String(step.expect)))
        record.ok = true
      } catch (e) {
        record.error = e.message
      }
    }
    record.ms = Date.now() - t0
    if (record.ok) {
      const shot = await shoot(send, step.id)
      if (shot) record.shot = shot
    } else {
      // A failed step's screen is the evidence; keep it out of the slot path.
      const shot = await shoot(send, `${step.id}-failed`)
      if (shot) record.failedShot = shot
    }
    await holdAndRecord(send, DWELL_MS)
    trace.steps.push(record)
    const mark = record.ok ? 'ok' : record.skipped ? 'skip' : 'FAIL'
    console.log(`${mark.padEnd(4)} ${step.id}${record.reason ? ` (${record.reason})` : ''}${record.error ? ` (${record.error})` : ''}`)
    if (TO && step.id === TO) break
  }
  ws.close()

  trace.finishedAt = new Date().toISOString()
  trace.ok = trace.steps.every((s) => s.ok || s.skipped)
  if (TRACE) {
    mkdirSync(dirname(TRACE), { recursive: true })
    writeFileSync(TRACE, JSON.stringify(trace, null, 2) + '\n')
  }

  if (VIDEO && videoFrames > 0) {
    const ffmpeg = findFfmpeg()
    if (!ffmpeg) throw new Error('video requested but ffmpeg is not on PATH')
    mkdirSync(dirname(VIDEO), { recursive: true })
    execFileSync(ffmpeg, [
      '-y', '-loglevel', 'error',
      '-framerate', String(FPS),
      '-i', join(framesDir, 'frame-%05d.png'),
      '-c:v', 'libx264', '-pix_fmt', 'yuv420p', '-r', String(FPS),
      '-vf', 'scale=trunc(iw/2)*2:trunc(ih/2)*2',
      VIDEO,
    ], { stdio: 'inherit' })
    console.log(`video ${VIDEO} (${videoFrames} frames)`)
  }

  const failed = trace.steps.filter((s) => !s.ok && !s.skipped)
  const skipped = trace.steps.filter((s) => s.skipped)
  console.log(`trail-run: ${trace.steps.length - failed.length - skipped.length} ok, ${skipped.length} skipped, ${failed.length} failed`)
  process.exitCode = failed.length ? 1 : 0
}

main().catch((e) => {
  console.error(`trail-run: ${e.message}`)
  process.exitCode = 1
}).finally(cleanup)
