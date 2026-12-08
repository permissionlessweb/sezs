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

/** Key 2's session. The record key in `outers` is the bidder tag. */
export type OuterSession = {
  bidderSeat: string
  sessionId: string
}

export type Custody = {
  shares: 'not-stored'
  signer: 'zafu-frostd'
  chain: string
}

export type AuctionView = {
  id: string
  eventId: string
  artistParticipantId: string
  closeHeight: number
  height: number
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

/** A preview of the statement. Not a signature and not a broadcast. */
export type SpendAuth = {
  kind: SpendKind
  amountZat: number
  gasZat: number
  seats: string[]
  statementId: string
  rail: 'shielded' | 'transparent'
}

export type AuctionResult =
  | { ok: true; auction: AuctionView }
  | { ok: false; error: string; preview?: SpendAuth; auction?: AuctionView }

export type AuctionList =
  | { ok: true; auctions: AuctionView[] }
  | { ok: false; error: string }
