import assert from 'node:assert/strict'
import { test } from 'node:test'
import { createHash } from 'node:crypto'

import {
  sha256ForTest,
  ticketLeaf,
  doorNullifier,
  toHex,
  fromHex,
  makeTree,
  poseidon2,
  fromU64,
  toBytes,
  TREE_DEPTH,
} from './poseidon.mjs'
import {
  newSecret,
  commitmentOf,
  nullifierOf,
  memoOf,
  parseMemo,
  qrPayload,
  parseQr,
  ticketRecord,
  EVENT_ID,
  DEFAULT_SKU,
} from './commitment.mjs'
import { buildZip321, parseZip321 } from './zip321.mjs'
import { zecUriLabOk, zecUriMainnetOk, zecUriOk, penumbraDestOk } from '../pay/network.ts'

test('sha256 matches node crypto', () => {
  for (const s of ['', 'abc', 'sezs-poseidon-pallas-t3-v1']) {
    assert.equal(toHex(sha256ForTest(Buffer.from(s))), createHash('sha256').update(s).digest('hex'))
  }
})

// P128Pow5T3 parity lock. poseidon.mjs now uses the circuit's constants,
// MDS, and sponge layout (capacity L<<64 at state[2], output state[0]), so
// these values must match the wasm/circuit. The nullifier differs from the
// leaf and swapping sku/event must not match.
test('fixed secret produces the circuit leaf and a different nullifier', () => {
  const secret = new Uint8Array(32)
  secret[0] = 1
  const C = ticketLeaf(secret, 'ga', 'speakez-sessions')
  const N = doorNullifier(secret, 'speakez-sessions')
  assert.equal(toHex(C), '912fa2e76e7b76fd58491f66e500d34a2fffc885512c3446c969e0c796d2451d')
  assert.equal(toHex(N), 'a8a667be7c7a9151d97b1cfe72ba8cc9c1f5371eeb51b598c6cf1298c6667230')
  assert.notEqual(toHex(C), toHex(N))
  // sku-before-event_id: swapping the string arguments must not match the circuit leaf
  const wrong = ticketLeaf(secret, 'speakez-sessions', 'ga')
  assert.notEqual(toHex(wrong), toHex(C))
})

test('tree empty root is stable; append is incremental', () => {
  const t = makeTree()
  assert.equal(t.depth, TREE_DEPTH)
  assert.equal(toHex(t.rootBytes()), '74cb897bc0643f418ac9a2eaaafaeb83179d6d6fa54ef6d559b32998b747020f')
  const secret = new Uint8Array(32)
  secret[0] = 1
  const idx = t.append(ticketLeaf(secret, 'ga', 'speakez-sessions'))
  assert.equal(idx, 0)
  assert.equal(toHex(t.rootBytes()), 'f8247880912757f7417341b489a3949ec05d88cb30f8569d74830e03949ccd09')
})

test('newSecret masks the top two bits and is 32 bytes', () => {
  const fixed = newSecret(() => {
    const b = new Uint8Array(32)
    b.fill(0xff)
    return b
  })
  assert.equal(fixed.length, 32)
  assert.equal(fixed[31], 0x3f)
})

test('memo and QR bind C without putting the secret in the memo', () => {
  const secret = newSecret(() => {
    const b = new Uint8Array(32)
    b[0] = 1
    return b
  })
  const C = commitmentOf(secret, DEFAULT_SKU, EVENT_ID)
  const memo = memoOf(C)
  assert.match(memo, /^sezs1:[0-9a-f]{64}$/)
  assert.equal(toHex(parseMemo(memo)), toHex(C))
  assert.ok(!memo.includes(toHex(secret)))
  const qr = qrPayload(secret, DEFAULT_SKU, EVENT_ID)
  const parsed = parseQr(qr)
  assert.equal(parsed.ok, true)
  assert.equal(parsed.eventId, EVENT_ID)
  assert.equal(parsed.sku, DEFAULT_SKU)
  assert.equal(toHex(parsed.secret), toHex(secret))
  assert.equal(toHex(parsed.commitment), toHex(C))
  assert.equal(toHex(parsed.nullifier), toHex(nullifierOf(secret, EVENT_ID)))
  assert.equal(parseQr('zcash:utest1abc').ok, false)
})

test('ZIP-321 carries the memo; lab URIs are accepted, mainnet is not', () => {
  const uri = buildZip321({
    address: 'uregtest1labonlydonotsendrealfunds00000000000000000000000000',
    memo: 'sezs1:5d0a9000ba970e7adb34477c2e327dc8d769aeb03abed95d94934299e0083a3a',
    message: 'Speakez Sessions',
  })
  assert.ok(zecUriLabOk(uri))
  const p = parseZip321(uri)
  assert.equal(p.memo.startsWith('sezs1:'), true)
  assert.equal(zecUriLabOk('zcash:u1thisisnotalab'), false)
  assert.equal(zecUriLabOk('zcash://uregtest1abc'), false)
  assert.equal(penumbraDestOk('penumbra1mainnet'), false)
  assert.equal(penumbraDestOk('penumbratest1labonlydonotsendrealfunds00000000000000'), true)
})

test('ticket record keeps the secret off the memo line', () => {
  const secret = new Uint8Array(32)
  secret[0] = 2
  const rec = ticketRecord({ secret, rail: 'zec' })
  assert.equal(rec.eventId, EVENT_ID)
  assert.ok(rec.qr.startsWith('sezs3') || rec.qr.startsWith('sezs1://ticket?'))
  assert.ok(!rec.memo.includes(rec.secretHex))
})

test('mainnet builds accept shielded mainnet URIs only', () => {
  const ua = 'u1' + 'qpzry9x8gf2tvdw0s3jn54khce6mua7l'.repeat(4)
  const zs = 'zs1' + 'qpzry9x8gf2tvdw0s3jn54khce6mua7l'.repeat(2)
  assert.ok(zecUriMainnetOk(`zcash:${ua}?amount=0.5&memo=sezs1`))
  assert.ok(zecUriMainnetOk(`zcash:${zs}`))
  assert.equal(zecUriMainnetOk('zcash:uregtest1' + 'q'.repeat(80)), false)
  assert.equal(zecUriMainnetOk('zcash:utest1' + 'q'.repeat(80)), false)
  assert.equal(zecUriMainnetOk('zcash:t1abcdefghijkmnopqrstuvwxyz123456789'), false)
  assert.equal(zecUriMainnetOk('zcash:u1short'), false)
  assert.equal(zecUriMainnetOk(`zcash://${ua}`), false)
  assert.equal(zecUriOk(`zcash:${ua}`, 'lab'), false)
  assert.ok(zecUriOk(`zcash:${ua}`, 'main'))
  assert.equal(zecUriOk('zcash:uregtest1abc', 'main'), false)
  assert.ok(zecUriOk('zcash:uregtest1abc', 'lab'))
})
