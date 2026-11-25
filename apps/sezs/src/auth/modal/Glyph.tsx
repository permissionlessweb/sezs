import type { Mark } from '../adapters/registry'

/** Line glyphs, 16px grid, currentColor. One stroke weight across the modal. */
const PATHS = {
  user: 'M8 8.2a2.6 2.6 0 1 0 0-5.2 2.6 2.6 0 0 0 0 5.2ZM3.2 13.4c.6-2.4 2.5-3.6 4.8-3.6s4.2 1.2 4.8 3.6',
  ticket: 'M2.5 5.2h11v1.6a1.4 1.4 0 0 0 0 2.4v1.6h-11V9.2a1.4 1.4 0 0 0 0-2.4ZM9.6 5.4v5.2',
  brush: 'M10.2 2.8l3 3-5.6 5.6-3-3ZM4.6 8.4l-1.1 1.1c-.8.8-.6 2.6-1 3.6 1-.4 2.8-.2 3.6-1l1.1-1.1',
  bell: 'M4.4 10.6V7.4a3.6 3.6 0 0 1 7.2 0v3.2l1.1 1.4H3.3ZM6.8 13.2a1.3 1.3 0 0 0 2.4 0',
  copy: 'M5.6 5.6h7v7h-7ZM10.4 5.6V3.4h-7v7h2.2',
  check: 'M3.4 8.4l2.9 2.9 6.3-6.6',
  key: 'M6.2 9.8a2.8 2.8 0 1 1 2-2l4.6 4.6v1.4h-1.6v-1.2H10v-1.2H8.8Z',
  chain: 'M6.9 9.1l2.2-2.2M5.6 7.2l-1.4 1.4a2.1 2.1 0 0 0 3 3l1.4-1.4M10.4 8.8l1.4-1.4a2.1 2.1 0 0 0-3-3L7.4 5.8',
  devices: 'M2.4 4h7.4v5.6H2.4ZM1.4 11.6h9.4M11.6 6.2h3v6.2h-3Z',
  print: 'M8 2.6c2.4 0 4.2 1.8 4.2 4.2v1.6M3.8 9.4V6.8c0-1 .3-1.8.9-2.6M6 13.2c.6-1.4.8-2.7.8-4.2a1.2 1.2 0 0 1 2.4 0c0 2-.4 3.4-1.2 4.8M10.4 12.6c.3-.9.4-1.8.4-2.8',
  chip: 'M4.6 4.6h6.8v6.8H4.6ZM6.6 6.6h2.8v2.8H6.6ZM6.4 2.4v2.2M9.6 2.4v2.2M6.4 11.4v2.2M9.6 11.4v2.2M2.4 6.4h2.2M2.4 9.6h2.2M11.4 6.4h2.2M11.4 9.6h2.2',
  mail: 'M2.4 4.2h11.2v7.6H2.4ZM2.6 4.6 8 8.8l5.4-4.2',
  lock: 'M4.2 7.4h7.6v5.8H4.2ZM5.8 7.4V5.6a2.2 2.2 0 0 1 4.4 0v1.8',
  zafu: 'M3.6 4.2h8.8L3.6 11.8h8.8',
  out: 'M9.6 3.2H3.4v9.6h6.2M7 8h6.6M11.4 5.8 13.6 8l-2.2 2.2',
  grid: 'M2.8 2.8h4v4h-4ZM9.2 2.8h4v4h-4ZM2.8 9.2h4v4h-4ZM9.2 9.2h4v4h-4Z',
  arrow: 'M3.4 8h9.2M9.4 4.8 12.6 8l-3.2 3.2',
} as const

export type GlyphName = keyof typeof PATHS

export const Glyph = ({ name, size = 16, label }: { name: GlyphName; size?: number; label?: string }) => (
  <svg
    className="glyph"
    viewBox="0 0 16 16"
    width={size}
    height={size}
    fill="none"
    stroke="currentColor"
    strokeWidth="1.2"
    strokeLinecap="round"
    strokeLinejoin="round"
    role={label ? 'img' : undefined}
    aria-label={label}
    aria-hidden={label ? undefined : true}
  >
    <path d={PATHS[name]} />
  </svg>
)

const MARK_LABEL: Record<Mark, string> = { yes: 'yes', part: 'depends', no: 'no' }

/** Capability mark: lit core, half-lit, or an empty hairline ring. */
export const MarkDot = ({ v }: { v: Mark }) => (
  <svg className={'mark mark-' + v} viewBox="0 0 12 12" width={12} height={12} role="img" aria-label={MARK_LABEL[v]}>
    <circle cx="6" cy="6" r="4.6" fill="none" />
    {v === 'yes' ? <circle cx="6" cy="6" r="3.4" className="mark-core" /> : null}
    {v === 'part' ? <path d="M6 2.6a3.4 3.4 0 0 1 0 6.8Z" className="mark-core" /> : null}
  </svg>
)
