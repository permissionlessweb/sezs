import { withBasePath } from '../../ui/basePath'
import { GAINS, GainId, NEEDS, NeedId, WalletAdapter, markOf } from '../adapters/registry'
import { Glyph, GlyphName, MarkDot } from './Glyph'

const GAIN_GLYPH: Record<GainId, GlyphName> = { signin: 'key', account: 'chain', devices: 'devices' }
const NEED_GLYPH: Record<NeedId, GlyphName> = { zafu: 'zafu', passkey: 'print', prf: 'chip', inbox: 'mail' }

/** Every option side by side: what you get, what you need, where the key lives. */
export const CompareMatrix = ({
  adapters,
  onPick,
}: {
  adapters: WalletAdapter[]
  onPick?: (id: string) => void
}) => {
  const cols = adapters.filter((a) => a.profile)
  const needsUsed = NEEDS.filter((n) => cols.some((a) => a.profile?.needs.includes(n.id)))
  return (
    <div className="cmp" style={{ ['--cols' as string]: cols.length }} data-compare="all">
      <table className="cmp-t">
        <thead>
          <tr>
            <th scope="col" className="cmp-corner" />
            {cols.map((a) => (
              <th key={a.id} scope="col">
                <button type="button" className="cmp-head" onClick={() => onPick?.(a.id)}>
                  <img src={withBasePath(a.logo)} alt="" width={22} height={22} />
                  <span>{a.title}</span>
                </button>
              </th>
            ))}
          </tr>
        </thead>
        <tbody className="cmp-group" data-group="gets">
          <tr className="cmp-sec">
            <th scope="rowgroup" colSpan={cols.length + 1}>Get</th>
          </tr>
          {GAINS.map((g) => (
            <tr key={g.id}>
              <th scope="row">
                <Glyph name={GAIN_GLYPH[g.id]} />
                <span>{g.label}</span>
              </th>
              {cols.map((a) => (
                <td key={a.id}>
                  <MarkDot v={markOf(a.profile, g.id)} />
                </td>
              ))}
            </tr>
          ))}
        </tbody>
        <tbody className="cmp-group" data-group="needs">
          <tr className="cmp-sec">
            <th scope="rowgroup" colSpan={cols.length + 1}>Need</th>
          </tr>
          {needsUsed.map((n) => (
            <tr key={n.id}>
              <th scope="row">
                <Glyph name={NEED_GLYPH[n.id]} />
                <span>{n.label}</span>
              </th>
              {cols.map((a) => (
                <td key={a.id}>
                  <MarkDot v={a.profile?.needs.includes(n.id) ? 'yes' : 'no'} />
                </td>
              ))}
            </tr>
          ))}
        </tbody>
        <tbody className="cmp-group" data-group="kept">
          <tr className="cmp-sec">
            <th scope="rowgroup" colSpan={cols.length + 1}>Key lives</th>
          </tr>
          <tr className="cmp-text">
            <th scope="row">
              <Glyph name="lock" />
              <span>With</span>
            </th>
            {cols.map((a) => (
              <td key={a.id}>{a.profile?.kept}</td>
            ))}
          </tr>
          <tr className="cmp-text">
            <th scope="row">
              <Glyph name="grid" />
              <span>Server sees</span>
            </th>
            {cols.map((a) => (
              <td key={a.id}>{a.profile?.sees}</td>
            ))}
          </tr>
        </tbody>
      </table>
      <p className="cmp-key" aria-hidden="true">
        <MarkDot v="yes" /> yes <MarkDot v="part" /> depends on your app <MarkDot v="no" /> no
      </p>
    </div>
  )
}

/** One option, end-user view: gets, needs, where the key lives. */
export const AdapterProfile = ({ adapter }: { adapter: WalletAdapter }) => {
  const p = adapter.profile
  if (!p) return null
  return (
    <div className="prof" data-wallet-info={adapter.id}>
      <ul className="prof-row" aria-label="You get">
        {GAINS.map((g) => (
          <li key={g.id} className={'prof-cap is-' + markOf(p, g.id)}>
            <MarkDot v={markOf(p, g.id)} />
            <Glyph name={GAIN_GLYPH[g.id]} />
            <span>{g.label}</span>
          </li>
        ))}
      </ul>
      <ul className="prof-row prof-needs" aria-label="You need">
        {p.needs.map((n) => (
          <li key={n} className="prof-need">
            <Glyph name={NEED_GLYPH[n]} />
            <span>{NEEDS.find((x) => x.id === n)?.label}</span>
          </li>
        ))}
      </ul>
      <dl className="prof-kept">
        <div>
          <dt>
            <Glyph name="lock" label="Key lives with" />
          </dt>
          <dd>{p.kept}</dd>
        </div>
        <div>
          <dt>
            <Glyph name="grid" label="Server sees" />
          </dt>
          <dd>{p.sees}</dd>
        </div>
      </dl>
    </div>
  )
}
