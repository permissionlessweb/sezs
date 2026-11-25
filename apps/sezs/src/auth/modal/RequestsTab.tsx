import Link from 'next/link'

import { requestsError } from '../../frost/payrollRequests.mjs'
import { canManagePayroll } from '../roles.mjs'
import { AuthSession, signInComplete } from '../types'
import { Locked } from './ArtistTab'
import { Glyph } from './Glyph'
import { RequestsState } from './usePayrollRequests'

const ago = (ms: number) => {
  if (!ms) return ''
  const m = Math.max(0, Math.round((Date.now() - ms) / 60000))
  if (m < 60) return `${m}m`
  const h = Math.round(m / 60)
  return h < 48 ? `${h}h` : `${Math.round(h / 24)}d`
}

/**
 * Payment verification requests: payroll batches waiting for the FROST
 * signers (or for execution once signed). Read-only here; the signing and
 * execution happen in Admin › Participants.
 */
export const RequestsTab = ({
  session,
  state,
  onSignIn,
  onRetry,
}: {
  session: AuthSession | null
  state: RequestsState
  onSignIn: () => void
  onRetry: () => void
}) => {
  if (!signInComplete(session)) return <Locked onSignIn={onSignIn} />
  if (!canManagePayroll(session?.role)) {
    return (
      <div className="tab-empty" data-requests="none">
        <span className="tab-orb" aria-hidden="true">
          <Glyph name="bell" size={22} />
        </span>
        <strong className="tab-state-t">No requests</strong>
        <span className="acct-chip">{session?.role || "guest"}</span>
      </div>
    )
  }
  if (state.kind === 'loading' || state.kind === 'off') {
    return (
      <div className="tab-empty" data-requests="loading">
        <span className="tab-orb is-pulse" aria-hidden="true">
          <Glyph name="bell" size={22} />
        </span>
      </div>
    )
  }
  if (state.kind === 'error') {
    return (
      <div className="tab-empty" data-requests="error" data-error={state.code}>
        <span className="tab-orb is-bad" aria-hidden="true">
          <Glyph name="bell" size={22} />
        </span>
        <strong className="tab-state-t">{requestsError(state.code)}</strong>
        <button type="button" className="pix-link" onClick={onRetry}>
          retry
        </button>
      </div>
    )
  }
  if (!state.items.length) {
    return (
      <div className="tab-empty" data-requests="clear">
        <span className="tab-orb is-on" aria-hidden="true">
          <Glyph name="check" size={22} />
        </span>
        <strong className="tab-state-t">Nothing to sign</strong>
        {state.done ? <span className="acct-chip">{state.done} paid out</span> : null}
      </div>
    )
  }
  return (
    <div className="tab-requests" data-requests={state.items.length}>
      <ul className="req-list">
        {state.items.map((r) => (
          <li key={r.id}>
            <Link className={'req-row is-' + r.action} href="/admin?tab=participants">
              <i className="tick-dot" aria-hidden="true" />
              <span className="req-what">
                <strong>{r.action === 'sign' ? 'Sign payout' : 'Execute payout'}</strong>
                <small>
                  {r.payees} payee{r.payees === 1 ? '' : 's'}
                  {r.roles.length ? ` · ${r.roles.join(', ')}` : ''}
                </small>
              </span>
              <span className="req-meta mono">
                {r.digest}
                {r.createdAt ? ` · ${ago(r.createdAt)}` : ''}
              </span>
              <Glyph name="arrow" size={14} />
            </Link>
          </li>
        ))}
      </ul>
      {state.done ? <p className="tab-links"><span className="acct-chip">{state.done} paid out</span></p> : null}
    </div>
  )
}
