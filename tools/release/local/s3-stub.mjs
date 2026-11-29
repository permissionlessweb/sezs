/**
 * Minimal S3-compatible stub for exercising the release flow without Docker.
 *
 * It implements only what the release path uses: PUT, GET, HEAD, LIST v2,
 * DELETE, path-style. It does not verify signatures (there is no secret), but
 * it rejects unsigned requests and checks that `x-amz-content-sha256` matches
 * the body, which catches the common SigV4 mistakes.
 *
 * Never used in production; the broker talks to the real endpoint.
 */
import { createHash } from 'node:crypto'
import { createServer } from 'node:http'

const sha256 = (b) => createHash('sha256').update(b).digest('hex')

export async function startS3Stub({ port = 0 } = {}) {
  const objects = new Map() // `${bucket}/${key}` -> {bytes, contentType}
  const server = createServer(async (req, res) => {
    const send = (status, body = '', headers = {}) => {
      res.writeHead(status, headers)
      res.end(body)
    }
    const auth = String(req.headers.authorization || '')
    if (!/^AWS4-HMAC-SHA256 Credential=[^,]+\/\d{8}\/[^/]+\/s3\/aws4_request/.test(auth)) {
      return send(403, 'unsigned', { 'content-type': 'text/plain' })
    }
    if (!/SignedHeaders=.*host/.test(auth) || !/Signature=[0-9a-f]{64}$/.test(auth)) {
      return send(403, 'bad authorization header', { 'content-type': 'text/plain' })
    }

    const url = new URL(req.url, 'http://127.0.0.1')
    const parts = url.pathname.split('/').filter(Boolean)
    const bucket = decodeURIComponent(parts.shift() || '')
    const key = parts.map(decodeURIComponent).join('/')

    if (!bucket) return send(400, 'bucket required')

    const full = `${bucket}/${key}`
    const chunks = []
    for await (const c of req) chunks.push(c)
    const body = Buffer.concat(chunks)

    if (req.method === 'PUT') {
      const claimed = String(req.headers['x-amz-content-sha256'] || '')
      if (claimed && claimed !== 'UNSIGNED-PAYLOAD' && claimed !== sha256(body)) {
        return send(400, 'payload hash mismatch', { 'content-type': 'text/plain' })
      }
      objects.set(full, {
        bytes: body,
        contentType: req.headers['content-type'] || 'application/octet-stream',
      })
      return send(200, '', { etag: `"${sha256(body).slice(0, 32)}"` })
    }

    if (req.method === 'GET' && url.searchParams.get('list-type') === '2') {
      const prefix = url.searchParams.get('prefix') || ''
      const items = [...objects.entries()]
        .filter(([k]) => k.startsWith(`${bucket}/${prefix}`))
        .map(
          ([k, v]) =>
            `<Contents><Key>${k.slice(bucket.length + 1)}</Key><Size>${v.bytes.length}</Size></Contents>`,
        )
        .join('')
      return send(
        200,
        `<?xml version="1.0" encoding="UTF-8"?><ListBucketResult><Name>${bucket}</Name><Prefix>${prefix}</Prefix><KeyCount>${items.length}</KeyCount>${items}</ListBucketResult>`,
        { 'content-type': 'application/xml' },
      )
    }

    const hit = objects.get(full)
    if (!hit) return send(404, 'not found', { 'content-type': 'text/plain' })
    if (req.method === 'HEAD') {
      return send(200, '', { 'content-length': String(hit.bytes.length), 'content-type': hit.contentType })
    }
    if (req.method === 'GET') {
      return send(200, hit.bytes, { 'content-type': hit.contentType })
    }
    if (req.method === 'DELETE') {
      objects.delete(full)
      return send(204)
    }
    return send(405, 'method not allowed')
  })

  await new Promise((resolve) => server.listen(port, '127.0.0.1', resolve))
  const addr = server.address()
  return {
    url: `http://127.0.0.1:${addr.port}`,
    objects,
    close: () => new Promise((resolve) => server.close(resolve)),
  }
}
