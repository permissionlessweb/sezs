/**
 * Release manifest: what a cold signature authorizes.
 *
 * A release is a set of immutable objects under one prefix. The manifest
 * carries a per-object sha256 and one tree digest; the cold device signs the
 * short text produced by `manifestText`, never the JSON. That keeps the QR
 * small and keeps the signing surface dumb.
 */
import { createHash } from 'node:crypto'
import { lstatSync, readdirSync, readFileSync } from 'node:fs'
import { extname, join, posix } from 'node:path'

export const SCHEMA = 'sezs.release/v1'
export const TEXT_HEADER = 'SEZS-RELEASE-V1'

const CONTENT_TYPES = new Map([
  ['.html', 'text/html; charset=utf-8'],
  ['.js', 'text/javascript; charset=utf-8'],
  ['.mjs', 'text/javascript; charset=utf-8'],
  ['.css', 'text/css; charset=utf-8'],
  ['.json', 'application/json'],
  ['.svg', 'image/svg+xml'],
  ['.png', 'image/png'],
  ['.jpg', 'image/jpeg'],
  ['.jpeg', 'image/jpeg'],
  ['.webp', 'image/webp'],
  ['.avif', 'image/avif'],
  ['.ico', 'image/x-icon'],
  ['.woff', 'font/woff'],
  ['.woff2', 'font/woff2'],
  ['.ttf', 'font/ttf'],
  ['.wasm', 'application/wasm'],
  ['.txt', 'text/plain; charset=utf-8'],
  ['.xml', 'application/xml'],
  ['.map', 'application/json'],
  ['.webmanifest', 'application/manifest+json'],
])

export const sha256 = (bytes) => createHash('sha256').update(bytes).digest('hex')
export const sha256Text = (text) => sha256(Buffer.from(text, 'utf8'))

export const contentTypeFor = (path) =>
  CONTENT_TYPES.get(extname(path).toLowerCase()) || 'application/octet-stream'

/** Reject anything that could escape the prefix. */
export function assertSafePath(path) {
  const p = String(path)
  if (!p || p.startsWith('/') || p.includes('\\') || p.includes('\0')) {
    throw new Error(`unsafe object path: ${JSON.stringify(path)}`)
  }
  const norm = posix.normalize(p)
  if (norm !== p || norm.startsWith('..') || norm.split('/').includes('..')) {
    throw new Error(`unsafe object path: ${JSON.stringify(path)}`)
  }
  return p
}

export function sortObjects(objects) {
  return [...objects].sort((a, b) => (a.path < b.path ? -1 : a.path > b.path ? 1 : 0))
}

/**
 * sha256 over `path\0sha256\0bytes\0content_type\0cache_control\n` in sorted
 * order. The served headers are part of the tree, so the device's signature
 * covers what visitors receive, not only the bytes.
 */
export function treeDigest(objects) {
  const h = createHash('sha256')
  for (const o of sortObjects(objects)) {
    h.update(`${o.path}\0${o.sha256}\0${o.bytes}\0${o.content_type || ''}\0${o.cache_control || ''}\n`, 'utf8')
  }
  return h.digest('hex')
}

/** A stored response header value: printable ASCII, no CR/LF, short. */
export function assertHeaderValue(name, value) {
  if (typeof value !== 'string' || !/^[\x20-\x7e]{1,256}$/.test(value)) {
    throw new Error(`bad ${name} value: ${JSON.stringify(value)}`)
  }
  return value
}

/** The exact bytes a cold device signs. Field order is part of the format. */
export function manifestText(m) {
  const lines = [
    TEXT_HEADER,
    `kind: ${m.kind}`,
    `component: ${m.component}`,
    `version: ${m.version}`,
    `bucket: ${m.target.bucket}`,
    `prefix: ${m.target.prefix}`,
    `channel: ${m.channel ?? ''}`,
    `tree: ${m.tree_sha256}`,
    `nonce: ${m.nonce}`,
    `expiry: ${Math.floor(new Date(m.expires_at).getTime() / 1000)}`,
  ]
  return lines.join('\n')
}

export function manifestDigest(m) {
  return sha256Text(manifestText(m))
}

/** Deterministic JSON for storage and hashing. */
export function canonicalJson(value) {
  return JSON.stringify(value, Object.keys(value).sort())
}

export function listFiles(dir, { prefix = '' } = {}) {
  const out = []
  for (const name of readdirSync(dir)) {
    const full = join(dir, name)
    const st = lstatSync(full)
    const rel = prefix ? `${prefix}/${name}` : name
    if (st.isSymbolicLink()) throw new Error(`refusing symlink in release tree: ${rel}`)
    if (st.isDirectory()) out.push(...listFiles(full, { prefix: rel }))
    else if (st.isFile()) out.push({ path: assertSafePath(rel), full, bytes: st.size })
  }
  return out
}

/** Build objects[] for a directory (no writes). */
export function collectObjects(dir) {
  return sortObjects(
    listFiles(dir).map((f) => {
      const data = readFileSync(f.full)
      return {
        path: f.path,
        sha256: sha256(data),
        bytes: data.length,
        content_type: contentTypeFor(f.path),
        data,
      }
    }),
  )
}

export function newNonce() {
  return createHash('sha256').update(`${Date.now()}:${Math.random()}`).digest('hex').slice(0, 32)
}

/**
 * Assemble a manifest. `objects` may carry a `data` Buffer (used by the
 * uploader) but only path/sha256/bytes/content_type/cache_control are serialized
 * (cache_control only when set: the object's stored Cache-Control).
 */
export function buildManifest({
  kind,
  component,
  version,
  source,
  target,
  channel = null,
  objects,
  scope,
  nonce = newNonce(),
  issuedAt = new Date(),
  ttlSeconds = 30 * 60,
}) {
  if (!['static', 'runtime'].includes(kind)) throw new Error(`bad kind: ${kind}`)
  if (!version) throw new Error('version required')
  if (!Array.isArray(objects) || objects.length === 0) throw new Error('objects required')
  if (!Array.isArray(scope) || scope.length === 0) throw new Error('scope required')
  const cleaned = sortObjects(
    objects.map((o) => ({
      path: assertSafePath(o.path),
      sha256: o.sha256,
      bytes: o.bytes,
      content_type: assertHeaderValue('content_type', o.content_type || contentTypeFor(o.path)),
      ...(o.cache_control ? { cache_control: assertHeaderValue('cache_control', o.cache_control) } : {}),
    })),
  )
  const issued = new Date(issuedAt)
  const expires = new Date(issued.getTime() + ttlSeconds * 1000)
  return {
    schema: SCHEMA,
    kind,
    component,
    version,
    source,
    target,
    channel,
    objects: cleaned,
    tree_sha256: treeDigest(cleaned),
    nonce,
    issued_at: issued.toISOString(),
    expires_at: expires.toISOString(),
    scope: [...scope].sort(),
  }
}
