import { FormEvent, useEffect, useState } from 'react'

import { Movement } from '../ui/primitives'
import {
  approveTransfer,
  chooseWinner,
  closeAuction,
  createAuction,
  isArtistKeyId,
  listAuctions,
  openAuction,
  payArtist,
  recordArtistKey,
  recordHeight,
  refundBidder,
  refundNote,
} from './client'
import type { AuctionResult, AuctionView } from './types'

const phaseLabel = (a: AuctionView): string => {
  const p = a.phase
  if (p.kind === 'winnerChosen') return `winner chosen · payout ${p.payout}`
  if (p.kind === 'settled') return `settled · ${p.winner.slice(0, 8)}`
  return p.kind
}

const say = (r: AuctionResult): string => {
  if (r.ok) return `Book updated. Phase ${phaseLabel(r.auction)}.`
  if (r.error === 'chain_unavailable' && r.preview) {
    const a = r.preview
    return `Chain spend refused. Preview ${a.kind} of ${a.amountZat} zat (gas ${a.gasZat}) on the ${a.rail} rail. Seats ${a.seats.join(' + ')}. Statement ${a.statementId.slice(0, 12)}. This is not a signature.`
  }
  if (r.error === 'no_bidder_key') {
    return 'This note has no bidder key. It stays on the book and is not refunded.'
  }
  return r.error
}

export const AuctionDesk = ({ eventId }: { eventId?: string }) => {
  const [rows, setRows] = useState<AuctionView[]>([])
  const [selected, setSelected] = useState<string>('')
  const [note, setNote] = useState('Key 1 is the artist and the runtime. Key 2 is the bidder. This page does not collect either signature.')
  const [busy, setBusy] = useState(false)
  const [artist, setArtist] = useState('')
  const [closeHeight, setCloseHeight] = useState('10')
  const [eventField, setEventField] = useState(eventId || '')
  const [keyId, setKeyId] = useState('')
  const [height, setHeight] = useState('10')
  const [bidder, setBidder] = useState('')

  useEffect(() => {
    if (eventId) setEventField((cur) => cur || eventId)
  }, [eventId])

  const current = rows.find((a) => a.id === selected) || null

  const load = async () => {
    const d = await listAuctions()
    if (!d.ok) {
      setNote(d.error === 'not_coordinator' ? 'Only a coordinator can open Auctions.' : d.error)
      setRows([])
      return
    }
    setRows(d.auctions)
    setSelected((cur) => cur || d.auctions[0]?.id || '')
  }

  useEffect(() => {
    void load()
  }, [])

  const apply = (r: AuctionResult) => {
    setNote(say(r))
    if (r.auction) {
      setRows((prev) => {
        const rest = prev.filter((a) => a.id !== r.auction!.id)
        return [r.auction!, ...rest]
      })
      setSelected(r.auction.id)
    }
  }

  const run = async (fn: () => Promise<AuctionResult>) => {
    setBusy(true)
    try {
      apply(await fn())
      await load()
    } catch {
      setNote('The event backend could not be reached.')
    } finally {
      setBusy(false)
    }
  }

  const onCreate = (e: FormEvent) => {
    e.preventDefault()
    const close = Number(closeHeight)
    if (!eventField.trim() || !artist.trim() || !Number.isFinite(close) || close <= 0) {
      setNote('Need an event, an artist participant id, and a close height.')
      return
    }
    void run(() => createAuction(eventField.trim(), artist.trim(), close))
  }

  const onKey = (e: FormEvent) => {
    e.preventDefault()
    if (!current) return
    if (!isArtistKeyId(keyId)) {
      setNote('The artist key id is the 64-hex public id, generated once for this auction.')
      return
    }
    void run(() => recordArtistKey(current.id, keyId.trim()))
  }

  const losers = current?.bids.filter((b) => {
    const p = current.phase
    return p.kind !== 'winnerChosen' || b.bidderTag !== p.winner
  }) || []

  return (
    <div className="admin-stack">
      <Movement n={1} title="New auction" lede="One artist key for the auction. Each bidder is key 2. The artist or the runtime offline freezes every unsigned spend. A bidder offline freezes only their own notes, and the winner can freeze the artist's payment." align="left">
        <form className="inline-form" onSubmit={onCreate}>
          <label className="fine">
            Event
            <input className="field" value={eventField} onChange={(e) => setEventField(e.target.value)} name="eventId" />
          </label>
          <label className="fine">
            Artist participant
            <input className="field" value={artist} onChange={(e) => setArtist(e.target.value)} name="artistParticipantId" />
          </label>
          <label className="fine">
            Close height
            <input className="field" value={closeHeight} onChange={(e) => setCloseHeight(e.target.value)} inputMode="numeric" name="closeHeight" />
          </label>
          <button className="pix-btn" type="submit" disabled={busy}>Create</button>
        </form>
      </Movement>

      <Movement n={2} title="Book" lede="Shares stay in zafu. This page never asks for a shard." align="left">
        <table className="payroll-table">
          <thead>
            <tr>
              <th>Auction</th>
              <th>Event</th>
              <th>Phase</th>
              <th>Height</th>
            </tr>
          </thead>
          <tbody>
            {rows.map((a) => (
              <tr key={a.id} onClick={() => setSelected(a.id)} data-selected={a.id === selected ? '1' : undefined}>
                <td className="mono">{a.id.slice(0, 8)}</td>
                <td>{a.eventId}</td>
                <td>{phaseLabel(a)}</td>
                <td className="mono">{a.height}/{a.closeHeight}</td>
              </tr>
            ))}
          </tbody>
        </table>
        {!rows.length ? <p className="fine">No auctions yet.</p> : null}
        {current ? (
          <p className="fine">
            Custody {current.custody.shares}, signer {current.custody.signer}, chain {current.custody.chain}.
            {current.inner ? ` Nested position ${current.inner.nestedPositionId.slice(0, 12)}…` : ' Artist key not recorded.'}
          </p>
        ) : null}
      </Movement>

      {current ? (
        <Movement n={3} title="Settle" lede="Pay the winner and refund the others are separate statements. Both stop at the chain. A preview is not a signature." align="left">
          <form className="inline-form" onSubmit={onKey}>
            <label className="fine">
              Artist key id
              <input className="field" value={keyId} onChange={(e) => setKeyId(e.target.value)} spellCheck={false} autoComplete="off" name="artistKeyId" />
            </label>
            <button className="pix-btn" type="submit" disabled={busy}>Record key</button>
          </form>
          <div className="row" style={{ display: 'flex', gap: '0.75rem', flexWrap: 'wrap' }}>
            <button className="pix-btn ghost" type="button" disabled={busy} onClick={() => void run(() => openAuction(current.id))}>Open</button>
            <label className="fine">
              Chain height
              <input className="field" value={height} onChange={(e) => setHeight(e.target.value)} inputMode="numeric" />
            </label>
            <button
              className="pix-btn ghost"
              type="button"
              disabled={busy}
              onClick={() => void run(() => recordHeight(current.id, Number(height)))}
            >
              Record height
            </button>
            <button className="pix-btn ghost" type="button" disabled={busy} onClick={() => void run(() => closeAuction(current.id))}>Close</button>
            <button className="pix-btn ghost" type="button" disabled={busy} onClick={() => void run(() => chooseWinner(current.id))}>Choose</button>
            <button className="pix-btn ghost" type="button" disabled={busy} onClick={() => void run(() => approveTransfer(current.id))}>Approve transfer</button>
          </div>
          {current.phase.kind === 'winnerChosen' ? (
            <div className="row" style={{ display: 'flex', gap: '0.75rem', flexWrap: 'wrap' }}>
              <button className="pix-btn" type="button" disabled={busy} onClick={() => void run(() => payArtist(current.id))}>
                Pay artist
              </button>
              <label className="fine">
                Losing bidder
                <select className="field" value={bidder} onChange={(e) => setBidder(e.target.value)}>
                  <option value="">Select</option>
                  {losers.map((b) => (
                    <option key={b.bidderTag} value={b.bidderTag}>
                      {b.bidderTag.slice(0, 8)} · refund {b.refundDueZat}
                    </option>
                  ))}
                </select>
              </label>
              <button
                className="pix-btn ghost"
                type="button"
                disabled={busy || !bidder}
                onClick={() => void run(() => refundBidder(current.id, bidder))}
              >
                Refund loser
              </button>
            </div>
          ) : null}
          {current.notes.some((n) => n.class !== 'counted') ? (
            <table className="payroll-table">
              <thead>
                <tr>
                  <th>Uncounted note</th>
                  <th>Class</th>
                  <th>Zat</th>
                  <th></th>
                </tr>
              </thead>
              <tbody>
                {current.notes.filter((n) => n.class !== 'counted').map((n) => (
                  <tr key={n.txid}>
                    <td className="mono">{n.txid.slice(0, 12)}</td>
                    <td>{n.class}</td>
                    <td className="mono">{n.zat}</td>
                    <td>
                      <button
                        className="pix-btn ghost"
                        type="button"
                        disabled={busy || current.uncountedDone.includes(n.txid)}
                        onClick={() => void run(() => refundNote(current.id, n.txid))}
                      >
                        Refund note
                      </button>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          ) : null}
          {current.bids.length ? (
            <table className="payroll-table">
              <thead>
                <tr>
                  <th>Bidder</th>
                  <th>Counted</th>
                  <th>Refund due</th>
                </tr>
              </thead>
              <tbody>
                {current.bids.map((b) => (
                  <tr key={b.bidderTag}>
                    <td className="mono">{b.bidderTag.slice(0, 12)}</td>
                    <td className="mono">{b.countedZat}</td>
                    <td className="mono">{b.refundDueZat}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          ) : (
            <p className="fine">No counted bids yet. The watcher posts notes; this desk does not paste them.</p>
          )}
        </Movement>
      ) : null}
      <p className="honest">{note}</p>
    </div>
  )
}
