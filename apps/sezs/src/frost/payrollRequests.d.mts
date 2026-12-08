export type PayrollRequest = {
  id: string
  status: 'proposed' | 'signing' | 'signed'
  action: 'sign' | 'execute'
  payees: number
  roles: string[]
  digest: string
  createdAt: number
}
export declare const pendingRequests: (state: { batches?: unknown[] } | null | undefined) => PayrollRequest[]
export declare const executedCount: (state: { batches?: unknown[] } | null | undefined) => number
export declare const requestsError: (code: string | null | undefined) => string
