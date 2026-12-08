/** JSON shapes for `/sezs/auctions`. Field names match the server's camelCase serde. */

export type Payout = 'notApproved' | 'transferApproved' | 'paid'

export type Phase =
  | { kind: 'creating' }
  | { kind: 'open' }
  | { kind: 'bidding' }
  | { kind: 'closed' }
  | {
      kind: 'winnerChosen'
      winner: string
      refunds: { pending: string[]; done: string[] }
      payout: Payout
      untilHeight: number
      skipped: string[]
    }
  | { kind: 'settled'; winner: string }
  | { kind: 'failed' }

export type NoteClass = 'counted' | 'dust' | 'badMemo' | 'late'

export type BidNote = {
  txid: string
  bidder: string
  zat: number
  height: number
  class: NoteClass
}

export type BidFold = {
  bidderTag: string
  countedZat: number
  notes: number
  refundDueZat: number
}

export type InnerSession = {
  artistKeyId: string
  backendInnerSeat: string
  nestedPositionId: string
  sessionId: string
}

/** Bidder session id. The record key in `outers` is the bidder tag. Shares are not here. */
export type OuterSession = {
  bidderSeat: string
  sessionId: string
}

export type Custody = {
  shares: 'not-stored'
  signer: 'zafu-frostd'
  chain: 'unavailable'
}

export type AuctionView = {
  id: string
  eventId: string
  artistParticipantId: string
  closeHeight: number
  windowLen: number
  engineFeeZat: number
  height: number
  absent: string[]
  phase: Phase
  registered: boolean
  paidAmount: number
  refundPaid: Record<string, number>
  bids: BidFold[]
  notes: BidNote[]
  inner: InnerSession | null
  outers: Record<string, OuterSession>
  uncountedDone: string[]
  custody: Custody
}

export type SpendKind = 'countedRefund' | 'uncountedRefund' | 'artistPayment'

export type Leg = {
  role: 'artist' | 'engine'
  amountZat: number
}

/** A preview of the statement. Not a signature and not a broadcast. */
export type SpendPreview = {
  kind: SpendKind
  amountZat: number
  gasZat: number
  seats: ['bidder', 'bidder']
  threshold: 2
  bidderShares: 2
  cosignerShares: 1
  legs: Leg[]
  statementId: string
  rail: 'shielded'
}

export type AuctionResult =
  | { ok: true; auction: AuctionView }
  | { ok: false; error: string; preview?: SpendPreview; auction?: AuctionView }

export type AuctionList =
  | { ok: true; auctions: AuctionView[] }
  | { ok: false; error: string }
