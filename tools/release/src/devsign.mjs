/** Development signer: the software stand-in for the zigner cold wallet. */
import { createPrivateKey, generateKeyPairSync, sign as nodeSign } from 'node:crypto'
import { DEFAULT_FORMAT, SIG_SCHEMA, signedMessage } from './verify.mjs'
import { sha256 } from './manifest.mjs'

export function publicHex(publicKey, alg) {
  const der = publicKey.export({ format: 'der', type: 'spki' })
  // ed25519 raw key is the last 32 bytes; secp256k1 SPKI ends with the
  // uncompressed point (65 bytes including the 0x04 tag).
  return der.subarray(der.length - (alg === 'ed25519' ? 32 : 65)).toString('hex')
}

export function generateDevKey(alg = 'ed25519') {
  if (!['ed25519', 'secp256k1'].includes(alg)) throw new Error(`unsupported alg: ${alg}`)
  const pair =
    alg === 'ed25519'
      ? generateKeyPairSync('ed25519')
      : generateKeyPairSync('ec', { namedCurve: 'secp256k1' })
  return {
    alg,
    private_pkcs8: pair.privateKey.export({ format: 'der', type: 'pkcs8' }).toString('base64'),
    public_hex: publicHex(pair.publicKey, alg),
  }
}

export function signEnvelope(manifest, key, { format = DEFAULT_FORMAT } = {}) {
  const message = signedMessage(manifest, format)
  const privateKey = createPrivateKey({
    key: Buffer.from(key.private_pkcs8, 'base64'),
    format: 'der',
    type: 'pkcs8',
  })
  const sig =
    key.alg === 'ed25519'
      ? nodeSign(null, message, privateKey)
      : nodeSign('sha256', message, privateKey)
  return {
    schema: SIG_SCHEMA,
    format,
    alg: key.alg,
    pubkey: key.public_hex,
    sig: sig.toString('base64'),
    signed_sha256: sha256(message),
  }
}
