import assert from 'node:assert/strict'
import { test } from 'node:test'

import { isMobileBrowser } from './device.ts'

test('isMobileBrowser: phones and tablets, including iPadOS desktop-mode Safari', () => {
  const iphone = 'Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Mobile/15E148 Safari/604.1'
  const android = 'Mozilla/5.0 (Linux; Android 15; Pixel 9) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Mobile Safari/537.36'
  const mac = 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Safari/605.1.15'
  assert.equal(isMobileBrowser({ userAgent: iphone }), true)
  assert.equal(isMobileBrowser({ userAgent: android }), true)
  assert.equal(isMobileBrowser({ userAgent: mac, maxTouchPoints: 5 }), true)
  assert.equal(isMobileBrowser({ userAgent: mac, maxTouchPoints: 0 }), false)
  assert.equal(isMobileBrowser({ userAgent: 'Mozilla/5.0 (X11; Linux x86_64) Chrome/131.0', userAgentData: { mobile: false } }), false)
  assert.equal(isMobileBrowser({ userAgent: '', userAgentData: { mobile: true } }), true)
})
