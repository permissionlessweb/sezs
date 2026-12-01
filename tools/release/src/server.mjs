#!/usr/bin/env node
/**
 * Broker entrypoint. All configuration comes from the environment so the same
 * code runs in the local harness and on the deploy host.
 */
import { execFileSync } from 'node:child_process'
import { readFileSync } from 'node:fs'

import { createBroker } from './broker.mjs'
import { createPointer } from './pointer.mjs'
import { fsStore } from './store.mjs'
import { s3Store } from './s3.mjs'
import { keyWarning, loadKeys } from './verify.mjs'

const env = process.env
const need = (name) => {
  const v = env[name]
  if (!v) {
    console.error(`sezs-release-broker: ${name} is required`)
    process.exit(2)
  }
  return v
}
const bool = (name) => ['1', 'true', 'yes'].includes(String(env[name] || '').toLowerCase())

const keys = loadKeys(JSON.parse(readFileSync(need('SEZS_RELEASE_KEYS'), 'utf8')))
for (const k of keys) {
  const warning = keyWarning(k)
  if (warning) console.warn(`sezs-release-broker: WARNING ${warning}; this key will not verify`)
}

const credentialCmd = env.SEZS_S3_CREDENTIAL_CMD || ''
const credentials = credentialCmd
  ? async () => {
      // The provider may mint an scoped STS key. It runs per request so the
      // broker never serves with an expired credential; stdout is the only
      // channel and it is never logged.
      const raw = execFileSync('sh', ['-c', credentialCmd], {
        encoding: 'utf8',
        stdio: ['ignore', 'pipe', 'pipe'],
        timeout: 30_000,
        maxBuffer: 1024 * 1024,
        env,
      })
      const c = JSON.parse(raw)
      if (!c.accessKey || !c.secretKey) throw new Error('credential command returned no key')
      return {
        accessKey: String(c.accessKey),
        secretKey: String(c.secretKey),
        sessionToken: String(c.sessionToken || c.token || ''),
      }
    }
  : null

const storeKind = env.SEZS_RELEASE_STORE || 'fs'
const store =
  storeKind === 's3'
    ? s3Store({
        endpoint: need('SEZS_S3_ENDPOINT'),
        credentials,
        accessKey: credentials ? env.SEZS_S3_ACCESS_KEY || '' : need('SEZS_S3_ACCESS_KEY'),
        secretKey: credentials ? env.SEZS_S3_SECRET_KEY || '' : need('SEZS_S3_SECRET_KEY'),
        region: env.SEZS_S3_REGION || 'us-east-1',
      })
    : fsStore(need('SEZS_RELEASE_FS_ROOT'))

const pointer = env.SEZS_POINTER_DIR
  ? createPointer({
      dir: env.SEZS_POINTER_DIR,
      nginxTest: bool('SEZS_NGINX_TEST'),
      reload: bool('SEZS_NGINX_RELOAD'),
      log: (m) => console.log(`[pointer] ${m}`),
      live: env.SEZS_NGINX_LIVE_TEMPLATE
        ? {
            template: env.SEZS_NGINX_LIVE_TEMPLATE,
            file: env.SEZS_NGINX_LIVE_FILE || 'alpha-sezs.conf',
            channel: env.SEZS_NGINX_LIVE_CHANNEL || 'beta',
          }
        : null,
      canary: env.SEZS_NGINX_CANARY_TEMPLATE
        ? {
            template: env.SEZS_NGINX_CANARY_TEMPLATE,
            file: env.SEZS_NGINX_CANARY_FILE || 'alpha-sezs-next.conf',
            channel: env.SEZS_NGINX_CANARY_CHANNEL || 'canary',
          }
        : null,
    })
  : null

const broker = createBroker({
  store,
  keys,
  statePath: env.SEZS_BROKER_STATE || null,
  pointer,
  brokerToken: env.SEZS_BROKER_TOKEN || null,
  log: (m) => console.log(`[broker] ${m}`),
})

const port = Number(env.SEZS_BROKER_PORT || 9444)
const host = env.SEZS_BROKER_HOST || '127.0.0.1'
const addr = await broker.listen(port, host)
console.log(
  `sezs-release-broker listening on http://${addr.address}:${addr.port} ` +
    `(store=${store.kind}, keys=${keys.length}, pointer=${pointer ? pointer.path : 'none'})`,
)

const shutdown = async () => {
  await broker.close()
  process.exit(0)
}
process.on('SIGINT', shutdown)
process.on('SIGTERM', shutdown)
