import { fromHex, type TicketRecord } from '../ticket'
import { encodeGuestQr, parseGuestQr } from '../ticket/v2/guest-qr.mjs'

/** Compact door QR for a stored ticket (sezs3), falling back to its saved QR. */
export const compactQrOf = (t: TicketRecord): string => {
  try {
    if (t.qr && parseGuestQr(t.qr).ok && String(t.qr).startsWith('sezs3')) return t.qr
    return encodeGuestQr({ secret: fromHex(t.secretHex), sku: t.sku, eventId: t.eventId })
  } catch {
    return t.qr
  }
}

export const ticketShortId = (t: TicketRecord) => (t.commitmentHex || '').slice(0, 8)

export const ticketStatusOf = (t: TicketRecord): 'unused' | 'consumed' | 'transferred' | 'refunded' =>
  t.status === 'consumed' || t.status === 'transferred' || t.status === 'refunded' ? t.status : 'unused'
