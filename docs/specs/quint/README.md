# Quint models

`quint` 0.32. `just specs-quint` typechecks, runs the named tests, and simulates the invariants below. `quint verify` (Apalache) is not required.

Quint 0.32 executes a `run` only when the name ends in `Test`. Older modules keep their names and pass `--match` (see the justfile). A bare `quint test` on those files reports success and runs nothing.

| Module | What it locks | Invariants |
|---|---|---|
| `ticket_lifecycle.qnt` | admit once; cancel/refund exclusive | `P1_admit_at_most_once`, `P1_count_agrees`, `P3_cancel_refund_exclusive` |
| `usher_authority.qnt` | ushers admit, they do not issue | `P2_ushers_cannot_issue_or_forge` |
| `door_consume.qnt` | door consume once | `P1_door_consume_once`, `P2_door_not_issued_by_usher` |
| `auction_lifecycle.qnt` | one auction: OTP, counted memos, winner, separate refund and artist transfer. A losing refund is the counted sum minus `GAS` per counted note. The winner is paid the full sum. | `inv_one_winner`, `inv_never_refund_winner`, `inv_pay_after_winner_final`, `inv_refund_idempotent`, `inv_gas_withheld`, `inv_accumulated_equals_memos`, `inv_otp_single_use` |
| `spend_request.qnt` | 2-of-3 inbox over that auction (`refund`, artist pay, vendor) | `inv_inbox_pay_after_winner`, `inv_inbox_refund_not_winner`, `inv_pay_only_through_inbox`, `inv_vendor_threshold`, `inv_approval_once` |
| `escrow_keys.qnt` | static artist+backend 2-of-2 as the nested key of each bid's 2-of-3. One artist key per auction. Two backend sessions. | `inv_artist_once`, `inv_outer_after_inner`, `inv_same_nested_vk`, `inv_distinct_keys`, `inv_two_backend_states`, `inv_refund_artist_idle`, `inv_payout_needs_inner`, `inv_key_stable` |

Auction and inbox design: `~/hermes-ops/sezs/design/auctions-frost.md`.

| Action | Route |
|---|---|
| `redeem` | `POST /sezs/payroll/register` (one-time `sezsreg_` key, optional `eventId`). Second use is `key_consumed`. Register stores shielded `zec` and transparent `zecTransparent`. |
| `generateArtistKey` / `establishInner` | `POST /sezs/auctions/{id}/artist-key`. One 64-hex public id per auction. |
| `open` | `POST /sezs/auctions/{id}/open` |
| `confirm` | `POST /sezs/auctions/{id}/note` accepts `sezsb1:`. The watcher parses that prefix and does not post it yet. |
| `close` / `chooseWinner` | `POST /sezs/auctions/{id}/close` and `.../choose`. Close needs the recorded height at or past `closeHeight` (`.../tick`). |
| `approve` | `POST /sezs/auctions/{id}/approve` |
| `armInner` | `POST /sezs/auctions/{id}/inner-sign` |
| `pay` / `refund` | `POST /sezs/auctions/{id}/pay` and `.../refund`. The book authorizes the amount, then `broadcast` returns `chain_unavailable` and does not move the book. Signing stays zafu frostd. `POST /sezs/payroll/batches/frost` stays until that PCZT exists. |
| `proposeVendor` | still the hash-market inbox, not an auction route. |
