/**
 * The API base is the difference between a working checkout and a 404 in
 * production: the app is served under /alpha/sezs, and nginx maps
 * /alpha/sezs/api/ to the backend.
 */
import assert from 'node:assert/strict'
import { test } from 'node:test'

import { apiBase, apiUrl } from './base.ts'

const withEnv = (value, fn) => {
  const prev = process.env.NEXT_PUBLIC_BASE_PATH
  if (value === undefined) delete process.env.NEXT_PUBLIC_BASE_PATH
  else process.env.NEXT_PUBLIC_BASE_PATH = value
  try {
    return fn()
  } finally {
    if (prev === undefined) delete process.env.NEXT_PUBLIC_BASE_PATH
    else process.env.NEXT_PUBLIC_BASE_PATH = prev
  }
}

test('dev has no base path', () => {
  withEnv('', () => {
    assert.equal(apiBase(), '')
    assert.equal(apiUrl('/sezs/v2/invoice'), '/sezs/v2/invoice')
  })
})

test('production prefixes the base path with /api', () => {
  withEnv('/alpha/sezs', () => {
    assert.equal(apiBase(), '/alpha/sezs/api')
    assert.equal(apiUrl('/sezs/v2/invoice'), '/alpha/sezs/api/sezs/v2/invoice')
    assert.equal(apiUrl('sezs/v2/leaves'), '/alpha/sezs/api/sezs/v2/leaves')
  })
})

test('trailing slashes and missing leading slashes are normalised', () => {
  withEnv('/alpha/sezs///', () => {
    assert.equal(apiUrl('/sezs/session/health'), '/alpha/sezs/api/sezs/session/health')
  })
  withEnv('alpha/sezs', () => {
    assert.equal(apiUrl('/sezs/session/me'), '/alpha/sezs/api/sezs/session/me')
  })
})
