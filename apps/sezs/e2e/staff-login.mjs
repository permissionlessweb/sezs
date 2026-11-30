/**
 * ADR-36 staff login against the loopback splash, using a session keyring
 * coordinator. Production path. Never logs key material.
 */
import { sessionCoordinator, sessionKey } from './session-coord-sign.mjs'

export const staffLogin = async (
  app = process.env.SEZS_APP || 'http://127.0.0.1:3051',
  { origin = process.env.SEZS_APP || 'http://127.0.0.1:3051', key = '' } = {},
) => {
  const coord = key ? sessionKey(key) : sessionCoordinator()
  const chRes = await fetch(app + '/sezs/session/challenge', {
    method: 'POST',
    headers: { 'content-type': 'application/json', 'x-sezs-frost': '1' },
    body: JSON.stringify({ origin, artist_id: coord.address }),
  })
  const ch = await chRes.json().catch(() => ({}))
  if (!ch?.ok || !ch.message || !ch.nonce) {
    throw new Error(`challenge: ${chRes.status} ${ch?.error || JSON.stringify(ch).slice(0, 200)}`)
  }
  const signed = coord.sign(ch.message)
  const verRes = await fetch(app + '/sezs/session/verify', {
    method: 'POST',
    headers: { 'content-type': 'application/json', 'x-sezs-frost': '1' },
    body: JSON.stringify({
      origin,
      artist_id: coord.address,
      nonce: ch.nonce,
      ts: ch.ts,
      method: 'adr036',
      login_id: coord.address,
      pub_key: signed.pub_key,
      signature: signed.signature,
    }),
  })
  const body = await verRes.json()
  const raw = verRes.headers.get('set-cookie') || ''
  // The Rust server names its cookie sezs_session; the removed Node splash
  // used sezs_splash. Accept either, and echo back the name it chose.
  const m = /(sezs_session|sezs_splash)=([A-Za-z0-9._-]{1,640})/.exec(raw)
  if (!body?.ok || !m) {
    throw new Error(`verify: ${verRes.status} ${body?.error || 'no session cookie'}`)
  }
  return {
    address: coord.address,
    role: body.role,
    cookie: m[2],
    header: `${m[1]}=${m[2]}`,
    cookieName: m[1],
    live: body.live,
    source: body.source,
  }
}
