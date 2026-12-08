/**
 * Read model for `GET /sezs/payroll/state`.
 * Unknown statuses stay `unknown` so a new server string cannot look redeemed.
 */

export type OtpUse = 'unused' | 'redeemed' | 'unknown'

export type BatchStep = 'proposed' | 'signing' | 'signed' | 'executed' | 'unknown'

export type PayrollInvite = {
  id: string
  role: string
  use: OtpUse
}

export type PayrollBatch = {
  id: string
  step: BatchStep
  items: number
  execution: string | null
}

export type PayrollDesk = {
  invites: PayrollInvite[]
  batches: PayrollBatch[]
}

export type PayrollRead = { ok: true; desk: PayrollDesk } | { ok: false; error: string }

export const otpUse = (status: string): OtpUse => {
  if (status === 'invited') return 'unused'
  if (status === 'registered') return 'redeemed'
  return 'unknown'
}

export const batchStep = (status: string): BatchStep => {
  if (status === 'proposed' || status === 'signing' || status === 'signed' || status === 'executed') return status
  return 'unknown'
}

export type OtpCounts = {
  artistUnused: number
  artistRedeemed: number
  artistUnknown: number
  otherUnused: number
  otherRedeemed: number
}

export const countOtps = (invites: readonly PayrollInvite[]): OtpCounts => {
  const counts: OtpCounts = {
    artistUnused: 0,
    artistRedeemed: 0,
    artistUnknown: 0,
    otherUnused: 0,
    otherRedeemed: 0,
  }
  for (const invite of invites) {
    const artist = invite.role === 'artist'
    if (invite.use === 'unused') {
      if (artist) counts.artistUnused += 1
      else counts.otherUnused += 1
    } else if (invite.use === 'redeemed') {
      if (artist) counts.artistRedeemed += 1
      else counts.otherRedeemed += 1
    } else if (artist) counts.artistUnknown += 1
  }
  return counts
}

const str = (v: unknown): string | null => (typeof v === 'string' ? v : null)

const inviteOf = (v: unknown): PayrollInvite | null => {
  if (!v || typeof v !== 'object') return null
  const row = v as Record<string, unknown>
  const id = str(row.id)
  const role = str(row.role)
  const status = str(row.status)
  if (!id || !role || status === null) return null
  return { id, role, use: otpUse(status) }
}

const executionKind = (v: unknown): string | null => {
  if (!v || typeof v !== 'object') return null
  const kind = (v as Record<string, unknown>).kind
  return typeof kind === 'string' ? kind : null
}

const batchOf = (v: unknown): PayrollBatch | null => {
  if (!v || typeof v !== 'object') return null
  const row = v as Record<string, unknown>
  const id = str(row.id)
  const status = str(row.status)
  if (!id || status === null) return null
  const items = Array.isArray(row.items) ? row.items.length : 0
  return { id, step: batchStep(status), items, execution: executionKind(row.execution) }
}

export const parsePayroll = (v: unknown): PayrollRead => {
  if (!v || typeof v !== 'object') return { ok: false, error: 'bad_response' }
  const row = v as Record<string, unknown>
  if (row.ok !== true) return { ok: false, error: typeof row.error === 'string' ? row.error : 'refused' }
  if (!Array.isArray(row.invites) || !Array.isArray(row.participants) || !Array.isArray(row.batches)) {
    return { ok: false, error: 'bad_response' }
  }
  return {
    ok: true,
    desk: {
      invites: row.invites.map(inviteOf).filter((item): item is PayrollInvite => item !== null),
      batches: row.batches.map(batchOf).filter((item): item is PayrollBatch => item !== null),
    },
  }
}
