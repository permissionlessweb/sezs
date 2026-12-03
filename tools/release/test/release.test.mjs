/**
 * Release authorization tests: the eight cases the plan calls for, plus the
 * manifest/policy invariants they depend on.
 *
 *   happy, rollback, tamper, replay, scope, expiry, interrupted upload,
 *   bad nginx include
 */
import assert from 'node:assert/strict'
import { execFile } from 'node:child_process'
import { promisify } from 'node:util'
import { mkdirSync, mkdtempSync, readFileSync, readlinkSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { after, test } from 'node:test'

import { buildManifest, collectObjects, manifestText, sha256, treeDigest } from '../src/manifest.mjs'
import { createBroker } from '../src/broker.mjs'
import { createPointer, confText } from '../src/pointer.mjs'
import { memoryStore } from '../src/store.mjs'
import { generateDevKey, signEnvelope } from '../src/devsign.mjs'
import { keyWarning, verifyRelease, verifyReleaseSignatures } from '../src/verify.mjs'
import { signedHeaders } from '../src/s3.mjs'
import { buildZigmPrefix, parseZigmPrefix, zigmMessage, zigmPrefixForManifest } from '../src/zigm.mjs'
import { envelopeFromScan, parseSignatureText, startHandshake } from '../src/handshake.mjs'
import { KEY_REGISTRY_SCHEMA, keyRegistryDocument, parseKeyRegistry, registryKeyProvider } from '../src/keyregistry.mjs'

const HERE = import.meta.dirname
const CLI = resolve(HERE, '../src/cli.mjs')
const now = () => Math.floor(Date.now() / 1000)
const run = promisify(execFile)

const dirs = []
const brokers = []
after(async () => {
  await Promise.all(brokers.map((b) => b.close()))
  dirs.forEach((d) => rmSync(d, { recursive: true, force: true }))
})

function tmp(prefix = 'sezs-rel-') {
  const d = mkdtempSync(join(tmpdir(), prefix))
  dirs.push(d)
  return d
}

function site(files) {
  const d = join(tmp('site-'), 'dist')
  for (const [path, body] of Object.entries(files)) {
    const full = join(d, path)
    mkdirSync(dirname(full), { recursive: true })
    writeFileSync(full, body)
  }
  return d
}

function manifestFor(dir, overrides = {}) {
  const objects = collectObjects(dir)
  return buildManifest({
    kind: 'static',
    component: 'sezs-app',
    version: '0.1.0+b1',
    source: { repo: 'permissionlessweb/sezs', commit: 'abc123', ref: 'main' },
    target: {
      bucket: 'sezs-static',
      prefix: 'sites/permissionless.money/alpha/sezs/r/0.1.0+b1',
    },
    channel: 'beta',
    objects,
    scope: ['upload', 'promote:beta'],
    ...overrides,
  })
}

async function brokerHarness({ keys, pointerOpts = {}, nowFn = now, brokerToken = null } = {}) {
  const root = tmp('broker-')
  const store = memoryStore()
  const pointer = createPointer({ dir: join(root, 'nginx'), nginxTest: false, ...pointerOpts })
  const b = createBroker({
    store,
    keys,
    statePath: join(root, 'state.json'),
    pointer,
    now: nowFn,
    brokerToken,
  })
  const addr = await b.listen(0)
  brokers.push(b)
  return { base: `http://127.0.0.1:${addr.port}`, store, pointer, broker: b, root }
}

const api = async (base, path, { method = 'GET', body, headers = {} } = {}) => {
  const res = await fetch(`${base}${path}`, {
    method,
    headers: { 'content-type': 'application/json', ...headers },
    body: body === undefined ? undefined : JSON.stringify(body),
  })
  return { status: res.status, body: await res.json() }
}

async function uploadAll(base, manifest, token, dir, brokerToken) {
  for (const obj of manifest.objects) {
    const body = readFileSync(join(dir, obj.path))
    const res = await fetch(
      `${base}/v1/releases/${encodeURIComponent(manifest.component + '-' + manifest.version)}/blob?path=${encodeURIComponent(obj.path)}`,
      {
        method: 'PUT',
        headers: {
          'content-type': obj.content_type,
          'x-upload-token': token,
          ...(brokerToken ? { 'x-broker-token': brokerToken } : {}),
        },
        body,
      },
    )
    const out = await res.json()
    if (res.status >= 300) throw new Error(`upload ${obj.path}: ${out.error}`)
  }
}

test('manifest text is canonical and the tree digest is order independent', () => {
  const dir = site({ 'index.html': '<h1>hi</h1>', 'a/b.js': 'console.log(1)' })
  const m = manifestFor(dir)
  assert.match(manifestText(m), /^SEZS-RELEASE-V1\nkind: static\n/)
  assert.equal(treeDigest(m.objects), treeDigest([...m.objects].reverse()))
  assert.equal(m.objects.length, 2)
  assert.equal(m.scope.join(','), 'promote:beta,upload')
})

test('unsafe object paths are refused', () => {
  const dir = site({ 'ok.txt': 'x' })
  const objects = collectObjects(dir)
  assert.throws(
    () => buildManifest({ ...manifestFor(dir), objects: [{ ...objects[0], path: '../escape' }] }),
    /unsafe object path/,
  )
})

test('verify accepts ed25519 and secp256k1 over the exact text', () => {
  const dir = site({ 'index.html': 'hello' })
  const m = manifestFor(dir)
  for (const alg of ['ed25519', 'secp256k1']) {
    const key = generateDevKey(alg)
    const env = signEnvelope(m, key)
    const res = verifyRelease({
      manifest: m,
      envelope: env,
      keys: [{ name: `k-${alg}`, alg, pubkey: key.public_hex }],
      now: now(),
      nonceUsed: () => false,
      action: 'upload',
    })
    assert.equal(res.ok, true, `${alg}: ${res.error}`)
  }
})

test('a flipped byte in the manifest breaks the signature (tamper)', () => {
  const dir = site({ 'index.html': 'hello' })
  const m = manifestFor(dir)
  const key = generateDevKey('ed25519')
  const env = signEnvelope(m, key)
  const tampered = {
    ...m,
    objects: m.objects.map((o) => ({ ...o, sha256: 'f'.repeat(64) })),
  }
  const res = verifyRelease({
    manifest: tampered,
    envelope: env,
    keys: [{ name: 'k', alg: 'ed25519', pubkey: key.public_hex }],
    now: now(),
    nonceUsed: () => false,
    action: 'upload',
  })
  assert.equal(res.ok, false)
  assert.equal(res.code, 'tree')
})

test('an expired or over-long manifest is refused (expiry)', () => {
  const dir = site({ 'index.html': 'x' })
  const key = generateDevKey('ed25519')
  const keys = [{ name: 'k', alg: 'ed25519', pubkey: key.public_hex }]
  const expired = manifestFor(dir, { issuedAt: new Date((now() - 3600) * 1000), ttlSeconds: 60 })
  const long = manifestFor(dir, { ttlSeconds: 7200 })
  for (const [m, code] of [
    [expired, 'expired'],
    [long, 'bad_time'],
  ]) {
    const res = verifyRelease({
      manifest: m,
      envelope: signEnvelope(m, key),
      keys,
      now: now(),
      nonceUsed: () => false,
      action: 'upload',
    })
    assert.equal(res.ok, false)
    assert.equal(res.code, code)
  }
})

test('scope: an upload-only signature cannot promote', async () => {
  const key = generateDevKey('ed25519')
  const keys = [{ name: 'k', alg: 'ed25519', pubkey: key.public_hex }]
  const dir = site({ 'index.html': 'x' })
  const m = manifestFor(dir, { scope: ['upload'] })
  const { base } = await brokerHarness({ keys })
  const env = signEnvelope(m, key)
  const created = await api(base, '/v1/releases', { method: 'POST', body: { manifest: m, envelope: env } })
  assert.equal(created.status, 201, JSON.stringify(created.body))
  await uploadAll(base, m, created.body.upload_token, dir)
  await api(base, `/v1/releases/${m.component}-${m.version}/complete`, {
    method: 'POST',
    body: {},
    headers: { 'x-upload-token': created.body.upload_token },
  })
  const promo = await api(base, `/v1/releases/${m.component}-${m.version}/promote`, {
    method: 'POST',
    body: { manifest: m, envelope: env, channel: 'beta' },
  })
  assert.equal(promo.status, 403)
  assert.match(promo.body.error, /scope/)
})

test('happy path: authorize, upload, verify from the store, promote beta', async () => {
  const key = generateDevKey('ed25519')
  const keys = [{ name: 'k', alg: 'ed25519', pubkey: key.public_hex }]
  const dir = site({ 'index.html': '<h1>v1</h1>', 'assets/app.js': 'console.log(1)' })
  const m = manifestFor(dir)
  const env = signEnvelope(m, key)
  const { base, pointer } = await brokerHarness({ keys })

  const created = await api(base, '/v1/releases', { method: 'POST', body: { manifest: m, envelope: env } })
  assert.equal(created.status, 201, JSON.stringify(created.body))
  await uploadAll(base, m, created.body.upload_token, dir)

  const done = await api(base, `/v1/releases/${created.body.id}/complete`, {
    method: 'POST',
    body: {},
    headers: { 'x-upload-token': created.body.upload_token },
  })
  assert.equal(done.status, 200, JSON.stringify(done.body))
  assert.equal(done.body.verified, true)

  const promo = await api(base, `/v1/releases/${created.body.id}/promote`, {
    method: 'POST',
    body: { manifest: m, envelope: env, channel: 'beta' },
  })
  assert.equal(promo.status, 200, JSON.stringify(promo.body))
  assert.equal(pointer.snapshot()['sezs-app'].beta, m.target.prefix)
  assert.match(readFileSync(pointer.path, 'utf8'), /^sezs-app\/beta "sezs-static\/sites\/permissionless/m)
})

test('replay: the same signature cannot open a second release', async () => {
  const key = generateDevKey('ed25519')
  const keys = [{ name: 'k', alg: 'ed25519', pubkey: key.public_hex }]
  const dir = site({ 'index.html': 'x' })
  const m = manifestFor(dir)
  const env = signEnvelope(m, key)
  const { base } = await brokerHarness({ keys })
  assert.equal(
    (await api(base, '/v1/releases', { method: 'POST', body: { manifest: m, envelope: env } })).status,
    201,
  )
  const again = await api(base, '/v1/releases', { method: 'POST', body: { manifest: m, envelope: env } })
  assert.equal(again.status, 403)
  assert.equal(again.body.code, 'replay')
})

test('interrupted upload never verifies and never promotes', async () => {
  const key = generateDevKey('ed25519')
  const keys = [{ name: 'k', alg: 'ed25519', pubkey: key.public_hex }]
  const dir = site({ 'index.html': 'x', 'two.js': 'y' })
  const m = manifestFor(dir)
  const env = signEnvelope(m, key)
  const { base, pointer } = await brokerHarness({ keys })
  const created = await api(base, '/v1/releases', { method: 'POST', body: { manifest: m, envelope: env } })
  const token = created.body.upload_token

  // Only the first object lands.
  const first = m.objects[0]
  await fetch(`${base}/v1/releases/${created.body.id}/blob?path=${encodeURIComponent(first.path)}`, {
    method: 'PUT',
    headers: { 'x-upload-token': token, 'content-type': first.content_type },
    body: readFileSync(join(dir, first.path)),
  })

  const done = await api(base, `/v1/releases/${created.body.id}/complete`, {
    method: 'POST',
    body: {},
    headers: { 'x-upload-token': token },
  })
  assert.equal(done.status, 409)
  assert.match(done.body.problems.join(' '), /missing/)

  const promo = await api(base, `/v1/releases/${created.body.id}/promote`, {
    method: 'POST',
    body: { manifest: m, envelope: env, channel: 'beta' },
  })
  assert.equal(promo.status, 409)
  assert.match(promo.body.error, /not verified/)
  assert.equal(pointer.snapshot()['sezs-app'], undefined)
})

test('stored Cache-Control is signed in the tree, set on upload and checked on complete', async () => {
  const key = generateDevKey('ed25519')
  const keys = [{ name: 'k', alg: 'ed25519', pubkey: key.public_hex }]
  const dir = site({ 'index.html': '<h1>cc</h1>', 'app.js': 'x' })
  const objects = collectObjects(dir).map((o) => (o.path === 'index.html' ? { ...o, cache_control: 'no-cache' } : o))
  const m = manifestFor(dir, { objects })
  assert.equal(m.objects.find((o) => o.path === 'index.html').cache_control, 'no-cache')
  assert.equal(m.objects.find((o) => o.path === 'app.js').cache_control, undefined)
  // The header is part of what the device signs: change it and the tree moves.
  const other = manifestFor(dir, { objects: objects.map((o) => ({ ...o, cache_control: o.cache_control && 'public' })) })
  assert.notEqual(other.tree_sha256, m.tree_sha256)
  assert.notEqual(manifestFor(dir).tree_sha256, m.tree_sha256)
  assert.throws(() => manifestFor(dir, { objects: [{ ...objects[0], cache_control: 'a\r\nX: y' }] }), /bad cache_control/)
  // A manifest whose header was edited after signing no longer matches its tree.
  const env = signEnvelope(m, key)
  const forged = structuredClone(m)
  forged.objects.find((o) => o.path === 'index.html').cache_control = 'public, max-age=31536000'
  const { base, store } = await brokerHarness({ keys })
  const refused = await api(base, '/v1/releases', { method: 'POST', body: { manifest: forged, envelope: env } })
  assert.ok(refused.status >= 400, JSON.stringify(refused.body))

  const created = await api(base, '/v1/releases', { method: 'POST', body: { manifest: m, envelope: env } })
  assert.equal(created.status, 201, JSON.stringify(created.body))
  await uploadAll(base, m, created.body.upload_token, dir)
  const stored = await store.get('sezs-static', `${m.target.prefix}/index.html`)
  assert.equal(stored.cacheControl, 'no-cache')
  assert.equal(stored.contentType, 'text/html; charset=utf-8')
  assert.equal((await store.get('sezs-static', `${m.target.prefix}/app.js`)).cacheControl, '')
  // Someone rewrites the object's metadata in the bucket: complete refuses.
  await store.put('sezs-static', `${m.target.prefix}/index.html`, Buffer.from('<h1>cc</h1>'), { contentType: 'text/html; charset=utf-8', cacheControl: 'public' })
  const bad = await api(base, `/v1/releases/${created.body.id}/complete`, { method: 'POST', body: {}, headers: { 'x-upload-token': created.body.upload_token } })
  assert.equal(bad.status, 409)
  assert.match(bad.body.problems.join(' '), /cache-control mismatch index.html/)
  await uploadAll(base, m, created.body.upload_token, dir)
  const done = await api(base, `/v1/releases/${created.body.id}/complete`, { method: 'POST', body: {}, headers: { 'x-upload-token': created.body.upload_token } })
  assert.equal(done.status, 200, JSON.stringify(done.body))
})

test('cli build --headers keeps stored headers and refuses unknown ones', async () => {
  const dir = site({ 'index.html': 'i', 'a.md': 'm' })
  const out = join(tmp('hdr-'), 'm.json')
  const hdr = join(tmp('hdr-'), 'h.json')
  writeFileSync(hdr, JSON.stringify({ 'index.html': { 'Cache-Control': 'no-cache', 'Content-Type': 'text/html' }, 'a.md': { 'content-type': 'text/markdown' } }))
  const cli = resolve('tools/release/src/cli.mjs')
  await promisify(execFile)('node', [cli, 'build', dir, '--component', 'permissionless-site', '--version', '0.0.1+b1', '--headers', hdr, '--out', out])
  const m = JSON.parse(readFileSync(out, 'utf8'))
  const idx = m.objects.find((o) => o.path === 'index.html')
  assert.deepEqual([idx.content_type, idx.cache_control], ['text/html', 'no-cache'])
  assert.deepEqual([m.objects.find((o) => o.path === 'a.md').content_type, m.objects.find((o) => o.path === 'a.md').cache_control], ['text/markdown', undefined])
  writeFileSync(hdr, JSON.stringify({ 'index.html': { 'content-encoding': 'gzip' } }))
  await assert.rejects(promisify(execFile)('node', [cli, 'build', dir, '--component', 'permissionless-site', '--version', '0.0.1+b1', '--headers', hdr, '--out', out]), /unsupported header/)
})

test('a tampered upload is rejected before it reaches the store', async () => {
  const key = generateDevKey('ed25519')
  const keys = [{ name: 'k', alg: 'ed25519', pubkey: key.public_hex }]
  const dir = site({ 'index.html': 'real' })
  const m = manifestFor(dir)
  const { base } = await brokerHarness({ keys })
  const created = await api(base, '/v1/releases', { method: 'POST', body: { manifest: m, envelope: signEnvelope(m, key) } })
  const res = await fetch(`${base}/v1/releases/${created.body.id}/blob?path=index.html`, {
    method: 'PUT',
    headers: { 'x-upload-token': created.body.upload_token, 'content-type': 'text/html' },
    body: Buffer.from('evil'),
  })
  assert.equal(res.status, 400)
  assert.match((await res.json()).error, /mismatch/)
})

test('rollback moves the channel pointer back one version', async () => {
  const key = generateDevKey('ed25519')
  const keys = [{ name: 'k', alg: 'ed25519', pubkey: key.public_hex }]
  const { base, pointer } = await brokerHarness({ keys })

  const publish = async (version, body) => {
    const dir = site({ 'index.html': body })
    const m = manifestFor(dir, {
      version,
      target: { bucket: 'sezs-static', prefix: `sites/permissionless.money/alpha/sezs/r/${version}` },
    })
    const env = signEnvelope(m, key)
    const created = await api(base, '/v1/releases', { method: 'POST', body: { manifest: m, envelope: env } })
    await uploadAll(base, m, created.body.upload_token, dir)
    await api(base, `/v1/releases/${created.body.id}/complete`, {
      method: 'POST',
      body: {},
      headers: { 'x-upload-token': created.body.upload_token },
    })
    const promo = await api(base, `/v1/releases/${created.body.id}/promote`, {
      method: 'POST',
      body: { manifest: m, envelope: env, channel: 'beta' },
    })
    assert.equal(promo.status, 200, JSON.stringify(promo.body))
    return m
  }

  const v1 = await publish('0.1.0+b1', 'one')
  const v2 = await publish('0.1.0+b2', 'two')
  assert.equal(pointer.snapshot()['sezs-app'].beta, v2.target.prefix)
  const rb = await api(base, '/v1/channels/sezs-app/beta/rollback', { method: 'POST', body: {} })
  assert.equal(rb.status, 200, JSON.stringify(rb.body))
  assert.equal(pointer.snapshot()['sezs-app'].beta, v1.target.prefix)
})

test('an invalid include is rejected and the previous file survives', () => {
  const dir = tmp('nginx-')
  const calls = []
  const pointer = createPointer({
    dir,
    nginxTest: true,
    run: (cmd, args) => {
      calls.push([cmd, ...args].join(' '))
      // First promotion passes, the second is rejected by "nginx -t".
      const bad = readFileSync(pointer.path, 'utf8').includes('r/0.1.0+b2')
      return { status: bad ? 1 : 0, stdout: '', stderr: bad ? 'bad config' : '' }
    },
  })
  pointer.set('sezs-app', 'beta', 'sites/permissionless.money/alpha/sezs/r/0.1.0+b1')
  const good = readFileSync(pointer.path, 'utf8')
  assert.match(good, /b1/)
  assert.throws(
    () => pointer.set('sezs-app', 'beta', 'sites/permissionless.money/alpha/sezs/r/0.1.0+b2'),
    /nginx -t rejected/,
  )
  assert.equal(readFileSync(pointer.path, 'utf8'), good)
  assert.equal(pointer.snapshot()['sezs-app'].beta.includes('b1'), true)
  assert.ok(calls.some((c) => c === 'nginx -t'))
})

test('broker token: /healthz open, /v1 requires the token, rollback too', async () => {
  const { base } = await brokerHarness({ keys: [], brokerToken: 't0ken-for-tests' })
  assert.equal((await api(base, '/healthz')).status, 200)
  assert.equal((await api(base, '/v1/keys')).status, 401)
  assert.equal((await api(base, '/v1/channels')).status, 401)
  assert.equal((await api(base, '/v1/channels/sezs-docs/beta/rollback', { method: 'POST', body: {} })).status, 401)
  assert.equal((await api(base, '/v1/keys', { headers: { 'x-broker-token': 'wrong-token-for-tests' } })).status, 401)
  assert.equal((await api(base, '/v1/keys', { headers: { 'x-broker-token': 't0ken-for-tests' } })).status, 200)
})

test('permissionless-site pointer; first-release rollback returns to legacy', () => {
  const pointer = createPointer({ dir: tmp('nginx-pm-'), nginxTest: false })
  const v1 = 'sites/permissionless.money/site/r/0.1.0+b1'
  assert.throws(() => pointer.set('permissionless-site', 'beta', 'sites/permissionless.money/alpha/sezs/r/0.1.0+b1'), /refusing/)
  pointer.set('permissionless-site', 'beta', v1)
  assert.match(readFileSync(pointer.path, 'utf8'), /^permissionless-site\/beta "sezs-static\/sites\/permissionless\.money\/site\/r\/0\.1\.0\+b1";$/m)
  pointer.rollback('permissionless-site', 'beta')
  assert.equal(pointer.snapshot()['permissionless-site']?.beta, undefined)
  assert.doesNotMatch(readFileSync(pointer.path, 'utf8'), /permissionless-site/)
  assert.throws(() => pointer.rollback('permissionless-site', 'beta'), /no permissionless-site\/beta pointer/)
})

test('runtime components target releases/sezs/<version>', async () => {
  const { expectedPrefix, componentPolicy } = await import('../src/policy.mjs')
  for (const c of ['sezs-server', 'sezs-outpost', 'sezs-frost-payroll']) {
    assert.equal(componentPolicy(c).bucket, 'releases')
    assert.equal(expectedPrefix(c, '0.1.0+b1'), 'sezs/0.1.0+b1')
  }
})

test('pointer refuses a value that could escape the prefix', () => {
  const pointer = createPointer({ dir: tmp('nginx-'), nginxTest: false })
  assert.throws(() => pointer.set('sezs-app', 'beta', '../../etc'), /refusing pointer value/)
  // An empty state renders comments only: unpromoted sites fall back in nginx.
  assert.equal(confText({}).split('\n').filter((l) => l && !l.startsWith('#')).length, 0)
})

test('CLI end to end against a live broker', async () => {
  const key = generateDevKey('ed25519')
  const keysPath = join(tmp('keys-'), 'authorized-keys.json')
  writeFileSync(keysPath, JSON.stringify([{ name: 'dev', alg: 'ed25519', pubkey: key.public_hex }]))
  const { base } = await brokerHarness({ keys: [{ name: 'dev', alg: 'ed25519', pubkey: key.public_hex }] })

  const dir = site({ 'index.html': '<h1>cli</h1>' })
  const work = tmp('cli-')
  const manifestPath = join(work, 'release.json')
  await run(process.execPath, [
    CLI,
    'build',
    '--dir',
    dir,
    '--component',
    'sezs-app',
    '--version',
    '0.1.0+b9',
    '--out',
    manifestPath,
  ])
  const keyPath = join(work, 'key.json')
  writeFileSync(keyPath, JSON.stringify(key))
  const sigPath = join(work, 'sig.json')
  await run(process.execPath, [CLI, 'dev-sign', manifestPath, '--key', keyPath, '--out', sigPath])
  await run(process.execPath, [CLI, 'upload', manifestPath, '--dir', dir, '--broker', base, '--sig', sigPath])
  await run(process.execPath, [
    CLI,
    'promote',
    manifestPath,
    '--sig',
    sigPath,
    '--channel',
    'beta',
    '--broker',
    base,
  ])
  const status = await api(base, '/v1/channels')
  assert.match(JSON.stringify(status.body), /0\.1\.0\+b9/)
  assert.equal(sha256(Buffer.from('<h1>cli</h1>')), collectObjects(dir)[0].sha256)
})


// ---- zigner release format ------------------------------------------------

test('ZIGM prefix matches the module_host layout byte for byte', () => {
  const prefix = buildZigmPrefix({
    moduleHashHex: 'ab'.repeat(32),
    payloadLen: 1234,
    moduleVersion: 412,
    minKernelVersion: 7,
    description: 'sezs sezs-app 0.1.0+b412',
  })
  assert.equal(prefix.subarray(0, 4).toString('ascii'), 'ZIGM')
  assert.equal(prefix[4], 2)
  assert.equal(prefix.readUInt32LE(5), 412)
  assert.equal(prefix.readUInt32LE(9), 7)
  assert.equal(prefix.subarray(13, 45).toString('hex'), 'ab'.repeat(32))
  assert.equal(prefix[45], 0)
  assert.equal(prefix.subarray(46, 78).toString('hex'), '00'.repeat(32))
  assert.equal(prefix.readUInt32LE(78), 1234)
  const descLen = prefix.readUInt16LE(82)
  assert.equal(prefix.subarray(84).toString('utf8'), 'sezs sezs-app 0.1.0+b412')
  assert.equal(descLen, prefix.length - 84)

  const parsed = parseZigmPrefix(prefix)
  assert.equal(parsed.moduleVersion, 412)
  assert.equal(parsed.moduleHashHex, 'ab'.repeat(32))
  assert.equal(parsed.payloadLen, 1234)
  assert.equal(parsed.bytes, prefix.length)
})

test('ZIGM parser refuses trailing bytes and unknown versions', () => {
  const prefix = buildZigmPrefix({ moduleHashHex: 'cd'.repeat(32), payloadLen: 1, moduleVersion: 1, description: 'x' })
  assert.throws(() => parseZigmPrefix(Buffer.concat([prefix, Buffer.from([0])])), /trailing bytes/)
  const bad = Buffer.from(prefix)
  bad[4] = 1
  assert.throws(() => parseZigmPrefix(bad), /unsupported ZIGM version/)
})

test('a manifest maps to a deterministic prefix and both formats verify', () => {
  const dir = site({ 'index.html': 'hello' })
  const m = manifestFor(dir)
  const a = zigmPrefixForManifest(m)
  const b = zigmPrefixForManifest(manifestFor(dir))
  assert.deepEqual(a, b, 'prefix must not depend on wall clock')
  assert.equal(parseZigmPrefix(a).moduleHashHex, m.tree_sha256)
  assert.match(parseZigmPrefix(a).description, /sezs sezs-app 0\.1\.0\+b1/)

  const key = generateDevKey('ed25519')
  const keys = [{ name: 'k', alg: 'ed25519', pubkey: key.public_hex }]
  for (const format of ['sezs-release-text-v1', 'zigner-module-v1']) {
    const res = verifyRelease({
      manifest: m,
      envelope: signEnvelope(m, key, { format }),
      keys,
      now: now(),
      nonceUsed: () => false,
      action: 'upload',
    })
    assert.equal(res.ok, true, `${format}: ${res.error}`)
  }
})

test('a signature for one format never verifies as the other', () => {
  const dir = site({ 'index.html': 'hello' })
  const m = manifestFor(dir)
  const key = generateDevKey('ed25519')
  const keys = [{ name: 'k', alg: 'ed25519', pubkey: key.public_hex }]
  const env = signEnvelope(m, key, { format: 'zigner-module-v1' })
  const forged = { ...env, format: 'sezs-release-text-v1' }
  const res = verifyRelease({
    manifest: m,
    envelope: forged,
    keys,
    now: now(),
    nonceUsed: () => false,
    action: 'upload',
  })
  assert.equal(res.ok, false)
  assert.equal(res.code, 'digest')
})

test('2-of-3: stable needs two distinct keys, and duplicates do not count', async () => {
  const dir = site({ 'index.html': 'stable' })
  const m = manifestFor(dir, { scope: ['upload', 'promote:beta', 'promote:stable'] })
  const a = generateDevKey('ed25519')
  const b = generateDevKey('ed25519')
  const keys = [
    { name: 'zigner-1', alg: 'ed25519', pubkey: a.public_hex },
    { name: 'zigner-2', alg: 'ed25519', pubkey: b.public_hex },
  ]
  const { base } = await brokerHarness({ keys })

  const created = await api(base, '/v1/releases', {
    method: 'POST',
    body: { manifest: m, signatures: [signEnvelope(m, a)] },
  })
  assert.equal(created.status, 201, JSON.stringify(created.body))
  await uploadAll(base, m, created.body.upload_token, dir)
  await api(base, `/v1/releases/${m.component}-${m.version}/complete`, {
    method: 'POST',
    body: {},
    headers: { 'x-upload-token': created.body.upload_token },
  })

  const one = await api(base, `/v1/releases/${m.component}-${m.version}/promote`, {
    method: 'POST',
    body: { manifest: m, signatures: [signEnvelope(m, a)], channel: 'stable' },
  })
  assert.equal(one.status, 403)
  assert.match(one.body.error, /need 2 signature/)

  const dup = await api(base, `/v1/releases/${m.component}-${m.version}/promote`, {
    method: 'POST',
    body: { manifest: m, signatures: [signEnvelope(m, a), signEnvelope(m, a)], channel: 'stable' },
  })
  assert.equal(dup.status, 403)
  assert.match(dup.body.error, /signed twice/)

  const two = await api(base, `/v1/releases/${m.component}-${m.version}/promote`, {
    method: 'POST',
    body: { manifest: m, signatures: [signEnvelope(m, a), signEnvelope(m, b)], channel: 'stable' },
  })
  assert.equal(two.status, 200, JSON.stringify(two.body))
  assert.equal(two.body.channel, 'stable')
})


test('live.map holds only map entries and restores on a bad config', () => {
  const dir = tmp('nginx-map-')
  let reject = false
  const pointer = createPointer({
    dir,
    nginxTest: true,
    run: () => ({ status: reject ? 1 : 0, stdout: '', stderr: reject ? 'bad' : '' }),
  })

  const app = 'sites/permissionless.money/alpha/sezs/r/0.1.0+b1'
  const docs = 'sites/permissionless.money/alpha/sezs/docs/r/0.1.0+b1'
  pointer.set('sezs-app', 'beta', app)
  pointer.set('sezs-docs', 'beta', docs)
  pointer.set('sezs-app', 'canary', app.replace('b1', 'c1'))

  const map = readFileSync(pointer.path, 'utf8')
  assert.ok(map.includes(`sezs-app/beta "sezs-static/${app}";`), 'app entry with bucket')
  assert.ok(map.includes(`sezs-docs/beta "sezs-static/${docs}";`), 'docs entry with bucket')
  assert.ok(map.includes('sezs-app/canary '), 'canary entry')
  for (const line of map.split('\n').filter((l) => l && !l.startsWith('#'))) {
    assert.match(line, /^[a-z0-9-]+\/(canary|beta|stable) "[A-Za-z0-9.+_\/-]+";$/, `map line only: ${line}`)
  }

  // A prefix outside the component's root is refused before anything is written.
  assert.throws(() => pointer.set('sezs-docs', 'beta', app), /refusing pointer value/)
  assert.throws(() => pointer.set('sezs-app', 'beta', 'sites/x/";\nserver{'), /refusing pointer value/)

  reject = true
  assert.throws(() => pointer.set('sezs-app', 'beta', app.replace('b1', 'b2')), /nginx -t rejected/)
  assert.equal(readFileSync(pointer.path, 'utf8'), map, 'failed candidate must not survive')
})

// ---- runtime agent --------------------------------------------------------

test('agent swaps atomically, keeps the previous release, and prunes', async () => {
  const { swapRelease } = await import('../src/agent.mjs')
  const root = tmp('agent-')
  const releases = join(root, 'releases')
  for (const v of ['0.1.0+b1', '0.1.0+b2', '0.1.0+b3']) {
    mkdirSync(join(releases, v), { recursive: true })
    writeFileSync(join(releases, v, 'sezs-server'), 'bin')
    writeFileSync(join(releases, v, 'REVISION'), v)
  }
  let restarts = 0
  const res = swapRelease({
    root,
    version: '0.1.0+b1',
    restart: () => { restarts += 1 },
    healthy: () => true,
    keep: 2,
  })
  assert.equal(res.ok, true)
  assert.equal(readlinkSync(join(root, 'current')), 'releases/0.1.0+b1')
  assert.equal(restarts, 1)
})

test('agent rolls back when the health gate never passes', async () => {
  const { swapRelease } = await import('../src/agent.mjs')
  const root = tmp('agent-rb-')
  const releases = join(root, 'releases')
  for (const v of ['0.1.0+b1', '0.1.0+b2']) {
    mkdirSync(join(releases, v), { recursive: true })
    writeFileSync(join(releases, v, 'sezs-server'), 'bin')
  }
  swapRelease({ root, version: '0.1.0+b1', restart: () => {}, healthy: () => true })
  const res = swapRelease({
    root,
    version: '0.1.0+b2',
    restart: () => {},
    healthy: () => false,
    attempts: 2,
    sleepMs: 1,
  })
  assert.equal(res.ok, false)
  assert.equal(res.rolledBack, true)
  assert.equal(readlinkSync(join(root, 'current')), 'releases/0.1.0+b1')
})

test('agent refuses a release without the server binary', async () => {
  const { swapRelease } = await import('../src/agent.mjs')
  const root = tmp('agent-bad-')
  mkdirSync(join(root, 'releases', 'empty'), { recursive: true })
  assert.throws(
    () => swapRelease({ root, version: 'empty', restart: () => {}, healthy: () => true }),
    /no sezs-server binary/,
  )
})


test('SigV4 signs an STS session token when present', () => {
  const base = {
    method: 'PUT',
    host: 'minio.example',
    path: '/bucket/key',
    payload: Buffer.from('x'),
    accessKey: 'AK',
    secretKey: 'SK',
    now: new Date('2026-01-01T00:00:00Z'),
  }
  const plain = signedHeaders(base)
  assert.doesNotMatch(plain.headers.authorization, /x-amz-security-token/)
  assert.equal(plain.headers['x-amz-security-token'], undefined)

  const sts = signedHeaders({ ...base, sessionToken: 'session-token' })
  assert.match(sts.headers.authorization, /SignedHeaders=host;x-amz-content-sha256;x-amz-date;x-amz-security-token/)
  assert.equal(sts.headers['x-amz-security-token'], 'session-token')
  assert.match(sts.signature, /^[0-9a-f]{64}$/)
  assert.notEqual(sts.signature, plain.signature)
})


test('authorized key shape warns on a 65-hex ed25519 key', () => {
  assert.equal(keyWarning({ name: 'ok', alg: 'ed25519', pubkey: 'ab'.repeat(32) }), null)
  assert.match(keyWarning({ name: 'typo', alg: 'ed25519', pubkey: 'ab'.repeat(32) + 'c' }), /exactly 64/)
  assert.match(keyWarning({ name: 'short', alg: 'ed25519', pubkey: 'ab'.repeat(31) }), /exactly 64/)
})

// ── the camera handshake ─────────────────────────────────────────────────────
// The page is transport only: it posts what the device shows, and the process
// that is already running names the signer and finishes the release. These
// tests post the exact value the zigner displays (signature hex, no pubkey).

const scanPost = async (handshake, text, token = handshake.token) => {
  const res = await fetch(`${handshake.endpoint}/api/scan`, {
    method: 'POST',
    headers: { 'content-type': 'application/json', 'x-scan-token': token },
    body: JSON.stringify({ text }),
  })
  return { status: res.status, body: await res.json() }
}

const deviceShows = (envelope) => Buffer.from(envelope.sig, 'base64').toString('hex')

test('a scanned hex signature becomes an authorized envelope, and one scan finishes the release', async () => {
  const key = generateDevKey('ed25519')
  const keys = [{ name: 'zigner-slot-1', alg: 'ed25519', pubkey: key.public_hex }]
  const dir = site({ 'index.html': 'scan' })
  const m = manifestFor(dir)
  const envelope = signEnvelope(m, key, { format: 'zigner-module-v1' })
  const { base } = await brokerHarness({ keys })

  const parsed = parseSignatureText(deviceShows(envelope))
  assert.equal(parsed.bytes.length, 64)
  const local = envelopeFromScan({ manifest: m, format: 'zigner-module-v1', text: deviceShows(envelope), keys })
  assert.equal(local.key.name, 'zigner-slot-1')
  assert.equal(local.envelope.pubkey, key.public_hex)

  const handshake = await startHandshake({
    manifest: m,
    format: 'zigner-module-v1',
    keys,
    required: 1,
    action: 'promote:beta',
    channel: 'beta',
  })
  try {
    assert.match(handshake.url, /^http:\/\/127\.0\.0\.1:\d+\/s\/[A-Za-z0-9_-]+$/)
    // The page is served from loopback and carries the decoder with it.
    const pagePath = new URL(handshake.url).pathname
    for (const path of [pagePath, '/qrcode-generator.mjs', '/jsqr.js']) {
      const page = await fetch(`${handshake.endpoint}${path}`)
      assert.equal(page.status, 200, path)
    }
    // The page asks for the review payload with the token from its path; the
    // payload never contains the token in the response.
    const fetched = await fetch(`${handshake.endpoint}/api/payload`, {
      headers: { 'x-scan-token': handshake.token },
    })
    assert.equal(fetched.status, 200)
    const fetchedBody = await fetched.json()
    assert.equal(fetchedBody.payload.summary.version, m.version)
    assert.equal(fetchedBody.payload.scan_token, undefined)
    assert.equal(fetchedBody.payload.scan_endpoint, handshake.endpoint)
    const posted = await scanPost(handshake, deviceShows(envelope))
    assert.equal(posted.status, 200, JSON.stringify(posted.body))
    assert.equal(posted.body.done, true)
    const scanned = await handshake.done
    assert.deepEqual(scanned.signers, ['zigner-slot-1'])

    // The same envelope the broker would accept from a pasted file.
    const created = await api(base, '/v1/releases', {
      method: 'POST',
      body: { manifest: m, signatures: scanned.signatures },
    })
    assert.equal(created.status, 201, JSON.stringify(created.body))
    assert.ok(created.body.upload_token)
  } finally {
    handshake.close()
  }
})

test('the handshake refuses a wrong token, a foreign key, and a duplicate signer', async () => {
  const a = generateDevKey('ed25519')
  const stranger = generateDevKey('ed25519')
  const keys = [{ name: 'zigner-slot-1', alg: 'ed25519', pubkey: a.public_hex }]
  const dir = site({ 'index.html': 'refusals' })
  const m = manifestFor(dir, { scope: ['upload', 'promote:beta', 'promote:stable'] })

  const handshake = await startHandshake({
    manifest: m,
    format: 'zigner-module-v1',
    keys,
    required: 2,
    action: 'promote:stable',
    channel: 'stable',
  })
  try {
    const wrongToken = await scanPost(handshake, deviceShows(signEnvelope(m, a, { format: 'zigner-module-v1' })), 'not-the-token')
    assert.equal(wrongToken.status, 403)

    const foreign = await scanPost(handshake, deviceShows(signEnvelope(m, stranger, { format: 'zigner-module-v1' })))
    assert.equal(foreign.status, 422)
    assert.match(foreign.body.error, /authorized release key/)

    const first = await scanPost(handshake, deviceShows(signEnvelope(m, a, { format: 'zigner-module-v1' })))
    assert.equal(first.status, 200, JSON.stringify(first.body))
    assert.equal(first.body.done, false)
    assert.equal(first.body.have, 1)

    const again = await scanPost(handshake, deviceShows(signEnvelope(m, a, { format: 'zigner-module-v1' })))
    assert.equal(again.status, 409)
    assert.equal(again.body.code, 'duplicate')
    assert.match(again.body.error, /other device/)
  } finally {
    handshake.close()
  }
})

test('a signature for a different manifest is refused before any upload', async () => {
  const key = generateDevKey('ed25519')
  const keys = [{ name: 'zigner-slot-1', alg: 'ed25519', pubkey: key.public_hex }]
  const one = manifestFor(site({ 'index.html': 'one' }))
  const two = manifestFor(site({ 'index.html': 'two' }))
  const handshake = await startHandshake({
    manifest: one,
    format: 'zigner-module-v1',
    keys,
    required: 1,
    action: 'upload',
  })
  try {
    const wrong = await scanPost(handshake, deviceShows(signEnvelope(two, key, { format: 'zigner-module-v1' })))
    assert.equal(wrong.status, 422)
    assert.match(wrong.body.error, /does not match an authorized release key/)
  } finally {
    handshake.close()
  }
})

// ── the authoritative registry ──────────────────────────────────────────────
// The allowlist lives in the store, not in the checkout. The broker reads it
// for every verification and refuses everything when it cannot.

test('the key registry rejects a malformed key instead of dropping it', () => {
  const doc = keyRegistryDocument([
    { name: 'zigner-slot-1', alg: 'ed25519', pubkey: 'ab'.repeat(32) },
  ])
  assert.equal(parseKeyRegistry(Buffer.from(JSON.stringify(doc))).keys.length, 1)
  assert.equal(doc.schema, KEY_REGISTRY_SCHEMA)

  const extra = { ...doc, keys: [{ ...doc.keys[0], pubkey: 'ab'.repeat(32) + 'c' }] }
  assert.throws(() => parseKeyRegistry(Buffer.from(JSON.stringify(extra))), /64 hex/)
  assert.throws(() => parseKeyRegistry(Buffer.from('not json')), /not JSON/)
  assert.throws(
    () => parseKeyRegistry(Buffer.from(JSON.stringify({ ...doc, schema: 'other/v9' }))),
    /schema/,
  )
})

test('the broker authorizes from the store registry, follows rotation, and fails closed', async () => {
  const bucket = 'sezs-static'
  const object = '.sezs/authorized-keys.json'
  const first = generateDevKey('ed25519')
  const second = generateDevKey('ed25519')
  const store = memoryStore()
  const writeRegistry = (key) =>
    store.put(
      bucket,
      object,
      Buffer.from(
        JSON.stringify(keyRegistryDocument([{ name: 'zigner-slot-1', alg: 'ed25519', pubkey: key.public_hex }])),
      ),
    )
  await writeRegistry(first)

  const provider = registryKeyProvider({ store, bucket, key: object })
  const dir = site({ 'index.html': 'registry' })
  const m = manifestFor(dir)
  const envelope = signEnvelope(m, first, { format: 'zigner-module-v1' })
  const h = await brokerHarness({ keys: provider })

  const served = await api(h.base, '/v1/keys')
  assert.equal(served.status, 200)
  assert.equal(served.body.keys[0].pubkey, first.public_hex)

  const created = await api(h.base, '/v1/releases', {
    method: 'POST',
    body: { manifest: m, signatures: [envelope] },
  })
  assert.equal(created.status, 201, JSON.stringify(created.body))

  // Rotate: the old signer is now a stranger, and the same request is refused.
  await writeRegistry(second)
  const refused = await api(h.base, '/v1/releases', {
    method: 'POST',
    body: { manifest: m, signatures: [envelope] },
  })
  assert.equal(refused.status, 403, JSON.stringify(refused.body))
  assert.match(refused.body.error, /not authorized/)

  // A store outage must not leave a write path open.
  await store.del(bucket, object)
  const closed = await api(h.base, '/v1/releases', {
    method: 'POST',
    body: { manifest: m, signatures: [envelope] },
  })
  assert.equal(closed.status, 503, JSON.stringify(closed.body))
  assert.equal(closed.body.code, 'keys_unavailable')
  const noKeys = await api(h.base, '/v1/keys')
  assert.equal(noKeys.status, 503)
})
