# Quint models

`quint` 0.32. `just specs-quint` typechecks, runs the named tests, and simulates the invariants below. `quint verify` (Apalache) is not required.

Quint 0.32 executes a `run` only when the name ends in `Test`. Older modules keep their names and pass `--match` (see the justfile). A bare `quint test` on those files reports success and runs nothing.

| Module | What it locks | Invariants |
|---|---|---|
| `ticket_lifecycle.qnt` | admit once; cancel/refund exclusive | `P1_admit_at_most_once`, `P1_count_agrees`, `P3_cancel_refund_exclusive` |
| `usher_authority.qnt` | ushers admit, they do not issue | `P2_ushers_cannot_issue_or_forge` |
| `door_consume.qnt` | door consume once | `P1_door_consume_once`, `P2_door_not_issued_by_usher` |
| `auction_lifecycle.qnt` | one auction: OTP, counted memos, an offer window, and a walk to the next present bid. The artist leg is the present sum minus `ENGINE_FEE` (model stand-in 1). An assisted loser refund quotes the counted sum minus `GAS` per note and is not what a bidder who spends alone must take. Dust, a bad memo, and a late note are parked and refunded at full zat, except a bad memo, which has no bidder and is not paid. | `inv_one_winner`, `inv_never_refund_winner`, `inv_pay_after_winner_final`, `inv_refund_idempotent`, `inv_gas_withheld`, `inv_paid_from_present`, `inv_terminates`, `inv_bidder_flag`, `inv_accumulated_equals_memos`, `inv_uncounted_full_value`, `inv_otp_single_use`, `inv_dust_not_counted`, `inv_counted_subset_applied`, `inv_open_empty_bidding_nonempty`, `inv_snipe_not_modeled` |
| `spend_request.qnt` | admin 2-of-3 inbox over that auction (`refund`, artist pay, vendor). This inbox is not the bid escrow. | `inv_inbox_pay_after_winner`, `inv_inbox_refund_not_winner`, `inv_pay_only_through_inbox`, `inv_vendor_threshold`, `inv_approval_once` |
| `escrow_keys.qnt` | 2-of-3 escrow. The bidder holds two shares and meets threshold 2 alone. The third share is a 2-of-2 label of the runtime and the artist, and that label is not a key. Online bits are not signatures. The co-signer alone does not seal. | `inv_artist_once`, `inv_threshold`, `inv_label_not_a_key`, `inv_share_count`, `inv_bidder_threshold` |

Auction and inbox design: `~/hermes-ops/sezs/design/auctions-frost.md`.

| Action | Route |
|---|---|
| `redeem` | `POST /sezs/payroll/register` (one-time `sezsreg_` key, optional `eventId`). Second use is `key_consumed`. Register stores shielded `zec` and transparent `zecTransparent`. |
| `generateArtistKey` / `establishInner` | `POST /sezs/auctions/{id}/artist-key`. One 64-hex public id per auction. |
| `open` | `POST /sezs/auctions/{id}/open` |
| `confirm` | `POST /sezs/auctions/{id}/note` accepts the 32-hex tag `64eca326e18e27e66a3fc8ed146d55c0`. The watcher parses that prefix and does not post it yet. |
| `close` / `chooseWinner` | `POST /sezs/auctions/{id}/close` and `.../choose`. Close needs the recorded height at or past `closeHeight` (`.../tick`). |
| `authorize` | `POST /sezs/auctions/{id}/authorize`. Book flag only. Not a signature. |
| `approve` | `POST /sezs/auctions/{id}/approve` returns `bidder_authorizes` and does not set the flag. |
| `leave` / `lapse` | `POST /sezs/auctions/{id}/leave` and `.../lapse`. Book transitions. They are not chain broadcasts. |
| `pay` / `refund` | `POST /sezs/auctions/{id}/pay` and `.../refund`. The book previews the amount, then `broadcast` returns `chain_unavailable` and does not move the book. Signing stays zafu frostd. `POST /sezs/payroll/batches/frost` stays until that PCZT exists. |
| `proposeVendor` | still the hash-market inbox, not an auction route. |
