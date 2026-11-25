import type { ReactNode } from 'react'

/** A decision that is not made yet. Shown as an open question, never as a value. */
export function Open({ children, label = 'Open question' }: { children: ReactNode; label?: string }) {
  return (
    <aside className="sezs-open">
      <span className="sezs-open-label">{label}</span>
      <div>{children}</div>
    </aside>
  )
}
