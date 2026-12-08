import { FormEvent, useEffect, useState } from 'react'

import { Movement } from '../ui/primitives'
import {
  authorizeBidder,
  chooseWinner,
  closeAuction,
  createAuction,
  isArtistKeyId,
  lapseWindow,
  listAuctions,
  markAbsent,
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
  if (p.kind === 'winnerChosen') return `offered · ${p.payout} · until ${p.untilHeight}`
  if (p.kind === 'settled') return `settled · ${p.winner.slice(0, 8)}`
  return p.kind
}

const say = (r: AuctionResult): string => {
  if (r.ok) return `Book updated. Phase ${phaseLabel(r.auction)}.`
  if (r.error === 'chain_unavailable' && r.preview) {
    const a = r.preview
    const legs = a.legs.map((leg) => `${leg.role} ${leg.amountZat}`).join(', ') || 'no legs'
    return `Chain spend refused. Preview ${a.kind} of ${a.amountZat} zat (gas ${a.gasZat}) on the ${a.rail} rail. Policy numbers: two bidder seats, threshold ${a.threshold}. This page did not check shares. Legs: ${legs}. Statement ${a.statementId.slice(0, 12)}. This is not a signature.`
  }
  if (r.error === 'no_bidder_key') {
    return 'This note has no bidder key. It stays on the book and is not refunded.'
  }
  return r.error
}

export const AuctionDesk = ({ eventId }: { eventId?: string }) => {
  const [rows, setRows] = useState<AuctionView[]>([])
  const [selected, setSelected] = useState<string>('')
  const [note, setNote] = useState('Policy numbers are two bidder seats and threshold 2. This page does not check shares and does not collect a signature.')
  const [busy, setBusy] = useState(false)
  const [artist, setArtist] = useState('')
  const [closeHeight, setCloseHeight] = useState('10')
  const [windowLen, setWindowLen] = useState('2')
  const [engineFee, setEngineFee] = useState('')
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
    const window = Number(windowLen)
    const fee = engineFee.trim() === '' ? 0 : Number(engineFee)
    if (!eventField.trim() || !artist.trim() || !Number.isInteger(close) || close <= 0) {
      setNote('Need an event, an artist participant id, and a close height.')
      return
    }
    if (!Number.isInteger(window) || window <= 0) {
      setNote('Window length is a positive number of heights.')
      return
    }
    if (!Number.isInteger(fee) || fee < 0) {
      setNote('Engine fee is a non-negative zat amount, or empty while the rate is unset.')
      return
    }
    void run(() => createAuction(eventField.trim(), artist.trim(), close, window, fee))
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

  const bidders = current?.bids || []

  return (
    <div className="admin-stack">
      <Movement n={1} title="New auction" lede="The recorded policy is two bidder shares and one co-signer share. This page does not check shares and does not move the deposit. After a bid is offered, the book flag is set before the window height. If the balance is marked absent or the window lapses, the book offers the next present bid." align="left">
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
          <label className="fine">
            Window (heights)
            <input className="field" value={windowLen} onChange={(e) => setWindowLen(e.target.value)} inputMode="numeric" name="windowLen" />
          </label>
          <label className="fine">
            Engine fee (zat, optional)
            <input className="field" value={engineFee} onChange={(e) => setEngineFee(e.target.value)} inputMode="numeric" name="engineFeeZat" />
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
            Recorded policy: two bidder shares, one co-signer share. This page did not check shares. Custody {current.custody.shares}, signer {current.custody.signer}, chain {current.custody.chain}.
            {current.absent.length ? ` Absent ${current.absent.length}.` : ''}
            {current.inner ? ` Nested position ${current.inner.nestedPositionId.slice(0, 12)}…` : ' Artist key not recorded.'}
          </p>
        ) : null}
      </Movement>

      {current ? (
        <Movement n={3} title="Settle" lede="The offered bidder sets the book flag inside the window. Pay and refund stop at the chain. A preview is not a signature, and the admin route does not set the flag." align="left">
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
            <button className="pix-btn ghost" type="button" disabled={busy} onClick={() => void run(() => authorizeBidder(current.id))}>Authorize</button>
            <button className="pix-btn ghost" type="button" disabled={busy} onClick={() => void run(() => lapseWindow(current.id))}>Lapse</button>
          </div>
          {current.phase.kind === 'winnerChosen' ? (
            <div className="row" style={{ display: 'flex', gap: '0.75rem', flexWrap: 'wrap' }}>
              <button className="pix-btn" type="button" disabled={busy} onClick={() => void run(() => payArtist(current.id))}>
                Pay artist
              </button>
              <label className="fine">
                Bidder
                <select className="field" value={bidder} onChange={(e) => setBidder(e.target.value)}>
                  <option value="">Select</option>
                  {bidders.map((b) => (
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
              <button
                className="pix-btn ghost"
                type="button"
                disabled={busy || !bidder}
                onClick={() => void run(() => markAbsent(current.id, bidder))}
              >
                Mark absent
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
