import Link from 'next/link'
import { useState } from 'react'

import { withBasePath } from '../../ui/basePath'
import { useAuth } from '../AuthContext'
import { AuthSession, walletDisplayId, walletLabel } from '../types'
import { WalletAdapter } from '../adapters/registry'
import { Glyph } from './Glyph'

/** Full public identifier for copy: ZID key, terp address, passkey id, or email. */
const fullIdOf = (s: AuthSession): string => {
  const w = s.wallet
  if (!w) return ''
  if (w.kind === 'zid') return w.zidPubkey || ''
  if (w.kind === 'email') return w.email || ''
  if (w.kind === 'passkey') return w.passkeyCredId || ''
  return w.address || ''
}

const idKind = (s: AuthSession): string => {
  const k = s.wallet?.kind
  if (k === 'zid') return 'ZID'
  if (k === 'email') return 'Email'
  if (k === 'passkey') return 'Passkey'
  return 'Address'
}

export type AccountStat = { key: string; glyph: 'ticket' | 'bell'; value: number | string; label: string; onClick?: () => void }

/** Connected account: who, how, what is waiting, and the way out. */
export const AccountCard = ({
  session,
  adapter,
  stats,
  onSignedOut,
}: {
  session: AuthSession
  adapter?: WalletAdapter
  stats: AccountStat[]
  onSignedOut?: () => void
}) => {
  const { signOut } = useAuth()
  const [copied, setCopied] = useState(false)
  const full = fullIdOf(session)
  const shown = walletDisplayId(session.wallet)

  const copy = async () => {
    if (!full) return
    try {
      await navigator.clipboard.writeText(full)
      setCopied(true)
      setTimeout(() => setCopied(false), 1600)
    } catch {
      setCopied(false)
    }
  }

  return (
    <section className="acct" data-signed-in="true" aria-label="Connected account">
      <div className="acct-id">
        <span className="acct-seal" aria-hidden="true">
          <img src={withBasePath(adapter?.logo || '/wallets/passkey.svg')} alt="" width={30} height={30} />
        </span>
        <div className="acct-who">
          <strong className="acct-alias">{session.alias}</strong>
          {shown ? (
            <button
              type="button"
              className={'acct-addr' + (copied ? ' is-copied' : '')}
              onClick={() => void copy()}
              aria-label={copied ? `${idKind(session)} copied` : `Copy ${idKind(session)}`}
              title={full}
              data-copy-id="1"
            >
              <span className="mono">{shown}</span>
              <Glyph name={copied ? 'check' : 'copy'} size={14} />
            </button>
          ) : null}
        </div>
      </div>
      <ul className="acct-chips" aria-label="Session">
        <li className="acct-chip is-on">{walletLabel(session.wallet?.kind) || 'signed in'}</li>
        {session.role && session.role !== 'guest' ? <li className="acct-chip is-on">{session.role}</li> : null}
        {session.paid ? <li className="acct-chip is-ok">paid · {session.paid.rail}</li> : null}
      </ul>
      {stats.length ? (
        <ul className="acct-stats">
          {stats.map((st) => (
            <li key={st.key}>
              <button type="button" className="acct-stat" onClick={st.onClick} data-stat={st.key}>
                <span className="acct-stat-n">{st.value}</span>
                <span className="acct-stat-l">
                  <Glyph name={st.glyph} size={14} />
                  {st.label}
                </span>
              </button>
            </li>
          ))}
        </ul>
      ) : null}
      <div className="acct-actions">
        <Link className="pix-link" href="/keys">
          <Glyph name="key" size={14} /> Keys
        </Link>
        <button
          type="button"
          className="pix-btn ghost acct-out"
          onClick={() => {
            signOut()
            onSignedOut?.()
          }}
        >
          <Glyph name="out" size={14} /> Sign out
        </button>
      </div>
    </section>
  )
}
