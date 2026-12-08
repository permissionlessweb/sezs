/**
 * Typed client for the auction book. Spend routes return `chain_unavailable`
 * until zafu frostd can build the PCZT. This module does not invent a signature.
 */
import { apiUrl } from '../api/base'
import type { AuctionList, AuctionResult, AuctionView, Phase, SpendPreview } from './types'

const HEX64 = /^[0-9a-f]{64}$/i

export const isArtistKeyId = (s: string): boolean => HEX64.test(s.trim())

const str = (v: unknown): string | null => (typeof v === 'string' ? v : null)
const num = (v: unknown): number | null => (typeof v === 'number' && Number.isFinite(v) ? v : null)

const phaseOf = (v: unknown): Phase | null => {
  if (!v || typeof v !== 'object') return null
  const o = v as Record<string, unknown>
  const kind = str(o.kind)
  if (kind === 'creating') return { kind }
  if (kind === 'open') return { kind }
  if (kind === 'bidding') return { kind }
  if (kind === 'closed') return { kind }
  if (kind === 'failed') return { kind }
  if (kind === 'settled') {
    const winner = str(o.winner)
    return winner === null ? null : { kind, winner }
  }
  if (kind === 'winnerChosen') {
    const winner = str(o.winner)
    const payout = str(o.payout)
    const refunds = o.refunds
    if (winner === null || !refunds || typeof refunds !== 'object') return null
    if (payout !== 'notApproved' && payout !== 'transferApproved' && payout !== 'paid') return null
    const r = refunds as Record<string, unknown>
    if (!Array.isArray(r.pending) || !Array.isArray(r.done)) return null
    if (!r.pending.every((x) => typeof x === 'string') || !r.done.every((x) => typeof x === 'string')) return null
    const untilHeight = num(o.untilHeight)
    if (untilHeight === null || !Array.isArray(o.skipped) || !o.skipped.every((x) => typeof x === 'string')) return null
    return {
      kind,
      winner,
      payout,
      refunds: { pending: r.pending as string[], done: r.done as string[] },
      untilHeight,
      skipped: o.skipped as string[],
    }
  }
  return null
}

export const auctionOf = (v: unknown): AuctionView | null => {
  if (!v || typeof v !== 'object') return null
  const o = v as Record<string, unknown>
  const id = str(o.id)
  const eventId = str(o.eventId)
  const artistParticipantId = str(o.artistParticipantId)
  const closeHeight = num(o.closeHeight)
  const height = num(o.height)
  const phase = phaseOf(o.phase)
  const custody = o.custody
  const windowLen = num(o.windowLen)
  const engineFeeZat = num(o.engineFeeZat)
  if (!id || eventId === null || !artistParticipantId || closeHeight === null || height === null || !phase) return null
  if (windowLen === null || engineFeeZat === null || !Array.isArray(o.absent)) return null
  if (!o.absent.every((x) => typeof x === 'string')) return null
  if (typeof o.registered !== 'boolean' || typeof o.paidAmount !== 'number') return null
  if (!custody || typeof custody !== 'object') return null
  const c = custody as Record<string, unknown>
  if (c.shares !== 'not-stored' || c.signer !== 'zafu-frostd' || c.chain !== 'unavailable') return null
  return {
    id,
    eventId,
    artistParticipantId,
    closeHeight,
    windowLen,
    engineFeeZat,
    height,
    absent: o.absent as string[],
    phase,
    registered: o.registered,
    paidAmount: o.paidAmount,
    refundPaid: recordOfNumbers(o.refundPaid),
    bids: Array.isArray(o.bids) ? o.bids.filter(isBid) : [],
    notes: Array.isArray(o.notes) ? o.notes.filter(isNote) : [],
    inner: innerOf(o.inner),
    outers: outersOf(o.outers),
    uncountedDone: stringsOf(o.uncountedDone),
    custody: { shares: 'not-stored', signer: 'zafu-frostd', chain: 'unavailable' },
  }
}

const recordOfNumbers = (v: unknown): Record<string, number> => {
  if (!v || typeof v !== 'object' || Array.isArray(v)) return {}
  const out: Record<string, number> = {}
  for (const [k, n] of Object.entries(v as Record<string, unknown>)) {
    if (typeof n === 'number') out[k] = n
  }
  return out
}

const isBid = (v: unknown): v is AuctionView['bids'][number] => {
  if (!v || typeof v !== 'object') return false
  const o = v as Record<string, unknown>
  return typeof o.bidderTag === 'string' && typeof o.countedZat === 'number' && typeof o.notes === 'number' && typeof o.refundDueZat === 'number'
}

const isNote = (v: unknown): v is AuctionView['notes'][number] => {
  if (!v || typeof v !== 'object') return false
  const o = v as Record<string, unknown>
  return (
    typeof o.txid === 'string' &&
    typeof o.bidder === 'string' &&
    typeof o.zat === 'number' &&
    typeof o.height === 'number' &&
    (o.class === 'counted' || o.class === 'dust' || o.class === 'badMemo' || o.class === 'late')
  )
}

const innerOf = (v: unknown): AuctionView['inner'] => {
  if (v == null) return null
  if (!v || typeof v !== 'object') return null
  const o = v as Record<string, unknown>
  if (
    typeof o.artistKeyId !== 'string' ||
    typeof o.backendInnerSeat !== 'string' ||
    typeof o.nestedPositionId !== 'string' ||
    typeof o.sessionId !== 'string'
  ) {
    return null
  }
  return {
    artistKeyId: o.artistKeyId,
    backendInnerSeat: o.backendInnerSeat,
    nestedPositionId: o.nestedPositionId,
    sessionId: o.sessionId,
  }
}

const isOuter = (v: unknown): v is AuctionView['outers'][string] => {
  if (!v || typeof v !== 'object') return false
  const o = v as Record<string, unknown>
  return typeof o.bidderSeat === 'string' && typeof o.sessionId === 'string'
}

const outersOf = (v: unknown): AuctionView['outers'] => {
  if (!v || typeof v !== 'object' || Array.isArray(v)) return {}
  const out: AuctionView['outers'] = {}
  for (const [tag, raw] of Object.entries(v as Record<string, unknown>)) {
    if (isOuter(raw)) out[tag] = raw
  }
  return out
}

const stringsOf = (v: unknown): string[] =>
  Array.isArray(v) ? v.filter((s): s is string => typeof s === 'string') : []

const previewOf = (v: unknown): SpendPreview | undefined => {
  if (!v || typeof v !== 'object') return undefined
  const o = v as Record<string, unknown>
  if (o.kind !== 'countedRefund' && o.kind !== 'uncountedRefund' && o.kind !== 'artistPayment') return undefined
  if (typeof o.amountZat !== 'number' || typeof o.gasZat !== 'number') return undefined
  if (o.rail !== 'shielded') return undefined
  if (typeof o.statementId !== 'string') return undefined
  if (o.threshold !== 2 || o.bidderShares !== 2 || o.cosignerShares !== 1) return undefined
  if (!Array.isArray(o.seats) || o.seats.length !== 2 || o.seats[0] !== 'bidder' || o.seats[1] !== 'bidder') return undefined
  if (!Array.isArray(o.legs) || !o.legs.every(isLeg)) return undefined
  const seats: ['bidder', 'bidder'] = ['bidder', 'bidder']
  return {
    kind: o.kind,
    amountZat: o.amountZat,
    gasZat: o.gasZat,
    seats,
    threshold: 2,
    bidderShares: 2,
    cosignerShares: 1,
    legs: o.legs,
    statementId: o.statementId,
    rail: 'shielded',
  }
}

const isLeg = (v: unknown): v is SpendPreview['legs'][number] => {
  if (!v || typeof v !== 'object') return false
  const o = v as Record<string, unknown>
  return (o.role === 'artist' || o.role === 'engine') && typeof o.amountZat === 'number'
}

const post = async (path: string, body: unknown): Promise<AuctionResult> => {
  const res = await fetch(apiUrl(path), {
    method: 'POST',
    credentials: 'include',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(body),
  })
  const data: unknown = await res.json()
  if (!data || typeof data !== 'object') return { ok: false, error: 'bad_response' }
  const o = data as Record<string, unknown>
  const auction = auctionOf(o.auction)
  const preview = o.preview === undefined ? undefined : previewOf(o.preview)
  if (o.preview !== undefined && preview === undefined) {
    return { ok: false, error: 'bad_preview', auction: auction || undefined }
  }
  if (o.ok === true && auction) return { ok: true, auction }
  return {
    ok: false,
    error: typeof o.error === 'string' ? o.error : 'refused',
    preview,
    auction: auction || undefined,
  }
}

export const listAuctions = async (): Promise<AuctionList> => {
  const res = await fetch(apiUrl('/sezs/auctions'), { credentials: 'include' })
  const data: unknown = await res.json()
  if (!data || typeof data !== 'object') return { ok: false, error: 'bad_response' }
  const o = data as Record<string, unknown>
  if (o.ok !== true || !Array.isArray(o.auctions)) {
    return { ok: false, error: typeof o.error === 'string' ? o.error : 'refused' }
  }
  return { ok: true, auctions: o.auctions.map(auctionOf).filter((a): a is AuctionView => a !== null) }
}

export const createAuction = (
  eventId: string,
  artistParticipantId: string,
  closeHeight: number,
  windowLen: number,
  engineFeeZat: number,
) => post('/sezs/auctions', { eventId, artistParticipantId, closeHeight, windowLen, engineFeeZat })

export const recordArtistKey = (id: string, artistKeyId: string) =>
  post(`/sezs/auctions/${id}/artist-key`, { artistKeyId })

export const openAuction = (id: string) => post(`/sezs/auctions/${id}/open`, {})

export const recordHeight = (id: string, height: number) => post(`/sezs/auctions/${id}/tick`, { height })

export const closeAuction = (id: string) => post(`/sezs/auctions/${id}/close`, {})

export const chooseWinner = (id: string) => post(`/sezs/auctions/${id}/choose`, {})

export const authorizeBidder = (id: string) => post(`/sezs/auctions/${id}/authorize`, {})

export const markAbsent = (id: string, bidderTag: string) =>
  post(`/sezs/auctions/${id}/leave`, { bidderTag })

export const lapseWindow = (id: string) => post(`/sezs/auctions/${id}/lapse`, {})

export const payArtist = (id: string) => post(`/sezs/auctions/${id}/pay`, {})

export const refundBidder = (id: string, bidderTag: string) =>
  post(`/sezs/auctions/${id}/refund`, { bidderTag })

export const refundNote = (id: string, txid: string) =>
  post(`/sezs/auctions/${id}/refund-note`, { txid })
