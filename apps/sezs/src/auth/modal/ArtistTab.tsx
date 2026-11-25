import Link from 'next/link'

import type { ResolvedEvent } from '../../event/api'
import { AuthSession, signInComplete } from '../types'
import { Glyph } from './Glyph'

/** Artist desk: am I on the lineup, and the three places an artist works. */
export const ArtistTab = ({
  session,
  event,
  onSignIn,
}: {
  session: AuthSession | null
  event?: ResolvedEvent | null
  onSignIn: () => void
}) => {
  if (!signInComplete(session)) return <Locked onSignIn={onSignIn} />
  const addr = String(session?.wallet?.address || '').trim().toLowerCase()
  const me = addr ? (event?.artists || []).find((a) => String(a.address || '').trim().toLowerCase() === addr) : undefined
  const sets = me
    ? (event?.stages || []).flatMap((s) => s.sets.filter((x) => x.artist === me.name || x.artist === me.id))
    : []
  return (
    <div className="tab-artist" data-artist-listed={me ? 'true' : 'false'}>
      <div className="tab-state">
        <span className={'tab-orb' + (me ? ' is-on' : '')} aria-hidden="true">
          <Glyph name="brush" size={22} />
        </span>
        <div>
          <strong className="tab-state-t">{me ? me.name : 'Not on the lineup'}</strong>
          <span className="acct-chip">{me ? `listed${sets.length ? ` · ${sets.length} set${sets.length > 1 ? 's' : ''}` : ''}` : addr ? 'unlisted wallet' : 'no terp address'}</span>
        </div>
      </div>
      <nav className="tab-paths" aria-label="Artist desk">
        <Link href="/gallery?view=studio" className="tab-path">
          <Glyph name="grid" />
          <span>Showcase</span>
        </Link>
        <Link href="/desk" className="tab-path">
          <Glyph name="brush" />
          <span>Desk</span>
        </Link>
        <Link href="/register" className="tab-path">
          <Glyph name="key" />
          <span>Payout key</span>
        </Link>
        {me ? (
          <Link href={`/lineup?artist=${encodeURIComponent(me.id)}`} className="tab-path">
            <Glyph name="user" />
            <span>My page</span>
          </Link>
        ) : null}
      </nav>
    </div>
  )
}

export const Locked = ({ onSignIn }: { onSignIn: () => void }) => (
  <div className="tab-locked" data-locked="true">
    <span className="tab-orb" aria-hidden="true">
      <Glyph name="lock" size={22} />
    </span>
    <button type="button" className="pix-btn" onClick={onSignIn}>
      Sign in
    </button>
  </div>
)
