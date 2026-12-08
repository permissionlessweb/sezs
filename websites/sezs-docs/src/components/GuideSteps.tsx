import { GUIDES, SHOTS } from '../generated/guides'

type Props = {
  /** Narration guide id, as in docs/guides/narration/<id>.yaml. */
  guide: string
  /** First and last step ids to show, inclusive. Defaults to every step. */
  from?: string
  to?: string
}

/** Numbered steps from the narration guide, with the still `just guides` captured for each. */
export function GuideSteps({ guide, from, to }: Props) {
  const g = GUIDES[guide]
  if (!g) return null
  let steps = g.steps.filter((s) => s.role === 'step')
  if (from) {
    const i = steps.findIndex((s) => s.id === from)
    if (i >= 0) steps = steps.slice(i)
  }
  if (to) {
    const i = steps.findIndex((s) => s.id === to)
    if (i >= 0) steps = steps.slice(0, i + 1)
  }
  return (
    <ol className="sezs-steps">
      {steps.map((s, i) => {
        const shot = SHOTS[`${guide}/${s.id}`]
        return (
          <li key={s.id} className={s.status === 'gap' ? 'sezs-step is-gap' : 'sezs-step'}>
            <span className="sezs-step-n" aria-hidden="true">
              {String(i + 1).padStart(2, '0')}
            </span>
            <div className="sezs-step-body">
              <p>{s.text}</p>
              {shot ? (
                <figure className={`sezs-shot sezs-shot--${shot.viewport}`}>
                  <img src={shot.src} alt={shot.alt} width={shot.width} height={shot.height} loading="lazy" />
                </figure>
              ) : null}
            </div>
          </li>
        )
      })}
    </ol>
  )
}
