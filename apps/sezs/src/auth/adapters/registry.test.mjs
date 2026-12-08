import assert from 'node:assert/strict'
import { test } from 'node:test'

import { GAINS, NEEDS, adapterById, listWalletAdapters, markOf, registerWalletAdapter } from './registry.ts'

test('sign-in adapter registry lists built-in wallets in order and has no Keplr', () => {
  const prev = process.env.NEXT_PUBLIC_SEZS_HIDE_EMAIL
  delete process.env.NEXT_PUBLIC_SEZS_HIDE_EMAIL
  try {
    const ids = listWalletAdapters().map((a) => a.id)
    assert.deepEqual(
      ids.filter((id) => ['zafu', 'zafu-passkey', 'ephemeral', 'email', 'keplr'].includes(id)),
      ['zafu', 'zafu-passkey', 'ephemeral', 'email'],
    )
    assert.equal(adapterById('keplr'), undefined)
    assert.equal(adapterById('zafu')?.title, 'Zafu')
    assert.equal(adapterById('zafu')?.walletKind, 'zid')
    assert.equal(adapterById('zafu-passkey')?.walletKind, 'passkey')
    assert.equal(adapterById('ephemeral')?.walletKind, 'browser')
    assert.equal(adapterById('email')?.walletKind, 'email')

    process.env.NEXT_PUBLIC_SEZS_HIDE_EMAIL = '1'
    assert.equal(adapterById('email'), undefined)
  } finally {
    if (prev === undefined) delete process.env.NEXT_PUBLIC_SEZS_HIDE_EMAIL
    else process.env.NEXT_PUBLIC_SEZS_HIDE_EMAIL = prev
  }
})

test('registerWalletAdapter plugs a new option into the list', () => {
  registerWalletAdapter({
    id: 'lab-wallet',
    title: 'Lab wallet',
    logo: '/wallets/zafu.svg',
    blurb: 'Lab',
    docs: 'https://example.invalid',
    walletKind: 'zid',
    facts: [],
  })
  assert.equal(adapterById('lab-wallet')?.title, 'Lab wallet')
  assert.ok(listWalletAdapters().some((a) => a.id === 'lab-wallet'))
})

test('built-in adapters carry info facts and Zafu is a ZID login', () => {
  const zafu = adapterById('zafu')
  const passkey = adapterById('zafu-passkey')
  const browser = adapterById('ephemeral')
  assert.equal(zafu?.blurb || '', '')
  assert.ok(zafu?.facts.some((f) => f.label === 'Identity' && /ed25519 ZID/.test(f.value)))
  assert.ok(passkey?.facts.some((f) => /WebAuthn passkey/.test(f.value)))
  assert.ok(browser?.facts.some((f) => /PRF/.test(f.value) || f.label === 'PRF'))
  assert.equal(zafu?.official, 'https://zafu.pro')
  assert.ok(!JSON.stringify(listWalletAdapters()).includes('Keplr'))
})

test('listWalletAdapters hides the This browser option when PRF is known to be absent', () => {
  const ids = listWalletAdapters({ prf: 'no' }).map((a) => a.id)
  assert.ok(!ids.includes('ephemeral'))
  assert.ok(ids.includes('zafu-passkey'))
  assert.ok(ids.includes('zafu'))
  const shown = listWalletAdapters({ prf: 'yes' }).map((a) => a.id)
  assert.ok(shown.includes('ephemeral'))
  const unknown = listWalletAdapters({ prf: 'unknown' }).map((a) => a.id)
  assert.ok(unknown.includes('ephemeral'))
  assert.equal(adapterById('ephemeral')?.requiresPrf, true)
})


test('on mobile the passkey sign-in is offered as "Passkey"; Zafu and the browser-key option are hidden', () => {
  const mobile = listWalletAdapters({ mobile: true })
  const ids = mobile.map((a) => a.id)
  assert.ok(!ids.includes('zafu'))
  assert.ok(!ids.includes('ephemeral'))
  assert.equal(ids[0], 'zafu-passkey')
  assert.equal(mobile[0].title, 'Passkey')
  assert.ok(!mobile.some((a) => /zafu|browser/i.test(a.title)))
  // Desktop is unchanged.
  const desktop = listWalletAdapters({ mobile: false })
  assert.deepEqual(
    desktop.map((a) => a.id).filter((id) => ['zafu', 'zafu-passkey', 'ephemeral'].includes(id)),
    ['zafu', 'zafu-passkey', 'ephemeral'],
  )
  assert.equal(desktop.find((a) => a.id === 'zafu-passkey')?.title, 'Zafu passkey')
})

test('built-in adapters carry an end-user profile for the compare view', () => {
  const prev = process.env.NEXT_PUBLIC_SEZS_HIDE_EMAIL
  delete process.env.NEXT_PUBLIC_SEZS_HIDE_EMAIL
  try {
    for (const id of ['zafu', 'zafu-passkey', 'ephemeral', 'email']) {
      const p = adapterById(id)?.profile
      assert.ok(p, `${id} has a profile`)
      assert.equal(markOf(p, 'signin'), 'yes')
      assert.ok(p.needs.length > 0)
      assert.ok(p.kept && p.sees)
      for (const n of p.needs) assert.ok(NEEDS.some((x) => x.id === n))
    }
    assert.ok(adapterById('ephemeral')?.profile?.needs.includes('prf'))
    assert.equal(markOf(adapterById('ephemeral')?.profile, 'account'), 'yes')
    assert.equal(markOf(adapterById('zafu-passkey')?.profile, 'account'), 'no')
    assert.equal(markOf(undefined, 'account'), 'no')
    assert.deepEqual(GAINS.map((g) => g.id), ['signin', 'account', 'devices'])
  } finally {
    if (prev === undefined) delete process.env.NEXT_PUBLIC_SEZS_HIDE_EMAIL
    else process.env.NEXT_PUBLIC_SEZS_HIDE_EMAIL = prev
  }
})
