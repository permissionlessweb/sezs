```
ZIP: SEZS-0010
Title: Ticketing Process
Owners: SEZS contributors <noreply@permissionless.money>
Status: Draft
Category: Interface
Created: 2026-11-24
Last-Updated: 2026-12-21
License: Apache-2.0
```

Conformance keywords follow [BCP 14](https://www.rfc-editor.org/info/bcp14) ([RFC 2119](https://www.rfc-editor.org/rfc/rfc2119), [RFC 8174](https://www.rfc-editor.org/rfc/rfc8174)), as adopted with the ZIP document conventions in [SEZS-0000](sezs-0000.md).

## Definitions

- **Ticketing process.** The backend service that issues invoices, watches
  payment, publishes [ticket leaves](sezs-0003-session-coordinator.md) and
  guest-list roots, and serves public ticket-v2 reads. On-chain admission
  is `ConsumeTicket`
  ([SEZS-0003](sezs-0003-session-coordinator.md)). The deployed server also
  admits guests in its own door book through `POST /sezs/v2/door/consume`;
  see "Door admission" below.
- **Valid ticket.** A ticket that is paid and issued, has not been
  cancelled or refunded, and has not been admitted.
- **Payment watcher.** `sezs-zec-watcher`, a view-only process that holds
  the event wallet's Zcash full viewing key (UFVK) and reports confirmed
  memo-matched payments to this process.
- **Sealed ticket envelope.** Ciphertext of a ticket's inner payload
  (including the secret), sealed by the holder to the holder's own ZID.
  This process stores it and cannot open it.
- **Door book.** The in-memory ticket lifecycle kept by `sezs-server`
  (`crates/sezs-server/src/ticketing/{door,lifecycle}.rs`) that records
  issued, paid, admitted, cancelled, and refunded flags per commitment.

## Abstract

This document specifies the Ticketing Process: the server-side behaviour
that sits between an accepted-rail payment and an on-chain guest-list leaf,
together with the holder-facing flows that accompany the circuit in
[SEZS-0001](sezs-0001-ticketing-circuit.md) — invoice memo encoding, ticket
QR presentation, holder consent at the door, and on-chain verification of
a consume proof against a published root. The process may see commitment
memos and the public leaf list. It MUST NOT learn ticket secrets. Combined
with [SEZS-0001](sezs-0001-ticketing-circuit.md) and
[SEZS-0003](sezs-0003-session-coordinator.md), it is the subject of Quint
properties P1 (admit at most once) and P3 (cancel/refund exclusive with
valid). Staff and holder login sessions are specified here; email login is
[SEZS-0012](sezs-0012-email-process.md).

## Motivation

A single process specification lets the ticketing implementation
(`crates/sezs-server` and the hash-market `TicketingProcess` trait) be
judged against one set of rules: what the server may observe, how a paid
leaf becomes a published root, and how a holder presents and consents to
consume a ticket without giving the process the opening.

## Privacy Implications

The process observes payment memos that include `C`, builds the public
leaf list, and publishes roots. It MUST NOT receive, store, or log the
ticket secret, nullifier openings, or holder consent keys. Root
publication MAY use a service key until the admin FROST path in
[SEZS-0003](sezs-0003-session-coordinator.md) is the only path; that does
not relax the secret-handling rule. Login-session cookies and passkey
material are staff or guest login state, not ticket openings, and are
specified under Session below.

## Requirements

- The process MUST NOT store ticket secrets.
- After observed payment of an invoice whose memo is `C`, the process
  MUST register that leaf and MUST publish a guest-list root that includes
  it, subject to the contract's epoch rules.
- The process MUST NOT mark a ticket admitted on chain; only a successful
  `ConsumeTicket` does that. A backend door admission (see "Door
  admission") is a server-side record and MUST NOT be described as an
  on-chain consume.
- Only the payment watcher MAY report a payment. Payment status MUST NOT
  be settable from a browser or from the public network path.
- A cancellation or refund MUST take a ticket out of the valid set and
  MUST NOT leave it both valid and refunded (P3).
- The Ticketing, Session, and Email processes MUST be offered as one
  service surface. They MUST NOT run as competing independent listeners
  for the same routes.

## Specification

### Invoice memo and QR

A v2 invoice asks the buyer to pay in ZEC to a shielded address with a memo
that is only the commitment: `sezs1:` plus hex of `C`. The invoice MUST NOT
include a ticket public key or a nullifier. The secret is derived on the
holder's device with a KDF; it is never sent to the ticketing process.

The holder shows a single static ticket QR (v3, bech32m, prefix `sezs3`)
that carries the ticket opening (the secret), the sku when it is not the
default, and an 8-byte event tag. Older `sezs1://ticket?…` URIs MAY still
be accepted; how long that compatibility remains is an Open Issue.

Public leaf lists advertise a `root` computed by `sezs-ticket-v2::GuestTree`
(`P128Pow5T3`), as specified in
[SEZS-0001](sezs-0001-ticketing-circuit.md). Test vectors that were computed
against a different Poseidon constant set MUST be left as a lock on that
legacy module; they MUST NOT be rewritten to look like production roots,
and they are not a second source of truth for the circuit.

### Invoice, watch, and leaves

The process issues a v2 invoice as above. It watches the configured rail
for that memo. After payment is observed as a server-side fact (the
browser MUST NOT be trusted to assert payment), it:

1. records the paid commitment,
2. serves the public leaf list at `GET /sezs/v2/leaves`,
3. publishes the root with `UpdateGuestRoot` (see
   [SEZS-0003](sezs-0003-session-coordinator.md) for the signature rule).

#### Payment watcher (`sezs-zec-watcher`)

For the ZEC rail, payment is observed by `crates/sezs-zec-watcher`
(introduced on `fix/payments-zec-mainnet`, merged into `feat/unified`):

- It is view-only: it holds the event wallet's UFVK, never a spending key.
- It scans compact blocks from a lightwalletd server
  (`SEZS_ZEC_LIGHTWALLETD`; `SEZS_ZEC_NETWORK` is `main` or `test`), fetches
  the full transactions that pay the event wallet, and reads each memo.
- For a memo `sezs1:<C>` it reports `{commitment, txid, amountZat, height}`
  once the payment has `SEZS_ZEC_MIN_CONF` confirmations (default 3, at
  least 1). The watcher only reports; `sezs-server` decides settlement.
- It posts to `POST /sezs/v2/paid` (and `POST /sezs/v2/seen` for mempool
  sightings) with a bearer token read from `SEZS_WATCHER_TOKEN_FILE` (at
  least 32 characters, mode 0600).
- `sezs-server` accepts those two routes only with that token and only on
  a direct loopback call. A request that carries proxy headers
  (`X-Forwarded-*`, `Forwarded`) is refused even with a valid token.
  Without a configured token both routes answer 404.
- A ZEC report with `amountZat` is recorded by `record_zec_payment`:
  payments add up per invoice, are idempotent per txid, never create an
  invoice, and settle the invoice when the total reaches the quote less
  the underpay tolerance. Below that the invoice is `underpaid`.
- A cents-only report uses the lab ingest path `ingest_paid_leaf` and is
  refused in production (`amount_zat_required`). Outside production, that
  path can rebuild a paid leaf for a commitment with no live invoice
  (`rebuilt-<C prefix>`), and such a rebuilt invoice cannot authorize a
  refund.

`GET /sezs/v2/paid?commitment=<C>` is the public read of an invoice's
payment status.

#### Routes

Related routes, which implementations MUST preserve or advertise a mapping
for:

| Route | Who calls it | Purpose |
| --- | --- | --- |
| `POST /sezs/v2/invoice` | buyer | Issue a v2 invoice; returns `refundToken` once. |
| `GET /sezs/v2/leaves` | public | Public leaf list and root, per event (`?eventId=`). |
| `POST /sezs/v2/envelope` | holder | Store a sealed ticket envelope by `invoiceId`. |
| `GET /sezs/v2/envelope?invoice=<invoiceId>` | holder | Read stored envelopes for an invoice. |
| `GET /sezs/v2/paid?commitment=<C>` | public | Payment status of an invoice. |
| `POST /sezs/v2/paid`, `POST /sezs/v2/seen` | watcher only | Report a confirmed payment or a mempool sighting. |
| `POST /sezs/v2/cancel`, `POST /sezs/v2/refund` | buyer with `refundToken` | Cancel an unpaid invoice; refund a paid ticket. |
| `POST /sezs/v2/door/consume` (alias `POST /sezs/door/consume`) | door session | Backend door admission. |
| `GET /sezs/v2/door/config` | door client | Public door facts: suite, payment policy, events, and `domain`, `doorAuthPubkey`, `eventId` when set. |

`POST /sezs/v2/door/prepare` existed in the removed Node splash. The Rust
server has no prepare step; the v3 client derives the usher auth text
locally.

One server can hold one guest tree per event.

### Sealed ticket envelopes

A holder MAY seal the ticket secret to the holder's own ZID and store the
ciphertext with this process, so the ticket can be recovered on another
device. The inner payload is `sezs-ticket-envelope-v1` and contains the
secret; the process MUST only ever receive the public record.

`POST /sezs/v2/envelope` body: `invoiceId`, `ciphertext`, and optionally
`ephemeral_pubkey`, `pq_epoch`, `pq_suite`, `origin`.

- The envelope is addressed by `invoiceId` only. A body or query that
  names a `commitment` (32-byte hex) as the key is refused with
  `v2_envelope_by_invoice_only`. An unknown invoice is `unknown_invoice`;
  an empty ciphertext is `bad_ciphertext`.
- Bodies with secret fields are refused with 400.
- The stored record is `{invoiceId, ciphertext, ephemeral_pubkey,
  pq_epoch, pq_suite, origin, storedAt}`. The server defaults `pq_epoch`
  to 0 and `pq_suite` to null. It does not store a `postQuantum` flag.
- The process MUST NOT decrypt, and MUST NOT require the ability to
  decrypt, an envelope.

See "Post-quantum ticket flows" for the PQ fields.

### Consent and on-chain verification

Consent is RedPallas under `rk`, the spend-authorizing key bound into the
circuit as a public input ([SEZS-0001](sezs-0001-ticketing-circuit.md)).
Two transports are specified:

- **Live.** The usher issues a challenge: `sezs-door-v2\0` plus
  `event_id_fp`, `domain_fp`, a 16-byte nonce, `issued_at` as a big-endian
  `u64`, and the usher address. The holder signs under `rk`. The session
  contract checks a time window of ±600 seconds and that the transaction
  sender is that usher.
- **Printed.** The message is `sezs-print-v2\0` plus `event_id_fp`,
  `domain_fp`, `N`, and `door_auth_pubkey`. The client sends only the
  signature. The contract recomputes the message. The printed payload
  MUST NOT carry a client-supplied message field.

Only an on-chain usher MAY submit `ConsumeTicket` (see
[SEZS-0003](sezs-0003-session-coordinator.md)). The session contract
verifies the Halo2 bundle with the on-chain verifier selected for the
session (`zkid` / `SetGuestRootVk`). Consume MUST fail closed when no
verifier is set or when the root is unknown. Ushers MUST NOT be able to
issue or forge a commitment or a nullifier (property P2 in
`docs/specs/quint/usher_authority.qnt`).

The on-chain path above is the specified admission. What the deployed
backend does at the door is different; see the next section.

### Door admission (backend) and its security boundary

`POST /sezs/v2/door/consume` (alias `POST /sezs/door/consume`) admits a
ticket in the server's **door book**. It does not submit, relay, or check
a `ConsumeTicket`.

What the server does:

1. Resolve the caller's authority from the HttpOnly session cookie
   (`SessionService::authority`). A request header never grants door
   authority; the old Node desk's header-based `canDoor` was removed in
   `fix/session-role-authz`.
2. Treat the caller as a door role only if the live role is `usher`,
   `coordinator`, `admin`, or `frost_admin`. Otherwise the caller is
   `guest` and the request fails with 403 `not_usher`.
3. Read the commitment from `commitment`, `ticket`, or
   `consume.commitment` in the body.
4. Admit it in the door book if it is issued (paid) and not admitted,
   cancelled, or refunded. Otherwise `cannot_admit`. Success returns
   `{ok: true, admitted: true, p1}`.

What the server does **not** do: it does not read or verify the Halo2
proof, the nullifier, the root, the holder's consent signature, or the
usher auth envelope, even though the v2/v3 clients send them. It does not
check that the person at the door holds the ticket secret.

Security boundary and remaining gap:

- The commitment `C` is public: it is in the payment memo and in
  `GET /sezs/v2/leaves`. Anyone with a door-role session can therefore
  admit any paid ticket by naming its `C`, without the holder being
  present and without consent. Ushers are trusted for admission in
  [SEZS-0001](sezs-0001-ticketing-circuit.md), but this path also lets a
  door-role session admit a ticket the holder never presented, and it
  records admission against the public `C` rather than the unlinkable
  nullifier `N`.
- On-chain `ConsumeTicket` (proof against the published root, consent,
  nullifier recorded by the contract) remains the only admission that is
  verifiable by third parties. The backend door book and the chain are not
  reconciled by any code in this tree.
- The door book is in memory. A server restart forgets admissions,
  cancellations, and refunds in that book, so P1 (admit at most once) and
  P3 hold only for the lifetime of the process unless the book is rebuilt.
- Only `terp-bech32` (ADR-036) sessions can hold a door role (see
  "Session"). A ZID or passkey session signed in as an usher stays `guest`
  and is refused at the door.

Until this gap is closed, implementations MUST treat backend door
admission as an operator-trusted check-in record, and MUST NOT claim that
it provides the proof-and-consent guarantees of on-chain `ConsumeTicket`.
Which of the two is authoritative is an Open Issue for Austin.

### Cancellation and refund

A cancelled or refunded ticket MUST be removed from the valid set. If a
leaf was already published, the process MUST NOT silently keep treating
that ticket as admissible. The exact on-chain compensation (a later root
that omits the leaf, a spent-nullifier of a session-coordinator-authorised
kind, or a refused consume at the door only) is an Open Issue; whatever
path is chosen MUST satisfy P3.

Refund terms (v2, `crates/sezs-server`):

- A refund returns 80% of the paid amount. The server keeps 20% as a
  processing fee (`feeBps = 2000`) and computes both numbers; a client
  amount is never trusted.
- The buyer MUST present the refund capability issued once with the
  invoice. The commitment alone is public (it is on the guest list) and
  MUST NOT authorize a cancel or refund.
- A paid ticket MUST NOT be cancelled for free; cancel is only for an
  unpaid invoice. A refund MUST NOT run after the door admits, and MUST
  NOT run twice.
- The payout follows the original payment rail. This process records the
  split and invalidates the ticket; it does not move funds or invent a new
  destination. Automating the rail payout remains an operator step.

### Checkout links, referrals, and invalid-link refunds (reserved)

**Reserved. Not specified and not implemented.** A design for ambassador
and purchaser checkout links (recursive, blinded, one layer per link), for
ticket DDoS and scalper resistance, and for returning 95% of the payment
when a checkout link is not valid, is under research. The cryptographic
choice is not made, so this document does not define link tokens, memo
extensions, blinding, or refund destinations for that flow.

When that design is decided, this section will specify at least:

- where a checkout-link tag is carried (for example in the invoice memo
  beside `sezs1:<C>`), and how the invoice route and the watcher ingest
  path both check it;
- how link validity, fan-out, layers, and expiry are recorded;
- how the invalid-link refund differs from the 80% refund terms above,
  and how the buyer authorizes a refund destination.

Until then, the refund terms above remain the only specified refund rule,
and `POST /sezs/v2/invoice` has no link check.

### Post-quantum ticket flows

Post-quantum support touches three separate layers. They MUST NOT be
conflated.

#### 1. Sealed envelopes (hybrid X-Wing)

The holder seals the ticket secret to the holder's own ZID with
`zafu_encrypt`. As documented in `apps/sezs/docs/ZAFU-ZID-ZIRC-TICKETS.md`,
Zafu uses a classical sealed box (X25519, HKDF-SHA256, AES-256-GCM), or a
hybrid X-Wing box (X25519 + ML-KEM-768) when the recipient's
`recipient_pq` / `pq_pubkey` is set. The public record carries:

| Field | Meaning |
| --- | --- |
| `pq_epoch` | Key-rotation epoch of the recipient's PQ key. Default 0. |
| `pq_suite` | Identifier of the sealing suite, or null. No suite identifiers are registered in this repository. |
| `postQuantum` | Client-side flag. The legacy client envelope store also infers it from an empty `ephemeral_pubkey`. The Rust server neither stores nor returns it. |

- The in-repo lab provider (`apps/sezs/src/zafu/lab-provider.mjs`) is
  classical X25519 only. It refuses `recipient_pq` and refuses to open an
  X-Wing box. A PQ envelope path is therefore only exercised with a real
  Zafu wallet.
- A client MUST NOT silently fall back to a classical box when the holder
  asked for PQ sealing. The lab provider's refusal is the intended
  behaviour.
- The server stores `pq_epoch` and `pq_suite` as opaque metadata. It does
  not validate them.

#### 2. Guest consent (Bonsai)

In the next-generation circuit tracks (`circuits/consent-bonsai`), guest
consent is a pure Bonsai signature (ZPQ-SHA2-160, regular key mode,
stateless, no classical hybrid), domain-tagged
`sezs-guest-consent-v1\0`. The 7,812-byte signature is verified by the
CosmWasm host, not inside the circuit; each circuit commits the 40-byte
Bonsai public key into a public digest. Usher scan signatures use a
separate context, `sezs-usher-egress-v1`, framed as
`[len] || context || ticket || event || body`.

ZPQ-SHA2-160 is marked research code in `e2e/bonsai`. The Halo2 v2 door
consent specified above (RedPallas under `rk`) is unchanged.

#### 3. Account authenticator chain (Bonsai BPQ and Ed448)

`feat/e2e-bonsai` adds an on-chain scenario (`e2e/bonsai/src/bpq.rs`,
`bonsai-e2e bpq`) for smart-account authenticators. It checks, on a real
chain:

- the pinned Bonsai wasm code hash
  `f5751c21647e7c0055e78e1b219bb72016ac8a37cbed929a4aca558971985cbe`;
- an Ed448 authenticator accepts a valid signature, rejects a flipped
  signature, and rejects a non-canonical (dirty) public key;
- a classical composite leaf blocks `MsgRevokeClassical`;
- after revoke, a send with no extension or with a classical signature is
  rejected, adding classical or composite authenticators is rejected, and
  selecting Ed448 fails because a top-level Bonsai authenticator is
  required;
- the last post-quantum authenticator cannot be removed while BPQ is
  active; `MsgDeactivateBPQ` then allows removal;
- `MsgDeactivateBPQ` and `MsgRemoveAuthenticator` in one transaction need
  the Bonsai authenticator.

This is account authentication on the session chain. It is not ticket
sealing and not door admission, and no ticket route depends on it today.

#### Proof system

The Halo2 IPA circuit in [SEZS-0001](sezs-0001-ticketing-circuit.md) is not
post-quantum. The hash-based Ligerito/Flock ticket proof in
`circuits/ligerito-tree` is the candidate next-generation door proof.

### Session (staff and holder login)

Session routes:

- `POST /sezs/session/challenge`
- `POST /sezs/session/verify`
- `GET /sezs/session/me`
- `POST /sezs/session/logout`
- `GET /sezs/session/health`
- `GET /sezs/v2/event/roles`

#### Sign-in methods

Three verifiers are implemented (`crates/sezs-server/src/session/`). The
challenge `kind` selects one; if `kind` is omitted, the challenge is
`adr036` when the body has `address` or `artist_id`, otherwise `zid`.

| Challenge `kind` | Session `kind` | Proof | Notes |
| --- | --- | --- | --- |
| `zid` | `ed25519/zid` | Zafu ZID ed25519 signature over the domain-separated challenge | Primary holder sign-in. |
| `passkey` | `p256/passkey` | WebAuthn assertion (P-256) over a 32-byte challenge, bound to the RP ID resolved for the origin | The front end seals a browser key to the passkey PRF and fails closed if PRF is unavailable. |
| `adr036` | `terp-bech32` | ADR-036 `signArbitrary` secp256k1 signature by a `terp1...` address | The only method that carries a chain address. Used by the artist desk / chain wallet path. |

Email sign-in is a fourth path with its own routes and session; see
[SEZS-0012](sezs-0012-email-process.md).

Challenges are single-use and expire after 2 minutes. The verify step
checks that the challenge kind and, for `adr036`, the address match.
A successful verify issues a new session and revokes the caller's previous
session if one was presented.

#### Role derivation

Role is never taken from the request. `SessionService::authority` reads
the HttpOnly session cookie, verifies the signed token, checks that the
token's origin is allowed and that the session is active, then:

| Session | Role |
| --- | --- |
| No cookie, bad or expired token, foreign origin, revoked session | anonymous |
| `ed25519/zid`, `p256/passkey` | `guest` (no chain address) |
| `terp-bech32`, address listed as curator or coordinator in the event contract `roles {}` view | `coordinator` |
| `terp-bech32`, address listed as usher | `usher` |
| `terp-bech32`, address not listed | `guest` |
| Any session, no event contract configured | `guest` |
| `terp-bech32`, role lookup failed | authority fails closed: gated routes answer 503 `role_query_failed`; `/session/me` reports `guest` with `source: "query_failed"` |

The lookup is live on each request, so removing an address from the
contract takes effect without a new sign-in. `?contract=` selects which
allowed event contract is read.

The live contract reader returns `coordinator`, `usher`, or `guest`.
Door admission accepts `usher`, `coordinator`, `admin`, and
`frost_admin`. Payroll and auction routes accept `admin`, `coordinator`,
and `frost_admin`. `admin` and `frost_admin` are accepted by those gates
but are not produced by the contract reader.

Email sessions always report `role: "guest"`. Binding an email session to
a passkey or ZID does not change authority, because neither of those
session kinds carries a chain address.

#### Lifetimes, limits, and request checks

| Parameter | Value |
| --- | --- |
| Challenge lifetime | 2 minutes |
| Session lifetime | 12 hours (`Max-Age` 43200) |
| Rate-limit window | 15 minutes |
| `challenge` per IP | 30 per window |
| `verify` per IP | 60 per window |
| roles read per IP | 120 per window |
| Request body | at most 8 KiB, 5 s read timeout |

Rate-limited requests get 429 with `retry-after: 60`.

- Challenge and verify require an allowed origin (`origin_refused`
  otherwise). Default allowed origins are `http://127.0.0.1:3051` and
  `http://localhost:3051`.
- State-changing session requests require a non-empty `x-sezs-frost` or
  `x-sezs-csrf` header (`csrf_required`).
- Sessions, challenges, passkeys, and rate limits are stored in a local
  SQLite WAL. No third-party custody. Implementations MUST keep this
  schema or provide a migration.

#### Session cookie

- Name: `SEZS_COOKIE_NAME`, default `sezs_session`.
- Attributes: `Path=<SEZS_COOKIE_PATH>` (default `/`), `HttpOnly`,
  `SameSite=Strict`, and `Secure` when the origin is `https://` (or as
  forced by `SEZS_COOKIE_SECURE`).
- Invariant: the cookie that a sign-in sets and the cookie that logout
  clears MUST use the same name and `Path`, or logout leaves the session
  cookie in the browser. All sign-in methods on one deployment MUST agree
  on `Path`. See [SEZS-0012](sezs-0012-email-process.md) for the email
  cookie, which currently differs.

## Rationale

Splitting "watch payment and publish leaves" from "verify a proof and
store `N`" keeps the backend out of admission. Property P3 is stated here
because refund is a backend and policy action; the circuit only knows
nullifiers. Invoice memos, QR, consent, and verifier use belong here
because they are process and contract-interaction flows, not circuit
encodings.

## Reference Implementation

- Ticketing and session: [`crates/sezs-server`](https://github.com/permissionlessweb/sezs/tree/main/crates/sezs-server),
  with traits in hash-market.
- Client libraries: `apps/sezs/src/ticket/`
- Circuit encodings: [SEZS-0001](sezs-0001-ticketing-circuit.md)
- Models: `docs/specs/quint/ticket_lifecycle.qnt`,
  `docs/specs/quint/door_consume.qnt`
- Payment watcher: `crates/sezs-zec-watcher`
- Bonsai consent and authenticator chain: `circuits/consent-bonsai`,
  `e2e/bonsai`

## Open Issues

- The on-chain representation of refund after a leaf is published is not
  decided.
- Door authority: whether backend `POST /sezs/v2/door/consume` stays an
  operator-trusted admission, or the door must verify the proof and
  consent and/or submit on-chain `ConsumeTicket`, is not decided. The
  backend door book is also not persisted across restarts.
- PQ envelope suite identifiers, downgrade rules, and key rotation by
  `pq_epoch` are not specified. Whether PQ tickets means PQ-sealed
  envelopes, PQ consent and usher signatures, or both, is not decided.
- The recursive blinded referral and 95% invalid-link refund design is
  reserved (see above).
- Staff sign-in depends on ADR-036 (`terp-bech32`), because only that
  session kind can hold a role. Whether ZID or passkey identities should
  be linkable to a chain role is not decided.
- Whether older `sezs1://ticket?…` URIs remain accepted, and for how long,
  is listed here as open; no schedule exists.
- Accepted production rails are ZEC and, where configured, Penumbra.
  Historical ETH/Base rails are rejected on write by the contract
  ([SEZS-0003](sezs-0003-session-coordinator.md)).
