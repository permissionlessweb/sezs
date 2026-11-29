#!/usr/bin/env node
/**
 * One screenshot of a live page, over the Chrome DevTools Protocol.
 *
 *   node scripts/guides/cdp-shot.mjs <url> <out.png> [width] [height]
 *
 * Why CDP instead of `--screenshot`: the app is a Next export, and Chromium's
 * one-shot flag captures before hydration (the page still has Next's
 * `body{display:none}` FOUC style, so the PNG is blank). This waits until the
 * body is visible and has text, then captures.
 *
 * Uses the Playwright Chromium already on the machine. No package install.
 */
import { spawn } from 'node:child_process'
import { existsSync, mkdirSync, mkdtempSync, readdirSync, rmSync, writeFileSync } from 'node:fs'
import { homedir, tmpdir } from 'node:os'
import { dirname, join } from 'node:path'

const [url, out, wArg, hArg] = process.argv.slice(2)
if (!url || !out) {
  console.error('usage: cdp-shot.mjs <url> <out.png> [width] [height]')
  process.exit(2)
}
const width = Number(wArg || 1440)
const height = Number(hArg || 900)

function findBrowser() {
  const roots = [join(homedir(), 'Library/Caches/ms-playwright'), join(homedir(), '.cache/ms-playwright')]
  for (const root of roots) {
    if (!existsSync(root)) continue
    const dirs = readdirSync(root)
      .filter((d) => d.startsWith('chromium_headless_shell-'))
      .sort()
      .reverse()
    for (const d of dirs) {
      for (const arch of ['mac-arm64', 'mac-x64', 'linux']) {
        const p = join(root, d, `chrome-headless-shell-${arch}`, 'chrome-headless-shell')
        if (existsSync(p)) return p
      }
    }
  }
  return null
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

async function wsConnect(wsUrl) {
  const ws = new WebSocket(wsUrl)
  await new Promise((resolve, reject) => {
    ws.addEventListener('open', resolve, { once: true })
    ws.addEventListener('error', reject, { once: true })
  })
  let id = 0
  const pending = new Map()
  const events = []
  ws.addEventListener('message', (ev) => {
    const msg = JSON.parse(ev.data)
    if (msg.id !== undefined) {
      const p = pending.get(msg.id)
      if (p) {
        pending.delete(msg.id)
        msg.error ? p.reject(new Error(msg.error.message)) : p.resolve(msg.result)
      }
    } else {
      events.push(msg)
    }
  })
  const send = (method, params = {}) =>
    new Promise((resolve, reject) => {
      const mid = ++id
      pending.set(mid, { resolve, reject })
      ws.send(JSON.stringify({ id: mid, method, params }))
    })
  return { ws, send, events }
}

const browser = findBrowser()
if (!browser) {
  console.error('cdp-shot: no headless Chromium found')
  process.exit(2)
}

const profile = mkdtempSync(join(tmpdir(), 'sezs-cdp-'))
const port = 9200 + Math.floor(Math.random() * 700)
const proc = spawn(
  browser,
  [
    '--headless',
    '--disable-gpu',
    '--hide-scrollbars',
    '--no-first-run',
    '--no-default-browser-check',
    `--remote-debugging-port=${port}`,
    `--user-data-dir=${profile}`,
    'about:blank',
  ],
  { stdio: 'ignore' },
)

const cleanup = () => {
  try {
    proc.kill('SIGKILL')
  } catch {}
  try {
    rmSync(profile, { recursive: true, force: true })
  } catch {}
}

try {
  let version = null
  for (let i = 0; i < 100; i += 1) {
    try {
      const res = await fetch(`http://127.0.0.1:${port}/json/version`)
      if (res.ok) {
        version = await res.json()
        break
      }
    } catch {}
    await sleep(100)
  }
  if (!version) throw new Error('browser did not expose the debugging port')

  const target = await (await fetch(`http://127.0.0.1:${port}/json/new?about:blank`, { method: 'PUT' })).json()
  const { send, ws } = await wsConnect(target.webSocketDebuggerUrl)
  await send('Page.enable')
  await send('Runtime.enable')
  await send('Emulation.setDeviceMetricsOverride', {
    width,
    height,
    deviceScaleFactor: 1,
    mobile: width < 600,
  })
  await send('Page.navigate', { url })

  // Wait for hydration: body visible and carrying text.
  const deadline = Date.now() + 25_000
  let ready = false
  while (Date.now() < deadline) {
    const { result } = await send('Runtime.evaluate', {
      expression:
        "!!document.body && getComputedStyle(document.body).display !== 'none' && document.body.innerText.trim().length > 24",
      returnByValue: true,
    })
    if (result?.value === true) {
      ready = true
      break
    }
    await sleep(250)
  }
  if (!ready) throw new Error('page never became visible')

  // Let fonts and layout settle.
  await sleep(600)
  const shot = await send('Page.captureScreenshot', { format: 'png', captureBeyondViewport: false })
  mkdirSync(dirname(out), { recursive: true })
  writeFileSync(out, Buffer.from(shot.data, 'base64'))
  ws.close()
  console.log(`shot ${out}`)
} catch (e) {
  console.error(`cdp-shot: ${e.message}`)
  process.exitCode = 1
} finally {
  cleanup()
}
