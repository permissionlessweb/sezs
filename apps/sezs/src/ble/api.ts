/**
 * Usher BLE device client.
 *
 * Role lookup is served by the Rust backend. Device grant enrolment, rename,
 * revoke, and the frame queue are NOT: they were part of the removed Node
 * splash. The functions stay so the panels compile and can explain the gap,
 * but they never hit a route the server does not have.
 *
 * Tracked in docs/E2E-FLOWS.md ("door device grants").
 */
import { sessionUrl } from '../auth/session'

const headers = { 'content-type': 'application/json' }

const json = async (res: Response) => {
  const body = await res.json().catch(() => ({ ok: false, error: 'bad_json' }))
  return body as Record<string, unknown>
}

export const DEVICE_GRANTS_SUPPORTED = false
export const DEVICE_GRANTS_GAP =
  'Device grant enrolment is not served by this backend yet. Pair the usher device from the door desk.'

export type DeviceRecord = {
  hash: string
  label: string
  status: 'active' | 'revoked' | string
  usher: string
  eventId: string
  contract?: string
  capabilities: string
  expiry: number
  deviceSignPubkey: string
  deviceNoiseStatic: string
  lastSeen: number
  lastSeq: number
  revokedAt?: number
  createdAt?: number
  admin?: string
  connected?: boolean
}

export const listDevices = async (): Promise<DeviceRecord[]> => (DEVICE_GRANTS_SUPPORTED ? [] : [])

export const registerGrant = async (_body: {
  grantText: string
  adminSig: unknown
  admin?: string
  label?: string
}) => ({ ok: false, error: 'not_supported' })

export const renameDevice = async (_hash: string, _label: string) => ({ ok: false, error: 'not_supported' })

export const revokeDevice = async (_hash: string) => ({ ok: false, error: 'not_supported' })

export const nextIngestedFrame = async () =>
  ({ ok: false, frame: null }) as {
    ok: boolean
    frame?: { frameText: string; frameSig: string; grantHash?: string } | null
  }

export const shortPub = (hex: string) => {
  const s = String(hex || '')
  return s.length <= 16 ? s : `${s.slice(0, 8)}…${s.slice(-6)}`
}

export const formatSeen = (ts: number) => {
  if (!ts) return 'never'
  const sec = Math.max(0, Math.floor(Date.now() / 1000) - ts)
  if (sec < 10) return 'just now'
  if (sec < 60) return `${sec}s ago`
  if (sec < 3600) return `${Math.floor(sec / 60)}m ago`
  if (sec < 86400) return `${Math.floor(sec / 3600)}h ago`
  return new Date(ts * 1000).toLocaleString()
}

export type EventUsher = { terp: string; label?: string }
export type EventRoles = {
  ok?: boolean
  eventId?: string
  coordinators?: string[]
  curators?: string[]
  ushers?: EventUsher[]
  coordinatorsGroup?: string
  usherGroup?: string
  signing?: { methods?: string[] }
  error?: string
}

export const listRoles = async (): Promise<EventRoles> => {
  const res = await fetch(sessionUrl('/sezs/v2/event/roles'), { credentials: 'include', headers })
  return json(res) as Promise<EventRoles>
}
