# Expected user actions → e2e coverage

Every row is something a user (guest, usher, coordinator, admin) is expected to
do. "Covered" means a test asserts it through the same interface the product
uses, and it is green in the job named in the last column.

| # | User action | Spec | Where it is exercised | CI |
| --- | --- | --- | --- | --- |
| 1 | Load the lineup / tickets pages | SEZS-0005, 0010 | `apps/sezs` unit tests + `next build` | `js` |
| 2 | Guest requests a ticket (invoice + `sezs1:` memo + URI) | SEZS-0010 | `e2e/user-journeys.e2e.mjs` "a guest buys a ticket"; `tests/ticketing_parity.rs` | `e2e-unit` |
| 3 | Invoice refuses correlators and secret fields | SEZS-0010 | same file, first assertions; `ticketing_parity.rs` | `e2e-unit` |
| 4 | Guest pays; paid leaf is appended and root published | SEZS-0010, 0011 | `user-journeys` invoice→paid→leaves; `p128_pow5t3_tree_root_parity.rs` | `e2e-unit` |
| 5 | Public leaf list leaks no invoice link or secret | SEZS-0010 | `user-journeys`; `ticketing_parity.rs` paid leaves are append-only | `e2e-unit` |
| 6 | Door refuses anonymous and forged authority | SEZS-0010 (P2) | `user-journeys` "door refuses anonymous and forged authority"; `tests/p2_ushers_cannot_issue_or_forge.rs` | `e2e-unit` |
| 7 | Usher admits a paid ticket exactly once | SEZS-0010 (P1) | `user-journeys` usher leg (`SEZS_E2E_USHER=1` + instantiated contract); `tests/p1_admit_at_most_once.rs` | `e2e-chain` where a terpd is present |
| 8 | Cancel / refund removes a ticket from the valid set | SEZS-0010 (P3) | `user-journeys`; `tests/p3_cancel_refund_exclusive.rs` | `e2e-unit` |
| 9 | Staff signs in (ZID/ADR-036, passkey) and sees a role | SEZS-0003 | `e2e/user-journeys` usher leg via `e2e/staff-login.mjs`; `tests/session_parity.rs` | `e2e-chain` where a terpd is present |
| 10 | Session challenge is single-use and origin-bound | SEZS-0003 | `tests/session_parity.rs`; `user-journeys` uses the real origin policy | `rust` |
| 11 | Non-members cannot read or move payroll | SEZS-0022 | `user-journeys` "payroll refuses non-members"; `tests/session_role_authz.rs` | `e2e-unit` |
| 12 | Coordinator runs invites → register → amounts → batch → FROST → execute | SEZS-0022 | `tests/session_role_authz.rs`; `src/frost/admin-set.test.mjs` (DKG + sign) | `rust`, `e2e-unit` |
| 13 | Admin FROST set / jobs endpoints are gone, not half-exposed | SEZS-0022, admin.md | `user-journeys` "retired Node admin endpoints stay retired" | `e2e-unit` |
| 14 | Payment rails stay loopback-only and never write "paid" from the browser | SEZS-0010 | `user-journeys` "payment rails"; `src/pay/browser-paid-forge.test.mjs` | `e2e-unit` |
| 15 | Email sign-in: request → code → verify → session → logout (and a used code cannot be replayed) | SEZS-0012 | `user-journeys` email leg against the dev file sink; `tests/email_parity.rs`; `src/auth/emailAuth.test.mjs` | `e2e-unit` |
| 16 | Usher BLE outpost grant/consume framing | SEZS-0020, 0021 | `src/ble/{messages,verify}.test.mjs` (protocol only) | `js` |
| 17 | Private auction | SEZS-0007 | none — spec is explicitly unimplemented | — |

## Removed, with their guarantees kept

Six e2e files targeted the removed Node splash (`/__splash/*`, `:3051`
proxying, `:3052` sessions) and one drove a Chrome walkthrough of it. They
were deleted rather than left permanently skipped. What they asserted now
lives here:

| Was | Now |
| --- | --- |
| `admin-gate.e2e.mjs` | `user-journeys` "door refuses anonymous and forged authority" + "retired Node admin endpoints stay retired" |
| `guest-flow.e2e.mjs` | `user-journeys` guest journey, plus the `js` job's `next build` |
| `ticket-consume-v3.e2e.mjs` | `user-journeys` paid→leaf→door; `tests/p1_admit_at_most_once.rs` |
| `ticket-v2-chain.e2e.mjs`, `ticket-v2-flow.e2e.mjs` | `tests/p128_pow5t3_tree_root_parity.rs`, `tests/ticket_v2_*`, `user-journeys` leaves |
| `usher-ble-device.e2e.mjs` | `src/ble/{messages,verify}.test.mjs` (protocol), `user-journeys` usher leg (admit-once) |

The dead half of the old splash backend went with them: `ticket-v2.mjs`,
`ticket-leaves.mjs`, `root-publisher.mjs`, `chain-watchers.mjs`,
`consume-relay.mjs`, `live-roles.mjs`, `broadcast-tx.mjs`, `chain-tx.mjs`,
`guest-root.mjs` and their tests. `dev/splash/{lib,guards,envelopes,
ticket-pay,usher-group,chain-payouts}.mjs` stay because `src/` still imports
them for session readiness and envelope helpers.

## Contract guard

`apps/sezs/src/pay/invoice.test.mjs` fails the build when a client `fetch`
targets a `/sezs/*` path the Rust router does not serve, or when any app source
mentions the removed splash. It caught four live 404s on its first run:

- checkout posted invoices and root publishes to `/__splash/api/v2/*`
- paid polling used `?c=` while the server reads `?commitment=`
- envelope calls used `/sezs/ticket/envelope` instead of `/sezs/v2/envelope`
- print consent called `/sezs/door/config` instead of `/sezs/v2/door/config`

## Unserved by design

| Client surface | Status |
| --- | --- |
| `/sezs/frost/admin-set`, `/sezs/frost/jobs` | Retired in SEZS-0022; the FROST desk runs locally. `user-journeys` asserts the 404 stays. |
| Door device grants (`src/ble/api.ts`) | Enrolment and frame queue were splash-only. The module now returns `not_supported` with `DEVICE_GRANTS_GAP` instead of fetching a missing route. |
| Browser root publishing | Removed. Roots are published by the coordinator/orch, never the guest browser. |

## Chain-gated legs

`just e2e-chain` brings up terpd + backends and then runs what the machine
supports:

1. `scripts/e2e/lab-env.sh` finds `terpd` and assembles the cw-ave root.
2. `scripts/e2e/lab-assets.sh` finds `cw_event_manifold.wasm`, `cw420.wasm`,
   `sezs_consume_v2.params`, `sezs_consume_v2.vkbody`.
3. Without (2) the event contract is not instantiated, `terp-boot.json` has
   `contract: ""`, and every role-gated door flow is refused — the runner logs
   that and sets `SEZS_E2E_NO_CONTRACT=1`, so the usher leg skips instead of
   failing for the wrong reason.

## Findings from building this matrix

1. `src/ticket/ticket.test.mjs` had four golden hashes that matched no
   implementation (red since the initial import, hidden because `just test`
   listed files by hand). Goldens now lock the legacy JS suite, and
   `just test` runs every `*.test.mjs` (253 tests).
2. `e2e/staff-login.mjs` looked for a `sezs_splash` cookie and sent the backend
   origin; the Rust server issues `sezs_session` and only accepts the front-end
   origin (`http://127.0.0.1:3051`). Fixed in both places.
3. P3 as specified is weaker than its name: `refund` is still allowed after
   `cancel` for a paid ticket, so a ticket can be both `cancelled` and
   `refunded`. That satisfies the spec text ("never valid *and* refunded") but
   not "cancel/refund exclusive". The Quint model has the same rule
   (`docs/specs/quint/ticket_lifecycle.qnt`). Flagged, not changed.
4. `apps/sezs/dev/localterp/upgrade-v2.mjs` instantiated the manifold but threw
   before writing the address back, so `terp-boot.json` stayed
   `contract: ""` and the session could never read its own roles. It now
   persists `contract`, `coordinators`, `ushers` and `guestRootVk` immediately
   after instantiation. Verified: a chain run reports
   `contract=terp1kj8q8...`, and the usher leg passes (admit once, replay
   refused) with roles read from that contract.
5. The legacy JS Poseidon (`src/ticket/poseidon.mjs`) produces different
   commitments than the circuit's P128Pow5T3 suite
   (`crates/sezs-server/tests/p128_pow5t3_tree_root_parity.rs`). Anything that
   recomputes `C` from a secret in JS (for example `parseQr` in
   `src/ticket/commitment.mjs`) will not match the chain. Use the commitment
   the server returns, or the wasm `treeRoot`, until the JS suite is replaced.
