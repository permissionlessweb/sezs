/**
 * Client/backend contract guard. Fast, source-level, no TS execution.
 *
 * The removed Node splash is not a fallback: every /sezs/* path the client
 * fetches must exist in the Rust router, or the browser gets a 404 at the
 * worst moment. This is the regression guard for a bug that shipped once:
 * requestInvoice posted to /__splash/api/v2/invoice while the server only
 * serves /sezs/v2/invoice.
 */
import assert from 'node:assert/strict'
import { readdirSync, readFileSync, statSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { test } from 'node:test'

const APP = resolve(import.meta.dirname, '../..')
const REPO = resolve(APP, '../..')
const ROUTER = join(REPO, 'crates/sezs-server/src/app.rs')

const walk = (dir, exts) =>
  readdirSync(dir).flatMap((name) => {
    const full = join(dir, name)
    if (name === 'node_modules' || name === '.next') return []
    if (statSync(full).isDirectory()) return walk(full, exts)
    return exts.some((e) => name.endsWith(e)) ? [full] : []
  })

const read = (f) => readFileSync(f, 'utf8')

/** Drop comments so a doc example cannot trip a source scan. */
const stripComments = (t) =>
  t.replace(/\/\*[\s\S]*?\*\//g, '').replace(/(^|[^:])\/\/.*$/gm, '$1')

/** Simple string literals only; template paths are reported separately. */
const clientPaths = () => {
  const out = new Map()
  for (const file of walk(join(APP, 'src'), ['.ts', '.tsx'])) {
    const text = read(file)
    for (const m of text.matchAll(/fetch\(\s*[`'"](\/sezs\/[^`'"?]*)/g)) {
      out.set(m[1], file.replace(APP + '/', ''))
    }
    for (const m of text.matchAll(/fetch\(\s*[`'"](\/sezs\/[^`'"]*)\?/g)) {
      out.set(m[1], file.replace(APP + '/', ''))
    }
  }
  return out
}

/**
 * Routes the product knowingly does not serve. Keep this empty unless the
 * retirement is documented in docs/E2E-FLOWS.md; a new entry is a product
 * decision, not a test fix.
 */
const KNOWN_RETIRED = new Set([
  // SEZS-0022: the FROST admin desk is local tooling, not a server route.
  '/sezs/frost/admin-set',
  '/sezs/frost/jobs',
])

const serverRoutes = () => {
  const text = read(ROUTER)
  const paths = new Set()
  for (const m of text.matchAll(/"(\/[\w/{}.-]+)"/g)) paths.add(m[1])
  return paths
}

test('the client never calls the removed Node splash', () => {
  const needle = ['__', 'splash'].join('') // keep this file from matching itself
  const offences = walk(join(APP, 'src'), ['.ts', '.tsx', '.mjs'])
    .filter((f) => !f.endsWith('.test.mjs'))
    .filter((f) => read(f).includes(needle))
  assert.deepEqual(offences.map((f) => f.replace(APP + '/', '')), [])
})

test('every /sezs path the client fetches exists in the Rust router', () => {
  const routes = serverRoutes()
  const missing = []
  for (const [path, file] of clientPaths()) {
    if (routes.has(path) || KNOWN_RETIRED.has(path)) continue
    missing.push(`${path} (${file})`)
  }
  assert.deepEqual(missing, [], 'client path with no server route — the browser will get a 404')
})

test('every API call goes through apiUrl, never a bare fetch', () => {
  const offences = walk(join(APP, 'src'), ['.ts', '.tsx'])
    .filter((f) => !f.endsWith('.test.mjs'))
    .filter((f) => /fetch\(\s*[`'"]\/sezs\//.test(stripComments(read(f))))
  assert.deepEqual(offences.map((f) => f.replace(APP + '/', '')), [])
})

test('the checkout contract uses the documented query parameter', () => {
  const src = read(join(APP, 'src/pay/invoice.ts'))
  assert.match(src, /fetch\(apiUrl\('\/sezs\/v2\/invoice'\)/, 'invoice must POST through apiUrl')
  assert.match(
    src,
    /\/sezs\/v2\/paid\?commitment=/,
    'paid must be polled with ?commitment=, not the old ?c=',
  )
  assert.doesNotMatch(src, /publishRoot/, 'the browser cannot publish roots; the coordinator does')
})
