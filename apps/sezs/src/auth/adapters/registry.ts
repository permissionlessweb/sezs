import type { WalletKind } from '../types.ts'
/** Plug-in id for a sign-in option. New adapters register here. */
export type BuiltinAdapterId = 'zafu' | 'zafu-passkey' | 'ephemeral' | 'email'
export type AdapterId = BuiltinAdapterId | (string & {})

export type WalletFact = { label: string; value: string }

/** What a person gets from a sign-in option. */
export type GainId = 'signin' | 'account' | 'devices'
/** What a person needs to have on hand. */
export type NeedId = 'zafu' | 'passkey' | 'prf' | 'inbox'
/** yes, partly (depends on the wallet or passkey manager), or no. */
export type Mark = 'yes' | 'part' | 'no'

/**
 * End-user view of an option: what you get, what you need, where the key
 * lives, and what the event server sees. Drives the compare view; no prose.
 */
export type WalletProfile = {
  gets: Partial<Record<GainId, Mark>>
  needs: NeedId[]
  /** Where the secret lives. Short, shown in a narrow column. */
  kept: string
  /** What the event server learns at sign-in. */
  sees: string
}

export const GAINS: { id: GainId; label: string }[] = [
  { id: 'signin', label: 'Sign in' },
  { id: 'account', label: 'Terp account' },
  { id: 'devices', label: 'Other devices' },
]

export const NEEDS: { id: NeedId; label: string }[] = [
  { id: 'zafu', label: 'Zafu' },
  { id: 'passkey', label: 'Passkey' },
  { id: 'prf', label: 'PRF passkey' },
  { id: 'inbox', label: 'Email inbox' },
]

export const markOf = (p: WalletProfile | undefined, id: GainId): Mark => p?.gets[id] || 'no'

export type WalletAdapter = {
  id: AdapterId
  title: string
  logo: string
  /** Short label under the title. Empty when facts live in the info pane. */
  blurb?: string
  docs: string
  official?: string
  facts: WalletFact[]
  /** End-user profile for the info and compare views. */
  profile?: WalletProfile
  walletKind: WalletKind
  available?: () => boolean
  /** Hide this option when WebAuthn PRF is known to be unavailable in this browser. */
  requiresPrf?: boolean
  /** Not offered on phones and tablets (see isMobileBrowser). */
  desktopOnly?: boolean
  /** Title shown on phones and tablets instead of `title`. */
  mobileTitle?: string
}

export type PrfCapability = 'yes' | 'no' | 'unknown'

export type ListWalletAdaptersOpts = {
  prf?: PrfCapability
  /** Phone or tablet: drop desktop-only options and use mobile titles. */
  mobile?: boolean
}

const builtin = (): WalletAdapter[] => [
  {
    id: 'zafu',
    title: 'Zafu',
    logo: '/wallets/zafu.svg',
    docs: '/guides/general/wallets/',
    official: 'https://zafu.pro',
    walletKind: 'zid',
    // Zafu is a browser extension; mobile browsers can't run it.
    desktopOnly: true,
    profile: {
      gets: { signin: 'yes', account: 'part', devices: 'yes' },
      needs: ['zafu'],
      kept: 'Zafu',
      sees: 'ZID public key',
    },
    facts: [
      { label: 'What', value: 'Log in with Zafu (ZID)' },
      { label: 'Identity', value: 'site-scoped ed25519 ZID' },
      { label: 'API', value: '@zafu/zid' },
      { label: 'Signing', value: 'Login signs a site-scoped challenge. On-chain door actions still use Zafu.' },
    ],
  },
  {
    id: 'zafu-passkey',
    title: 'Zafu passkey',
    logo: '/wallets/passkey.svg',
    docs: '/guides/general/wallets/',
    official: 'https://zafu.pro',
    walletKind: 'passkey',
    // On a phone this is simply the passkey sign-in (Face ID, fingerprint, or a passkey manager).
    mobileTitle: 'Passkey',
    profile: {
      gets: { signin: 'yes', account: 'no', devices: 'part' },
      needs: ['passkey'],
      kept: 'Passkey manager',
      sees: 'Passkey public key',
    },
    facts: [
      { label: 'What', value: 'Passkey session sign-in' },
      { label: 'Identity', value: 'P-256 WebAuthn passkey' },
      { label: 'API', value: 'navigator.credentials' },
      { label: 'Signing', value: 'Verifies a one-time challenge with user verification. No browser key stored.' },
    ],
  },
  {
    id: 'ephemeral',
    title: 'This browser',
    logo: '/wallets/passkey.svg',
    blurb: 'Passkey + browser key',
    docs: '/guides/general/wallets/',
    walletKind: 'browser',
    requiresPrf: true,
    // The browser-key passkey; phones get the plain passkey sign-in instead.
    desktopOnly: true,
    profile: {
      gets: { signin: 'yes', account: 'yes', devices: 'no' },
      needs: ['passkey', 'prf'],
      kept: 'Passkey + this browser',
      sees: 'Public keys',
    },
    facts: [
      { label: 'What', value: 'Page-local browser key' },
      { label: 'Identity', value: 'P-256 passkey, browser key sealed with WebAuthn PRF' },
      { label: 'API', value: 'navigator.credentials' },
      { label: 'PRF', value: 'The authenticator seals the browser key after user verification. No plaintext fallback.' },
    ],
  },
  (() => {
    const emailFlag = (v: string | undefined): boolean =>
      v === '1' || v === 'true' || v === 'yes'
    const isEmailEnabled = (): boolean => {
      if (typeof process === 'undefined') return true
      if (process.env.NEXT_PUBLIC_SEZS_HIDE_EMAIL === '1') return false
      const explicit = process.env.SEZS_EMAIL_ENABLE ?? process.env.NEXT_PUBLIC_SEZS_EMAIL_ENABLE
      if (explicit === undefined) return true
      return emailFlag(explicit.toLowerCase())
    }
    const enabled = isEmailEnabled()
    return {
      id: 'email' as const,
      title: 'Email',
      available: isEmailEnabled,
      logo: '/wallets/passkey.svg',
      blurb: 'Mobile-friendly',
      docs: '/guides/general/wallets/',
      walletKind: 'email' as const,
      profile: {
        gets: { signin: 'yes' as const, account: 'no' as const, devices: 'yes' as const },
        needs: ['inbox'],
        kept: 'Your inbox',
        sees: 'Email address',
      },
      facts: [
        { label: 'What', value: 'Email sign-in (magic link or code)' },
        { label: 'Identity', value: 'Verified mailbox, bindable to a passkey or ZID' },
        { label: 'API', value: '/sezs/auth/email' },
        {
          label: 'Status',
          value: enabled
            ? 'Available when SEZS_EMAIL_ENABLE=1 is set on the server.'
            : 'Disabled (set SEZS_EMAIL_ENABLE=1 and unset NEXT_PUBLIC_SEZS_HIDE_EMAIL).',
        },
      ],
    }
  })(),
]

let extra: WalletAdapter[] = []

/** Add a sign-in option. Later wallets plug in through this list. */
export const registerWalletAdapter = (adapter: WalletAdapter) => {
  extra = [...extra.filter((a) => a.id !== adapter.id), adapter]
}

export const listWalletAdapters = (opts?: ListWalletAdaptersOpts): WalletAdapter[] => {
  const seen = new Set<string>()
  const out: WalletAdapter[] = []
  for (const a of [...extra, ...builtin()]) {
    if (seen.has(a.id)) continue
    if (a.available && !a.available()) continue
    if (a.requiresPrf && opts?.prf === 'no') continue
    if (a.desktopOnly && opts?.mobile) continue
    seen.add(a.id)
    out.push(opts?.mobile && a.mobileTitle ? { ...a, title: a.mobileTitle } : a)
  }
  const order: string[] = ['zafu', 'zafu-passkey', 'ephemeral', 'email']
  out.sort((a, b) => {
    const ia = order.indexOf(a.id as AdapterId)
    const ib = order.indexOf(b.id as AdapterId)
    return (ia < 0 ? 99 : ia) - (ib < 0 ? 99 : ib)
  })
  return out
}

export const adapterById = (id: string | null | undefined): WalletAdapter | undefined =>
  listWalletAdapters().find((a) => a.id === id)
