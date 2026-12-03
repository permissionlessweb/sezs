/**
 * Release broker.
 *
 * Owns every store write. A request is only accepted when it carries a zigner
 * signature over the release manifest, so CI never holds an S3 credential:
 * it holds a short-lived upload token that only covers one prefix.
 *
 * State is a single JSON file, rewritten atomically, so a restart keeps
 * nonces (replay protection) and release history.
 */
import { createHash, randomBytes, timingSafeEqual } from 'node:crypto'
import { createServer } from 'node:http'
import { mkdirSync, readFileSync, renameSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

import { sha256 } from './manifest.mjs'
import { promoteAllowed } from './policy.mjs'
import { verifyReleaseSignatures } from './verify.mjs'

const json = (status, body) => ({
  status,
  headers: { 'content-type': 'application/json' },
  body: JSON.stringify(body),
})

const UI_DIR = join(dirname(fileURLToPath(import.meta.url)), '../ui')
const UI_FILES = {
  '/ui/sign': ['sign.html', 'text/html; charset=utf-8'],
  '/ui/qrcode-generator.mjs': ['qrcode-generator.mjs', 'text/javascript; charset=utf-8'],
  // The page's camera fallback. Served for the broker-hosted page too, so the
  // same HTML works from either origin.
  '/ui/jsqr.js': ['jsqr.js', 'text/javascript; charset=utf-8'],
  // The page imports its assets by absolute path so it works both at `/s/<token>`
  // (the handshake) and at `/ui/sign` (the broker). These aliases keep that true
  // for the broker without a second copy of the files.
  '/qrcode-generator.mjs': ['qrcode-generator.mjs', 'text/javascript; charset=utf-8'],
  '/jsqr.js': ['jsqr.js', 'text/javascript; charset=utf-8'],
}

const nowSeconds = () => Math.floor(Date.now() / 1000)

export function loadOrInitState(path, initial = {}) {
  const empty = { releases: {}, nonces: {}, tokens: {}, channels: {}, ...initial }
  if (!path) return empty
  try {
    return { ...empty, ...JSON.parse(readFileSync(path, 'utf8')) }
  } catch {
    return empty
  }
}

export function saveState(path, state) {
  if (!path) return
  mkdirSync(dirname(path), { recursive: true })
  const tmp = `${path}.tmp-${process.pid}`
  writeFileSync(tmp, JSON.stringify(state, null, 2) + '\n')
  renameSync(tmp, path)
}

const releaseId = (manifest) => `${manifest.component}-${manifest.version}`
const tokenHash = (t) => createHash('sha256').update(String(t)).digest('hex')

export function createBroker({
  store,
  keys,
  keysSource = 'file',
  statePath = null,
  pointer = null,
  now = nowSeconds,
  requiredStable = 2,
  uploadTtlSeconds = 15 * 60,
  maxObjectBytes = 32 * 1024 * 1024,
  log = () => {},
  brokerToken = null,
}) {
  const state = loadOrInitState(statePath)
  const persist = () => saveState(statePath, state)
  // `keys` is either a fixed list (tests, local harness) or the registry
  // provider. The registry is re-read for every verification so a rotation
  // takes effect without a restart and a store outage fails closed.
  const resolveKeys = async () => (typeof keys === 'function' ? keys() : keys)
  const nonceKey = (nonce, action) => `${nonce}:${action}`
  const nonceUsed = (nonce, action) => Boolean(state.nonces[nonceKey(nonce, action)])
  // 2-of-3 for stable, one key otherwise. Upload and beta promotion share one
  // signature (the plan's "one scan" rule); stable needs its own set.
  const requiredFor = (action, channel) =>
    action === 'upload' ? 1 : channel === 'stable' ? requiredStable : 1
  const signaturesOf = (body) => {
    if (Array.isArray(body?.signatures)) return body.signatures
    if (body?.envelope) return [body.envelope]
    return []
  }

  const keysUnavailable = (e) => {
    log(`key registry unavailable: ${e.message}`)
    return json(503, {
      ok: false,
      error: 'the release key registry is unavailable; no write is authorized',
      code: 'keys_unavailable',
    })
  }

  const authBroker = (req) => {
    if (!brokerToken) return true
    const got = String(req.headers['x-broker-token'] || '')
    const want = String(brokerToken)
    if (got.length !== want.length) return false
    return timingSafeEqual(Buffer.from(got), Buffer.from(want))
  }

  const authUpload = (req, id) => {
    const raw = String(req.headers['x-upload-token'] || '')
    if (!raw) return null
    const hit = state.tokens[tokenHash(raw)]
    if (!hit) return null
    if (hit.release_id !== id) return null
    if (hit.expires_at <= now()) return null
    return hit
  }

  const readBody = (req, limit) =>
    new Promise((resolve, reject) => {
      const chunks = []
      let total = 0
      req.on('data', (c) => {
        total += c.length
        if (total > limit) {
          reject(Object.assign(new Error('body too large'), { status: 413 }))
          req.destroy()
          return
        }
        chunks.push(c)
      })
      req.on('end', () => resolve(Buffer.concat(chunks)))
      req.on('error', reject)
    })

  const readJson = async (req) => {
    const buf = await readBody(req, 1024 * 1024)
    try {
      return JSON.parse(buf.toString('utf8') || '{}')
    } catch {
      throw Object.assign(new Error('bad json'), { status: 400 })
    }
  }

  const routes = {
    'GET /healthz': async () => json(200, { ok: true, releases: Object.keys(state.releases).length }),

    'GET /v1/keys': async () => {
      let list
      try {
        list = await resolveKeys()
      } catch (e) {
        return keysUnavailable(e)
      }
      return json(200, {
        keys: list.map((k) => ({ name: k.name, alg: k.alg, pubkey: k.pubkey })),
        source: keysSource,
      })
    },

    'POST /v1/releases': async (req) => {
      const body = await readJson(req)
      const { manifest } = body
      let list
      try {
        list = await resolveKeys()
      } catch (e) {
        return keysUnavailable(e)
      }
      const check = verifyReleaseSignatures({
        manifest,
        signatures: signaturesOf(body),
        keys: list,
        now: now(),
        action: 'upload',
        required: 1,
      })
      if (!check.ok) return json(403, { ok: false, error: check.error, code: check.code })
      if (nonceUsed(manifest.nonce, 'upload')) {
        return json(403, { ok: false, error: 'nonce already used for upload', code: 'replay' })
      }

      const id = releaseId(manifest)
      const existing = state.releases[id]
      if (existing && existing.tree_sha256 !== manifest.tree_sha256) {
        return json(409, { ok: false, error: 'version already published with a different tree' })
      }
      state.nonces[nonceKey(manifest.nonce, 'upload')] = { used_at: now(), release: id }
      const token = randomBytes(24).toString('hex')
      state.tokens[tokenHash(token)] = {
        release_id: id,
        prefix: manifest.target.prefix,
        expires_at: now() + uploadTtlSeconds,
      }
      state.releases[id] = {
        id,
        component: manifest.component,
        version: manifest.version,
        kind: manifest.kind,
        tree_sha256: manifest.tree_sha256,
        bucket: manifest.target.bucket,
        prefix: manifest.target.prefix,
        channel: manifest.channel,
        scope: manifest.scope,
        objects: manifest.objects,
        manifest,
        verified: existing?.verified || false,
        signed_by: check.signers.map((s) => s.name),
        created_at: existing?.created_at || now(),
        uploads: existing?.uploads || [],
        promotions: existing?.promotions || [],
      }
      persist()
      log(`release ${id} authorized by ${check.signers.map((s) => s.name).join('+')} (${manifest.objects.length} objects)`)
      return json(201, {
        ok: true,
        id,
        upload_token: token,
        expires_at: state.tokens[tokenHash(token)].expires_at,
        objects: manifest.objects.length,
      })
    },

    'PUT /v1/releases/:id/blob': async (req, params, query) => {
      const release = state.releases[params.id]
      if (!release) return json(404, { ok: false, error: 'unknown release' })
      const token = authUpload(req, params.id)
      if (!token) return json(403, { ok: false, error: 'bad or expired upload token' })
      const path = query.get('path') || ''
      const want = release.objects.find((o) => o.path === path)
      if (!want) return json(400, { ok: false, error: `path not in manifest: ${path}` })
      const body = await readBody(req, Math.min(maxObjectBytes, want.bytes + 1))
      if (body.length !== want.bytes) {
        return json(400, {
          ok: false,
          error: `size mismatch for ${path}: got ${body.length}, want ${want.bytes}`,
        })
      }
      const got = sha256(body)
      if (got !== want.sha256) {
        return json(400, { ok: false, error: `digest mismatch for ${path}` })
      }
      await store.put(release.bucket, `${release.prefix}/${path}`, body, {
        contentType: want.content_type,
        cacheControl: want.cache_control || '',
      })
      if (!release.uploads.includes(path)) release.uploads.push(path)
      persist()
      return json(200, { ok: true, path, bytes: body.length })
    },

    'POST /v1/releases/:id/complete': async (req, params) => {
      const release = state.releases[params.id]
      if (!release) return json(404, { ok: false, error: 'unknown release' })
      if (!authUpload(req, params.id)) {
        return json(403, { ok: false, error: 'bad or expired upload token' })
      }
      const stored = await store.list(release.bucket, `${release.prefix}/`)
      const byKey = new Map(stored.map((o) => [o.key, o]))
      const problems = []
      for (const obj of release.objects) {
        const key = `${release.prefix}/${obj.path}`
        const hit = byKey.get(key)
        if (!hit) {
          problems.push(`missing ${obj.path}`)
          continue
        }
        byKey.delete(key)
        const got = await store.get(release.bucket, key)
        const digest = sha256(got.bytes)
        if (digest !== obj.sha256) problems.push(`digest mismatch ${obj.path}`)
        if (got.bytes.length !== obj.bytes) problems.push(`size mismatch ${obj.path}`)
        // The signed tree covers the served headers too; the store must hold them.
        if (obj.content_type && got.contentType !== obj.content_type) problems.push(`content-type mismatch ${obj.path}`)
        if ((got.cacheControl || '') !== (obj.cache_control || '')) problems.push(`cache-control mismatch ${obj.path}`)
      }
      for (const extra of byKey.keys()) problems.push(`unexpected object ${extra}`)
      if (problems.length) {
        release.verified = false
        persist()
        return json(409, { ok: false, error: 'store does not match the manifest', problems })
      }
      release.verified = true
      release.verified_at = now()
      persist()
      log(`release ${release.id} verified from the store (${release.objects.length} objects)`)
      return json(200, { ok: true, id: release.id, verified: true, objects: release.objects.length })
    },

    'POST /v1/releases/:id/promote': async (req, params) => {
      const release = state.releases[params.id]
      if (!release) return json(404, { ok: false, error: 'unknown release' })
      const body = await readJson(req)
      const { manifest, channel } = body
      if (!channel) return json(400, { ok: false, error: 'channel required' })
      if (manifest?.tree_sha256 !== release.tree_sha256) {
        return json(409, { ok: false, error: 'manifest does not match this release' })
      }
      if (!promoteAllowed(manifest.scope, channel)) {
        return json(403, { ok: false, error: `scope does not allow promoting ${channel}` })
      }
      const action = `promote:${channel}`
      let list
      try {
        list = await resolveKeys()
      } catch (e) {
        return keysUnavailable(e)
      }
      const check = verifyReleaseSignatures({
        manifest,
        signatures: signaturesOf(body),
        keys: list,
        now: now(),
        action,
        channel,
        required: requiredFor(action, channel),
      })
      if (!check.ok) return json(403, { ok: false, error: check.error, code: check.code })
      if (nonceUsed(manifest.nonce, action)) {
        return json(403, { ok: false, error: `nonce already used for ${action}`, code: 'replay' })
      }
      if (!release.verified) {
        return json(409, { ok: false, error: 'release is not verified; nothing is promoted' })
      }
      if (!pointer) return json(503, { ok: false, error: 'no pointer configured' })
      state.nonces[nonceKey(manifest.nonce, `promote:${channel}`)] = { used_at: now(), release: release.id }
      pointer.set(release.component, channel, release.prefix)
      release.promotions.push({ channel, at: now(), keys: check.signers.map((s) => s.name) })
      state.channels[`${release.component}/${channel}`] = {
        id: release.id,
        prefix: release.prefix,
        at: now(),
      }
      persist()
      log(`promoted ${release.id} -> ${release.component}/${channel} (${check.signers.map((s) => s.name).join('+')})`)
      return json(200, { ok: true, id: release.id, channel, prefix: release.prefix })
    },

    'POST /v1/channels/:component/:channel/rollback': async (req, params) => {
      if (!pointer) return json(503, { ok: false, error: 'no pointer configured' })
      pointer.rollback(params.component, params.channel)
      const snap = pointer.snapshot()
      state.channels[`${params.component}/${params.channel}`] = {
        prefix: snap?.[params.component]?.[params.channel] || '',
        at: now(),
        rolled_back: true,
      }
      persist()
      return json(200, { ok: true, component: params.component, channel: params.channel })
    },

    'GET /v1/releases/:id': async (req, params) => {
      const release = state.releases[params.id]
      if (!release) return json(404, { ok: false, error: 'unknown release' })
      return json(200, {
        ok: true,
        id: release.id,
        version: release.version,
        component: release.component,
        tree_sha256: release.tree_sha256,
        verified: release.verified,
        signed_by: release.signed_by,
        uploads: release.uploads.length,
        objects: release.objects.length,
        campaigns: release.promotions,
      })
    },

    'GET /v1/channels': async () => json(200, { ok: true, channels: state.channels }),
  }

  const match = (method, pathname) => {
    for (const [key, handler] of Object.entries(routes)) {
      const [m, pattern] = key.split(' ')
      if (m !== method) continue
      const pp = pattern.split('/')
      const ap = pathname.split('/')
      if (pp.length !== ap.length) continue
      const params = {}
      let ok = true
      for (let i = 0; i < pp.length; i += 1) {
        if (pp[i].startsWith(':')) params[pp[i].slice(1)] = decodeURIComponent(ap[i])
        else if (pp[i] !== ap[i]) {
          ok = false
          break
        }
      }
      if (ok) return { handler, params }
    }
    return null
  }

  const server = createServer(async (req, res) => {
    const url = new URL(req.url, 'http://127.0.0.1')
    const send = ({ status, headers, body }) => {
      res.writeHead(status, headers)
      res.end(body)
    }
    try {
      // The signing page is read-only and carries its payload in the URL
      // fragment, so it is safe to serve under a broker token. Operators reach
      // it through the loopback tunnel.
      if (req.method === 'GET' && UI_FILES[url.pathname]) {
        const [file, type] = UI_FILES[url.pathname]
        return send({
          status: 200,
          headers: { 'content-type': type, 'cache-control': 'no-store' },
          body: readFileSync(join(UI_DIR, file)),
        })
      }
      // Liveness stays open for monitors; it reveals only a release count.
      const open = req.method === 'GET' && url.pathname === '/healthz'
      if (!open && !authBroker(req)) return send(json(401, { ok: false, error: 'broker token required' }))
      const hit = match(req.method, url.pathname)
      if (!hit) return send(json(404, { ok: false, error: 'not found' }))
      const out = await hit.handler(req, hit.params, url.searchParams)
      send(out)
    } catch (e) {
      const status = e.status || 500
      if (status >= 500) log(`error ${req.method} ${url.pathname}: ${e.message}`)
      send(json(status, { ok: false, error: e.message }))
    }
  })

  return {
    server,
    state,
    listen(port = 0, host = '127.0.0.1') {
      return new Promise((resolve) => {
        server.listen(port, host, () => resolve(server.address()))
      })
    },
    close() {
      return new Promise((resolve) => server.close(resolve))
    },
  }
}
