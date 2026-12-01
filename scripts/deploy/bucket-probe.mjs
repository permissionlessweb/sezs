#!/usr/bin/env node
/**
 * Prove what a bucket credential can do, without printing it.
 *
 *   SEZS_S3_ACCESS_KEY=… SEZS_S3_SECRET_KEY=… \
 *     node scripts/deploy/bucket-probe.mjs --bucket sezs-static \
 *       --prefix sites/permissionless.money/alpha/sezs/.probe
 *
 * Or let the o-line/STS path supply short-lived credentials:
 *
 *   SEZS_S3_CREDENTIAL_CMD='oline auth minio session-issue --scope-path sites/… --json' \
 *     node scripts/deploy/bucket-probe.mjs
 *
 * Performs PUT, GET, HEAD, DELETE on one scratch key and reports the HTTP
 * outcome of each. It never logs the endpoint credentials, only the bucket,
 * prefix, and status. A read-only public-edge key is expected to fail PUT.
 */
import { execFileSync } from 'node:child_process'
import { parseArgs } from 'node:util'

import { s3Store } from '../../tools/release/src/s3.mjs'

const { values } = parseArgs({
  options: {
    endpoint: { type: 'string' },
    bucket: { type: 'string' },
    prefix: { type: 'string' },
    region: { type: 'string' },
  },
})
const env = process.env
const endpoint = values.endpoint || env.SEZS_S3_ENDPOINT || ''
const bucket = values.bucket || env.SEZS_S3_BUCKET || 'sezs-static'
const prefix = (values.prefix || env.SEZS_S3_PROBE_PREFIX || 'sites/permissionless.money/alpha/sezs/.probe').replace(/\/$/, '')
const region = values.region || env.SEZS_S3_REGION || 'us-east-1'

if (!endpoint) {
  console.error('bucket-probe: SEZS_S3_ENDPOINT is required')
  process.exit(2)
}

const cmd = env.SEZS_S3_CREDENTIAL_CMD || ''
const credentials = cmd
  ? async () => {
      const c = JSON.parse(
        execFileSync('sh', ['-c', cmd], { encoding: 'utf8', env, timeout: 30_000, maxBuffer: 1024 * 1024 }),
      )
      if (!c.accessKey || !c.secretKey) throw new Error('credential command returned no key')
      return { accessKey: c.accessKey, secretKey: c.secretKey, sessionToken: c.sessionToken || c.token || '' }
    }
  : null

if (!credentials && (!env.SEZS_S3_ACCESS_KEY || !env.SEZS_S3_SECRET_KEY)) {
  console.error('bucket-probe: set SEZS_S3_ACCESS_KEY/SECRET_KEY or SEZS_S3_CREDENTIAL_CMD')
  process.exit(2)
}

const store = s3Store({
  endpoint,
  region,
  credentials,
  accessKey: env.SEZS_S3_ACCESS_KEY || '',
  secretKey: env.SEZS_S3_SECRET_KEY || '',
  sessionToken: env.SEZS_S3_SESSION_TOKEN || '',
})

const key = `${prefix}/probe-${Date.now()}-${Math.floor(Math.random() * 1e6)}.txt`
const body = Buffer.from(`sezs bucket probe ${new Date().toISOString()}\n`)
const results = []
const run = async (name, fn) => {
  try {
    const out = await fn()
    results.push({ op: name, ok: true, detail: out })
    console.log(`ok    ${name}${out ? ` ${out}` : ''}`)
  } catch (e) {
    results.push({ op: name, ok: false, error: e.message })
    console.log(`FAIL  ${name}: ${e.message}`)
  }
}

console.log(`bucket ${bucket} prefix ${prefix} endpoint ${new URL(endpoint).host} (credentials not printed)`)
await run('put', async () => {
  await store.put(bucket, key, body, { contentType: 'text/plain' })
  return `${body.length} bytes`
})
await run('get', async () => {
  const got = await store.get(bucket, key)
  return `${got.bytes.length} bytes`
})
await run('head', async () => {
  const h = await store.head(bucket, key)
  return h ? `${h.bytes} bytes` : 'missing'
})
await run('delete', async () => {
  await store.del(bucket, key)
  return 'removed'
})

const bad = results.filter((r) => !r.ok)
if (bad.length) {
  console.error(`bucket-probe: ${bad.map((r) => r.op).join(', ')} failed; this key cannot publish here`)
  process.exit(1)
}
console.log('bucket-probe: credential can PUT/GET/HEAD/DELETE the scratch key')
