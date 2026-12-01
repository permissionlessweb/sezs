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
import { loadKeys, verifyReleaseSignatures } from './verify.mjs'
import { parseZigmPrefix, zigmPrefixForManifest, zigmPrefixSha256 } from './zigm.mjs'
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

const b64url = (v) => Buffer.from(typeof v === 'string' ? v : JSON.stringify(v)).toString('base64').replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '')

function uiUrl(base, payload) {
  if (!base) return null
  return `${String(base).replace(/\/$/, '')}/ui/sign#p=${b64url(payload)}`
}

async function cmdSignRequest(values) {
  const manifest = readJson(values.manifest || values._[1] || die('manifest path required'))
  const format = values.format || 'sezs-release-text-v1'
  const broker = values.ui || ''
  const summary = {
    component: manifest.component,
    version: manifest.version,
    bucket: manifest.target.bucket,
    prefix: manifest.target.prefix,
    objects: manifest.objects.length,
    scope: manifest.scope,
    expires_at: manifest.expires_at,
    format,
  }

  if (format === 'zigner-module-v1') {
    const prefix = zigmPrefixForManifest(manifest)
    const parsed = parseZigmPrefix(prefix)
    const b64 = prefix.toString('base64')
    const qr = values.qr === undefined ? null : await renderQr(b64)
    out({
      ok: true,
      format,
      scan_this_base64: b64,
      prefix_sha256: zigmPrefixSha256(prefix),
      device_will_show: parsed,
      qr_svg: qr,
      ui_url: uiUrl(broker, { format, scan_base64: b64, device_will_show: parsed, summary, broker }),
      summary,
    })
    return
  }

  const text = manifestText(manifest)
  out({
    ok: true,
    format,
    sign_this_text: text,
    digest: manifestDigest(manifest),
    ui_url: uiUrl(broker, { format, sign_text: text, summary, broker }),
    summary,
  })
}

/** Optional QR in the terminal, only when the local workspace has a generator. */
async function renderQr(text) {
  try {
    const mod = await import('qrcode-generator')
    const qr = (mod.default || mod)(0, 'M')
    qr.addData(text)
    qr.make()
    return qr.createSvgTag({ cellSize: 4, margin: 2 })
  } catch {
    return null
  }
}

function cmdDevSign(values) {
  const manifestPath = values.manifest || values._[1] || die('manifest path required')
  const manifest = readJson(manifestPath)
  const keyPaths = values.key ? [].concat(values.key) : []
  if (!keyPaths.length) die('--key required (repeat it for a multi-signature release)')
  const format = values.format || 'sezs-release-text-v1'
  const signatures = keyPaths.map((path) => signEnvelope(manifest, readJson(path), { format }))
  const target = values.out || manifestPath.replace(/\.json$/, '.sig.json')
  const payload = signatures.length === 1 ? signatures[0] : { signatures }
  writeJson(target, payload)
  out({
    ok: true,
    envelope: target,
    format,
    count: signatures.length,
    pubkeys: signatures.map((s) => s.pubkey),
  })
}

function cmdVerify(values) {
  const manifest = readJson(values.manifest || values._[1] || die('manifest path required'))
  const sig = readJson(values.sig || values._[2] || die('envelope path required'))
  const signatures = Array.isArray(sig.signatures) ? sig.signatures : [sig]
  const keys = loadKeys(readJson(values.keys || die('--keys required')))
  const res = verifyReleaseSignatures({
    manifest,
    signatures,
    keys,
    now: Math.floor(Date.now() / 1000),
    action: values.action || 'upload',
    channel: values.channel,
    required: Number(values.required || 1),
  })
  out(res)
  if (!res.ok) process.exit(1)
}

async function cmdUpload(values) {
  const manifest = readJson(values.manifest || values._[1] || die('manifest path required'))
  const dir = resolve(values.dir || die('--dir required'))
  const broker = values.broker || die('--broker required')
  const sig = readJson(values.sig || die('--sig required'))
  const signatures = Array.isArray(sig.signatures) ? sig.signatures : [sig]

  const created = await brokerCall(broker, '/v1/releases', {
    method: 'POST',
    body: { manifest, signatures },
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
  const sig = readJson(values.sig || die('--sig required'))
  const signatures = Array.isArray(sig.signatures) ? sig.signatures : [sig]
  const channel = values.channel || die('--channel required')
  const broker = values.broker || die('--broker required')
  const id = `${manifest.component}-${manifest.version}`
  const res = await brokerCall(broker, `/v1/releases/${encodeURIComponent(id)}/promote`, {
    method: 'POST',
    body: { manifest, signatures, channel },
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
    format: { type: 'string' },
    qr: { type: 'boolean' },
    ui: { type: 'string' },
    required: { type: 'string' },
    key: { type: 'string', multiple: true },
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
