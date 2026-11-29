/**
 * v3 door client: usher device proves, Zafu (or a lab stand-in) authorizes,
 * the splash backend relays ConsumeTicket.
 */
import type { ConsumeBody } from './door-v2'
import { encodeAuthMessage } from '../ticket/v2/usher-auth.mjs'
import { fetchDoorV2Config, submitConsumeV2, type DoorV2Config } from './door-v2'
import { apiUrl } from '../api/base.ts'

export type PrepareBody = ConsumeBody & {
  usher: string
  eventId?: string
  proofHash?: string
  frameText?: string
  frameSig?: string
  grantHash?: string
}

export type AuthEnvelope = {
  typ: string
  signature: string
  pubKey: string
  signer: string
  message?: string
  bytes?: Uint8Array
  expiresAt?: number
  usher?: string
  eventId?: string
  nullifier?: string
  root?: string
  proofHash?: string
  expiry?: number
}

/**
 * The auth text the usher signs is derived locally. The removed splash had a
 * /v2/door/prepare relay for this; the Rust server has no prepare step, and
 * the on-chain consume is submitted by the usher's Zafu, so a network call
 * here only produced a 404 on the hot path.
 */
export const prepareConsumeV3 = async (body: PrepareBody) => {
  const expiry = Date.now() + 5 * 60 * 1000
  try {
    const authText = encodeAuthMessage({
      usher: body.usher,
      eventId: body.eventId || '',
      nullifier: body.nullifier,
      root: body.root,
      proofHash: String(body.proofHash || '').toLowerCase(),
      expiry,
    })
    return { ok: true as const, authText, expiresAt: expiry, usher: body.usher }
  } catch (e) {
    return { ok: false as const, error: e instanceof Error ? e.message : 'bad_auth_message' }
  }
}

export const submitConsumeV3 = async (body: {
  consume: ConsumeBody & { eventId?: string; proofHash?: string }
  auth: AuthEnvelope
  signedTx?: string
  frameText?: string
  frameSig?: string
  grantHash?: string
}) => {
  const res = await fetch(apiUrl('/sezs/v2/door/consume'), {
    method: 'POST',
    credentials: 'include',
    headers: { 'content-type': 'application/json', 'x-sezs-splash': '1', 'x-sezs-frost': '1' },
    body: JSON.stringify(body),
  })
  return (await res.json()) as {
    ok: boolean
    error?: string
    message?: string
    txhash?: string
    height?: number
    gasUsed?: number
  }
}

export { fetchDoorV2Config, submitConsumeV2 }
export type { DoorV2Config, ConsumeBody }
