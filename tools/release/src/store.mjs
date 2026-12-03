/**
 * Object stores: memory (tests), filesystem (local exercise), S3 (the real
 * target: s3.terp.network, or a local MinIO in the compose harness).
 */
import { createHash } from 'node:crypto'
import { mkdirSync, readFileSync, readdirSync, renameSync, rmSync, statSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'

export const md5 = (buf) => createHash('md5').update(buf).digest('hex')

export function memoryStore() {
  const buckets = new Map() // bucket -> Map(key -> {bytes, contentType})
  const b = (bucket) => {
    if (!buckets.has(bucket)) buckets.set(bucket, new Map())
    return buckets.get(bucket)
  }
  return {
    kind: 'memory',
    async put(bucket, key, bytes, { contentType = 'application/octet-stream', cacheControl = '' } = {}) {
      b(bucket).set(key, { bytes: Buffer.from(bytes), contentType, cacheControl })
    },
    async get(bucket, key) {
      const hit = b(bucket).get(key)
      if (!hit) throw new Error(`no such object: ${bucket}/${key}`)
      return hit
    },
    async head(bucket, key) {
      return b(bucket).get(key) || null
    },
    async list(bucket, prefix) {
      return [...b(bucket).entries()]
        .filter(([k]) => k.startsWith(prefix))
        .map(([key, v]) => ({ key, bytes: v.bytes.length }))
        .sort((x, y) => (x.key < y.key ? -1 : 1))
    },
    async del(bucket, key) {
      b(bucket).delete(key)
    },
  }
}

export function fsStore(root) {
  const pathOf = (bucket, key) => join(root, bucket, key)
  return {
    kind: 'fs',
    root,
    async put(bucket, key, bytes, { contentType = 'application/octet-stream', cacheControl = '' } = {}) {
      const dest = pathOf(bucket, key)
      mkdirSync(dirname(dest), { recursive: true })
      const tmp = `${dest}.tmp-${process.pid}`
      writeFileSync(tmp, bytes)
      renameSync(tmp, dest)
      writeFileSync(`${dest}.meta.json`, JSON.stringify({ contentType, cacheControl }))
    },
    async get(bucket, key) {
      const dest = pathOf(bucket, key)
      let contentType = 'application/octet-stream'
      let cacheControl = ''
      try {
        const meta = JSON.parse(readFileSync(`${dest}.meta.json`, 'utf8'))
        contentType = meta.contentType || contentType
        cacheControl = meta.cacheControl || ''
      } catch {
        /* no meta is fine */
      }
      return { bytes: readFileSync(dest), contentType, cacheControl }
    },
    async head(bucket, key) {
      try {
        const st = statSync(pathOf(bucket, key))
        return { bytes: st.size }
      } catch {
        return null
      }
    },
    async list(bucket, prefix) {
      const base = join(root, bucket)
      const out = []
      const walk = (dir, rel) => {
        let names = []
        try {
          names = readdirSync(dir)
        } catch {
          return
        }
        for (const name of names) {
          if (name.endsWith('.meta.json')) continue
          const full = join(dir, name)
          const key = rel ? `${rel}/${name}` : name
          if (statSync(full).isDirectory()) walk(full, key)
          else if (key.startsWith(prefix)) out.push({ key, bytes: statSync(full).size })
        }
      }
      walk(base, '')
      return out.sort((x, y) => (x.key < y.key ? -1 : 1))
    },
    async del(bucket, key) {
      rmSync(pathOf(bucket, key), { force: true })
      rmSync(`${pathOf(bucket, key)}.meta.json`, { force: true })
    },
  }
}
