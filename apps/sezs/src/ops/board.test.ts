import assert from 'node:assert/strict'
import { test } from 'node:test'

import type { AuctionView } from '../auction/types.ts'
import { armedOuters, authWatch, chainWatch, countLanes, payoutLine, phaseTitle, tallyNotes } from './board.ts'
import { countOtps, parsePayroll } from './payroll.ts'

const row = (phase: AuctionView['phase'], extra: Partial<AuctionView> = {}): AuctionView => ({
  id: 'auc-1',
  eventId: 'ev',
  artistParticipantId: 'art-1',
  closeHeight: 10,
  height: 4,
  phase,
  registered: true,
  paidAmount: 0,
  refundPaid: {},
  bids: [],
  notes: [],
  inner: null,
  outers: [],
  custody: { shares: 'not-stored', signer: 'zafu-frostd', chain: 'unavailable' },
  ...extra,
})

test('lanes count every phase, including empty ones', () => {
  const board = countLanes([
    row({ kind: 'open' }),
    row({ kind: 'open' }, { id: 'auc-2' }),
    row({ kind: 'failed' }, { id: 'auc-3' }),
  ])
  assert.equal(board.open, 2)
  assert.equal(board.failed, 1)
  assert.equal(board.creating, 0)
  assert.equal(board.winnerChosen, 0)
})

test('pay stays off before a winner, and a tie has no payout', () => {
  assert.deepEqual(authWatch(row({ kind: 'bidding' })), { kind: 'held' })
  assert.deepEqual(authWatch(row({ kind: 'closed' })), { kind: 'held' })
  assert.deepEqual(authWatch(row({ kind: 'failed' })), { kind: 'noPayout' })
  assert.equal(phaseTitle(row({ kind: 'creating' })), 'creating')
})

test('a chosen winner keeps refund sets and the payout word', () => {
  const watch = authWatch(
    row({
      kind: 'winnerChosen',
      winner: 'bbbbbbbbbbbbbbbb',
      payout: 'transferApproved',
      refunds: { pending: ['loser'], done: [] },
    }),
  )
  assert.equal(watch.kind, 'winner')
  if (watch.kind !== 'winner') return
  assert.equal(watch.pending, 1)
  assert.equal(watch.done, 0)
  assert.equal(watch.payout, 'transferApproved')
  assert.match(payoutLine(watch.payout), /approved/)
  assert.equal(
    phaseTitle(
      row({
        kind: 'winnerChosen',
        winner: 'bbbbbbbbbbbbbbbb',
        payout: 'transferApproved',
        refunds: { pending: ['loser'], done: [] },
      }),
    ),
    'winner chosen · transferApproved',
  )
})

test('settled names the winner and does not invent a chain', () => {
  const settled = row({ kind: 'settled', winner: 'winner-tag' })
  assert.deepEqual(authWatch(settled), { kind: 'settled', winner: 'winner-tag' })
  assert.deepEqual(chainWatch(settled), { kind: 'unavailable' })
  assert.deepEqual(chainWatch(row({ kind: 'open' }, { custody: { shares: 'not-stored', signer: 'zafu-frostd', chain: 'regtest' } })), {
    kind: 'reported',
    chain: 'regtest',
  })
})

test('note classes and armed inners are counts, not a second book', () => {
  const auction = row(
    { kind: 'bidding' },
    {
      notes: [
        { txid: 'aa', bidder: 'b1', zat: 5, height: 2, class: 'counted' },
        { txid: 'bb', bidder: 'b1', zat: 1, height: 2, class: 'dust' },
        { txid: 'cc', bidder: '', zat: 9, height: 3, class: 'badMemo' },
        { txid: 'dd', bidder: 'b2', zat: 4, height: 11, class: 'late' },
      ],
      outers: [
        {
          bidderTag: 'b1',
          bidderSeat: 's',
          backendOuterSeat: 'o',
          nestedPositionId: 'n',
          sessionId: 'sess',
          innerAuthorization: 'armed',
        },
        {
          bidderTag: 'b2',
          bidderSeat: 's2',
          backendOuterSeat: 'o2',
          nestedPositionId: 'n2',
          sessionId: 'sess2',
          innerAuthorization: 'idle',
        },
      ],
    },
  )
  assert.deepEqual(tallyNotes(auction), { counted: 1, dust: 1, badMemo: 1, late: 1 })
  assert.equal(armedOuters(auction), 1)
})

test('payroll rejects a bad body and does not treat an unknown invite as redeemed', () => {
  assert.deepEqual(parsePayroll(null), { ok: false, error: 'bad_response' })
  assert.deepEqual(parsePayroll({ ok: false, error: 'not_coordinator' }), { ok: false, error: 'not_coordinator' })
  const parsed = parsePayroll({
    ok: true,
    invites: [
      { id: 'i1', role: 'artist', label: 'Ada', status: 'invited', eventId: 'ev' },
      { id: 'i2', role: 'artist', label: 'Bea', status: 'registered', eventId: 'ev' },
      { id: 'i3', role: 'vendor', label: 'Cam', status: 'invited', eventId: 'ev' },
      { id: 'i4', role: 'artist', label: 'Dee', status: 'mystery', eventId: '' },
      { role: 'artist' },
    ],
    participants: [{ id: 'p1', role: 'artist', displayName: 'Ada', status: 'paid', amount: '1' }],
    batches: [
      { id: 'b1', status: 'signed', items: [{}, {}], execution: { kind: 'chain_unavailable' } },
      { id: 'b2', status: 'weird', items: 'nope', execution: null },
    ],
  })
  assert.equal(parsed.ok, true)
  if (!parsed.ok) return
  assert.equal(parsed.desk.invites.length, 4)
  assert.deepEqual(countOtps(parsed.desk.invites), {
    artistUnused: 1,
    artistRedeemed: 1,
    artistUnknown: 1,
    otherUnused: 1,
    otherRedeemed: 0,
  })
  assert.equal(parsed.desk.batches[0]?.step, 'signed')
  assert.equal(parsed.desk.batches[0]?.items, 2)
  assert.equal(parsed.desk.batches[0]?.execution, 'chain_unavailable')
  assert.equal(parsed.desk.batches[1]?.step, 'unknown')
  assert.equal(parsed.desk.batches[1]?.items, 0)
})
