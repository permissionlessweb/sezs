/**
 * Signature envelope verification.
 *
 * Two algorithms, because the zigner wallet can act as either:
 *   ed25519    ZID derives an ed25519 key from the seed; signature over the
 *              exact UTF-8 release text.
 *   secp256k1  ECDSA-SHA256 over the same text, DER signature, as emitted by
 *              ADR-036 signers.
 *
 * The verifier is pure: keys, clock, and used-nonce lookup are injected, so the
 * broker and the tests share one implementation.
 */
import { createPublicKey, verify as nodeVerify } from 'node:crypto'
import { manifestText, sha256Text, treeDigest } from './manifest.mjs'
import { checkScope, checkTarget, promoteAllowed, scopeCovers } from './policy.mjs'

export const SIG_SCHEMA = 'sezs.release-sig/v1'
export const ALGS = ['ed25519', 'secp256k1']

// SPKI DER prefixes for raw public keys.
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

export function verifySignature({ alg, pubkey, sig, text }) {
  if (!ALGS.includes(alg)) return { ok: false, error: `unsupported alg: ${alg}` }
  const signature = Buffer.from(String(sig), 'base64')
  try {
    if (alg === 'ed25519') {
      return {
        ok: nodeVerify(null, Buffer.from(text, 'utf8'), ed25519KeyFromHex(pubkey), signature),
        error: 'signature mismatch',
      }
    }
    return {
      ok: nodeVerify('sha256', Buffer.from(text, 'utf8'), secp256k1KeyFromHex(pubkey), signature),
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
 * Full check of envelope + manifest for an action.
 *
 * @param {object} args
 * @param {object} args.manifest
 * @param {object} args.envelope   {schema, alg, pubkey, sig, signed_sha256}
 * @param {Array}  args.keys       allowlist [{name, alg, pubkey, scopes?}]
 * @param {number} args.now        unix seconds
 * @param {(nonce:string, action:string)=>boolean} args.nonceUsed
 * @param {string} args.action     'upload' | 'promote:beta' | ...
 * @param {string} [args.channel]  required for promote actions
 */
export function verifyRelease({ manifest, envelope, keys, now, nonceUsed, action, channel }) {
  const fail = (error, code) => ({ ok: false, error, code })

  if (!manifest || manifest.schema !== 'sezs.release/v1') return fail('bad manifest schema', 'bad_schema')
  if (!envelope || envelope.schema !== SIG_SCHEMA) return fail('bad envelope schema', 'bad_schema')

  const targetErr = checkTarget(manifest)
  if (targetErr) return fail(targetErr, 'bad_target')
  if (!Array.isArray(manifest.objects) || manifest.objects.length === 0) {
    return fail('manifest has no objects', 'bad_manifest')
  }
  // The signed text only carries the tree digest, so the objects must still
  // hash to it. Without this, a per-object sha could be swapped after signing.
  if (treeDigest(manifest.objects) !== manifest.tree_sha256) {
    return fail('object list does not match the signed tree', 'tree')
  }
  const scopeErr = checkScope(manifest)
  if (scopeErr) return fail(scopeErr, 'bad_scope')
  if (!scopeCovers(manifest.scope, action)) return fail(`scope does not include ${action}`, 'scope')
  if (action.startsWith('promote:') && channel && !promoteAllowed(manifest.scope, channel)) {
    return fail(`scope does not allow promoting ${channel}`, 'scope')
  }

  const expiry = Math.floor(new Date(manifest.expires_at).getTime() / 1000)
  const issued = Math.floor(new Date(manifest.issued_at).getTime() / 1000)
  if (!Number.isFinite(expiry) || !Number.isFinite(issued)) return fail('bad timestamps', 'bad_time')
  if (expiry <= now) return fail('manifest expired', 'expired')
  if (issued > now + 300) return fail('manifest issued in the future', 'bad_time')
  if (expiry - issued > 3600) return fail('manifest TTL over one hour', 'bad_time')

  const text = manifestText(manifest)
  const digest = sha256Text(text)
  if (envelope.signed_sha256 && envelope.signed_sha256 !== digest) {
    return fail('envelope digest does not match the manifest', 'digest')
  }

  const key = findKey(keys, envelope)
  if (!key) return fail('public key is not authorized', 'unknown_key')
  if (Array.isArray(key.scopes) && !key.scopes.includes(action)) {
    return fail(`key ${key.name} may not ${action}`, 'key_scope')
  }

  const sig = verifySignature({ alg: envelope.alg, pubkey: envelope.pubkey, sig: envelope.sig, text })
  if (!sig.ok) return fail(sig.error, 'signature')

  if (nonceUsed(manifest.nonce, action)) return fail(`nonce already used for ${action}`, 'replay')

  return { ok: true, key: key.name, digest, text }
}

export function loadKeys(json) {
  const keys = Array.isArray(json) ? json : json.keys
  if (!Array.isArray(keys) || keys.length === 0) throw new Error('authorized key list is empty')
  for (const k of keys) {
    if (!ALGS.includes(k.alg)) throw new Error(`key ${k.name || '?'} has unsupported alg ${k.alg}`)
    Buffer.from(String(k.pubkey), 'hex')
  }
  return keys
}
