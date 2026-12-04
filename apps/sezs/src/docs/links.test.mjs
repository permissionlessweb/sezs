import assert from 'node:assert/strict'
import { test } from 'node:test'

import { DOCS, docsHref } from './links.ts'

const withEnv = (env, fn) => {
  const prev = { NODE_ENV: process.env.NODE_ENV, NEXT_PUBLIC_SEZS_DOCS: process.env.NEXT_PUBLIC_SEZS_DOCS }
  const set = (vars) => {
    for (const [k, v] of Object.entries(vars)) {
      if (v === undefined) delete process.env[k]
      else process.env[k] = v
    }
  }
  set(env)
  try {
    fn()
  } finally {
    set(prev)
  }
}

test('production builds link the docs on the same origin', () => {
  withEnv({ NODE_ENV: 'production', NEXT_PUBLIC_SEZS_DOCS: undefined }, () => {
    assert.equal(docsHref(DOCS.wallets), '/alpha/sezs/docs/guides/general/wallets/')
    assert.ok(!docsHref(DOCS.gallery).includes('127.0.0.1'))
  })
})

test('dev keeps the local docs server; NEXT_PUBLIC_SEZS_DOCS overrides both', () => {
  withEnv({ NODE_ENV: 'development', NEXT_PUBLIC_SEZS_DOCS: undefined }, () => {
    assert.equal(docsHref('specs/gallery/'), 'http://127.0.0.1:3054/specs/gallery/')
  })
  withEnv({ NODE_ENV: 'production', NEXT_PUBLIC_SEZS_DOCS: 'https://preview.example/docs/' }, () => {
    assert.equal(docsHref(DOCS.tickets), 'https://preview.example/docs/guides/general/purchasing-a-ticket/')
  })
})
