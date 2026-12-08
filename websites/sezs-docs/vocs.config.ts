import { defineConfig } from 'vocs/config'
import { specSidebarItems } from './src/generated/spec-sidebar.ts'
import { walkthroughSidebarItems } from './src/generated/walkthrough-sidebar.ts'

export default defineConfig({
  basePath: '/alpha/sezs/docs',
  title: 'Speak-Ez Sessions',
  description: 'Specs, guides, wallets, and packages for Speak-Ez Sessions',
  titleTemplate: '%s · Speak-Ez Sessions',
  logoUrl: {
    light: '/alpha/sezs/docs/sez-mark-light.svg',
    dark: '/alpha/sezs/docs/sez-mark.svg',
  },
  iconUrl: '/alpha/sezs/docs/favicon.svg',
  ogImageUrl: '/alpha/sezs/docs/og-banner.svg',
  renderStrategy: 'full-static',
  // Webapp tokens: core amber on a dark field; ember on cream in light mode.
  accentColor: 'light-dark(#a0521a, #ffb347)',
  checkDeadlinks: 'warn',
  topNav: [
    { text: 'Specs', link: '/specs' },
    { text: 'Guides', link: '/guides' },
    { text: 'Wallets', link: '/wallets' },
    { text: 'Packages', link: '/packages' },
    { text: 'Blog', link: '/blog' },
    { text: 'Disclaimers', link: '/disclaimers' },
    { text: 'Event', link: 'https://permissionless.money/alpha/sezs/', external: true },
  ],
  sidebar: [
    { text: 'Welcome', link: '/' },
    {
      text: 'Specs',
      collapsed: false,
      items: specSidebarItems,
    },
    {
      text: 'Guides',
      collapsed: false,
      items: [
        { text: 'Guides', link: '/guides' },
        {
          text: 'Guests',
          collapsed: false,
          items: [
            { text: 'Buy ZEC for the first time', link: '/guides/general/purchasing-zec' },
            { text: 'Buy a ticket', link: '/guides/general/purchasing-a-ticket' },
            { text: 'Send a ticket to a friend', link: '/guides/general/send-a-ticket' },
            { text: 'Check in at the door', link: '/guides/general/check-in' },
          ],
        },
        {
          text: 'Event ushers',
          collapsed: false,
          items: [
            { text: 'Event ushers', link: '/guides/usher' },
            { text: 'Door check-in', link: '/guides/usher/door-check-in' },
            { text: 'Zigner usher app', link: '/guides/usher/zigner-usher' },
            { text: 'Bluetooth outpost', link: '/guides/usher/outpost' },
            { text: 'Consuming tickets', link: '/guides/usher/consuming-tickets' },
            { text: 'Usher channel', link: '/guides/usher/usher-channel' },
          ],
        },
        {
          text: 'Artists & vendors',
          collapsed: false,
          items: [
            { text: 'Submit payment addresses', link: '/guides/artists/submitting-wallet-addresses' },
            { text: 'Post art in the gallery', link: '/guides/artists/posting-art' },
          ],
        },
        {
          text: 'Walkthroughs',
          collapsed: false,
          items: walkthroughSidebarItems,
        },
      ],
    },
    {
      text: 'Wallets',
      collapsed: false,
      items: [
        { text: 'Wallets', link: '/wallets' },
        { text: 'Install a wallet', link: '/wallets/install' },
        { text: 'Zafu', link: '/wallets/zafu' },
        { text: 'Passkey', link: '/wallets/passkey' },
        { text: 'Passkey and browser key', link: '/wallets/browser-key' },
        { text: 'Ephemeral keys', link: '/wallets/ephemeral-keys' },
        { text: 'Zigner', link: '/wallets/zigner' },
        { text: 'Keplr', link: '/wallets/keplr' },
      ],
    },
    {
      text: 'Packages',
      collapsed: false,
      items: [
        { text: 'Packages', link: '/packages' },
        { text: 'Sponsorship', link: '/packages/sponsorship' },
        { text: 'Vendor', link: '/packages/vendor' },
        { text: 'Artist', link: '/packages/artist' },
        { text: 'Event venue', link: '/packages/venue' },
      ],
    },
    { text: 'Blog', link: '/blog' },
    { text: 'Disclaimers', link: '/disclaimers' },
  ],
})
