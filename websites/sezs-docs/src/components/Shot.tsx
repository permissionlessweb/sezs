import { SHOTS } from '../generated/guides'

/** One captured still by key (`<group>/<id>` in docs/guides/capture.yaml). Renders nothing until captured. */
export function Shot({ id, caption }: { id: string; caption?: string }) {
  const shot = SHOTS[id]
  if (!shot) return null
  return (
    <figure className={`sezs-shot sezs-shot--${shot.viewport} sezs-shot--solo`}>
      <img src={shot.src} alt={shot.alt} width={shot.width} height={shot.height} loading="lazy" />
      {caption ? <figcaption>{caption}</figcaption> : null}
    </figure>
  )
}
