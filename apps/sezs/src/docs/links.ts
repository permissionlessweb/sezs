/**
 * Where the docs live. Production serves them on the same origin under
 * /alpha/sezs/docs/, so the default there is that path. `next dev` keeps the
 * local docs server. NEXT_PUBLIC_SEZS_DOCS (an origin or a path, read at build
 * time) overrides both, e.g. for a preview build.
 *
 * Write `process.env.X` literally: Next inlines it into the client bundle.
 */
export const PRODUCTION_DOCS = '/alpha/sezs/docs'
export const DEV_DOCS = 'http://127.0.0.1:3054'

export const docsOrigin = (): string => {
  const env = String(process.env.NEXT_PUBLIC_SEZS_DOCS || '').trim()
  const base = env || (process.env.NODE_ENV === 'production' ? PRODUCTION_DOCS : DEV_DOCS)
  return base.replace(/\/+$/, '')
}

export const docsHref = (path: string): string => {
  const p = path.startsWith('/') ? path : `/${path}`
  return `${docsOrigin()}${p}`
}

export const DOCS = {
  wallets: '/guides/general/wallets/',
  tickets: '/guides/general/purchasing-a-ticket/',
  gallery: '/specs/gallery/',
} as const
