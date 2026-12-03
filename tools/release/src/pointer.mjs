/**
 * Channel pointers: which release each static site serves.
 *
 * The broker owns one small nginx `map` data file, `live.map`:
 *
 *   sezs-docs/beta  "sezs-static/sites/permissionless.money/alpha/sezs/docs/r/0.1.0+b412";
 *
 * Each public site's `location` sets `$release` to its `<component>/<channel>`
 * key and nginx looks up `$release_root` (conf.d/releases.conf), so promotion
 * and rollback are a rewrite of this file plus `nginx -t && reload`. No
 * location blocks are generated. The file holds only key/value pairs inside a
 * `map {}`, so it cannot carry any other nginx directive.
 *
 * When the broker runs without nginx (container), leave SEZS_NGINX_TEST and
 * SEZS_NGINX_RELOAD off and let the host test and reload on change
 * (deploy/release/systemd/sezs-release-nginx.{path,service}).
 */
import { spawnSync } from 'node:child_process'
import { mkdirSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'

import { COMPONENTS, STATIC_BUCKET } from './policy.mjs'

export const CHANNELS = ['canary', 'beta', 'stable']

/** Static components the pointer can serve (everything `kind: 'static'` in policy.mjs). */
export const STATIC_COMPONENTS = Object.entries(COMPONENTS)
  .filter(([, p]) => p.kind === 'static')
  .map(([name]) => name)

const VERSION_RE = /^[A-Za-z0-9.+_-]+$/
const escapeRe = (s) => s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')

/** Any static component's `<root><version>`; kept for callers that test shape only. */
export const PREFIX_RE = new RegExp(
  `^(?:${STATIC_COMPONENTS.map((c) => escapeRe(COMPONENTS[c].root)).join('|')})[A-Za-z0-9.+_-]+$`,
)

export function assertPointerPrefix(prefix, component = null) {
  const roots = component ? [COMPONENTS[component]?.root] : STATIC_COMPONENTS.map((c) => COMPONENTS[c].root)
  const ok = roots.some((root) => {
    if (!root || typeof prefix !== 'string' || !prefix.startsWith(root)) return false
    return VERSION_RE.test(prefix.slice(root.length)) && !prefix.includes('..')
  })
  if (!ok) throw new Error(`refusing pointer value: ${JSON.stringify(prefix)}`)
  return prefix
}

/** The `live.map` text: one `<component>/<channel> "<bucket>/<prefix>";` per promoted channel. */
export function confText(state) {
  const lines = [
    '# Live static releases: <component>/<channel> -> <bucket>/<prefix>.',
    '# Written by sezs-release-broker on promote and rollback. Do not edit by hand.',
  ]
  for (const component of STATIC_COMPONENTS) {
    for (const channel of CHANNELS) {
      const prefix = state?.[component]?.[channel]
      if (!prefix) continue
      const bucket = COMPONENTS[component].bucket || STATIC_BUCKET
      lines.push(`${component}/${channel} "${bucket}/${assertPointerPrefix(prefix, component)}";`)
    }
  }
  return lines.join('\n') + '\n'
}

export function createPointer({
  dir,
  file = 'live.map',
  statePath,
  nginxTest = false,
  reload = false,
  run = spawnSync,
  log = () => {},
}) {
  mkdirSync(dir, { recursive: true })
  const confPath = join(dir, file)
  const stPath = statePath || join(dir, '.live.json')

  const readState = () => {
    try {
      return JSON.parse(readFileSync(stPath, 'utf8'))
    } catch {
      return {}
    }
  }

  const writeAtomic = (path, text) => {
    const tmp = `${path}.tmp-${process.pid}`
    writeFileSync(tmp, text)
    renameSync(tmp, path)
  }

  const nginx = (args) => {
    const res = run('nginx', args, { encoding: 'utf8' })
    if (res.error) return { status: 1, stderr: res.error.message }
    return res
  }

  // Write live.map (gated on `nginx -t` when enabled), then the state, then reload.
  const commit = (next, message) => {
    const conf = confText(next)
    if (nginxTest) {
      // `nginx -t` reads the map by its real path, so the candidate has to be
      // in place for the test; a rejected candidate never survives on disk.
      let previous = null
      try {
        previous = readFileSync(confPath, 'utf8')
      } catch {
        previous = null
      }
      writeAtomic(confPath, conf)
      const res = nginx(['-t'])
      if (res.status !== 0) {
        if (previous !== null) writeAtomic(confPath, previous)
        else rmSync(confPath, { force: true })
        throw new Error(`nginx -t rejected the channel file: ${res.stderr || res.stdout}`)
      }
    } else {
      writeAtomic(confPath, conf)
    }
    writeAtomic(stPath, JSON.stringify(next, null, 2) + '\n')
    log(message)
    if (reload) {
      const res = nginx(['-s', 'reload'])
      if (res.status !== 0) throw new Error(`nginx reload failed: ${res.stderr || res.stdout}`)
    }
    return next
  }

  const pointer = {
    path: confPath,
    statePath: stPath,
    readState,
    set(component, channel, prefix) {
      if (!STATIC_COMPONENTS.includes(component)) throw new Error(`no pointer for ${component}`)
      if (!CHANNELS.includes(channel)) throw new Error(`unknown channel: ${channel}`)
      assertPointerPrefix(prefix, component)

      const state = readState()
      const current = state?.[component]?.[channel]
      const next = {
        ...state,
        [component]: { ...(state[component] || {}), [channel]: prefix },
      }
      if (current && current !== prefix) {
        next[`${component}:previous`] = {
          ...(state[`${component}:previous`] || {}),
          [channel]: current,
        }
      }

      return commit(next, `pointer ${component}/${channel} -> ${prefix}`)
    },
    rollback(component, channel) {
      const state = readState()
      const prev = state?.[`${component}:previous`]?.[channel]
      if (prev) return pointer.set(component, channel, prev)
      if (!state?.[component]?.[channel]) throw new Error(`no ${component}/${channel} pointer to roll back`)
      // First signed release: drop the entry, so nginx serves the site's
      // legacy path again ($release_legacy).
      const next = { ...state, [component]: { ...state[component] } }
      delete next[component][channel]
      return commit(next, `pointer ${component}/${channel} -> legacy (entry removed)`)
    },
    snapshot() {
      return readState()
    },
  }
  return pointer
}
