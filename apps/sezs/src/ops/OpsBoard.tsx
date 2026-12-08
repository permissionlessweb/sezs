import { useEffect, useState } from 'react'

import { apiUrl } from '../api/base'
import { listAuctions } from '../auction/client'
import type { AuctionList, AuctionView } from '../auction/types'
import { Movement } from '../ui/primitives'
import {
  type AuthWatch,
  type ChainWatch,
  type Lane,
  LANES,
  NOTE_CLASSES,
  bidderSessions,
  uncountedOpen,
  authWatch,
  chainWatch,
  clip,
  countLanes,
  payoutLine,
  phaseTitle,
  tallyNotes,
} from './board'
import { type PayrollRead, countOtps, parsePayroll } from './payroll'

const loadBook = async (): Promise<AuctionList> => {
  try {
    return await listAuctions()
  } catch {
    return { ok: false, error: 'The event backend could not be reached.' }
  }
}

const loadPayroll = async (): Promise<PayrollRead> => {
  try {
    const res = await fetch(apiUrl('/sezs/payroll/state'), { credentials: 'include', cache: 'no-store' })
    return parsePayroll(await res.json())
  } catch {
    return { ok: false, error: 'The payroll desk could not be reached.' }
  }
}

const chainLine = (watch: ChainWatch): string =>
  watch.kind === 'unavailable' ? 'Chain spend is unavailable.' : `Chain reports ${watch.chain}. This board does not treat that as a broadcast.`

const authLine = (watch: AuthWatch): string => {
  switch (watch.kind) {
    case 'held':
      return 'Pay and refund stay off until a winner is chosen.'
    case 'noPayout':
      return 'No artist payment. The book does not name a winner.'
    case 'winner':
      return `${payoutLine(watch.payout)} Refunds pending ${watch.pending}, done ${watch.done}.`
    case 'settled':
      return `Settled. Winner ${clip(watch.winner)}.`
  }
}

const AuthDetail = ({ row }: { row: AuctionView }) => {
  const auth = authWatch(row)
  const notes = tallyNotes(row)
  const sessions = bidderSessions(row)
  const open = uncountedOpen(row)
  return (
    <>
      <p className="fine">{authLine(auth)}</p>
      <p className="fine">{chainLine(chainWatch(row))}</p>
      <p className="fine">
        {sessions} bidder session{sessions === 1 ? '' : 's'}. {open} uncounted note{open === 1 ? '' : 's'} still open.
      </p>
      {auth.kind === 'winner' ? <p className="mono fine">Winner {clip(auth.winner, 12)}</p> : null}
      <table className="payroll-table">
        <thead>
          <tr>
            <th>Notes</th>
            <th>Count</th>
          </tr>
        </thead>
        <tbody>
          {NOTE_CLASSES.map((name) => (
            <tr key={name}>
              <td>{name}</td>
              <td className="mono">{notes[name]}</td>
            </tr>
          ))}
        </tbody>
      </table>
      {row.bids.length ? (
        <table className="payroll-table">
          <thead>
            <tr>
              <th>Bidder</th>
              <th>Counted</th>
              <th>Refund due</th>
            </tr>
          </thead>
          <tbody>
            {row.bids.map((bid) => (
              <tr key={bid.bidderTag}>
                <td className="mono">{clip(bid.bidderTag, 12)}</td>
                <td className="mono">{bid.countedZat}</td>
                <td className="mono">{bid.refundDueZat}</td>
              </tr>
            ))}
          </tbody>
        </table>
      ) : (
        <p className="fine">No counted bids.</p>
      )}
    </>
  )
}

export const OpsBoard = () => {
  const [book, setBook] = useState<AuctionList | null>(null)
  const [payroll, setPayroll] = useState<PayrollRead | null>(null)
  const [lane, setLane] = useState<Lane | 'all'>('all')
  const [selected, setSelected] = useState('')

  const refresh = () => {
    void loadBook().then((next) => {
      setBook(next)
      if (next.ok) {
        setSelected((cur) => (next.auctions.some((row) => row.id === cur) ? cur : next.auctions[0]?.id || ''))
      }
    })
    void loadPayroll().then(setPayroll)
  }

  useEffect(() => {
    refresh()
    const timer = setInterval(refresh, 15000)
    return () => clearInterval(timer)
  }, [])

  const rows = book?.ok ? book.auctions : []
  const lanes = countLanes(rows)
  const visible = lane === 'all' ? rows : rows.filter((row) => row.phase.kind === lane)
  const current = rows.find((row) => row.id === selected) || null
  const otps = payroll?.ok ? countOtps(payroll.desk.invites) : null
  const bookError = book && !book.ok ? (book.error === 'not_coordinator' ? 'Only a coordinator can read the book.' : book.error) : ''
  const payrollError = payroll && !payroll.ok ? (payroll.error === 'not_coordinator' ? 'Only a coordinator can read payroll.' : payroll.error) : ''

  return (
    <div className="admin-stack" data-ops="board">
      <Movement n={1} title="Lifecycle" lede="Read-only. The Auctions tab is where a coordinator steps the book." align="left">
        <div className="admin-badges ops-lanes" role="toolbar" aria-label="Auction phases">
          <button className={lane === 'all' ? 'pix-btn' : 'pix-btn ghost'} type="button" onClick={() => setLane('all')}>
            All {rows.length}
          </button>
          {LANES.map((name) => (
            <button key={name} className={lane === name ? 'pix-btn' : 'pix-btn ghost'} type="button" onClick={() => setLane(name)}>
              {name} {lanes[name]}
            </button>
          ))}
          <button className="pix-btn ghost" type="button" onClick={refresh}>
            Refresh
          </button>
        </div>
        {book === null ? <p className="fine">Reading the book.</p> : null}
        {bookError ? <p className="honest">{bookError}</p> : null}
        {book?.ok ? (
          <table className="payroll-table">
            <thead>
              <tr>
                <th>Auction</th>
                <th>Event</th>
                <th>Phase</th>
                <th>Height</th>
                <th>Chain</th>
              </tr>
            </thead>
            <tbody>
              {visible.map((row) => (
                <tr key={row.id} data-selected={row.id === selected ? '1' : undefined} onClick={() => setSelected(row.id)}>
                  <td className="mono">{clip(row.id)}</td>
                  <td>{row.eventId}</td>
                  <td>{phaseTitle(row)}</td>
                  <td className="mono">
                    {row.height}/{row.closeHeight}
                  </td>
                  <td>{chainWatch(row).kind === 'unavailable' ? 'unavailable' : 'reported'}</td>
                </tr>
              ))}
            </tbody>
          </table>
        ) : null}
        {book?.ok && !visible.length ? <p className="fine">Nothing in this lane.</p> : null}
      </Movement>

      {current ? (
        <Movement n={2} title="Authorization" lede="Seat ids stay on the server response. This page does not ask for a shard." align="left">
          <AuthDetail row={current} />
        </Movement>
      ) : null}

      <Movement n={3} title="Payroll" lede="One-time keys are issued on Participants. Redeemed means the invite status is registered." align="left">
        {payroll === null ? <p className="fine">Reading payroll.</p> : null}
        {payrollError ? <p className="honest">{payrollError}</p> : null}
        {otps ? (
          <div className="admin-badges ops-lanes" aria-label="One-time keys">
            <span className="admin-badge">Artist unused {otps.artistUnused}</span>
            <span className="admin-badge ok">Artist redeemed {otps.artistRedeemed}</span>
            {otps.artistUnknown ? <span className="admin-badge bad">Artist unknown {otps.artistUnknown}</span> : null}
            <span className="admin-badge">Other unused {otps.otherUnused}</span>
            <span className="admin-badge">Other redeemed {otps.otherRedeemed}</span>
          </div>
        ) : null}
        {payroll && payroll.ok && payroll.desk.batches.length ? (
          <table className="payroll-table">
            <thead>
              <tr>
                <th>Batch</th>
                <th>Step</th>
                <th>Items</th>
                <th>Execution</th>
              </tr>
            </thead>
            <tbody>
              {payroll.desk.batches.map((batch) => (
                <tr key={batch.id}>
                  <td className="mono">{clip(batch.id)}</td>
                  <td>{batch.step}</td>
                  <td className="mono">{batch.items}</td>
                  <td>{batch.execution || 'none'}</td>
                </tr>
              ))}
            </tbody>
          </table>
        ) : null}
        {payroll && payroll.ok && !payroll.desk.batches.length ? <p className="fine">No payout batches.</p> : null}
      </Movement>
    </div>
  )
}
