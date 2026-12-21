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
| `POST /sezs/v2/links/ambassador` | coordinator session | Mint a root RedPallas checkout link (`DelegationDepth::Root`) with bounded fan-out `n`, TTL, and optional diversified Orchard address. |
| `POST /sezs/v2/links/delegate` | link holder | Delegate a 1-hop child link (`DelegationDepth::OneHop`) from an active root link; multi-hop chains are rejected. |
| `POST /sezs/v2/links/share` | paid ticket holder | Mint a blinded, privately linkable 1-hop purchaser share link bound to a paid ticket commitment. |
| `POST /sezs/v2/refund/invalid-link` | buyer with ownership proof | Claim a 95% refund (5% anti-DoS fee) to a fresh shielded Orchard/Sapling address for a payment with an invalid/spoofed/exhausted link. |
| `GET /sezs/v2/links/telemetry` | coordinator session | Link-level scalper/burst telemetry (invalid/expired/exhausted counts by link hash; zero buyer PII). |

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

Hardened backend door admission (`crates/sezs-server/src/ticketing/door.rs`):

- **Persistence (P1 across restarts):** The door book is backed by SQLite
  (`door-admissions.sqlite`) with atomic `UNIQUE` constraints on both
  `door_admissions(commitment)` and `door_admissions(nullifier)`. Server
  restarts preserve every admission, cancellation, and refund.
- **Fail-closed verification (`DoorAdmissionMode`):** Production defaults
  to `DoorAdmissionMode::VerifiedProofAndConsent`, requiring non-empty
  `proof`, `consent`/`consentSig`, and 32-byte hex `nullifier` on
  `POST /sezs/v2/door/consume`. `DoorAdmissionMode::LabUnsignedOverride`
  is rejected whenever `SEZS_ENV=production` or `NODE_ENV=production`.
- **Role boundary:** Only `terp-bech32` (ADR-036) sessions resolve a
  live contract role (`SessionRole::{Admin, Coordinator, FrostAdmin, Usher}`).
  ZID and passkey sessions remain `SessionRole::Guest` and receive 403
  `not_usher`.
- **Chain reconciliation:** On-chain `ConsumeTicket` (proof against the
  published root, consent, nullifier recorded by the contract) remains the
  third-party-verifiable admission; automatic reconciliation between the
  SQLite door book and chain state remains an Open Issue.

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

### Checkout links, referrals, and invalid-link refunds

Implemented in `crates/sezs-server/src/ticketing/referrals.rs`,
`crates/sezs-server/src/ticketing/v2.rs`, and
`crates/sezs-zec-watcher/src/{memo,scan,report}.rs`.

1. **RedPallas one-hop delegation certificates (`zakura-reddsa`):**
   - Mounted directly onto Orchard's `reddsa::orchard::SpendAuth` curve
     (Pallas) already compiled in `circuits/sezs-ticket-v2`.
   - Each `CheckoutLink` carries `DelegationDepth::{Root, OneHop}`,
     `LinkOrigin::{AmbassadorRoot, DelegatedChild { parent_hash }, PurchaserShare { parent_hash }}`,
     bounded `FanOut` (`n`), expiry (`expires_at_ms`), rerandomized
     verification key, and RedPallas signature.
   - Strict 1-layer association: a `Root` link may delegate up to `n`
     `OneHop` child links (`POST /sezs/v2/links/delegate`), and a paid
     ticket holder may mint a blinded `PurchaserShare`
     (`POST /sezs/v2/links/share`). Attempting to delegate from a
     `OneHop` link fails with `max_depth_exceeded`, preventing
     multi-hop attribution graphs.
   - Certificates encode into URL `#fragment` tokens (never sent in HTTP
     referers) and verify offline over BLE or air-gapped relays.

2. **Payment binding and anti-DDoS gating:**
   - `POST /sezs/v2/invoice` enforces per-link rate limits, a pending
     invoice cap, stale pending-invoice expiry, and link validation when
     the referral gate is active.
   - Payment binding supports per-link diversified Orchard addresses
     (`DiversifierTag`, 11-byte hex extracted from
     `v_received_outputs.diversifier` when present) with deterministic
     memo fallback `sezs1:<C>;l:<16-hex-tag>` parsed by
     `sezs-zec-watcher` (`link_tag_of`).
   - `IngestPolicy::RequireLiveInvoice` is the default everywhere:
     unsolicited orphan leaves without a live invoice are rejected.

3. **95% invalid-link refund queue and scalper telemetry:**
   - Unified `RefundSchedule::{VoluntaryBuyer80, InvalidLink95}`:
     payments arriving with a missing, malformed, forged, expired,
     exhausted, or revoked link are **never** admitted to the guest list.
   - Instead, `record_invalid_link_payment` marks the invoice
     `invalid_link_refund_eligible`, queues a 95% refund (5% anti-DoS
     slash, `500 bps`), and records link-hash burst counters (zero buyer
     PII) readable by coordinators at `GET /sezs/v2/links/telemetry`.
   - Because shielded senders are invisible on-chain, the buyer claims
     the 95% refund to a fresh shielded Orchard/Sapling address via
     `POST /sezs/v2/refund/invalid-link` authorized by their ticket
     secret (`OwnershipProof`, verified against commitment `C`).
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
- Door authority: backend `POST /sezs/v2/door/consume` is now SQLite-persisted
  and requires proof, consent, and nullifier in production
  (`DoorAdmissionMode::VerifiedProofAndConsent`); automatic reconciliation
  between the SQLite door book and on-chain `ConsumeTicket` remains open.
- PQ envelope suite identifiers, downgrade rules, and key rotation by
  `pq_epoch` are not specified. Whether PQ tickets means PQ-sealed
  envelopes, PQ consent and usher signatures, or both, is not decided.
- Staff sign-in depends on ADR-036 (`terp-bech32`), because only that
  session kind can hold a role. Whether ZID or passkey identities should
  be linkable to a chain role is not decided.
- Whether older `sezs1://ticket?…` URIs remain accepted, and for how long,
  is listed here as open; no schedule exists.
- Accepted production rails are ZEC and, where configured, Penumbra.
  Historical ETH/Base rails are rejected on write by the contract
  ([SEZS-0003](sezs-0003-session-coordinator.md)).
