#!/usr/bin/env node
/**
 * Obtain a loopback staff session cookie by signing the ADR-36 challenge with
 * the session keyring (the local, offline key path). Prints one JSON line:
 * `{ address, role, cookieName, header, cookie }`.
 *
 *   SEZS_SESSION_ROOT=/tmp/sezs-session/current \
 *     node scripts/guides/staff-session.mjs [app-url]
 *
 * This is the same login the e2e staff tests use; it never prints key material.
 * The cookie is only useful for a local session, and the guide runner feeds it
 * to the browser via SEZS_TRAIL_COOKIE.
 */
import { staffLogin } from '../../apps/sezs/e2e/staff-login.mjs'

const app = process.argv[2] || process.env.SEZS_APP || 'http://127.0.0.1:3051'
const key = process.argv[3] || ''
try {
  const s = await staffLogin(app, { origin: app, key })
  console.log(JSON.stringify(s))
} catch (e) {
  console.error(`staff-session: ${e.message}`)
  process.exit(1)
}
