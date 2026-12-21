```
ZIP: SEZS-0012
Title: Email Process
Owners: SEZS contributors <noreply@permissionless.money>
Status: Draft
Category: Interface
Created: 2026-11-24
Last-Updated: 2026-12-21
License: Apache-2.0
```

Conformance keywords follow [BCP 14](https://www.rfc-editor.org/info/bcp14) ([RFC 2119](https://www.rfc-editor.org/rfc/rfc2119), [RFC 8174](https://www.rfc-editor.org/rfc/rfc8174)), as adopted with the ZIP document conventions in [SEZS-0000](sezs-0000.md).

## Definitions

- **Email process.** The backend that issues email-login challenges, delivers
  them through a provider adapter, verifies them, and binds the resulting
  session to a passkey or ZID when requested.
- **Provider adapter.** A narrow send interface. The core process MUST NOT
  import a vendor SDK.

## Abstract

SEZS offers email as a self-hosted sign-in path, not as a public identity
on the alpha site. This document specifies issuance, rate limits, the
delivery adapter, session binding, and the threat model. The default From
identity is `sezs@permissionless.money`. Production DNS and the mail
provider itself are operational issues (see Open Issues). Login sessions
that email binds to are specified in
[SEZS-0010](sezs-0010-ticketing-process.md).

## Motivation

Passkey and ZID are the primary authenticators. Email is a recovery and
convenience path that has to work without handing mailbox custody to the
event app. A provider adapter lets a self-hosted deployment plug a sender
without baking a vendor into the core crate.

## Privacy Implications

Email addresses are personal data. They MUST NOT be published on the
alpha front end. They MUST NOT be logged in full. Challenges MUST be
single-use and short-lived. A delivery failure MUST NOT still store a
usable challenge. Binding to a passkey or ZID is opt-in and MUST be
authenticated as that authenticator.

## Requirements

- The core process MUST NOT depend on a vendor email SDK.
- Challenges MUST be single-use, expiry-bounded, and rate-limited by
  address and by source.
- Default From MUST be `sezs@permissionless.money` unless explicitly
  overridden by configuration.
- Email addresses MUST stay hidden on the public alpha UI.
- The Email process MUST be offered on the same service surface as
  Session and Ticketing ([SEZS-0010](sezs-0010-ticketing-process.md)).

## Specification

### Routes

- `GET  /sezs/auth/email/health`
- `POST /sezs/auth/email/request`
- `POST /sezs/auth/email/verify`
- `GET  /sezs/auth/email/session`
- `POST /sezs/auth/email/logout`
- `POST /sezs/auth/email/bind-challenge`
- `POST /sezs/auth/email/bind`

### Issuance and verification

`request` accepts an email address, creates a one-time challenge, and
hands a message to the adapter. `verify` consumes that challenge and
establishes a session. `logout` ends it.

### Adapter

The adapter has one required method: send a message (from, to, subject,
body). Production plugs a single adapter behind the same interface. SMTP,
IMAP, and vendor SDKs, if used, live only in that adapter.

The email routes are mounted in `sezs-server` only when
`SEZS_EMAIL_ENABLE` is `1`, `true`, or `yes`; otherwise they answer 404.

`SEZS_EMAIL_PROVIDER` selects the adapter (`crates/sezs-server/src/email/sink.rs`):

| Provider | Behaviour |
| --- | --- |
| unset | `file` outside production; `none` in production (`SEZS_ENV` or `NODE_ENV` = `production`). |
| `file` | Writes each message to the outbox directory (`SEZS_EMAIL_OUTBOX_DIR`, default `<state_dir>/email-outbox`, files mode 0600). Ignored in production. |
| `smtp` | `SmtpSink` (lettre) sends to the MTA at `SEZS_EMAIL_SMTP_URL`: `smtp://host:port`, `smtp://host:port?tls=required`, or `smtps://host:port`, optional `user:pass@`. Plain SMTP is allowed only to a loopback MTA. A bad URL falls back to the unavailable adapter, and email sign-in then fails. |
| other / `none` | Unavailable adapter; `request` fails with `delivery_unavailable`. |

A delivery failure MUST NOT leave a usable challenge.

Development and local end-to-end behaviour:

- Unit tests and local dev use the file or memory sink, with no network
  egress.
- The no-mock local end-to-end environment (`feat/e2e-ephemeral-env`,
  `docs/E2E-ENV.md`) runs `SEZS_EMAIL_PROVIDER=smtp` against real local
  MTAs: the usher's MTA delivers to a guest MX, with per-guest
  subdomains. This is a local SMTP hop, not a vendor service.

Earlier revisions said the development adapter MUST be a file or memory
sink with no network egress. That rule still holds for unit tests. For
the local end-to-end environment, allowing SMTP to a loopback or
environment-local MTA is the recorded default in the open question E5;
confirming it is Austin's call (see Open Issues).


### Binding

`bind-challenge` and `bind` attach a verified passkey or ZID to the
email session, or refuse. They MUST NOT silently invent a binding.

### Lifetimes and rate limits

Implemented defaults (`crates/sezs-server/src/email/service.rs`):

| Parameter | Value |
| --- | --- |
| One-time code / link lifetime | 10 minutes |
| Bind challenge lifetime | 2 minutes |
| Email session lifetime | 12 hours |
| Rate-limit window | 15 minutes |
| Resend cooldown per address | 30 seconds |
| Code attempts per challenge | 5 |
| `request` per address and origin | 3 per window |
| `request` per IP | 30 per window |
| `verify` per address and origin | 5 per window |
| `verify` per IP | 60 per window |
| `bind` per session | 5 per window |
| Proof of work | `SEZS_EMAIL_POW_BITS` (default 0 = off); adaptive threshold default 0 = off; a PoW challenge lives 2 minutes and is single-use |

Email requests require an allowed origin and a non-empty `x-sezs-csrf`
header. Unlike the Session process, the email process does not accept
`x-sezs-frost` as the CSRF header. The code is 6 digits.

### Rate limits and store

The store MAY be the same SQLite WAL as Session
([SEZS-0010](sezs-0010-ticketing-process.md)). Rate limits MUST cover
request and verify. Persisted challenge files, if any, MUST be created
with restrictive permissions.

### Sessions, cookies, and roles

An email session is a separate session object from the Session process.
`GET /sezs/auth/email/session` returns `kind: "email"` and always
`role: "guest"`, `live: false`. Binding a passkey (`p256/passkey`) or ZID
(`ed25519/zid`) records the binding but does not grant a staff role,
because roles come only from a `terp-bech32` address
([SEZS-0010](sezs-0010-ticketing-process.md) "Role derivation").

The email cookie differs from the session cookie:

| | Session process | Email process |
| --- | --- | --- |
| Cookie name | `SEZS_COOKIE_NAME`, default `sezs_session` | fixed `sezs_splash` |
| `Path` | `SEZS_COOKIE_PATH`, default `/` | fixed `/` |
| `Secure` | when origin is `https://`, or `SEZS_COOKIE_SECURE` | when origin is `https://` |
| Signing secret | `SEZS_SESSION_SECRET` | `SEZS_EMAIL_SESSION_SECRET` (required in production) |

Because the names differ, an email sign-in and a ZID/passkey/ADR-036
sign-in set different cookies. Because the email `Path` ignores
`SEZS_COOKIE_PATH`, a deployment served under a base path (for example
`/alpha/sezs`) with `SEZS_COOKIE_PATH` set gets session and email cookies
on different paths. Logout of one does not clear the other.

Invariant (target): every sign-in method on one deployment MUST set and
clear its cookie with the same `Path`, and the relationship between the
email cookie and the session cookie (same cookie or separate) MUST be
specified. Aligning them is a code fix, not done here.


## Rationale

Keeping vendors out of the core crate follows the self-hosted email
decision and makes the process testable with a memory sink.

## Reference Implementation

- [`crates/sezs-server`](https://github.com/permissionlessweb/sezs/tree/main/crates/sezs-server)
  (provider adapter, no vendor SDK)

## Open Issues

- The production provider and DNS for `sezs@permissionless.money` are
  still an operational decision.
- Whether email sign-in is offered on the public alpha, or only on staff
  surfaces, follows the standing rule that email stays hidden on the
  alpha. The default product surface does not expose it; the process
  MAY mount `/sezs/auth/email/*` when email sign-in is explicitly enabled.
- SMTP in the local end-to-end environment versus the no-network dev rule
  (E5) needs confirmation.
- Cookie name and `Path` alignment between email and session (above).
- Email unbind and secondary-factor rotation are not implemented.

### Stability fixes needed (code and CI)

These are recorded for implementers. None is fixed by this document.

1. Make the email cookie honour `SEZS_COOKIE_PATH` and decide whether it
   shares the session cookie name (`crates/sezs-server/src/email/service.rs`).
2. Wire the auth end-to-end tests `apps/sezs/src/auth/e2e-node.mjs` and
   `e2e-http.mjs` (`pnpm test:auth`) into CI. They need the front end on
   `:3051` and are not in CI (`docs/CI.md` gap 6).
3. The email adapter entry in `apps/sezs/src/auth/adapters/registry.ts`
   shows the status "Email sign-in is not available on this build." even
   though the server mounts email when `SEZS_EMAIL_ENABLE` is set. The
   status SHOULD reflect server availability.
4. `apps/sezs/src/auth/ARCHITECTURE.md` described a removed runtime; it is
   rewritten in this revision to match the server.
