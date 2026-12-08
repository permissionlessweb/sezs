const BASE = '/alpha/sezs/docs'

/** A page that moved. Static redirect (meta refresh) plus a plain link. */
export function Moved({ to, title }: { to: string; title: string }) {
  const href = `${BASE}${to}`
  return (
    <>
      <meta httpEquiv="refresh" content={`0; url=${href}`} />
      <link rel="canonical" href={href} />
      <p>
        This page moved to <a href={href}>{title}</a>.
      </p>
    </>
  )
}
