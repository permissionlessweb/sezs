/**
 * The signing handshake.
 *
 * The page is the camera. The device shows its signature as a QR; the page
 * reads it and posts the raw signature to this process, which attributes it to
 * an authorized release key and hands the envelope to the command that is
 * already running. Nothing is copied, no `sig.json` is written, and no path is
 * typed between two invocations.
 *
 * Verification never moves into the browser. The page transports bytes; this
 * module builds the envelope with the same rules the broker applies, and the
 * broker re-verifies against its own copy of the allowlist. The page is served
 * from loopback only and every POST carries the one-shot token from the URL
 * fragment, so another tab (or a drive-by request) cannot feed us a signature.
 */
import { createServer } from 'node:http'
import { randomBytes } from 'node:crypto'
import { readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

import { sha256 } from './manifest.mjs'
import { SIG_SCHEMA, signedMessage, verifyReleaseSignatures, verifySignature } from './verify.mjs'
import { parseZigmPrefix, zigmPrefixForManifest } from './zigm.mjs'

const UI_DIR = join(dirname(fileURLToPath(import.meta.url)), '../ui')
const PAGE_FILES = {
  '/index.html': ['sign.html', 'text/html; charset=utf-8'],
  '/qrcode-generator.mjs': ['qrcode-generator.mjs', 'text/javascript; charset=utf-8'],
  '/jsqr.js': ['jsqr.js', 'text/javascript; charset=utf-8'],
}

const nowSeconds = () => Math.floor(Date.now() / 1000)
const b64url = (v) => Buffer.from(JSON.stringify(v)).toString('base64')
  .replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '')

/** What the page shows before anything is signed. */
export function scanPayload(manifest, format, broker, { endpoint = null, token = null, required = 1 } = {}) {
  const summary = {
    component: manifest.component,
    version: manifest.version,
    bucket: manifest.target.bucket,
    prefix: manifest.target.prefix,
    objects: manifest.objects.length,
    scope: manifest.scope,
    expires_at: manifest.expires_at,
    format,
  }
  const payload = { format, summary, broker, scan_endpoint: endpoint, scan_token: token, required }
  if (format === 'zigner-module-v1') {
    const prefix = zigmPrefixForManifest(manifest)
    payload.scan_base64 = prefix.toString('base64')
    payload.device_will_show = parseZigmPrefix(prefix)
    payload.signed_sha256 = sha256(signedMessage(manifest, format))
  } else {
    payload.sign_text = signedMessage(manifest, format).toString('utf8')
    payload.signed_sha256 = sha256(signedMessage(manifest, format))
  }
  return payload
}

/** The page URL. The payload and the token live in the fragment: never sent to a server. */
export function pageURL(base, payload) {
  return `${String(base).replace(/\/$/, '')}/#p=${b64url(payload)}`
}

/**
 * Read what the device shows: 128 hex characters (`0x` and a module index are
 * tolerated) or the same 64 bytes in base64.
 */
export function parseSignatureText(text) {
  let s = String(text || '').trim()
  if (!s) return { error: 'empty scan' }
  s = s.replace(/^\d+:/, '').replace(/^0x/i, '')
  const bytes = /^[0-9a-fA-F]+$/.test(s)
    ? Buffer.from(s.length % 2 ? s.slice(0, -1) : s, 'hex')
    : Buffer.from(s, 'base64')
  if (bytes.length < 32 || bytes.length > 128) {
    return { error: `the scan is ${bytes.length} bytes, not a signature` }
  }
  return { bytes, encoding: /^[0-9a-fA-F]+$/.test(s) ? 'hex' : 'base64' }
}

/**
 * Attribute one scanned signature to an authorized key.
 *
 * The device shows the signature only - no public key - so the key is found by
 * verifying against the allowlist. Two release keys: two checks.
 */
export function envelopeFromScan({ manifest, format, text, keys }) {
  const parsed = parseSignatureText(text)
  if (parsed.error) return { error: parsed.error }
  let message
  try {
    message = signedMessage(manifest, format)
  } catch (e) {
    return { error: e.message }
  }
  const sig = parsed.bytes.toString('base64')
  for (const key of keys || []) {
    if (!key || !key.pubkey) continue
    if (verifySignature({ alg: key.alg, pubkey: key.pubkey, sig, message }).ok) {
      return {
        envelope: {
          schema: SIG_SCHEMA,
          format,
          alg: key.alg,
          pubkey: key.pubkey,
          sig,
          signed_sha256: sha256(message),
        },
        key,
      }
    }
  }
  return { error: 'this signature does not match an authorized release key for this manifest' }
}

const send = (res, status, body) => {
  const text = JSON.stringify(body)
  res.writeHead(status, {
    'content-type': 'application/json',
    'content-length': Buffer.byteLength(text),
    'cache-control': 'no-store',
  })
  res.end(text)
}

/**
 * Serve the page, collect scans, resolve once `required` distinct keys signed.
 *
 * @returns {Promise<{url: string, endpoint: string, token: string,
 *   done: Promise<{signatures: object[], signers: string[]}>, close: () => void}>}
 */
export async function startHandshake({
  manifest,
  format = 'zigner-module-v1',
  keys,
  required = 1,
  action = 'upload',
  channel,
  broker = '',
  port = 0,
  ttlSeconds = 900,
  log = () => {},
} = {}) {
  if (!Array.isArray(keys) || keys.length === 0) throw new Error('handshake needs the authorized keys')
  const token = randomBytes(18).toString('base64url')
  const signatures = []
  const signers = new Set()
  let settled = false
  let resolveDone
  let rejectDone
  const done = new Promise((res, rej) => { resolveDone = res; rejectDone = rej })

  const finish = (value) => {
    if (settled) return
    settled = true
    resolveDone(value)
  }
  const fail = (message) => {
    if (settled) return
    settled = true
    rejectDone(new Error(message))
  }

  const scan = (body) => {
    const env = envelopeFromScan({ manifest, format, text: body.text, keys })
    if (env.error) return { status: 422, body: { ok: false, error: env.error } }
    // The same rules the broker applies, one signature at a time, so a scope or
    // format mistake is named here instead of after the upload.
    const single = verifyReleaseSignatures({
      manifest,
      signatures: [env.envelope],
      keys,
      now: nowSeconds(),
      action,
      channel,
      required: 1,
    })
    if (!single.ok) return { status: 403, body: { ok: false, error: single.error, code: single.code } }
    const name = single.signers[0].name
    if (signers.has(name)) {
      return {
        status: 409,
        body: {
          ok: false,
          code: 'duplicate',
          error: `${name} already signed; hold the other device's QR to the camera`,
          have: signatures.length,
          need: required,
        },
      }
    }
    const candidate = [...signatures, env.envelope]
    const have = candidate.length
    const out = { ok: true, have, need: required, done: have >= required, signer: name, signers: [...signers, name] }
    if (out.done) {
      // The whole set must pass before anything is committed: the broker asks
      // for the same rule, and a set that only looks complete is worse than none.
      const all = verifyReleaseSignatures({
        manifest,
        signatures: candidate,
        keys,
        now: nowSeconds(),
        action,
        channel,
        required,
      })
      if (!all.ok) return { status: 403, body: { ok: false, error: all.error, code: all.code } }
      out.signers = all.signers.map((s) => s.name)
    }
    signatures.push(env.envelope)
    signers.add(name)
    return { status: 200, body: out, finish: out.done }
  }

  const server = createServer((req, res) => {
    const url = new URL(req.url, 'http://127.0.0.1')
    const pageToken = /^\/s\/([A-Za-z0-9_-]+)$/.exec(url.pathname)?.[1] || ''
    if (req.method === 'GET' && (url.pathname === '/' || pageToken || PAGE_FILES[url.pathname])) {
      // The token is in the path, not a 1.4 KB fragment: the URL survives a
      // copy/paste, a chat client, and a browser that drops fragments.
      if (pageToken && pageToken !== token) {
        send(res, 404, { ok: false, error: 'not found' })
        return
      }
      const [file, type] = PAGE_FILES[url.pathname] || PAGE_FILES['/index.html']
      try {
        const body = readFileSync(join(UI_DIR, file))
        res.writeHead(200, { 'content-type': type, 'cache-control': 'no-store', 'content-length': body.length })
        res.end(body)
      } catch (e) {
        send(res, 500, { ok: false, error: `page unavailable: ${e.message}` })
      }
      return
    }
    if (req.method === 'GET' && url.pathname === '/api/payload') {
      if (String(req.headers['x-scan-token'] || '') !== token) {
        send(res, 403, { ok: false, error: 'wrong scan token' })
        return
      }
      // The token authenticates the fetch; it is never echoed in the body.
      const { scan_token, ...safe } = payload
      send(res, 200, { ok: true, payload: safe })
      return
    }
    if (req.method !== 'POST' || (url.pathname !== '/api/scan' && url.pathname !== '/api/cancel')) {
      send(res, 404, { ok: false, error: 'not found' })
      return
    }
    if (String(req.headers['x-scan-token'] || '') !== token) {
      send(res, 403, { ok: false, error: 'wrong scan token' })
      return
    }
    if (url.pathname === '/api/cancel') {
      send(res, 200, { ok: true, cancelled: true })
      fail('the scan was cancelled on the page')
      return
    }
    const chunks = []
    let total = 0
    req.on('data', (c) => {
      total += c.length
      if (total > 64 * 1024) {
        send(res, 413, { ok: false, error: 'scan body too large' })
        req.destroy()
        return
      }
      chunks.push(c)
    })
    req.on('end', () => {
      let body
      try {
        body = JSON.parse(Buffer.concat(chunks).toString('utf8') || '{}')
      } catch {
        send(res, 400, { ok: false, error: 'bad json' })
        return
      }
      const out = scan(body)
      send(res, out.status, out.body)
      if (out.finish) {
        log(`scanned by ${out.body.signers.join(' + ')}`)
        finish({ signatures: [...signatures], signers: out.body.signers })
      }
    })
  })

  const timer = setTimeout(() => fail('no signature scanned before the handshake expired; run the same command again'), ttlSeconds * 1000)
  timer.unref?.()

  await new Promise((resolve, reject) => {
    server.once('error', reject)
    server.listen(port, '127.0.0.1', resolve)
  })
  const bound = server.address().port
  const endpoint = `http://127.0.0.1:${bound}`
  const payload = scanPayload(manifest, format, broker, { endpoint, token, required })
  // Clearing the timer must not create a rejecting promise nobody handles.
  done.then(() => clearTimeout(timer), () => clearTimeout(timer))

  return {
    url: `${endpoint}/s/${token}`,
    endpoint,
    token,
    payload,
    done,
    close() {
      clearTimeout(timer)
      server.closeAllConnections?.()
      server.close()
    },
  }
}
