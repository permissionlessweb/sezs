/**
 * Zigner release-signing wire format.
 *
 * Zigner's release keys sign `"zigner-module-v1" || prefix`, where the prefix
 * is a fixed little-endian manifest region with the magic "ZIGM". The device
 * parses the prefix itself, displays the fields, and prepends the domain
 * locally, so the host never supplies a pre-domained blob.
 *
 * We reuse that format for store releases: `module_hash` carries our tree
 * digest, `module_version` the build counter, `payload_len` the total bytes,
 * and `description` the human string the device shows. Nothing in the format
 * is web-specific, and the file is byte-for-byte what
 * `module_host::manifest::build_signing_prefix` produces.
 *
 * Field order (LE):
 *   "ZIGM" | manifest_version u8 (=2) | module_version u32 | min_kernel u32 |
 *   module_hash [32] | payload_kind u8 | base_hash [32] | payload_len u32 |
 *   desc_len u16 | description
 */
import { createHash } from 'node:crypto'

export const ZIGM_MAGIC = Buffer.from('ZIGM', 'ascii')
export const ZIGM_VERSION = 2
export const ZIGM_DOMAIN = Buffer.from('zigner-module-v1', 'ascii')
export const ZIGM_PAYLOAD_FULL = 0
export const ZIGM_MAX_DESCRIPTION = 0xffff

const sha256 = (b) => createHash('sha256').update(b).digest('hex')

export function buildZigmPrefix({
  moduleHashHex,
  payloadKind = ZIGM_PAYLOAD_FULL,
  baseHashHex = null,
  payloadLen,
  moduleVersion,
  minKernelVersion = 0,
  description,
}) {
  const hash = Buffer.from(String(moduleHashHex), 'hex')
  if (hash.length !== 32) throw new Error('module hash must be 32 bytes of hex')
  const base = baseHashHex ? Buffer.from(baseHashHex, 'hex') : Buffer.alloc(32)
  if (base.length !== 32) throw new Error('base hash must be 32 bytes of hex')
  const desc = Buffer.from(String(description || ''), 'utf8')
  if (desc.length > ZIGM_MAX_DESCRIPTION) throw new Error('description too long for a ZIGM prefix')
  if (!Number.isInteger(payloadLen) || payloadLen < 0 || payloadLen > 0xffffffff) {
    throw new Error('payload length must fit in u32')
  }
  if (!Number.isInteger(moduleVersion) || moduleVersion < 0 || moduleVersion > 0xffffffff) {
    throw new Error('module version must fit in u32')
  }
  if (!Number.isInteger(minKernelVersion) || minKernelVersion < 0 || minKernelVersion > 0xffffffff) {
    throw new Error('min kernel version must fit in u32')
  }

  const out = Buffer.alloc(4 + 1 + 4 + 4 + 32 + 1 + 32 + 4 + 2 + desc.length)
  let at = 0
  ZIGM_MAGIC.copy(out, at); at += 4
  out.writeUInt8(ZIGM_VERSION, at); at += 1
  out.writeUInt32LE(moduleVersion, at); at += 4
  out.writeUInt32LE(minKernelVersion, at); at += 4
  hash.copy(out, at); at += 32
  out.writeUInt8(payloadKind, at); at += 1
  base.copy(out, at); at += 32
  out.writeUInt32LE(payloadLen, at); at += 4
  out.writeUInt16LE(desc.length, at); at += 2
  desc.copy(out, at)
  return out
}

/** Mirror of `module_host::manifest::parse_signing_prefix`. */
export function parseZigmPrefix(buf) {
  const b = Buffer.from(buf)
  let at = 0
  const need = (n) => {
    if (b.length - at < n) throw new Error('ZIGM prefix is truncated')
    const start = at
    at += n
    return b.subarray(start, at)
  }
  if (!need(4).equals(ZIGM_MAGIC)) throw new Error('bad ZIGM magic')
  const version = need(1)[0]
  if (version !== ZIGM_VERSION) throw new Error(`unsupported ZIGM version ${version}`)
  const moduleVersion = need(4).readUInt32LE(0)
  const minKernelVersion = need(4).readUInt32LE(0)
  const moduleHash = need(32)
  const payloadKind = need(1)[0]
  const baseHash = need(32)
  const payloadLen = need(4).readUInt32LE(0)
  const descLen = need(2).readUInt16LE(0)
  const description = need(descLen).toString('utf8')
  if (at !== b.length) throw new Error('trailing bytes after the ZIGM prefix')
  return {
    manifestVersion: version,
    moduleVersion,
    minKernelVersion,
    moduleHashHex: moduleHash.toString('hex'),
    payloadKind,
    baseHashHex: baseHash.toString('hex'),
    payloadLen,
    description,
    bytes: at,
  }
}

export function zigmMessage(prefix) {
  return Buffer.concat([ZIGM_DOMAIN, Buffer.from(prefix)])
}

/** Deterministic mapping from a release manifest to the signed prefix. */
export function zigmPrefixForManifest(manifest) {
  const m = /\+b(\d+)$/.exec(String(manifest.version || ''))
  if (!m) throw new Error('a ZIGM signature needs a build counter in the version (0.1.0+b412)')
  const total = manifest.objects.reduce((n, o) => n + o.bytes, 0)
  const commit = String(manifest.source?.commit || '').slice(0, 12)
  const description = `sezs ${manifest.component} ${manifest.version}${commit ? ` ${commit}` : ''}`
  return buildZigmPrefix({
    moduleHashHex: manifest.tree_sha256,
    payloadLen: total,
    moduleVersion: Number(m[1]),
    minKernelVersion: Number(manifest.zigner?.min_kernel_version || 0),
    description,
  })
}

export const zigmPrefixSha256 = (prefix) => sha256(prefix)
