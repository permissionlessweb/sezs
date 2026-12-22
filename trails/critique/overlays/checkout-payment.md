# Overlay: Checkout & Shielded Payment

Apply these additional payment-flow checks:
- **Focal point**: the payment amount (ZEC / fiat), unified address or QR code, and current invoice state must dominate the light cone.
- **clipping**: any payment QR code must be completely unclipped with an intact quiet zone around all four edges so Zafu / Zigner wallets can scan it reliably.
- **contrast**: shielded address text, expiry countdown, copy-address button, and warning banners (e.g. single-ticket memo rule or refund notice) must be high-contrast and immediately legible.
- **parity**: payment rail selector, invoice status badge, and confirmation CTA must follow consistent button/card styling.
