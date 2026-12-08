# Quint models

`quint` 0.32. `just specs-quint` typechecks, runs the named tests, and simulates the invariants below. `quint verify` (Apalache) is not required.

Quint 0.32 executes a `run` only when the name ends in `Test`. Older modules keep their names and pass `--match` (see the justfile). A bare `quint test` on those files reports success and runs nothing.

| Module | What it locks | Invariants |
|---|---|---|
| `ticket_lifecycle.qnt` | admit once; cancel/refund exclusive | `P1_admit_at_most_once`, `P1_count_agrees`, `P3_cancel_refund_exclusive` |
| `usher_authority.qnt` | ushers admit, they do not issue | `P2_ushers_cannot_issue_or_forge` |
| `door_consume.qnt` | door consume once | `P1_door_consume_once`, `P2_door_not_issued_by_usher` |
| `auction_lifecycle.qnt` | one auction: OTP, counted memos, winner, separate refund and artist transfer. A losing counted refund is the counted sum minus `GAS` per counted note. The winner is paid the full sum. Dust, a bad memo, and a late note are parked and refunded at full zat, except a bad memo, which has no bidder and is not paid. | `inv_one_winner`, `inv_never_refund_winner`, `inv_pay_after_winner_final`, `inv_refund_idempotent`, `inv_gas_withheld`, `inv_accumulated_equals_memos`, `inv_uncounted_full_value`, `inv_otp_single_use` |
| `spend_request.qnt` | admin 2-of-3 inbox over that auction (`refund`, artist pay, vendor). This inbox is not the bid escrow. | `inv_inbox_pay_after_winner`, `inv_inbox_refund_not_winner`, `inv_pay_only_through_inbox`, `inv_vendor_threshold`, `inv_approval_once` |
| `escrow_keys.qnt` | 2-of-2 escrow. Key 1 is the runtime+artist role (one artist key per auction). Key 2 is the bidder. Online-for-purpose bits are not signatures. A refund bit does not seal a payout. t30u's idle-artist refund is not a transition. | `inv_artist_once`, `inv_outer_after_inner`, `inv_label_not_a_key`, `inv_distinct_sessions`, `inv_both_keys`, `inv_key_stable` |

Auction and inbox design: `~/hermes-ops/sezs/design/auctions-frost.md`.

| Action | Route |
|---|---|
| `redeem` | `POST /sezs/payroll/register` (one-time `sezsreg_` key, optional `eventId`). Second use is `key_consumed`. Register stores shielded `zec` and transparent `zecTransparent`. |
| `generateArtistKey` / `establishInner` | `POST /sezs/auctions/{id}/artist-key`. One 64-hex public id per auction. |
| `open` | `POST /sezs/auctions/{id}/open` |
| `confirm` | `POST /sezs/auctions/{id}/note` accepts the 32-hex tag `64eca326e18e27e66a3fc8ed146d55c0`. The watcher parses that prefix and does not post it yet. |
| `close` / `chooseWinner` | `POST /sezs/auctions/{id}/close` and `.../choose`. Close needs the recorded height at or past `closeHeight` (`.../tick`). |
| `approve` | `POST /sezs/auctions/{id}/approve` |
| `armInner` | `POST /sezs/auctions/{id}/inner-sign` |
| `pay` / `refund` | `POST /sezs/auctions/{id}/pay` and `.../refund`. The book authorizes the amount, then `broadcast` returns `chain_unavailable` and does not move the book. Signing stays zafu frostd. `POST /sezs/payroll/batches/frost` stays until that PCZT exists. |
| `proposeVendor` | still the hash-market inbox, not an auction route. |
