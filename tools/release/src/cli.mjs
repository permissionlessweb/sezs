#!/usr/bin/env node
/**
 * sezs-release — build a release manifest, have a cold device sign it, upload
 * and promote through the broker.
 *
 *   sezs-release keygen --alg ed25519 --out .release
 *   sezs-release build dist --component sezs-app --version 0.1.0+b412 \
 *       --kind static --channel beta --scope upload,promote:beta
 *   sezs-release sign-request release.json --wait
 *   sezs-release dev-sign release.json --key .release/key.json --out sig.json
 *   sezs-release upload release.json --dir dist --broker http://127.0.0.1:9444 --wait --promote beta
 *   sezs-release upload release.json --dir dist --broker http://127.0.0.1:9444 --sig sig.json
 *   sezs-release promote release.json --sig sig.json --channel beta --broker ...
 *   sezs-release rollback --component sezs-app --channel beta --broker ...
 *
 * `--wait` is the real path: it serves the signing page on loopback, the page
 * reads the device's signature QR with its camera, and this process carries on
 * with the scanned envelope. `--sig` stays for offline ceremonies and CI.
 * `dev-sign` exists for the local exercise only.
 */
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { homedir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { parseArgs } from 'node:util'

import { buildManifest, collectObjects, manifestDigest, manifestText } from './manifest.mjs'
import { generateDevKey, signEnvelope } from './devsign.mjs'
import { loadKeys, verifyReleaseSignatures } from './verify.mjs'
import { parseZigmPrefix, zigmPrefixForManifest, zigmPrefixSha256 } from './zigm.mjs'
import { expectedPrefix, componentPolicy } from './policy.mjs'
import { startHandshake } from './handshake.mjs'
import { keyRegistryDocument, parseKeyRegistry } from './keyregistry.mjs'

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

/**
 * The local fallback allowlist.
 *
 * The authoritative set is the bucket registry, read through the broker's
 * `/v1/keys`. This checkout copy is used only when no broker is configured
 * (`sign-request` review) or when `--keys` names another file, and the broker
 * always re-verifies against the registry.
 */
const REPO_KEYS = resolve(import.meta.dirname, '../../../deploy/release/authorized-keys.json')

/** The authoritative set for this operation: broker registry, then file override. */
async function fetchReleaseKeys(values) {
  if (values.keys) return loadKeys(readJson(values.keys))
  if (values.broker) {
    const base = String(values.broker).replace(/\/$/, '')
    const res = await fetch(`${base}/v1/keys`, { headers: tokenHeader(), signal: AbortSignal.timeout(5000) })
    if (!res.ok) throw new Error(`the broker at ${base} returned ${res.status}`)
    return loadKeys(await res.json())
  }
  return loadKeys(readJson(REPO_KEYS))
}

async function releaseKeys(values) {
  try {
    return await fetchReleaseKeys(values)
  } catch (e) {
    die(`cannot read the authorized release keys: ${e.message}. Pass --keys <authorized-keys.json>.`)
  }
}

/** The allowlist for a fail-fast check, or null when it cannot be read. */
async function tryReleaseKeys(values) {
  try {
    return await fetchReleaseKeys(values)
  } catch {
    return null
  }
}

const readSignatures = (path) => {
  const sig = readJson(path)
  return Array.isArray(sig.signatures) ? sig.signatures : [sig]
}

/**
 * Serve the page, wait for the camera to read the device's signature QR.
 *
 * The page URL is printed before the wait. It is a short `/s/<token>` URL: the
 * payload is fetched from this process with the one-shot token, so the page
 * never carries the manifest in a fragment and another tab cannot feed us a
 * signature.
 */
async function scanForSignatures(values, manifest, { action, channel, required }) {
  const format = values.format || 'zigner-module-v1'
  const broker = values.broker || ''
  const keys = await releaseKeys(values)
  const handshake = await startHandshake({
    manifest,
    format,
    keys,
    required,
    action,
    channel,
    broker,
    port: Number(values['scan-port'] || 0),
    ttlSeconds: Number(values['scan-timeout'] || 900),
    log: (line) => process.stderr.write(`sezs-release: ${line}\n`),
  })
  const need = required > 1 ? ` (${required} distinct keys)` : ''
  process.stderr.write(
    `sezs-release: open this page and hold the device's signature QR to the camera${need}:\n\n  ${handshake.url}\n\n`,
  )
  try {
    const scanned = await handshake.done
    return { ...scanned, keys }
  } finally {
    handshake.close()
  }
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

/**
 * The broker token, from (in order) --broker-token, SEZS_BROKER_TOKEN,
 * SEZS_BROKER_TOKEN_FILE, or ~/.config/sezs-release/broker.token. It is sent
 * as `x-broker-token` on every broker call and never printed.
 */
let BROKER_TOKEN = ''
function resolveBrokerToken(values) {
  if (values['broker-token']) return String(values['broker-token'])
  if (process.env.SEZS_BROKER_TOKEN) return process.env.SEZS_BROKER_TOKEN
  const file = process.env.SEZS_BROKER_TOKEN_FILE || join(homedir(), '.config/sezs-release/broker.token')
  if (existsSync(file)) return readFileSync(file, 'utf8').trim()
  return ''
}
const tokenHeader = () => (BROKER_TOKEN ? { 'x-broker-token': BROKER_TOKEN } : {})

async function brokerCall(base, path, { method = 'GET', body, headers = {} } = {}) {
  const res = await fetch(`${base.replace(/\/$/, '')}${path}`, {
    method,
    headers: { 'content-type': 'application/json', ...tokenHeader(), ...headers },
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
  // --types <json>: { "<path>": "<content-type>" } to keep the types a site is
  // already served with (signed like everything else in the manifest).
  if (values.types) {
    const types = JSON.parse(readFileSync(values.types, 'utf8'))
    for (const o of objects) if (typeof types[o.path] === 'string' && types[o.path]) o.content_type = types[o.path]
  }
  // --headers <json>: { "<path>": { "content-type": "...", "cache-control": "..." } },
  // the stored response headers to keep (e.g. read from the live objects).
  // Only these two are supported; anything else is refused, not dropped.
  if (values.headers) {
    const all = JSON.parse(readFileSync(values.headers, 'utf8'))
    const known = new Set(objects.map((o) => o.path))
    for (const p of Object.keys(all)) if (!known.has(p)) die(`--headers names a path not in the tree: ${p}`)
    for (const o of objects) {
      const h = all[o.path] || {}
      for (const name of Object.keys(h)) {
        if (!['content-type', 'cache-control'].includes(name.toLowerCase())) die(`--headers: unsupported header ${name} on ${o.path}`)
      }
      const lower = Object.fromEntries(Object.entries(h).map(([k, v]) => [k.toLowerCase(), v]))
      if (lower['content-type']) o.content_type = lower['content-type']
      if (lower['cache-control']) o.cache_control = lower['cache-control']
    }
  }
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
    // Signing window. verify.mjs refuses anything over one hour.
    ...(values.ttl ? { ttlSeconds: Number(values.ttl) } : {}),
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

  if (values.wait) {
    const scanned = await scanForSignatures(values, manifest, {
      action: values.action || 'upload',
      channel: values.channel,
      required: Number(values.required || 1),
    })
    const envelope = scanned.signatures.length === 1 ? scanned.signatures[0] : { signatures: scanned.signatures }
    if (values.out) writeJson(values.out, envelope)
    out({ ok: true, signers: scanned.signers, signatures: scanned.signatures, envelope: values.out || null })
    return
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

async function cmdVerify(values) {
  const manifest = readJson(values.manifest || values._[1] || die('manifest path required'))
  const sig = readJson(values.sig || values._[2] || die('envelope path required'))
  const signatures = Array.isArray(sig.signatures) ? sig.signatures : [sig]
  // Same source order as upload: --keys, then the broker registry, then the
  // reviewed checkout copy. This lets an offline operator verify an envelope
  // without a broker, while the default is still the authoritative set.
  const keys = await releaseKeys(values)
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
  let scanned = null
  let signatures
  if (values.sig) {
    signatures = readSignatures(values.sig)
  } else if (values.wait) {
    scanned = await scanForSignatures(values, manifest, {
      action: 'upload',
      channel: values.channel,
      required: values.promote === 'stable' ? 2 : 1,
    })
    signatures = scanned.signatures
  } else {
    die('pass --wait to scan the signature with the camera, or --sig <envelope.json> for an offline signature')
  }

  // One scan may have to carry the promotion too. Name the missing scope here
  // instead of after the upload has already spent the nonce.
  if (values.promote) {
    const keys = scanned ? scanned.keys : await tryReleaseKeys(values)
    if (keys) {
      const pre = verifyReleaseSignatures({
        manifest,
        signatures,
        keys,
        now: Math.floor(Date.now() / 1000),
        action: `promote:${values.promote}`,
        channel: values.promote,
        required: values.promote === 'stable' ? 2 : 1,
      })
      if (!pre.ok) die(`the scanned signature(s) cannot promote ${values.promote}: ${pre.error}`)
    }
  }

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
  if (done.status >= 300) {
    out(done.body)
    process.exit(1)
  }
  // `--promote` keeps the same envelope in the same process: the signature
  // covers the manifest, and the broker keys replay per action, so one scan
  // authorises the upload and the beta promotion together.
  if (!values.promote) {
    out(done.body)
    return
  }
  const promoted = await promoteRelease({
    manifest,
    signatures,
    channel: values.promote,
    broker,
    brokerToken: values['broker-token'],
  })
  out({ ...done.body, promoted: promoted.body })
  if (promoted.status >= 300) process.exit(1)
}

async function promoteRelease({ manifest, signatures, channel, broker, brokerToken }) {
  const id = `${manifest.component}-${manifest.version}`
  return brokerCall(broker, `/v1/releases/${encodeURIComponent(id)}/promote`, {
    method: 'POST',
    body: { manifest, signatures, channel },
    headers: brokerToken ? { 'x-broker-token': brokerToken } : {},
  })
}

async function cmdPromote(values) {
  const manifest = readJson(values.manifest || values._[1] || die('manifest path required'))
  const channel = values.channel || die('--channel required')
  const broker = values.broker || die('--broker required')
  const required = channel === 'stable' ? 2 : 1
  const signatures = values.sig
    ? readSignatures(values.sig)
    : values.wait
      ? (await scanForSignatures(values, manifest, { action: `promote:${channel}`, channel, required })).signatures
      : die('pass --wait to scan the signature with the camera, or --sig <envelope.json> for an offline signature')
  const res = await promoteRelease({
    manifest,
    signatures,
    channel,
    broker,
    brokerToken: values['broker-token'],
  })
  out(res.body)
  if (res.status >= 300) process.exit(1)
}

async function cmdKeys(values) {
  const sub = values._[1] || 'show'
  const shape = (reg) => ({
    schema: reg.schema,
    updated_at: reg.updated_at,
    keys: reg.keys.map((k) => ({ name: k.name, alg: k.alg, pubkey: k.pubkey })),
  })
  if (sub === 'check') {
    const path = values._[2] || die('key registry path required')
    let reg
    try {
      reg = parseKeyRegistry(readFileSync(path))
    } catch (e) {
      die(`${path}: ${e.message}`)
    }
    // `--out` writes the canonical registry document (schema + updated_at),
    // which is what the bucket object should contain.
    if (values.out) writeJson(values.out, keyRegistryDocument(reg.keys))
    out({ ok: true, ...shape(reg), out: values.out || null })
    return
  }
  if (sub === 'show') {
    const broker = values.broker || die('--broker required')
    const res = await fetch(`${String(broker).replace(/\/$/, '')}/v1/keys`, {
      headers: tokenHeader(),
      signal: AbortSignal.timeout(5000),
    })
    const body = await res.json().catch(() => ({}))
    out(body)
    if (!res.ok) process.exit(1)
    return
  }
  die('keys <check <file> [--out <file>] | show --broker <url>>')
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
  keys: cmdKeys,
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
    ttl: { type: 'string' },
    types: { type: 'string' },
    headers: { type: 'string' },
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
    wait: { type: 'boolean' },
    promote: { type: 'string' },
    'scan-port': { type: 'string' },
    'scan-timeout': { type: 'string' },
    broker: { type: 'string' },
    'broker-token': { type: 'string' },
    action: { type: 'string' },
    id: { type: 'string' },
    dryrun: { type: 'boolean' },
  },
})

const [command, ...rest] = positionals
BROKER_TOKEN = resolveBrokerToken(values)
if (BROKER_TOKEN && !values['broker-token']) values['broker-token'] = BROKER_TOKEN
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
