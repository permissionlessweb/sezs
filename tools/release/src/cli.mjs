#!/usr/bin/env node
/**
 * sezs-release — build a release manifest, have a cold device sign it, upload
 * and promote through the broker.
 *
 *   sezs-release keygen --alg ed25519 --out .release
 *   sezs-release build dist --component sezs-app --version 0.1.0+b412 \
 *       --kind static --channel beta --scope upload,promote:beta
 *   sezs-release sign-request release.json
 *   sezs-release dev-sign release.json --key .release/key.json --out sig.json
 *   sezs-release upload release.json --dir dist --broker http://127.0.0.1:9444 --sig sig.json
 *   sezs-release promote release.json --sig sig.json --channel beta --broker ...
 *   sezs-release rollback --component sezs-app --channel beta --broker ...
 *
 * `dev-sign` exists for the local exercise only; on a real release the
 * envelope comes back from the zigner after it scans `sign-request`.
 */
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { dirname, join, resolve } from 'node:path'
import { parseArgs } from 'node:util'

import { buildManifest, collectObjects, manifestDigest, manifestText } from './manifest.mjs'
import { generateDevKey, signEnvelope } from './devsign.mjs'
import { loadKeys, verifyRelease } from './verify.mjs'
import { expectedPrefix, componentPolicy } from './policy.mjs'

const out = (v) => process.stdout.write(JSON.stringify(v, null, 2) + '\n')
const die = (msg) => {
  process.stderr.write(`sezs-release: ${msg}\n`)
  process.exit(1)
}

const readJson = (path) => JSON.parse(readFileSync(path, 'utf8'))
const writeJson = (path, value) => {
  mkdirSync(dirname(resolve(path)), { recursive: true })
  writeFileSync(path, JSON.stringify(value, null, 2) + '\n')
}

function keygen({ alg, out: dir }) {
  if (!['ed25519', 'secp256k1'].includes(alg)) die(`--alg must be ed25519 or secp256k1`)
  const { private_pkcs8: privatePkcs8, public_hex: pub } = generateDevKey(alg)
  mkdirSync(dir, { recursive: true })
  const keyPath = join(dir, 'key.json')
  writeJson(keyPath, { alg, private_pkcs8: privatePkcs8, public_hex: pub })
  const keysPath = join(dir, 'authorized-keys.json')
  const keys = readSafeKeys(keysPath)
  keys.push({ name: `dev-${alg}-${pub.slice(0, 8)}`, alg, pubkey: pub })
  writeJson(keysPath, keys)
  out({ ok: true, alg, pubkey: pub, key: keyPath, authorized_keys: keysPath })
}

function readSafeKeys(path) {
  try {
    const v = readJson(path)
    return Array.isArray(v) ? v : v.keys || []
  } catch {
    return []
  }
}

async function brokerCall(base, path, { method = 'GET', body, headers = {} } = {}) {
  const res = await fetch(`${base.replace(/\/$/, '')}${path}`, {
    method,
    headers: { 'content-type': 'application/json', ...headers },
    body: body === undefined ? undefined : typeof body === 'string' ? body : JSON.stringify(body),
  })
  const text = await res.text()
  let parsed
  try {
    parsed = JSON.parse(text)
  } catch {
    parsed = { raw: text }
  }
  return { status: res.status, body: parsed }
}

function cmdBuild(values) {
  const dir = resolve(values.dir || values._[1] || '.')
  const component = values.component || die('--component is required')
  const policy = componentPolicy(component)
  const version = values.version || die('--version is required')
  const kind = values.kind || policy.kind
  const bucket = values.bucket || policy.bucket
  const prefix = values.prefix || expectedPrefix(component, version)
  const scope = String(values.scope || 'upload,promote:beta')
    .split(',')
    .map((s) => s.trim())
    .filter(Boolean)
  const objects = collectObjects(dir)
  if (!objects.length) die(`no files under ${dir}`)
  const manifest = buildManifest({
    kind,
    component,
    version,
    source: {
      repo: values.repo || 'permissionlessweb/sezs',
      commit: values.commit || '',
      ref: values.ref || '',
    },
    target: { bucket, prefix },
    channel: values.channel || (policy.kind === 'static' ? 'beta' : null),
    objects,
    scope,
  })
  const target = values.out || join(dirname(dir), `${component}-${version}.release.json`)
  writeJson(target, manifest)
  out({
    ok: true,
    manifest: target,
    objects: manifest.objects.length,
    bytes: manifest.objects.reduce((n, o) => n + o.bytes, 0),
    tree_sha256: manifest.tree_sha256,
    digest: manifestDigest(manifest),
  })
}

function cmdSignRequest(values) {
  const manifest = readJson(values.manifest || values._[1] || die('manifest path required'))
  out({
    ok: true,
    sign_this_text: manifestText(manifest),
    digest: manifestDigest(manifest),
    summary: {
      component: manifest.component,
      version: manifest.version,
      bucket: manifest.target.bucket,
      prefix: manifest.target.prefix,
      objects: manifest.objects.length,
      scope: manifest.scope,
      expires_at: manifest.expires_at,
    },
  })
}

function cmdDevSign(values) {
  const manifest = readJson(values.manifest || values._[1] || die('manifest path required'))
  const key = readJson(values.key || die('--key required'))
  const envelope = signEnvelope(manifest, key)
  const target = values.out || values.manifest.replace(/\.json$/, '.sig.json')
  writeJson(target, envelope)
  out({ ok: true, envelope: target, alg: envelope.alg, pubkey: envelope.pubkey })
}

function cmdVerify(values) {
  const manifest = readJson(values.manifest || values._[1] || die('manifest path required'))
  const envelope = readJson(values.sig || values._[2] || die('envelope path required'))
  const keys = loadKeys(readJson(values.keys || die('--keys required')))
  const action = values.action || 'upload'
  const res = verifyRelease({
    manifest,
    envelope,
    keys,
    now: Math.floor(Date.now() / 1000),
    nonceUsed: () => false,
    action,
    channel: values.channel,
  })
  out(res)
  if (!res.ok) process.exit(1)
}

async function cmdUpload(values) {
  const manifest = readJson(values.manifest || values._[1] || die('manifest path required'))
  const dir = resolve(values.dir || die('--dir required'))
  const broker = values.broker || die('--broker required')
  const envelope = readJson(values.sig || die('--sig required'))

  const created = await brokerCall(broker, '/v1/releases', {
    method: 'POST',
    body: { manifest, envelope },
    headers: values['broker-token'] ? { 'x-broker-token': values['broker-token'] } : {},
  })
  if (created.status >= 300) {
    out(created.body)
    die(`broker rejected the release (${created.status}): ${created.body.error || ''}`)
  }
  const { id, upload_token: token } = created.body
  if (values.dryrun !== undefined) {
    out({ ok: true, dryrun: true, id, objects: manifest.objects.length })
    return
  }
  for (const obj of manifest.objects) {
    const file = join(dir, obj.path)
    const body = readFileSync(file)
    const res = await fetch(
      `${broker.replace(/\/$/, '')}/v1/releases/${encodeURIComponent(id)}/blob?path=${encodeURIComponent(obj.path)}`,
      {
        method: 'PUT',
        headers: {
          'content-type': obj.content_type,
          'x-upload-token': token,
          ...(values['broker-token'] ? { 'x-broker-token': values['broker-token'] } : {}),
        },
        body,
      },
    )
    const parsed = await res.json().catch(() => ({}))
    if (res.status >= 300) {
      out(parsed)
      die(`upload failed for ${obj.path} (${res.status})`)
    }
  }
  const done = await brokerCall(broker, `/v1/releases/${encodeURIComponent(id)}/complete`, {
    method: 'POST',
    headers: {
      'x-upload-token': token,
      ...(values['broker-token'] ? { 'x-broker-token': values['broker-token'] } : {}),
    },
    body: {},
  })
  out(done.body)
  if (done.status >= 300) process.exit(1)
}

async function cmdPromote(values) {
  const manifest = readJson(values.manifest || values._[1] || die('manifest path required'))
  const envelope = readJson(values.sig || die('--sig required'))
  const channel = values.channel || die('--channel required')
  const broker = values.broker || die('--broker required')
  const id = `${manifest.component}-${manifest.version}`
  const res = await brokerCall(broker, `/v1/releases/${encodeURIComponent(id)}/promote`, {
    method: 'POST',
    body: { manifest, envelope, channel },
    headers: values['broker-token'] ? { 'x-broker-token': values['broker-token'] } : {},
  })
  out(res.body)
  if (res.status >= 300) process.exit(1)
}

async function cmdStatus(values) {
  const broker = values.broker || die('--broker required')
  const path = values.id ? `/v1/releases/${encodeURIComponent(values.id)}` : '/v1/channels'
  const res = await brokerCall(broker, path, {
    headers: values['broker-token'] ? { 'x-broker-token': values['broker-token'] } : {},
  })
  out(res.body)
  if (res.status >= 300) process.exit(1)
}

async function cmdRollback(values) {
  const broker = values.broker || die('--broker required')
  const component = values.component || die('--component required')
  const channel = values.channel || die('--channel required')
  const res = await brokerCall(
    broker,
    `/v1/channels/${encodeURIComponent(component)}/${encodeURIComponent(channel)}/rollback`,
    {
      method: 'POST',
      body: {},
      headers: values['broker-token'] ? { 'x-broker-token': values['broker-token'] } : {},
    },
  )
  out(res.body)
  if (res.status >= 300) process.exit(1)
}

const COMMANDS = {
  keygen: cmdBuildCommandless(keygen),
  build: cmdBuild,
  'sign-request': cmdSignRequest,
  'dev-sign': cmdDevSign,
  verify: cmdVerify,
  upload: cmdUpload,
  promote: cmdPromote,
  status: cmdStatus,
  rollback: cmdRollback,
}

function cmdBuildCommandless(fn) {
  return (values) => fn({ alg: values.alg || 'ed25519', out: values.out || '.release' })
}

const { values, positionals } = parseArgs({
  allowPositionals: true,
  options: {
    dir: { type: 'string' },
    out: { type: 'string' },
    component: { type: 'string' },
    version: { type: 'string' },
    kind: { type: 'string' },
    bucket: { type: 'string' },
    prefix: { type: 'string' },
    channel: { type: 'string' },
    scope: { type: 'string' },
    repo: { type: 'string' },
    commit: { type: 'string' },
    ref: { type: 'string' },
    alg: { type: 'string' },
    key: { type: 'string' },
    sig: { type: 'string' },
    keys: { type: 'string' },
    broker: { type: 'string' },
    'broker-token': { type: 'string' },
    action: { type: 'string' },
    id: { type: 'string' },
    dryrun: { type: 'boolean' },
  },
})

const [command, ...rest] = positionals
values._ = [command, ...rest]
const fn = COMMANDS[command]
if (!fn) {
  process.stderr.write(
    `usage: sezs-release <${Object.keys(COMMANDS).join('|')}> ...\n`,
  )
  process.exit(2)
}
try {
  await fn(values)
} catch (e) {
  die(e.stack || e.message)
}
