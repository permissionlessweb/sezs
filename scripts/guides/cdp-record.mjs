#!/usr/bin/env node
/**
 * Record a short MP4 of a live page over CDP: capture frames, then encode.
 *
 *   node scripts/guides/cdp-record.mjs <url> <out.mp4> [seconds] [width] [height] [--scroll]
 *
 * Frames come from `Page.captureScreenshot` at ~10 fps rather than
 * `Page.startScreencast`, because a static page emits almost no screencast
 * frames. `--scroll` walks the page top to bottom across the clip, which is
 * what a walkthrough of a long page looks like.
 *
 * This is the dependency-free half of the walkthrough harness: it records what
 * the app renders. Interacting (clicking a tier, paying) needs a scripted
 * step, which the flow coverage doc tracks as the next layer.
 */
import { spawn } from 'node:child_process'
import { existsSync, mkdirSync, mkdtempSync, readdirSync, rmSync, writeFileSync } from 'node:fs'
import { homedir, tmpdir } from 'node:os'
import { dirname, join } from 'node:path'

const args = process.argv.slice(2)
const scroll = args.includes('--scroll')
const positional = args.filter((a) => !a.startsWith('--'))
const [url, out, secondsArg, wArg, hArg] = positional
if (!url || !out) {
  console.error('usage: cdp-record.mjs <url> <out.mp4> [seconds] [width] [height] [--scroll]')
  process.exit(2)
}
const seconds = Number(secondsArg || 3)
const width = Number(wArg || 1440)
const height = Number(hArg || 900)
const fps = 10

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
  return null
}

function findFfmpeg() {
  // Prefer a real ffmpeg on PATH (the Playwright build is a minimal encoder
  // and may not carry libx264); fall back to the bundled one.
  const roots = [join(homedir(), 'Library/Caches/ms-playwright'), join(homedir(), '.cache/ms-playwright')]
  for (const root of roots) {
    if (!existsSync(root)) continue
    for (const d of readdirSync(root).filter((x) => x.startsWith('ffmpeg-')).sort().reverse()) {
      for (const name of ['ffmpeg-mac', 'ffmpeg-linux']) {
        const p = join(root, d, name)
        if (existsSync(p)) return process.env.FFMPEG || 'ffmpeg' === '' ? p : 'ffmpeg'
      }
    }
  }
  return process.env.FFMPEG || 'ffmpeg'
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

async function connect(wsUrl) {
  const ws = new WebSocket(wsUrl)
  await new Promise((resolve, reject) => {
    ws.addEventListener('open', resolve, { once: true })
    ws.addEventListener('error', reject, { once: true })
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
    new Promise((resolve, reject) => {
      const mid = ++id
      pending.set(mid, { resolve, reject })
      ws.send(JSON.stringify({ id: mid, method, params }))
    })
  return { ws, send }
}

async function run(bin, argv, opts = {}) {
  await new Promise((resolve, reject) => {
    let err = ''
    const p = spawn(bin, argv, { stdio: ['ignore', 'ignore', 'pipe'], ...opts })
    p.stderr.on('data', (d) => (err += d))
    p.on('error', reject)
    p.on('exit', (code) => (code === 0 ? resolve() : reject(new Error(`${bin} exited ${code}: ${err.slice(0, 300)}`))))
  })
}

const browser = findBrowser()
if (!browser) {
  console.error('cdp-record: no headless Chromium found')
  process.exit(2)
}

const profile = mkdtempSync(join(tmpdir(), 'sezs-rec-'))
const frames = mkdtempSync(join(tmpdir(), 'sezs-frames-'))
const port = 9900 + Math.floor(Math.random() * 700)
const proc = spawn(
  browser,
  ['--headless', '--disable-gpu', '--hide-scrollbars', '--no-first-run', `--remote-debugging-port=${port}`, `--user-data-dir=${profile}`, 'about:blank'],
  { stdio: 'ignore' },
)

const cleanup = () => {
  try { proc.kill('SIGKILL') } catch {}
  try { rmSync(profile, { recursive: true, force: true }) } catch {}
  try { rmSync(frames, { recursive: true, force: true }) } catch {}
}

try {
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
  await send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 1, mobile: width < 600 })
  await send('Page.navigate', { url })

  const deadline = Date.now() + 25_000
  let ready = false
  while (Date.now() < deadline) {
    const { result } = await send('Runtime.evaluate', {
      expression: "!!document.body && getComputedStyle(document.body).display !== 'none' && document.body.innerText.trim().length > 24",
      returnByValue: true,
    })
    if (result?.value) { ready = true; break }
    await sleep(250)
  }
  if (!ready) throw new Error('page never became visible')
  await sleep(400)

  let total = 0
  if (scroll) {
    const { result } = await send('Runtime.evaluate', {
      expression: 'Math.max(0, document.documentElement.scrollHeight - window.innerHeight)',
      returnByValue: true,
    })
    total = Number(result?.value || 0)
  }

  const count = Math.max(1, Math.round(seconds * fps))
  for (let i = 0; i < count; i += 1) {
    if (scroll && total > 0) {
      const y = Math.round((total * i) / Math.max(1, count - 1))
      await send('Runtime.evaluate', { expression: `window.scrollTo(0, ${y})` })
    }
    const shot = await send('Page.captureScreenshot', { format: 'png', captureBeyondViewport: false })
    writeFileSync(join(frames, `frame-${String(i).padStart(5, '0')}.png`), Buffer.from(shot.data, 'base64'))
    await sleep(1000 / fps)
  }
  ws.close()

  mkdirSync(dirname(out), { recursive: true })
  await run(findFfmpeg(), [
    '-y', '-loglevel', 'error',
    '-framerate', String(fps),
    '-i', join(frames, 'frame-%05d.png'),
    '-c:v', 'libx264', '-pix_fmt', 'yuv420p', '-r', String(fps),
    '-vf', 'scale=trunc(iw/2)*2:trunc(ih/2)*2',
    out,
  ])
  console.log(`recorded ${out} (${count} frames, ${seconds}s, ${width}x${height}${scroll ? ', scroll' : ''})`)
} catch (e) {
  console.error(`cdp-record: ${e.message}`)
  process.exitCode = 1
} finally {
  cleanup()
}
