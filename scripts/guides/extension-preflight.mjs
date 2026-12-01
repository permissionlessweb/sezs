#!/usr/bin/env node
/**
 * Prepare (and verify) a reusable Chromium profile with the Zafu extension.
 *
 *   node scripts/guides/extension-preflight.mjs --extension <unpacked> [--open-onboarding]
 *   node scripts/guides/extension-preflight.mjs --discover
 *
 * The extension cannot load in `chrome-headless-shell`, so this uses the full
 * Playwright Chromium and a persistent profile under `~/.sezs/chromium/`.
 * Onboarding (password + seed) is a one-time human step: run with
 * `--headed --open-onboarding`, finish it in the window, and every later trail
 * reuses that profile. This script never creates or prints a seed.
 *
 * State is written to `~/.sezs/chromium/<name>.json`:
 *   { executable, profile, extension, extensionId }
 * Feed it to a trail with:
 *   SEZS_TRAIL_PROFILE=... SEZS_TRAIL_EXTENSION=... SEZS_TRAIL_CHROME=...
 */
import { execFileSync, spawn } from 'node:child_process'
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { homedir } from 'node:os'
import { basename, join, resolve } from 'node:path'

const arg = (name, fallback = undefined) => {
  const prefix = `--${name}=`
  const hit = process.argv.find((a) => a.startsWith(prefix))
  if (hit) return hit.slice(prefix.length)
  const ix = process.argv.indexOf(`--${name}`)
  return ix === -1 ? fallback : process.argv[ix + 1] ?? true
}

const HOME = homedir()
const STATE_DIR = join(HOME, '.sezs', 'chromium')
const NAME = String(arg('name', process.env.SEZS_EXTENSION_NAME || 'zafu'))
const HEADED = Boolean(arg('headed', false))
const OPEN = Boolean(arg('onboarding', false) || arg('open-onboarding', false))
const PROFILE = String(arg('profile', join(STATE_DIR, `${NAME}-profile`)))
const SHOT = arg('shot', null)
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

function findFullChromium() {
  if (process.env.SEZS_TRAIL_CHROME && existsSync(process.env.SEZS_TRAIL_CHROME)) return process.env.SEZS_TRAIL_CHROME
  const roots = [join(HOME, 'Library/Caches/ms-playwright'), join(HOME, '.cache/ms-playwright')]
  for (const root of roots) {
    if (!existsSync(root)) continue
    const dirs = readdirSync(root)
      .filter((d) => /^chromium-\d+$/.test(d))
      .sort()
      .reverse()
    for (const d of dirs) {
      for (const rel of [
        'chrome-mac/Chromium.app/Contents/MacOS/Chromium',
        'chrome-mac-arm64/Chromium.app/Contents/MacOS/Chromium',
        'chrome-linux/chrome',
      ]) {
        const p = join(root, d, rel)
        if (existsSync(p)) return p
      }
    }
  }
  return null
}

function findExtension() {
  const explicit = arg('extension', process.env.SEZS_EXTENSION_DIR || '')
  if (explicit && existsSync(join(String(explicit), 'manifest.json'))) return resolve(String(explicit))
  const downloads = join(HOME, 'Downloads')
  if (existsSync(downloads)) {
    const candidates = readdirSync(downloads)
      .filter((d) => /^zafu/i.test(d))
      .sort()
      .reverse()
    for (const d of candidates) {
      for (const sub of ['beta', 'dist', '']) {
        const p = join(downloads, d, sub)
        if (existsSync(join(p, 'manifest.json'))) return p
      }
    }
  }
  return null
}

const extension = findExtension()
if (arg('discover')) {
  console.log(JSON.stringify({ chromium: findFullChromium(), extension }, null, 2))
  process.exit(extension ? 0 : 1)
}
if (!extension) {
  console.error('extension-preflight: no unpacked Zafu extension found; pass --extension <dir>')
  process.exit(2)
}
const manifest = JSON.parse(readFileSync(join(extension, 'manifest.json'), 'utf8'))
if (!manifest.manifest_version) {
  console.error(`extension-preflight: ${extension}/manifest.json is not a Chrome extension`)
  process.exit(2)
}

const chromium = findFullChromium()
if (!chromium) {
  console.error('extension-preflight: no full Chromium in the Playwright cache (headless shell cannot load extensions)')
  process.exit(2)
}

mkdirSync(PROFILE, { recursive: true })
const port = 9300 + Math.floor(Math.random() * 500)
const args = [
  `--user-data-dir=${PROFILE}`,
  `--load-extension=${extension}`,
  `--disable-extensions-except=${extension}`,
  '--no-first-run',
  '--no-default-browser-check',
  `--remote-debugging-port=${port}`,
  ...(HEADED ? [] : ['--headless=new']),
  'about:blank',
]
const proc = spawn(chromium, args, { stdio: 'ignore' })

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

let ws
try {
  let up = false
  for (let i = 0; i < 120; i += 1) {
    try {
      if ((await fetch(`http://127.0.0.1:${port}/json/version`)).ok) { up = true; break }
    } catch {}
    await sleep(100)
  }
  if (!up) throw new Error('Chromium did not expose the debugging port')

  const { result } = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json().then((v) => ({ result: v }))
  let targets = result
  let extTarget = targets.find((t) => String(t.url || '').startsWith('chrome-extension://'))
  for (let i = 0; i < 50 && !extTarget; i += 1) {
    await sleep(100)
    targets = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json()
    extTarget = targets.find((t) => String(t.url || '').startsWith('chrome-extension://'))
  }
  if (!extTarget) throw new Error('extension did not register a target (headless shell? wrong manifest?)')
  const extensionId = new URL(extTarget.url).hostname

  const page = targets.find((t) => t.type === 'page')
  if (page) {
    const c = await connect(page.webSocketDebuggerUrl)
    ws = c.ws
    await c.send('Page.enable')
    await c.send('Runtime.enable')
    if (OPEN) {
      await c.send('Page.navigate', { url: `chrome-extension://${extensionId}/page.html#/onboarding` })
      await sleep(1500)
      if (SHOT) {
        const shot = await c.send('Page.captureScreenshot', { format: 'png' })
        writeFileSync(resolve(String(SHOT)), Buffer.from(shot.data, 'base64'))
      }
    }
    c.ws.close()
  }

  const state = { executable: chromium, profile: PROFILE, extension, extensionId, manifestVersion: manifest.manifest_version }
  mkdirSync(STATE_DIR, { recursive: true })
  writeFileSync(join(STATE_DIR, `${NAME}.json`), JSON.stringify(state, null, 2) + '\n')
  console.log(JSON.stringify(state, null, 2))
} catch (e) {
  console.error(`extension-preflight: ${e.message}`)
  process.exitCode = 1
} finally {
  try { proc.kill('SIGKILL') } catch {}
}
