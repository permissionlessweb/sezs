import assert from 'node:assert/strict'
import { readdirSync, readFileSync, statSync } from 'node:fs'
import { join } from 'node:path'
import { test } from 'node:test'

// Production serves the app under /alpha/sezs and the backend under
// /alpha/sezs/api, so a bare fetch('/sezs/...') 404s (see src/api/base.ts).
const walk = (dir) =>
  readdirSync(dir).flatMap((name) => {
    const p = join(dir, name)
    return statSync(p).isDirectory() ? walk(p) : /\.(tsx?|mjs)$/.test(name) && !name.includes('.test.') ? [p] : []
  })

test('no page or module fetches a bare /sezs or /itl path', () => {
  const root = new URL('../..', import.meta.url).pathname
  const bare = /fetch\(\s*['"`]\/(sezs|itl)\//
  const code = (f) =>
    readFileSync(f, 'utf8')
      .split('\n')
      .filter((l) => !/^\s*(\*|\/\/|\/\*)/.test(l))
      .join('\n')
  const hits = [...walk(join(root, 'pages')), ...walk(join(root, 'src'))].filter((f) => bare.test(code(f)))
  assert.deepEqual(hits, [])
})
