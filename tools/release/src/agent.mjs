#!/usr/bin/env node
/**
 * Host-side release agent for the runtime binaries.
 *
 * The agent is the only thing that swaps `/srv/sezs/current` and restarts the
 * units. CI never holds an SSH key: it publishes a signed runtime release, and
 * an operator (or a timer) runs the same agent with the version to apply.
 *
 *   node tools/release/src/agent.mjs apply --root /srv/sezs --version 0.1.0+b412
 *   node tools/release/src/agent.mjs status --root /srv/sezs
 *
 * Sequence: verify the release directory → atomic symlink swap → restart →
 * health poll → roll back to the previous release on failure.
 */
import { spawnSync } from 'node:child_process'
import { chmodSync, existsSync, lstatSync, mkdirSync, readdirSync, readlinkSync, renameSync, rmSync, symlinkSync } from 'node:fs'
import { join } from 'node:path'
import { parseArgs } from 'node:util'

const BINARIES = ['sezs-server', 'sezs-outpost', 'sezs-frost-payroll']

const log = (m) => console.log(`[release-agent] ${m}`)

export function swapRelease({
  root,
  version,
  restart,
  healthy,
  sleepMs = 1000,
  attempts = 30,
  keep = 5,
  log: out = log,
}) {
  const releases = join(root, 'releases')
  const current = join(root, 'current')
  const target = join(releases, version)
  if (!existsSync(target)) throw new Error(`release directory does not exist: ${target}`)
  if (!existsSync(join(target, 'sezs-server'))) {
    throw new Error(`release ${version} has no sezs-server binary`)
  }
  chmodSync(join(target, 'sezs-server'), 0o755)

  let previous = null
  try {
    previous = lstatSync(current).isSymbolicLink() ? readlinkSync(current) || null : null
  } catch {
    previous = null
  }
  if (previous && !previous.startsWith('releases/')) previous = null

  const point = (rel) => {
    const tmp = `${current}.new`
    rmSync(tmp, { force: true })
    symlinkSync(rel, tmp)
    renameSync(tmp, current)
  }

  out(`swapping current -> releases/${version}`)
  point(`releases/${version}`)
  restart()
  const deadline = Date.now() + attempts * sleepMs
  while (Date.now() < deadline) {
    if (healthy()) {
      out(`release ${version} is live`)
      prune(releases, keep, version, previous ? previous.replace(/^releases\//, '') : null, out)
      return { ok: true, version, previous }
    }
    sleepSync(sleepMs)
  }

  if (previous) {
    out(`health gate failed; rolling back to ${previous}`)
    point(previous)
    restart()
    return { ok: false, version, previous, rolledBack: true }
  }
  return { ok: false, version, previous: null, rolledBack: false }
}

function prune(releases, keep, currentVersion, previousVersion, out) {
  let entries = []
  try {
    entries = readdirSync(releases, { withFileTypes: true })
      .filter((e) => e.isDirectory())
      .map((e) => e.name)
  } catch {
    return
  }
  const sorted = entries.sort().reverse()
  const doomed = sorted
    .filter((v) => v !== currentVersion && v !== previousVersion)
    .slice(Math.max(0, keep - (previousVersion ? 2 : 1)))
  for (const v of doomed) {
    out(`pruning releases/${v}`)
    rmSync(join(releases, v), { recursive: true, force: true })
  }
}

const sleepSync = (ms) => {
  const sab = new SharedArrayBuffer(4)
  Atomics.wait(new Int32Array(sab), 0, 0, ms)
}

function defaultRestart(services) {
  const units = services.split(',').filter(Boolean)
  const res = spawnSync('systemctl', ['restart', ...units], { encoding: 'utf8' })
  if (res.status !== 0) throw new Error(`systemctl restart failed: ${res.stderr || res.stdout}`)
}

function httpHealthy(url) {
  return () => {
    const res = spawnSync('curl', ['-fsS', '--max-time', '2', url], { encoding: 'utf8' })
    return res.status === 0
  }
}

if (import.meta.url === `file://${process.argv[1]}`) {
  const { values, positionals } = parseArgs({
    allowPositionals: true,
    options: {
      root: { type: 'string' },
      version: { type: 'string' },
      service: { type: 'string' },
      health: { type: 'string' },
      keep: { type: 'string' },
    },
  })
  const cmd = positionals[0]
  const root = values.root || '/srv/sezs'
  try {
    if (cmd === 'status') {
      const current = join(root, 'current')
      const target = existsSync(current) ? readlinkSync(current) : null
      const releases = existsSync(join(root, 'releases')) ? readdirSync(join(root, 'releases')) : []
      console.log(JSON.stringify({ root, current: target, releases }, null, 2))
      process.exit(0)
    }
    if (cmd !== 'apply') {
      console.error('usage: agent.mjs apply --root /srv/sezs --version <v> [--service sezs-server,sezs-outpost] [--health URL]')
      process.exit(2)
    }
    const version = values.version
    if (!version) throw new Error('--version is required')
    mkdirSync(join(root, 'releases'), { recursive: true })
    const res = swapRelease({
      root,
      version,
      restart: () => defaultRestart(values.service || 'sezs-server,sezs-outpost'),
      healthy: values.health
        ? httpHealthy(values.health)
        : () => true,
      keep: Number(values.keep || 5),
    })
    process.exit(res.ok ? 0 : 1)
  } catch (e) {
    console.error(`[release-agent] ${e.message}`)
    process.exit(1)
  }
}
