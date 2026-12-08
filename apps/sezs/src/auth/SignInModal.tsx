import { useCallback, useEffect, useState } from 'react'

import { eventNameOf } from '../event/title'
import { useEvent } from '../event/useEvent'
import { readTickets, type TicketRecord } from '../ticket'
import { withBasePath } from '../ui/basePath'
import { useIsMobile } from '../ui/device'
import { useAuth } from './AuthContext'
import { SignInPanel } from './SignInPanel'
import { AdapterId, listWalletAdapters } from './adapters/registry'
import { AccountCard, AccountStat } from './modal/AccountCard'
import { ArtistTab } from './modal/ArtistTab'
import { Glyph, GlyphName } from './modal/Glyph'
import { RequestsTab } from './modal/RequestsTab'
import { AdapterProfile, CompareMatrix } from './modal/SignInInfo'
import { TicketsTab } from './modal/TicketsTab'
import { usePayrollRequests } from './modal/usePayrollRequests'
import { detectPrfSupport } from './passkeyKey'
import { canManagePayroll } from './roles.mjs'
import { signInComplete } from './types'
import { docsHref } from '../docs/links'

type Info = false | 'one' | 'all'

/**
 * Sign-in options on the left, the chosen one on the right. Mobile is list,
 * then panel. Signed in, the whole pane is the connected account.
 */
export const SignInShell = ({
  variant = 'modal',
  stats = [],
}: {
  variant?: 'modal' | 'page'
  stats?: AccountStat[]
}) => {
  const { session, error, closeSignIn } = useAuth()
  const done = signInComplete(session)
  const [prf, setPrf] = useState<'yes' | 'no' | 'unknown'>('unknown')
  const mobile = useIsMobile()
  const adapters = listWalletAdapters({ prf, mobile })
  const [sel, setSel] = useState<AdapterId>(adapters[0]?.id || 'zafu')
  const [step, setStep] = useState<'list' | 'panel'>('list')
  const [info, setInfo] = useState<Info>(false)

  useEffect(() => {
    let cancelled = false
    void detectPrfSupport().then((value) => {
      if (cancelled) return
      setPrf(value)
      if (value === 'no') {
        setSel((cur) => {
          if (cur !== 'ephemeral') return cur
          const next = listWalletAdapters({ prf: 'no', mobile })
          return next[0]?.id || 'zafu'
        })
      }
    })
    return () => {
      cancelled = true
    }
  }, [])

  const signedAdapter = done && session?.wallet ? adapters.find((a) => a.walletKind === session.wallet?.kind) : undefined
  const current = signedAdapter || adapters.find((a) => a.id === sel) || adapters[0]

  if (done && session) {
    return (
      <div className="wallet-split" data-step="panel" data-signed-in="true" data-info="false">
        <div className="wallet-pane">
          <AccountCard
            session={session}
            adapter={signedAdapter}
            stats={stats}
            onSignedOut={() => {
              if (variant === 'modal') closeSignIn()
            }}
          />
        </div>
      </div>
    )
  }

  const pick = (id: AdapterId, nextInfo: Info) => {
    setSel(id)
    setStep('panel')
    setInfo(nextInfo)
  }

  return (
    <div className="wallet-split" data-step={step} data-signed-in="false" data-info={info || 'false'}>
      <div className="wallet-side">
        <ul className="wallet-list" role="listbox" aria-label="Sign-in options">
          {adapters.map((a) => (
            <li key={a.id}>
              <button
                type="button"
                data-sezs={`signin-${a.id}`}
                className={'wallet-opt' + (current?.id === a.id && info !== 'all' ? ' is-on' : '')}
                aria-selected={current?.id === a.id && info !== 'all'}
                onClick={() => pick(a.id, false)}
              >
                <img className="wallet-logo" src={withBasePath(a.logo)} alt="" width={28} height={28} />
                <span>
                  <strong>{a.title}</strong>
                  {a.blurb ? <small>{a.blurb}</small> : null}
                </span>
              </button>
              {a.profile ? (
                <button
                  type="button"
                  className={'wallet-info-btn' + (info === 'one' && current?.id === a.id ? ' is-on' : '')}
                  aria-label={`${a.title} info`}
                  onClick={() => pick(a.id, 'one')}
                >
                  i
                </button>
              ) : null}
            </li>
          ))}
        </ul>
        <button
          type="button"
          className={'wallet-compare' + (info === 'all' ? ' is-on' : '')}
          aria-pressed={info === 'all'}
          onClick={() => {
            setStep('panel')
            setInfo(info === 'all' ? false : 'all')
          }}
        >
          <Glyph name="grid" size={14} /> Compare
        </button>
      </div>
      <div className="wallet-pane">
        <button type="button" className="wallet-back pix-link" onClick={() => { setStep('list'); setInfo(false) }}>
          Options
        </button>
        {info === 'all' ? (
          <div className="wallet-pane-body">
            <CompareMatrix adapters={adapters} onPick={(id) => pick(id, false)} />
          </div>
        ) : (
          <>
            {current ? (
              <header className="wallet-pane-head">
                <img className="wallet-logo" src={withBasePath(current.logo)} alt="" width={36} height={36} />
                <div>
                  <h3 className="wallet-pane-title">{current.title}</h3>
                  {current.blurb && !info ? <small>{current.blurb}</small> : null}
                </div>
                {current.profile ? (
                  <button
                    type="button"
                    className={'wallet-info-btn' + (info ? ' is-on' : '')}
                    aria-pressed={!!info}
                    aria-label={info ? 'Close info' : `${current.title} info`}
                    onClick={() => setInfo((on) => (on ? false : 'one'))}
                  >
                    i
                  </button>
                ) : null}
              </header>
            ) : null}
            <div className="wallet-pane-body">
              {info === 'one' && current ? (
                <>
                  <AdapterProfile adapter={current} />
                  <p className="wallet-docs">
                    {current.official ? (
                      <a className="pix-link" href={current.official} target="_blank" rel="noopener noreferrer">
                        Official
                      </a>
                    ) : null}
                    {current.official ? ' · ' : null}
                    <a className="pix-link" href={docsHref(current.docs)} target="_blank" rel="noopener noreferrer">
                      Docs
                    </a>
                    {' · '}
                    <button type="button" className="pix-link" onClick={() => setInfo(false)}>
                      Use {current.title}
                    </button>
                  </p>
                </>
              ) : (
                <>
                  <SignInPanel adapterId={current?.id ?? sel} />
                  {error ? <p className="msg bad">{error}</p> : null}
                </>
              )}
            </div>
          </>
        )}
      </div>
    </div>
  )
}

type TabId = 'account' | 'tickets' | 'artist' | 'requests'
const TABS: { id: TabId; label: string; short: string; glyph: GlyphName }[] = [
  { id: 'account', label: 'Account', short: 'You', glyph: 'user' },
  { id: 'tickets', label: 'Tickets', short: 'Tickets', glyph: 'ticket' },
  { id: 'artist', label: 'Artist desk', short: 'Artist', glyph: 'brush' },
  { id: 'requests', label: 'Notifications', short: 'Alerts', glyph: 'bell' },
]

const useLocalTickets = (open: boolean): TicketRecord[] => {
  const [tickets, setTickets] = useState<TicketRecord[]>([])
  useEffect(() => {
    if (!open) return
    const read = () => {
      try {
        setTickets(readTickets() as TicketRecord[])
      } catch {
        setTickets([])
      }
    }
    read()
    window.addEventListener('storage', read)
    return () => window.removeEventListener('storage', read)
  }, [open])
  return tickets
}

/** Single sign-in dialog, opened from the rail, tickets checkout, or the artist desk. */
export const SignInModal = () => {
  const { signInOpen, closeSignIn, session } = useAuth()
  const [tab, setTab] = useState<TabId>('account')
  const [nonce, setNonce] = useState(0)
  const ev = useEvent()
  const done = signInComplete(session)
  const coordinator = done && canManagePayroll(session?.role)
  const tickets = useLocalTickets(signInOpen)
  const requests = usePayrollRequests(signInOpen && coordinator, nonce)
  const pending = requests.kind === 'ok' ? requests.items.length : 0
  const ready = tickets.filter((t) => t.status !== 'consumed' && t.status !== 'transferred' && t.status !== 'refunded').length
  const toAccount = useCallback(() => setTab('account'), [])

  useEffect(() => {
    if (!signInOpen) return
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') closeSignIn()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [signInOpen, closeSignIn])

  useEffect(() => {
    if (!signInOpen) setTab('account')
  }, [signInOpen])

  if (!signInOpen) return null

  const badge = (id: TabId) => (id === 'tickets' ? ready : id === 'requests' ? pending : 0)
  const stats: AccountStat[] = [
    { key: 'tickets', glyph: 'ticket', value: ready, label: 'ready', onClick: () => setTab('tickets') },
    ...(coordinator ? [{ key: 'requests', glyph: 'bell' as const, value: pending, label: 'to sign', onClick: () => setTab('requests') }] : []),
  ]

  return (
    <div className="wallet-scrim" role="presentation" onClick={() => closeSignIn()}>
      <div
        className="wallet-modal wallet-split-modal signin-tabs"
        role="dialog"
        aria-modal="true"
        aria-labelledby="wallet-modal-title"
        data-tab={tab}
        onClick={(e) => e.stopPropagation()}
      >
        <div className="wallet-modal-bar">
          <h2 id="wallet-modal-title">{done ? 'Account' : 'Sign in'}</h2>
          <button type="button" className="pix-link" onClick={() => closeSignIn()}>
            close
          </button>
        </div>
        <div className="mtabs" role="tablist" aria-label="Account">
          {TABS.map((t) => (
            <button
              key={t.id}
              type="button"
              role="tab"
              id={`mtab-${t.id}`}
              aria-selected={tab === t.id}
              aria-controls={`mpanel-${t.id}`}
              className={'mtab' + (tab === t.id ? ' is-on' : '')}
              onClick={() => setTab(t.id)}
            >
              <Glyph name={t.glyph} />
              <span className="mtab-l">{t.label}</span>
              <span className="mtab-s">{t.short}</span>
              {badge(t.id) ? <b className="mtab-n">{badge(t.id)}</b> : null}
            </button>
          ))}
        </div>
        <div className="mpanel" role="tabpanel" id={`mpanel-${tab}`} aria-labelledby={`mtab-${tab}`}>
          {tab === 'account' ? (
            <SignInShell variant="modal" stats={stats} />
          ) : tab === 'tickets' ? (
            <TicketsTab tickets={tickets} eventId={ev.data?.event.id} eventName={eventNameOf(ev.data?.event.name)} />
          ) : tab === 'artist' ? (
            <ArtistTab session={session} event={ev.data} onSignIn={toAccount} />
          ) : (
            <RequestsTab session={session} state={requests} onSignIn={toAccount} onRetry={() => setNonce((n) => n + 1)} />
          )}
        </div>
      </div>
    </div>
  )
}
