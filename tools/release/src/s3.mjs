/**
 * Minimal S3 client: SigV4, path-style, zero dependencies.
 *
 * Supports the four calls a release needs: PUT, GET, HEAD, LIST (v2) and
 * DELETE for pruning. Works against MinIO (local harness and s3.terp.network)
 * and any S3-compatible endpoint.
 */
import { createHash, createHmac } from 'node:crypto'

const enc = (s) =>
  encodeURIComponent(s).replace(/[!'()*]/g, (c) => `%${c.charCodeAt(0).toString(16).toUpperCase()}`)

const encPath = (path) => path.split('/').map(enc).join('/')
const sha256hex = (buf) => createHash('sha256').update(buf).digest('hex')
const hmac = (key, data) => createHmac('sha256', key).update(data).digest()

function amzDate(now = new Date()) {
  const iso = now.toISOString().replace(/[-:]/g, '').replace(/\.\d{3}/, '')
  return { full: iso, short: iso.slice(0, 8) }
}

export function signedHeaders({
  method,
  host,
  path,
  query = '',
  payload,
  accessKey,
  secretKey,
  region = 'us-east-1',
  service = 's3',
  now = new Date(),
  sessionToken = '',
}) {
  const { full, short } = amzDate(now)
  const payloadHash = sha256hex(payload ?? Buffer.alloc(0))
  const canonicalUri = encPath(path)
  const canonicalQuery = query
  const canonicalHeaders =
    `host:${host}\n` +
    `x-amz-content-sha256:${payloadHash}\n` +
    `x-amz-date:${full}\n` +
    (sessionToken ? `x-amz-security-token:${sessionToken}\n` : '')
  const signed = 'host;x-amz-content-sha256;x-amz-date' + (sessionToken ? ';x-amz-security-token' : '')
  const canonicalRequest = [
    method,
    canonicalUri,
    canonicalQuery,
    canonicalHeaders,
    signed,
    payloadHash,
  ].join('\n')
  const scope = `${short}/${region}/${service}/aws4_request`
  const stringToSign = ['AWS4-HMAC-SHA256', full, scope, sha256hex(Buffer.from(canonicalRequest))].join('\n')
  const kDate = hmac(`AWS4${secretKey}`, short)
  const kRegion = hmac(kDate, region)
  const kService = hmac(kRegion, service)
  const kSigning = hmac(kService, 'aws4_request')
  const signature = createHmac('sha256', kSigning).update(stringToSign).digest('hex')
  return {
    headers: {
      host,
      'x-amz-date': full,
      'x-amz-content-sha256': payloadHash,
      ...(sessionToken ? { 'x-amz-security-token': sessionToken } : {}),
      authorization: `AWS4-HMAC-SHA256 Credential=${accessKey}/${scope}, SignedHeaders=${signed}, Signature=${signature}`,
    },
    signature,
  }
}

export function s3Store({
  endpoint,
  accessKey,
  secretKey,
  sessionToken = '',
  // Optional short-lived credential provider (STS / o-line auth plane).
  // Returns { accessKey, secretKey, sessionToken? } and is called per request,
  // so an expired key is never cached in the broker.
  credentials = null,
  region = 'us-east-1',
  forcePathStyle = true,
}) {
  const url = new URL(endpoint)
  const base = url.origin
  const host = url.host

  const call = async (method, path, { query = '', body, contentType, cacheControl } = {}) => {
    const payload = body ? Buffer.from(body) : Buffer.alloc(0)
    const creds = credentials
      ? await credentials()
      : { accessKey, secretKey, sessionToken }
    if (!creds?.accessKey || !creds?.secretKey) throw new Error('s3: no credentials')
    const { headers } = signedHeaders({
      method,
      host,
      path,
      query,
      payload,
      accessKey: creds.accessKey,
      secretKey: creds.secretKey,
      sessionToken: creds.sessionToken || '',
      region,
    })
    const req = { ...headers }
    if (method === 'PUT') {
      req['content-length'] = String(payload.length)
      req['content-type'] = contentType || 'application/octet-stream'
      // Stored with the object and returned on every GET (served as-is by nginx).
      if (cacheControl) req['cache-control'] = cacheControl
    }
    const res = await fetch(`${base}${path}${query ? `?${query}` : ''}`, { method, headers: req, body: method === 'PUT' ? payload : undefined })
    if (!res.ok && res.status !== 404) {
      const text = await res.text().catch(() => '')
      throw new Error(`s3 ${method} ${path} -> ${res.status} ${text.slice(0, 300)}`)
    }
    return res
  }

  const objPath = (bucket, key) => (forcePathStyle ? `/${bucket}/${key}` : `/${key}`)

  return {
    kind: 's3',
    endpoint,
    async put(bucket, key, bytes, { contentType = 'application/octet-stream', cacheControl = '' } = {}) {
      await call('PUT', objPath(bucket, key), { body: bytes, contentType, cacheControl })
    },
    async get(bucket, key) {
      const res = await call('GET', objPath(bucket, key))
      if (res.status === 404) throw new Error(`no such object: ${bucket}/${key}`)
      return {
        bytes: Buffer.from(await res.arrayBuffer()),
        contentType: res.headers.get('content-type') || 'application/octet-stream',
        cacheControl: res.headers.get('cache-control') || '',
      }
    },
    async head(bucket, key) {
      const res = await call('HEAD', objPath(bucket, key))
      if (res.status === 404) return null
      return { bytes: Number(res.headers.get('content-length') || 0) }
    },
    async list(bucket, prefix) {
      const query = `list-type=2&prefix=${enc(prefix)}`
      const res = await call('GET', objPath(bucket, ''), { query })
      const xml = await res.text()
      const out = []
      for (const m of xml.matchAll(/<Contents>([\s\S]*?)<\/Contents>/g)) {
        const key = /<Key>([\s\S]*?)<\/Key>/.exec(m[1])?.[1] || ''
        const size = Number(/<Size>(\d+)<\/Size>/.exec(m[1])?.[1] || 0)
        if (key && !key.endsWith('/')) out.push({ key: decodeXml(key), bytes: size })
      }
      return out
    },
    async del(bucket, key) {
      await call('DELETE', objPath(bucket, key))
    },
  }
}

const decodeXml = (s) =>
  s
    .replace(/&lt;/g, '<')
    .replace(/&gt;/g, '>')
    .replace(/&quot;/g, '"')
    .replace(/&apos;/g, "'")
    .replace(/&amp;/g, '&')

/** Create the bucket if it is missing (used by the local harness). */
export async function ensureBucket(store, bucket) {
  try {
    await store.list(bucket, '')
    return
  } catch {
    /* fall through to PUT probe */
  }
  try {
    await store.put(bucket, '.sezs-keep', Buffer.from(''), { contentType: 'text/plain' })
    await store.del(bucket, '.sezs-keep')
  } catch (e) {
    throw new Error(`bucket ${bucket} is not writable: ${e.message}`)
  }
}
