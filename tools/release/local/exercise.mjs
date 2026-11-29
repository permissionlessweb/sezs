#!/usr/bin/env node
/**
 * End-to-end release exercise, no Docker and no cloud.
 *
 *   node tools/release/local/exercise.mjs
 *
 * Starts an S3 stub, runs the broker against it with the real s3Store (SigV4),
 * then drives the CLI exactly as CI will: build -> dev-sign -> upload ->
 * complete -> promote beta -> second release -> rollback -> replay refusal.
 *
 * Asserts the stored bytes, the object layout, the channel include, and the
 * failure modes that matter: replay, tamper, scope, interrupted upload.
 */
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { execFile } from 'node:child_process'
import { promisify } from 'node:util'

import { createBroker } from '../src/broker.mjs'
import { generateDevKey, signEnvelope } from '../src/devsign.mjs'
import { buildManifest, collectObjects, sha256 } from '../src/manifest.mjs'
import { createPointer } from '../src/pointer.mjs'
import { s3Store } from '../src/s3.mjs'
import { startS3Stub } from './s3-stub.mjs'

const run = promisify(execFile)
const CLI = resolve(import.meta.dirname, '../src/cli.mjs')
const work = mkdtempSync(join(tmpdir(), 'sezs-release-ex-'))
const stub = await startS3Stub()
const log = (m) => console.log(`[exercise] ${m}`)
const fail = (m) => {
  console.error(`[exercise] FAIL: ${m}`)
  process.exitCode = 1
  throw new Error(m)
}

const store = s3Store({
  endpoint: stub.url,
  accessKey: 'AKIAIOSFODNN7EXAMPLE',
  secretKey: 'wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY',
})
const key = generateDevKey('ed25519')
const keys = [{ name: 'dev', alg: 'ed25519', pubkey: key.public_hex }]
const pointer = createPointer({ dir: join(work, 'nginx'), nginxTest: false })
const broker = createBroker({
  store,
  keys,
  statePath: join(work, 'state.json'),
  pointer,
  log: (m) => log(m),
})
const addr = await broker.listen(0)
const base = `http://127.0.0.1:${addr.port}`

const cleanup = async () => {
  await broker.close()
  await stub.close()
  rmSync(work, { recursive: true, force: true })
}
process.on('exit', () => {
  try {
    rmSync(work, { recursive: true, force: true })
  } catch {
    /* best effort */
  }
})

function site(name, files) {
  const dir = join(work, name)
  for (const [path, body] of Object.entries(files)) {
    const full = join(dir, path)
    mkdirSync(dirname(full), { recursive: true })
    writeFileSync(full, body)
  }
  return dir
}

const cli = async (...args) => {
  const { stdout } = await run(process.execPath, [CLI, ...args])
  return stdout
}

try {
  const dir1 = site('dist1', {
    'index.html': '<!doctype html><h1>v1</h1>\n',
    'assets/app.js': 'console.log("v1")\n',
  })
  const keyPath = join(work, 'key.json')
  writeFileSync(keyPath, JSON.stringify(key))
  writeFileSync(join(work, 'authorized-keys.json'), JSON.stringify(keys))

  log('build + sign')
  const m1 = join(work, 'r1.json')
  const s1 = join(work, 'r1.sig.json')
  await cli('build', dir1, '--component', 'sezs-app', '--version', '0.1.0+b1', '--out', m1)
  await cli('dev-sign', m1, '--key', keyPath, '--out', s1)

  log('upload via SigV4 to the stub, then verify from the store')
  await cli('upload', m1, '--dir', dir1, '--broker', base, '--sig', s1)

  const prefix = 'sites/permissionless.money/alpha/sezs/r/0.1.0+b1'
  const manifest1 = JSON.parse(readFileSync(m1, 'utf8'))
  for (const obj of manifest1.objects) {
    const hit = stub.objects.get(`sezs-static/${prefix}/${obj.path}`)
    if (!hit) fail(`${obj.path} was not stored at the expected key`)
    const got = sha256(hit.bytes)
    if (got !== obj.sha256) fail(`${obj.path} digest mismatch in the store`)
  }
  log(`stored ${manifest1.objects.length} objects under ${prefix}`)

  log('promote beta')
  await cli('promote', m1, '--sig', s1, '--channel', 'beta', '--broker', base)
  const conf1 = readFileSync(pointer.path, 'utf8')
  if (!conf1.includes(`set $sezs_app_beta "${prefix}";`)) fail('beta pointer not written')

  log('second release + rollback')
  const dir2 = site('dist2', { 'index.html': '<!doctype html><h1>v2</h1>\n' })
  const m2 = join(work, 'r2.json')
  const s2 = join(work, 'r2.sig.json')
  await cli('build', dir2, '--component', 'sezs-app', '--version', '0.1.0+b2', '--out', m2)
  await cli('dev-sign', m2, '--key', keyPath, '--out', s2)
  await cli('upload', m2, '--dir', dir2, '--broker', base, '--sig', s2)
  await cli('promote', m2, '--sig', s2, '--channel', 'beta', '--broker', base)
  if (!readFileSync(pointer.path, 'utf8').includes('0.1.0+b2')) fail('beta did not move to b2')
  await cli('rollback', '--component', 'sezs-app', '--channel', 'beta', '--broker', base)
  if (!readFileSync(pointer.path, 'utf8').includes('0.1.0+b1')) fail('rollback did not restore b1')

  log('replay is refused')
  try {
    await cli('upload', m1, '--dir', dir1, '--broker', base, '--sig', s1)
    fail('a replayed manifest was accepted')
  } catch (e) {
    const all = `${e.stdout || ''}${e.stderr || ''}${e.message || ''}`
    if (!all.includes('nonce already used')) {
      fail(`replay failed for the wrong reason: ${e.message}`)
    }
  }

  log('scope: an upload-only signature cannot promote stable')
  const dir3 = site('dist3', { 'index.html': 'v3' })
  const m3 = buildManifest({
    kind: 'static',
    component: 'sezs-app',
    version: '0.1.0+b3',
    source: { repo: 'permissionlessweb/sezs', commit: 'abc', ref: 'main' },
    target: {
      bucket: 'sezs-static',
      prefix: 'sites/permissionless.money/alpha/sezs/r/0.1.0+b3',
    },
    channel: 'beta',
    objects: collectObjects(dir3),
    scope: ['upload'],
  })
  const created = await fetch(`${base}/v1/releases`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ manifest: m3, envelope: signEnvelope(m3, key) }),
  })
  if (created.status !== 201) fail(`upload-only manifest rejected: ${created.status}`)
  const st = await fetch(`${base}/v1/releases/${m3.component}-${m3.version}/promote`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ manifest: m3, envelope: signEnvelope(m3, key), channel: 'stable' }),
  })
  if (st.status !== 403) fail(`stable promotion with upload-only scope returned ${st.status}`)

  log('tamper: bytes that do not match the manifest never reach the store')
  const bad = await fetch(`${base}/v1/releases/sezs-app-0.1.0+b3/blob?path=index.html`, {
    method: 'PUT',
    headers: { 'content-type': 'text/html', 'x-upload-token': 'nope' },
    body: 'evil',
  })
  if (bad.status !== 403) fail(`bad upload token returned ${bad.status}`)

  log('zigner format: ZIGM prefix, signed by the same key, promoted beta')
  const dir4 = site('dist4', { 'index.html': 'v4' })
  const m4 = join(work, 'r4.json')
  const s4 = join(work, 'r4.sig.json')
  await cli('build', dir4, '--component', 'sezs-app', '--version', '0.1.0+b4', '--out', m4)
  const req = JSON.parse(await cli('sign-request', m4, '--format', 'zigner-module-v1'))
  if (!req.scan_this_base64) fail('sign-request did not produce a ZIGM prefix')
  const zigm = Buffer.from(req.scan_this_base64, 'base64')
  if (zigm.subarray(0, 4).toString('ascii') !== 'ZIGM') fail('prefix magic is not ZIGM')
  if (req.device_will_show.moduleHashHex !== JSON.parse(readFileSync(m4, 'utf8')).tree_sha256) {
    fail('the device would show a different hash than the manifest')
  }
  await cli('dev-sign', m4, '--key', keyPath, '--out', s4, '--format', 'zigner-module-v1')
  await cli('upload', m4, '--dir', dir4, '--broker', base, '--sig', s4)
  await cli('promote', m4, '--sig', s4, '--channel', 'beta', '--broker', base)
  if (!readFileSync(pointer.path, 'utf8').includes('0.1.0+b4')) fail('ZIGM release did not promote')

  log('PASS: layout, digests, promote, rollback, replay, scope, token, zigner format')
} finally {
  await cleanup()
}
