import assert from 'node:assert/strict'
import { test } from 'node:test'

import { executedCount, pendingRequests, requestsError } from './payrollRequests.mjs'

const batch = (id, status, createdAt, items = []) => ({ id, status, createdAt, digest: 'abcdef0123456789', items })

test('pendingRequests keeps batches that need a signature or execution, newest first', () => {
  const state = {
    batches: [
      batch('b1', 'executed', 1),
      batch('b2', 'proposed', 2, [{ role: 'artist' }, { role: 'usher' }, { role: 'artist' }]),
      batch('b3', 'signed', 5),
      batch('b4', 'signing', 3),
      batch('b5', 'weird', 9),
    ],
  }
  const out = pendingRequests(state)
  assert.deepEqual(out.map((r) => r.id), ['b3', 'b4', 'b2'])
  assert.deepEqual(out.map((r) => r.action), ['execute', 'sign', 'sign'])
  const b2 = out.find((r) => r.id === 'b2')
  assert.equal(b2.payees, 3)
  assert.deepEqual(b2.roles, ['artist', 'usher'])
  assert.equal(b2.digest, 'abcdef01')
  assert.equal(executedCount(state), 1)
})

test('pendingRequests tolerates missing or malformed state', () => {
  assert.deepEqual(pendingRequests(null), [])
  assert.deepEqual(pendingRequests({}), [])
  assert.deepEqual(pendingRequests({ batches: [null, { status: 'proposed' }] }), [])
  assert.equal(executedCount(undefined), 0)
})

test('requestsError maps server refusals to short reasons', () => {
  assert.equal(requestsError('not_coordinator'), 'Server did not grant coordinator access')
  assert.equal(requestsError('not_found'), 'Payroll is off on this server')
  assert.equal(requestsError('unreachable'), 'Payroll service unreachable')
  assert.equal(requestsError(''), 'Could not load')
})
