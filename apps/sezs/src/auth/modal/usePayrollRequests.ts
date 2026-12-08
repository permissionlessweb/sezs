import { useEffect, useState } from 'react'

import { executedCount, pendingRequests, type PayrollRequest } from '../../frost/payrollRequests.mjs'

export type { PayrollRequest } from '../../frost/payrollRequests.mjs'

export type RequestsState =
  | { kind: 'off' }
  | { kind: 'loading' }
  | { kind: 'error'; code: string }
  | { kind: 'ok'; items: PayrollRequest[]; done: number }

/**
 * Coordinator payment verification requests from the existing payroll
 * endpoint (same call the admin Participants tab makes). Only runs when the
 * session role can manage payroll; everyone else sees no request feed.
 */
export const usePayrollRequests = (enabled: boolean, nonce = 0): RequestsState => {
  const [st, setSt] = useState<RequestsState>({ kind: 'off' })
  useEffect(() => {
    if (!enabled) {
      setSt({ kind: 'off' })
      return
    }
    let live = true
    setSt({ kind: 'loading' })
    void (async () => {
      try {
        const res = await fetch('/sezs/payroll/state', { credentials: 'include', cache: 'no-store' })
        let d: { ok?: boolean; error?: string; batches?: unknown[] } | null = null
        try {
          d = await res.json()
        } catch {
          d = null
        }
        if (!live) return
        if (!d) setSt({ kind: 'error', code: 'unreachable' })
        else if (!d.ok) setSt({ kind: 'error', code: d.error || `http_${res.status}` })
        else setSt({ kind: 'ok', items: pendingRequests(d), done: executedCount(d) })
      } catch {
        if (live) setSt({ kind: 'error', code: 'unreachable' })
      }
    })()
    return () => {
      live = false
    }
  }, [enabled, nonce])
  return st
}
