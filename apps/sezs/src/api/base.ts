/**
 * One place that decides where `/sezs/*` requests go.
 *
 * The app is served under a base path (`/alpha/sezs` in production) and nginx
 * maps `<base>/api/` to the backend (`/alpha/sezs/api/` → `127.0.0.1:3058/`).
 * A bare `fetch('/sezs/v2/invoice')` therefore escapes the prefix and 404s at
 * `permissionless.money/sezs/...` — which is exactly what shipped once.
 *
 * Dev builds have no base path, so paths stay relative and the loopback
 * rewrite keeps working.
 */

const rawBase = () =>
  String(
    (typeof process !== 'undefined' &&
      (process.env.NEXT_PUBLIC_BASE_PATH || process.env.SEZS_BASE_PATH)) ||
      '',
  )
    .trim()
    .replace(/\/+$/, '')

/** Origin-relative API base: '' in dev, '/alpha/sezs/api' in production. */
export const apiBase = (): string => {
  // The static preview server on :3050 has no backend rewrite; keep it relative.
  if (typeof window !== 'undefined' && window.location.port === '3050') return ''
  const b = rawBase()
  if (!b) return ''
  return b.startsWith('/') ? `${b}/api` : `/${b}/api`
}

/** Prefix a `/sezs/...` path with the base path. Idempotent for the leading slash. */
export const apiUrl = (path: string): string => {
  const p = path.startsWith('/') ? path : `/${path}`
  const b = apiBase()
  return b ? `${b}${p}` : p
}
