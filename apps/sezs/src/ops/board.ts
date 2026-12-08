/**
 * Folds of the auction book the server already returns.
 * This module does not fetch and does not decide a new phase.
 */
import type { AuctionView, NoteClass, Payout } from '../auction/types'

export const LANES = ['creating', 'open', 'bidding', 'closed', 'winnerChosen', 'settled', 'failed'] as const

export type Lane = (typeof LANES)[number]

export type LaneBoard = Record<Lane, number>

export const emptyLanes = (): LaneBoard => ({
  creating: 0,
  open: 0,
  bidding: 0,
  closed: 0,
  winnerChosen: 0,
  settled: 0,
  failed: 0,
})

export const countLanes = (rows: readonly AuctionView[]): LaneBoard => {
  const board = emptyLanes()
  for (const row of rows) board[row.phase.kind] += 1
  return board
}

export const phaseTitle = (row: AuctionView): string => {
  const phase = row.phase
  switch (phase.kind) {
    case 'creating':
    case 'open':
    case 'bidding':
    case 'closed':
    case 'failed':
      return phase.kind
    case 'winnerChosen':
      return `winner chosen · ${phase.payout}`
    case 'settled':
      return 'settled'
  }
}

export const NOTE_CLASSES = ['counted', 'dust', 'badMemo', 'late'] as const

export type NoteTally = Record<NoteClass, number>

export const emptyNotes = (): NoteTally => ({ counted: 0, dust: 0, badMemo: 0, late: 0 })

export const tallyNotes = (row: AuctionView): NoteTally => {
  const tally = emptyNotes()
  for (const note of row.notes) tally[note.class] += 1
  return tally
}

/** Spends the book will still refuse. Failed is separate: there is no payout. */
export type AuthWatch =
  | { kind: 'held' }
  | { kind: 'noPayout' }
  | { kind: 'winner'; winner: string; payout: Payout; pending: number; done: number }
  | { kind: 'settled'; winner: string }

export const authWatch = (row: AuctionView): AuthWatch => {
  const phase = row.phase
  switch (phase.kind) {
    case 'creating':
    case 'open':
    case 'bidding':
    case 'closed':
      return { kind: 'held' }
    case 'failed':
      return { kind: 'noPayout' }
    case 'winnerChosen':
      return {
        kind: 'winner',
        winner: phase.winner,
        payout: phase.payout,
        pending: phase.refunds.pending.length,
        done: phase.refunds.done.length,
      }
    case 'settled':
      return { kind: 'settled', winner: phase.winner }
  }
}

/** The server reports `unavailable` until a frostd PCZT exists. Other strings are shown, not trusted as live. */
export type ChainWatch = { kind: 'unavailable' } | { kind: 'reported'; chain: string }

export const chainWatch = (row: AuctionView): ChainWatch =>
  row.custody.chain === 'unavailable' ? { kind: 'unavailable' } : { kind: 'reported', chain: row.custody.chain }

export const armedOuters = (row: AuctionView): number =>
  row.outers.reduce((n, outer) => n + (outer.innerAuthorization === 'armed' ? 1 : 0), 0)

export const clip = (value: string, n = 8): string => (value.length <= n ? value : value.slice(0, n))

export const payoutLine = (payout: Payout): string => {
  switch (payout) {
    case 'notApproved':
      return 'Transfer is not approved.'
    case 'transferApproved':
      return 'Transfer is approved. The book has not recorded a broadcast.'
    case 'paid':
      return 'The book marks the artist paid.'
  }
}
