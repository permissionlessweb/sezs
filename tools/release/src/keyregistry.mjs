/**
 * The authoritative release-key registry.
 *
 * The allowlist does not live in this repository. It lives in the store, next to
 * the releases it authorizes, so the code that publishes cannot also decide who
 * may publish. The broker reads the registry from the bucket on every
 * verification and refuses to write when it cannot read it; the broker's own
 * credential is denied write access to the registry object by the bucket policy.
 *
 * Changing who can sign is therefore a store operation performed with a
 * separate credential, not a repository change that ships with the broker.
 */
import { loadKeys, keyWarning } from './verify.mjs'

export const KEY_REGISTRY_SCHEMA = 'sezs.release-keys/v1'
export const DEFAULT_KEY_BUCKET = 'sezs-static'
export const DEFAULT_KEY_OBJECT = '.sezs/authorized-keys.json'

/** Parse the bytes stored at the registry object. Throws on anything doubtful. */
export function parseKeyRegistry(bytes) {
  let json
  try {
    json = JSON.parse(Buffer.from(bytes).toString('utf8'))
  } catch (e) {
    throw new Error(`the key registry is not JSON: ${e.message}`)
  }
  if (json.schema && json.schema !== KEY_REGISTRY_SCHEMA) {
    throw new Error(`the key registry has schema ${json.schema}, expected ${KEY_REGISTRY_SCHEMA}`)
  }
  const keys = loadKeys(json)
  for (const key of keys) {
    // A registry that names an unusable key is a broken registry, not a
    // registry with one fewer signer: fail closed and say which key is wrong.
    const warning = keyWarning(key)
    if (warning) throw new Error(warning)
  }
  return { schema: KEY_REGISTRY_SCHEMA, updated_at: json.updated_at || null, keys }
}

/** The document the enrollment step writes. */
export function keyRegistryDocument(keys, { updatedAt = new Date().toISOString() } = {}) {
  return {
    schema: KEY_REGISTRY_SCHEMA,
    updated_at: updatedAt,
    keys: loadKeys(keys),
  }
}

/**
 * A provider the broker can call before each verification.
 *
 * Default TTL is zero: one small GET per release creation or promotion, never a
 * stale allowlist after a rotation. Set a TTL only when the store round-trip is
 * measurably expensive.
 */
export function registryKeyProvider({ store, bucket, key, ttlMs = 0, log = () => {} }) {
  let cached = null
  let cachedAt = 0
  return async function registryKeys({ refresh = false } = {}) {
    if (!refresh && ttlMs > 0 && cached && Date.now() - cachedAt < ttlMs) return cached.keys
    let object
    try {
      object = await store.get(bucket, key)
    } catch (e) {
      throw new Error(`cannot read ${bucket}/${key}: ${e.message}`)
    }
    const registry = parseKeyRegistry(object.bytes)
    cached = registry
    cachedAt = Date.now()
    log(`key registry ${bucket}/${key} updated_at=${registry.updated_at || 'unset'} keys=${registry.keys.length}`)
    return registry.keys
  }
}
