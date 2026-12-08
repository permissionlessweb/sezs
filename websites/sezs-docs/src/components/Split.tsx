type Part = {
  label: string
  /** Percent of the whole. */
  value: number
  note?: string
}

type Props = {
  title: string
  parts: Part[]
  /** Short text in the middle of the ring. */
  center?: string
  /** Where the numbers come from. */
  source?: string
}

const TONES = ['var(--sez-core)', 'var(--sez-pale)', 'var(--sez-ember)', 'var(--sez-ok)', 'var(--sez-dim)']

/** A ring chart for a split. Values are percentages and should add up to 100. */
export function Split({ title, parts, center, source }: Props) {
  const r = 52
  const c = 2 * Math.PI * r
  const total = parts.reduce((a, p) => a + p.value, 0) || 1
  let offset = 0
  return (
    <figure className="sezs-split">
      <svg viewBox="0 0 140 140" role="img" aria-label={`${title}: ${parts.map((p) => `${p.label} ${p.value}%`).join(', ')}`}>
        <circle cx="70" cy="70" r={r} fill="none" stroke="var(--vocs-border-color-primary)" strokeWidth="14" />
        {parts.map((p, i) => {
          const len = (p.value / total) * c
          const seg = (
            <circle
              key={p.label}
              cx="70"
              cy="70"
              r={r}
              fill="none"
              stroke={TONES[i % TONES.length]}
              strokeWidth="14"
              strokeDasharray={`${Math.max(len - 1.5, 0)} ${c - Math.max(len - 1.5, 0)}`}
              strokeDashoffset={-offset}
              transform="rotate(-90 70 70)"
            />
          )
          offset += len
          return seg
        })}
        {center ? (
          <text x="70" y="74" textAnchor="middle" className="sezs-split-center">
            {center}
          </text>
        ) : null}
      </svg>
      <figcaption>
        <strong className="sezs-split-title">{title}</strong>
        <ul>
          {parts.map((p, i) => (
            <li key={p.label}>
              <span className="sezs-split-dot" style={{ background: TONES[i % TONES.length] }} aria-hidden="true" />
              <span className="sezs-split-value">{p.value}%</span>
              <span className="sezs-split-label">
                {p.label}
                {p.note ? <em>{p.note}</em> : null}
              </span>
            </li>
          ))}
        </ul>
        {source ? <small className="sezs-split-source">{source}</small> : null}
      </figcaption>
    </figure>
  )
}
