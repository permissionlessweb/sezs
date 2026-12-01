/**
 * Signature envelope verification.
 *
 * Two algorithms, because the zigner wallet can act as either:
 *   ed25519    ZID / zigner release keys sign raw ed25519 over the message.
 *   secp256k1  ECDSA-SHA256 (DER), as emitted by ADR-036 signers.
 *
 * Two message formats:
 *   sezs-release-text-v1   our own UTF-8 text, used by the CI/software key and
 *                          any wallet that signs arbitrary text.
 *   zigner-module-v1       "zigner-module-v1" || ZIGM prefix, which is what the
 *                          existing zigner release screen produces.
 *
 * The verifier is pure: keys, clock, and used-nonce lookup are injected.
 */
import { createPublicKey, verify as nodeVerify } from 'node:crypto'
import { manifestText, sha256, sha256Text, treeDigest } from './manifest.mjs'
import { checkScope, checkTarget, promoteAllowed, scopeCovers } from './policy.mjs'
import { parseZigmPrefix, zigmMessage, zigmPrefixForManifest } from './zigm.mjs'

export const SIG_SCHEMA = 'sezs.release-sig/v1'
export const ALGS = ['ed25519', 'secp256k1']
export const FORMATS = ['sezs-release-text-v1', 'zigner-module-v1']
export const DEFAULT_FORMAT = 'sezs-release-text-v1'

const ED25519_SPKI = Buffer.from('302a300506032b6570032100', 'hex')
// Uncompressed point (0x04 || X || Y): OpenSSL's SPKI parser wants 65 bytes.
const SECP256K1_SPKI = Buffer.from('3056301006072a8648ce3d020106052b8104000a034200', 'hex')

export function ed25519KeyFromHex(hex) {
  const raw = Buffer.from(String(hex), 'hex')
  if (raw.length !== 32) throw new Error('ed25519 public key must be 32 bytes of hex')
  return createPublicKey({ key: Buffer.concat([ED25519_SPKI, raw]), format: 'der', type: 'spki' })
}

export function secp256k1KeyFromHex(hex) {
  const raw = Buffer.from(String(hex), 'hex')
  if (raw.length !== 65 || raw[0] !== 0x04) {
    throw new Error('secp256k1 public key must be 65 bytes uncompressed hex (04||X||Y)')
  }
  return createPublicKey({ key: Buffer.concat([SECP256K1_SPKI, raw]), format: 'der', type: 'spki' })
}

export function verifySignature({ alg, pubkey, sig, message }) {
  if (!ALGS.includes(alg)) return { ok: false, error: `unsupported alg: ${alg}` }
  const signature = Buffer.from(String(sig), 'base64')
  try {
    if (alg === 'ed25519') {
      return {
        ok: nodeVerify(null, message, ed25519KeyFromHex(pubkey), signature),
        error: 'signature mismatch',
      }
    }
    return {
      ok: nodeVerify('sha256', message, secp256k1KeyFromHex(pubkey), signature),
      error: 'signature mismatch',
    }
  } catch (e) {
    return { ok: false, error: `bad key or signature: ${e.message}` }
  }
}

/** Constant-shape lookup: hex compare, case-insensitive. */
export function findKey(keys, { alg, pubkey }) {
  const want = String(pubkey || '').toLowerCase()
  return keys.find((k) => k.alg === alg && String(k.pubkey).toLowerCase() === want) || null
}

/**
 * The exact bytes a signature covers. The ZIGM prefix is rebuilt from the
 * manifest, so the operator's QR and the broker agree byte for byte.
 */
export function signedMessage(manifest, format = DEFAULT_FORMAT) {
  if (format === 'sezs-release-text-v1') {
    return Buffer.from(manifestText(manifest), 'utf8')
  }
  if (format === 'zigner-module-v1') {
    const prefix = zigmPrefixForManifest(manifest)
    const parsed = parseZigmPrefix(prefix) // refuse to sign something we cannot parse
    if (parsed.moduleHashHex !== manifest.tree_sha256) {
      throw new Error('ZIGM prefix hash does not match the manifest tree')
    }
    return zigmMessage(prefix)
  }
  throw new Error(`unknown signature format: ${format}`)
}

function checkManifest(manifest, action, channel) {
  if (!manifest || manifest.schema !== 'sezs.release/v1') return 'bad manifest schema'
  const targetErr = checkTarget(manifest)
  if (targetErr) return targetErr
  if (!Array.isArray(manifest.objects) || manifest.objects.length === 0) return 'manifest has no objects'
  if (treeDigest(manifest.objects) !== manifest.tree_sha256) {
    return 'object list does not match the signed tree'
  }
  const scopeErr = checkScope(manifest)
  if (scopeErr) return scopeErr
  if (!scopeCovers(manifest.scope, action)) return `scope does not include ${action}`
  if (action.startsWith('promote:') && channel && !promoteAllowed(manifest.scope, channel)) {
    return `scope does not allow promoting ${channel}`
  }
  return null
}

function checkTime(manifest, now) {
  const expiry = Math.floor(new Date(manifest.expires_at).getTime() / 1000)
  const issued = Math.floor(new Date(manifest.issued_at).getTime() / 1000)
  if (!Number.isFinite(expiry) || !Number.isFinite(issued)) return 'bad timestamps'
  if (expiry <= now) return 'manifest expired'
  if (issued > now + 300) return 'manifest issued in the future'
  if (expiry - issued > 3600) return 'manifest TTL over one hour'
  return null
}

/**
 * Verify a set of signatures against one manifest.
 *
 * @param {object} args
 * @param {object} args.manifest
 * @param {Array}  args.signatures  [{schema, format, alg, pubkey, sig, signed_sha256}]
 * @param {Array}  args.keys        allowlist [{name, alg, pubkey, scopes?, formats?}]
 * @param {number} args.now         unix seconds
 * @param {number} [args.required]  distinct authorized keys required (default 1)
 */
export function verifyReleaseSignatures({
  manifest,
  signatures,
  keys,
  now,
  required = 1,
  action = 'upload',
  channel,
}) {
  const fail = (error, code) => ({ ok: false, error, code })
  const shapeErr = checkManifest(manifest, action, channel)
  if (shapeErr) {
    const code = shapeErr.includes('tree') ? 'tree' : shapeErr.includes('scope') ? 'scope' : 'bad_manifest'
    return fail(shapeErr, code)
  }
  const timeErr = checkTime(manifest, now)
  if (timeErr) return fail(timeErr, timeErr.includes('expired') ? 'expired' : 'bad_time')

  const list = Array.isArray(signatures) ? signatures.filter(Boolean) : []
  if (list.length < required) {
    return fail(`need ${required} signature(s), got ${list.length}`, 'threshold')
  }

  const seen = new Set()
  const signers = []
  for (const envelope of list) {
    if (!envelope || envelope.schema !== SIG_SCHEMA) return fail('bad envelope schema', 'bad_schema')
    const format = envelope.format || DEFAULT_FORMAT
    if (!FORMATS.includes(format)) return fail(`unsupported format: ${format}`, 'bad_format')

    const key = findKey(keys, envelope)
    if (!key) return fail('public key is not authorized', 'unknown_key')
    if (Array.isArray(key.scopes) && !key.scopes.includes(action)) {
      return fail(`key ${key.name} may not ${action}`, 'key_scope')
    }
    if (Array.isArray(key.formats) && !key.formats.includes(format)) {
      return fail(`key ${key.name} may not sign ${format}`, 'key_format')
    }
    if (seen.has(key.name)) return fail(`key ${key.name} signed twice`, 'duplicate_signer')

    let message
    try {
      message = signedMessage(manifest, format)
    } catch (e) {
      return fail(e.message, 'bad_format')
    }
    if (envelope.signed_sha256 && envelope.signed_sha256 !== sha256(message)) {
      return fail('envelope digest does not match the manifest', 'digest')
    }
    const res = verifySignature({
      alg: envelope.alg,
      pubkey: envelope.pubkey,
      sig: envelope.sig,
      message,
    })
    if (!res.ok) return fail(res.error, 'signature')

    seen.add(key.name)
    signers.push({ name: key.name, alg: envelope.alg, format })
    if (signers.length >= required) break
  }

  if (signers.length < required) {
    return fail(`need ${required} distinct authorized keys, got ${signers.length}`, 'threshold')
  }
  return { ok: true, signers, signature: signers[0], digest: sha256(signedMessage(manifest, list[0].format || DEFAULT_FORMAT)) }
}

/** Single-signature convenience wrapper, kept for the CLI and older tests. */
export function verifyRelease({ manifest, envelope, keys, now, nonceUsed, action, channel, required = 1 }) {
  const res = verifyReleaseSignatures({ manifest, signatures: [envelope], keys, now, required, action, channel })
  if (!res.ok) return res
  if (nonceUsed && nonceUsed(manifest.nonce, action)) {
    return { ok: false, error: `nonce already used for ${action}`, code: 'replay' }
  }
  return { ...res, key: res.signers[0].name, text: '' }
}

/** Shape warning for an authorized key; null when canonical. */
export function keyWarning(k) {
  const hex = String(k.pubkey || '')
  if (k.alg === 'ed25519' && !/^[0-9a-f]{64}$/i.test(hex)) {
    return `key ${k.name || '?'}: ed25519 pubkey must be exactly 64 hex chars (got ${hex.length})`
  }
  if (k.alg === 'secp256k1' && !/^04[0-9a-f]{128}$/i.test(hex)) {
    return `key ${k.name || '?'}: secp256k1 pubkey must be 130 hex chars starting 04 (got ${hex.length})`
  }
  return null
}

export function loadKeys(json) {
  const keys = Array.isArray(json) ? json : json.keys
  if (!Array.isArray(keys) || keys.length === 0) throw new Error('authorized key list is empty')
  for (const k of keys) {
    if (!ALGS.includes(k.alg)) throw new Error(`key ${k.name || '?'} has unsupported alg ${k.alg}`)
    const bytes = Buffer.from(String(k.pubkey), 'hex')
    if (k.alg === 'ed25519' && bytes.length !== 32) throw new Error(`key ${k.name}: ed25519 needs 32 bytes`)
    if (k.alg === 'secp256k1' && bytes.length !== 65) throw new Error(`key ${k.name}: secp256k1 needs 65 bytes`)
    if (k.formats && !k.formats.every((f) => FORMATS.includes(f))) {
      throw new Error(`key ${k.name}: unknown format in ${k.formats.join(',')}`)
    }
  }
  return keys
}

export { sha256Text }
