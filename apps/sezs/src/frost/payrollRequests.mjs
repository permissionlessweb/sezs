/**
 * Payment verification requests for the signed-in coordinator, read from the
 * existing GET /sezs/payroll/state. A batch that is proposed or mid-signing
 * waits for a FROST signature; a signed batch waits for execution. Executed
 * batches are history, not requests.
 */

const ACTION = { proposed: 'sign', signing: 'sign', signed: 'execute' }

/** @param {{ batches?: Array<any> } | null | undefined} state */
export const pendingRequests = (state) =>
  (Array.isArray(state?.batches) ? state.batches : [])
    .filter((b) => b && typeof b.id === 'string' && ACTION[b.status])
    .map((b) => ({
      id: b.id,
      status: b.status,
      action: ACTION[b.status],
      payees: Array.isArray(b.items) ? b.items.length : 0,
      roles: [...new Set((Array.isArray(b.items) ? b.items : []).map((it) => String(it?.role || '')).filter(Boolean))],
      digest: typeof b.digest === 'string' ? b.digest.slice(0, 8) : '',
      createdAt: Number(b.createdAt) || 0,
    }))
    .sort((a, b) => b.createdAt - a.createdAt)

/** Count of executed batches, for the quiet "done" figure. */
export const executedCount = (state) =>
  (Array.isArray(state?.batches) ? state.batches : []).filter((b) => b?.status === 'executed').length

/**
 * Short, honest reason when the read fails. Codes come from the server
 * (not_member / not_coordinator / usher_forbidden / not_found) or the client.
 */
export const requestsError = (code) => {
  switch (code) {
    case 'not_member':
      return 'Sign in again'
    case 'not_coordinator':
    case 'usher_forbidden':
      return 'Server did not grant coordinator access'
    case 'not_found':
      return 'Payroll is off on this server'
    case 'unreachable':
      return 'Payroll service unreachable'
    default:
      return code ? String(code) : 'Could not load'
  }
}
