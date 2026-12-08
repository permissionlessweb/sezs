import Link from 'next/link'
import { useState } from 'react'

import { RevealTicketQr } from '../../event/RevealTicketQr'
import { compactQrOf, ticketShortId, ticketStatusOf } from '../../event/ticketQr'
import type { TicketRecord } from '../../ticket'
import { PixelDonut, PixSeg } from '../../ui/PixelDonut'
import { Glyph } from './Glyph'

const TONE = { unused: 'lit', consumed: 'pale', transferred: 'line', refunded: 'dither' } as const

/** Tickets held in this browser, ready to show at the door. Same store as /ticket. */
export const TicketsTab = ({
  tickets,
  eventId,
  eventName,
}: {
  tickets: TicketRecord[]
  eventId?: string
  eventName?: string
}) => {
  const [open, setOpen] = useState<string | null>(null)
  const label = (id: string) => (id && eventId && id === eventId && eventName ? eventName : id)
  const counts = { unused: 0, consumed: 0, transferred: 0, refunded: 0 }
  for (const t of tickets) counts[ticketStatusOf(t)] += 1
  const n = tickets.length
  const segs: PixSeg[] = n
    ? (Object.keys(counts) as (keyof typeof counts)[])
        .filter((k) => counts[k])
        .map((k) => ({ value: counts[k] / n, tone: TONE[k] }))
    : [{ value: 1, tone: 'dither' }]
  const active = tickets.find((t) => t.commitmentHex === open) || null

  return (
    <div className="tab-tickets" data-ticket-count={n}>
      <div className="tab-hero">
        <PixelDonut
          G={44}
          rings={[{ segs }]}
          label={`${counts.unused} ready, ${counts.consumed} used, ${counts.transferred} sent, ${counts.refunded} refunded`}
          center={String(counts.unused)}
          sub={n ? 'ready' : 'none'}
        />
        <ul className="tab-legend">
          <li className="is-lit">
            <i /> {counts.unused} ready
          </li>
          <li className="is-pale">
            <i /> {counts.consumed} used
          </li>
          <li className="is-line">
            <i /> {counts.transferred} sent
          </li>
          <li className="is-dither">
            <i /> {counts.refunded} refunded
          </li>
        </ul>
      </div>
      {n ? (
        <ul className="tick-list">
          {tickets.map((t) => {
            const st = ticketStatusOf(t)
            const on = open === t.commitmentHex
            return (
              <li key={t.commitmentHex} className={on ? 'is-open' : ''}>
                <button
                  type="button"
                  className={'tick-row is-' + st}
                  aria-expanded={on}
                  onClick={() => setOpen(on ? null : t.commitmentHex)}
                >
                  <i className="tick-dot" aria-hidden="true" />
                  <span className="tick-ev">{label(t.eventId)}</span>
                  <span className="tick-sku">{t.sku}</span>
                  <span className="tick-id mono">{ticketShortId(t)}</span>
                </button>
                {on && active ? (
                  <div className="tick-qr">
                    {st === 'unused' ? (
                      <RevealTicketQr value={compactQrOf(active)} label={ticketShortId(active)} />
                    ) : (
                      <span className="acct-chip">{st}</span>
                    )}
                  </div>
                ) : null}
              </li>
            )
          })}
        </ul>
      ) : null}
      <p className="tab-links">
        <Link className="pix-link" href="/tickets">
          <Glyph name="ticket" size={14} /> {n ? 'Get more' : 'Get tickets'}
        </Link>
        {n ? (
          <Link className="pix-link" href="/ticket">
            <Glyph name="arrow" size={14} /> All tickets
          </Link>
        ) : null}
      </p>
    </div>
  )
}
