# Quint models

`quint` 0.32. `just specs-quint` typechecks, runs the named tests, and simulates the invariants below. `quint verify` (Apalache) is not required.

Quint 0.32 executes a `run` only when the name ends in `Test`. Older modules keep their names and pass `--match` (see the justfile). A bare `quint test` on those files reports success and runs nothing.

| Module | What it locks | Invariants |
|---|---|---|
| `ticket_lifecycle.qnt` | admit once; cancel/refund exclusive | `P1_admit_at_most_once`, `P1_count_agrees`, `P3_cancel_refund_exclusive` |
| `usher_authority.qnt` | ushers admit, they do not issue | `P2_ushers_cannot_issue_or_forge` |
| `door_consume.qnt` | door consume once | `P1_door_consume_once`, `P2_door_not_issued_by_usher` |
| `auction_lifecycle.qnt` | one auction: OTP, counted memos, winner, separate refund and artist transfer | `inv_one_winner`, `inv_never_refund_winner`, `inv_pay_after_winner_final`, `inv_refund_idempotent`, `inv_accumulated_equals_memos`, `inv_otp_single_use` |
| `spend_request.qnt` | 2-of-3 inbox over that auction (`refund`, artist pay, vendor) | `inv_inbox_pay_after_winner`, `inv_inbox_refund_not_winner`, `inv_pay_only_through_inbox`, `inv_vendor_threshold`, `inv_approval_once` |

Auction and inbox design: `~/hermes-ops/sezs/design/auctions-frost.md`.

Stage 2 maps these actions onto routes. Nothing in that column exists yet.

| Action | Future route |
|---|---|
| `redeem` | existing `POST /sezs/payroll/register` (one-time `sezsreg_` key). Second use is `key_consumed`. |
| `open` / `close` / `chooseWinner` | auction routes on sezs-server, not written |
| `confirm` | `sezs-zec-watcher` memo report, new `sezsb1:` prefix. Amount is the note value. |
| `proposePay` / `approvePay` / `sealPay` / `broadcastPay` | hash-market `FrostInbox` (`POST /sezs/frost/jobs`, `.../share`, `.../broadcast`) for `artist_payment`. Signing rounds are zafu frostd, not `POST /sezs/payroll/batches/frost`. |
| `proposeRefund` / `sealRefund` | same inbox, kind `refund`. Cannot name the winner. |
| `proposeVendor` | same inbox, kind `vendor_payment`, after the vendor is registered. Does not move the auction. |
