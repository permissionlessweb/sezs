/** @type {import('next').NextConfig} */
const splashDev = process.env.NEXT_PUBLIC_SEZS_SPLASH === '1' && process.env.NODE_ENV !== 'production'
const rawBase = (process.env.NEXT_PUBLIC_BASE_PATH || process.env.SEZS_BASE_PATH || '').trim().replace(/\/+$/, '')
const basePath = rawBase && !rawBase.startsWith('/') ? `/${rawBase}` : rawBase

const sezsBackend = (process.env.SEZS_BACKEND_URL || 'http://127.0.0.1:3058').replace(/\/$/, '')
const labLcd = (process.env.SEZS_LCD || process.env.NEXT_PUBLIC_SEZS_LCD || 'http://127.0.0.1:1317').replace(/\/$/, '')
const isDev = process.env.NODE_ENV !== 'production'

const nextConfig = {
  reactStrictMode: true,
  output: splashDev ? undefined : 'export',
  trailingSlash: true,
  ...(basePath ? { basePath, assetPrefix: basePath } : {}),
  pageExtensions: ['tsx', 'ts'],
  // The browser reads a loopback LCD through the same-origin /lab-lcd proxy
  // (see src/query/lcd.ts). Production serves that from nginx; dev needs a
  // rewrite or every chain read 404s.
  ...(isDev
    ? {
        rewrites: async () => [
          { source: '/lab-lcd/:path*', destination: `${labLcd}/:path*` },
          ...(splashDev
            ? [
                { source: '/sezs/:path*', destination: `${sezsBackend}/sezs/:path*` },
                { source: '/itl/:path*', destination: `${sezsBackend}/itl/:path*` },
              ]
            : []),
        ],
      }
    : {}),
}

module.exports = nextConfig
