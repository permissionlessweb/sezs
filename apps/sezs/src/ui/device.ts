import { useEffect, useState } from 'react'

type NavLike = {
  userAgent?: string
  maxTouchPoints?: number
  userAgentData?: { mobile?: boolean }
}

/**
 * Phones and tablets. Their browsers run no extensions, so Zafu (a browser
 * extension) can't be offered there; sign-in is a passkey or email instead.
 */
export const isMobileBrowser = (nav?: NavLike): boolean => {
  const n: NavLike | undefined = nav ?? (typeof navigator !== 'undefined' ? (navigator as NavLike) : undefined)
  if (!n) return false
  if (n.userAgentData?.mobile) return true
  const ua = n.userAgent || ''
  if (/Android|iPhone|iPad|iPod|Mobile|Silk|Opera Mini/i.test(ua)) return true
  // iPadOS reports a desktop Safari user agent; touch support gives it away.
  return /Macintosh/.test(ua) && (n.maxTouchPoints ?? 0) > 1
}

/** False during the static render and the first client render, then the real answer. */
export const useIsMobile = (): boolean => {
  const [mobile, setMobile] = useState(false)
  useEffect(() => setMobile(isMobileBrowser()), [])
  return mobile
}
