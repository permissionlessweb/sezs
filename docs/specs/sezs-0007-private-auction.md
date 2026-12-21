```
ZIP: SEZS-0007
Title: Private Auction and Artist Raffles
Owners: SEZS contributors <noreply@permissionless.money>
Status: Draft
Category: Contract / Interface
Created: 2026-11-25
Last-Updated: 2026-12-21
License: Apache-2.0
```

Conformance keywords follow [BCP 14](https://www.rfc-editor.org/info/bcp14) ([RFC 2119](https://www.rfc-editor.org/rfc/rfc2119), [RFC 8174](https://www.rfc-editor.org/rfc/rfc8174)), as adopted with the ZIP document conventions in [SEZS-0000](sezs-0000.md).

This revision specifies the auction book as implemented in
`crates/sezs-server/src/auction/` (introduced on `feat/auctions-frost`,
frontend aligned on `feat/auctions-frontend`, both merged into
`feat/unified`). Earlier revisions said that no auction was implemented.

## Definitions

- **Artist raffle.** A raffle listing on the configured
  [`nftfi-raffle`](https://github.com/permissionlessweb/terp-rs/tree/main/contracts/nfts/raffle)
  contract, used for artist or vendor sales rather than attendee prizes.
- **Auction book.** The coordinator-operated state machine that records one
  auction: its escrow key sessions, bid notes, offers, refunds, and payout
  flags. It is stored as JSON (`SEZS_AUCTION_PATH`, default
  `<state_dir>/auctions.json`, mode 0600).
- **Bidder tag.** A 64-hex identifier that a bidder puts in the bid memo.
  It is the book key for that bidder. It is not a Zcash address and not a
  verifying key.
- **Counted note.** A bid note that the book adds to a bidder's balance.
- **Uncounted note.** A note classified `dust`, `badMemo`, or `late`. It is
  parked and never added to a balance.
- **Offer window.** The period, in block heights, during which the bidder
  currently offered the sale may authorize the artist payment.
- **Bidder-majority 2-of-3 escrow.** The intended custody policy for a
  bid deposit: three shares, threshold 2, of which the bidder holds two.
  The third share is one co-signer, itself a 2-of-2 of the auction runtime
  and the artist.

## Abstract

This document specifies artist-sale raffles and the SEZS private auction.
Artist raffles reuse
[`nftfi-raffle`](https://github.com/permissionlessweb/terp-rs/tree/main/contracts/nfts/raffle)
and the same
[`terp-beacon`](https://github.com/permissionlessweb/terp-rs/tree/main/contracts/nfts/terp-beacon)
randomness wiring described in
[SEZS-0005](sezs-0005-attendee-raffles.md).

The private auction is implemented as a **book**: a coordinator-gated HTTP
API under `/sezs/auctions`, a state machine, a bid-memo format, and a
coordinator UI (`apps/sezs/src/auction/`). The book decides who is offered
the sale, what a losing bidder is owed, and what the artist and engine legs
are. It does **not** hold keys or move funds. Refunds, uncounted refunds,
and the artist payout are computed and previewed, then refused with
`chain_unavailable`, because the zafu `frostd` PCZT that would spend the
escrow is not wired (see "Custody and frostd PCZT status").

## Motivation

Artists should be able to offer work by raffle or by a private bid without
SEZS inventing a second randomness source or a second custody path.
Reusing `nftfi-raffle`, and holding bid deposits under a threshold escrow
whose majority belongs to the bidder, keeps sales on primitives the stack
already has and keeps the artist from taking a deposit that the bidder did
not agree to release.

## Privacy Implications

On-chain `nftfi-raffle` listings and their randomness verifier are public
contract state.

A bid is a shielded Zcash payment to the escrow. The memo names the
auction id and the bidder tag. The shielded pool hides the sender and the
amount from outside observers; the tag is whatever the bidder chose, so a
bidder SHOULD use a fresh random tag per auction. The memo tag itself does
not authenticate the bidder (see "Bid memo").

The auction book is **not** a public bid book: every `/sezs/auctions`
route requires a coordinator session (see "Access"). The coordinator who
operates the book sees every note: txid, bidder tag, amount, height, and
class. Bidders do not get a read of the book through this API. "Private"
here means not published to every visitor; it is not privacy against the
operator.

Bid deposits are meant to be bidder-controlled: the bidder holds two of
three shares and can spend alone, so the operator and artist cannot seize a
deposit. This property depends on the escrow PCZT, which is not built yet.
Auction flows MUST NOT carry ticket secrets.

## Requirements

- Artist raffles MUST use the configured `nftfi-raffle` contract when one
  is set; they MUST NOT be specified as a second raffle contract in this
  monorepo.
- When `nftfi-raffle` is wired to a randomness verifier, that verifier
  SHOULD be the same class of on-chain beacon used for attendee raffles
  ([SEZS-0005](sezs-0005-attendee-raffles.md)).
- Auction routes MUST derive authority from the session cookie. They MUST
  NOT accept a role from a request header.
- The book MUST NOT store key shares, key packages, or signatures.
- The book MUST NOT mark a spend done unless a confirmed chain transaction
  exists. Until the frostd PCZT path exists, spend routes MUST refuse with
  `chain_unavailable` and leave the book unchanged.
- A note's txid MUST be applied at most once per auction.
- A listing MUST NOT be settled as a gallery purchase until escrow can
  move funds ([SEZS-0006](sezs-0006-virtual-gallery.md)).

## Specification

### Artist raffles (implemented read path)

The front end reads listings from a configured `nftfi-raffle` address
(`apps/sezs/src/event/raffle-client.ts`). Queries follow that contract
(`config`, `raffle`, `ticket_count`). The configured randomness verifier,
when present, is taken from the raffle contract's callback or from session
boot.

Orchestration in this repository may instantiate `nftfi-raffle` and point
its randomness at `terp-beacon` when those artifacts are supplied. That
wiring is the preferred reuse of the existing beacon primitive.

This path lists raffles. It does not, by itself, settle a gallery sale or
replace the attendee raffle messages on `cw-event-manifold`.

### Escrow policy: bidder-majority 2-of-3

The intended escrow for a bid deposit is 2-of-3:

| Share | Holder |
| --- | --- |
| 1 | bidder |
| 2 | bidder |
| 3 | co-signer = 2-of-2 of (auction runtime, artist) |

The bidder meets the threshold alone, so the deposit is bidder-controlled.
The co-signer holds one share and cannot move funds alone. The book
records only session and seat ids:

- `POST .../artist-key` records one 64-hex `artistKeyId` per auction, once,
  and establishes the inner session: `artistKeyId`,
  `backendInnerSeat`, `nestedPositionId`, `sessionId`. `nestedPositionId`
  is a length-prefixed hash label for the co-signer role
  (`sezs-nested-position-v1`). It is not a key and not a curve point.
- The first note from a bidder tag opens that bidder's outer session
  (`bidderSeat`, `sessionId`). The outer session requires the inner
  session.

The book does **not** check that the bidder holds two shares or that the
co-signer holds one. Previews report `seats: ["bidder", "bidder"]`,
`threshold: 2`, `bidderShares: 2`, `cosignerShares: 1` as roles for the
future PCZT. The Quint model `docs/specs/quint/escrow_keys.qnt` locks this
policy (`inv_bidder_threshold`, `inv_label_not_a_key`).

The design moved from a 2-of-2 escrow to this bidder-majority 2-of-3 on
2026-12-08.

### Bid memo

A bid memo is UTF-8 text of exactly this form:

```text
<MEMO_TAG>:<32 hex auction id>:<64 hex bidder tag>
```

`MEMO_TAG` is the first 16 bytes of `SHA-256("sezs.auction.memo.v2")`, in
hex:

```text
64eca326e18e27e66a3fc8ed146d55c0
```

- Parsers MUST compare the tag as a strict prefix and MUST reject anything
  after the bidder tag.
- The earlier ASCII stem `sezsb1:` is **not** accepted. It shares `sezs`
  with the ticket memo `sezs1:` and could be picked up by a substring
  search; the hex tag contains neither `s` nor `z`. Tests in
  `machine.rs` and `crates/sezs-zec-watcher/src/memo.rs` assert that
  `sezsb1:` is rejected.
- The tag is derived from the domain string only. It does not authenticate
  the auction id or the bidder tag, and it is not a secret.
- A ticket memo and a bid memo are disjoint: a bid memo never parses as a
  ticket commitment.

`sezs-zec-watcher` parses this prefix (`bid_of`) but does **not** post bid
notes to the book yet. Notes reach the book only through
`POST /sezs/auctions/:id/note`, entered by the coordinator.

### Access

All `/sezs/auctions` routes are mounted only when the auction service is
configured. By default the gate is the session:

| Caller | Result |
| --- | --- |
| No session | 403 `not_member` |
| Session whose live role is `admin`, `coordinator`, or `frost_admin` | allowed |
| Any other session | 403 `not_coordinator` |
| Role lookup failed | 503 `role_query_failed` |

Roles come from the session as specified in
[SEZS-0010](sezs-0010-ticketing-process.md) "Session": only `terp-bech32`
(ADR-036) sessions can hold a non-guest role. In debug builds,
`SEZS_PAYROLL_DEV_COORDINATOR=1` lets any signed-in member act as
coordinator; release builds ignore it. Bodies that carry secret fields are
refused with 400.

Errors from the book are returned with HTTP 200 and `{"ok": false,
"error": <code>}`, except 403/503 from the gate and 404 for unknown
auctions, actions, or paths.

### Routes

| Method and path | Body | Effect |
| --- | --- | --- |
| `GET /sezs/auctions` | - | List all auctions as views. |
| `POST /sezs/auctions` | `eventId`, `artistParticipantId`, `closeHeight`, `windowLen`, `engineFeeZat` | Create an auction in phase `creating`. `closeHeight` and `windowLen` MUST be non-zero. The id is 16 random bytes, hex. |
| `GET /sezs/auctions/:id` | - | One auction view. |
| `POST /sezs/auctions/:id/artist-key` | `artistKeyId` (64 hex) | Record the artist key id once and establish the inner session. |
| `POST /sezs/auctions/:id/open` | - | Bind registration and open. Requires the inner session. |
| `POST /sezs/auctions/:id/note` | `txid` (64 hex), `memo`, `zat`, `height` | Apply one bid note and classify it. |
| `POST /sezs/auctions/:id/tick` | `height` | Record the chain height. Heights MUST NOT go backwards (`height_rewind`). |
| `POST /sezs/auctions/:id/close` | - | Close once the recorded height is at or past `closeHeight`. |
| `POST /sezs/auctions/:id/choose` | - | Offer the sale to the highest offerable bid. |
| `POST /sezs/auctions/:id/authorize` | - | Book flag that the offered bidder authorizes the designated bundle. Not a signature. |
| `POST /sezs/auctions/:id/approve` | - | Always refused with `bidder_authorizes`. Only the bidder authorizes. |
| `POST /sezs/auctions/:id/leave` | `bidderTag` | Mark a bidder's balance absent. If that bidder held the offer, the offer walks on. |
| `POST /sezs/auctions/:id/lapse` | - | The offer window closed without authorization. The offer walks on. |
| `POST /sezs/auctions/:id/refund` | `bidderTag` | Preview a losing bidder's refund, then `chain_unavailable`. |
| `POST /sezs/auctions/:id/refund-note` | `txid` | Preview an uncounted note's full-value refund, then `chain_unavailable`. |
| `POST /sezs/auctions/:id/pay` | - | Preview the artist payment, then `chain_unavailable`. |
| `POST /sezs/auctions/:id/settle` | - | Move to `settled` once the payout is `paid` and no losing refund is pending. |

### Note classification

`note` refuses a repeated txid (`replay`), a memo that names a different
auction (`wrong_auction`), and a malformed txid (`bad_txid`). Otherwise the
note is classified, in this order:

1. `late` if `height > closeHeight`;
2. `badMemo` if the memo does not parse;
3. `dust` if `zat < 100000` (`DUST_ZAT`);
4. `counted` otherwise.

The first counted note moves `open` to `bidding`. A note at
`height == closeHeight` is not late.

### Phases and winner selection

Phases: `creating` -> `open` -> `bidding` -> `closed` -> `winnerChosen` ->
`settled`, or `failed`.

`winnerChosen` carries `winner`, `refunds {pending, done}`, `payout`
(`notApproved`, `transferApproved`, `paid`), `untilHeight`, and `skipped`.

- Ranking: counted sums, highest first. Equal sums are ordered by bidder
  tag, ascending. This tie-break is a book convention so the walk is a
  function; it is not a recorded product decision.
- A bidder is offerable if it is not skipped, not absent, and its counted
  sum is greater than `engineFeeZat`.
- `choose` on `closed` offers the first offerable bidder, with
  `untilHeight = height + windowLen`. If none is offerable the phase is
  `failed`.
- `authorize` requires `winnerChosen`, `payout = notApproved`, the recorded
  height at or before `untilHeight`, the winner's balance present, the
  winner's sum above `engineFeeZat`, and an outer session for the winner.
  It sets `payout = transferApproved`.
- `leave` (offered winner) and `lapse` (after `untilHeight`, payout not
  `paid`) skip the current winner and offer the next offerable bidder, or
  fail the auction.
- `settle` requires `payout = paid` and an empty `refunds.pending`.
  Because `pay` cannot succeed over HTTP yet, `settle` cannot succeed over
  HTTP yet.

### Losing-bid refund math

Let `sum` be a bidder's counted sum and `notes` its number of counted
notes.

| Case | Amount |
| --- | --- |
| Losing bidder, assisted refund | `max(0, sum - 10000 * notes)` zat (`GAS_PER_BID_TX = 10000` per counted bid transaction) |
| Uncounted note (`dust` or `late`) with a bidder tag | full `note.zat` |
| Uncounted `badMemo` note | not paid: it has no bidder tag, so no bidder key (`no_bidder_key`) |
| Winner | not refunded; pays the artist legs below |

- Withheld gas is not added to the artist leg.
- The assisted-refund quote is not enforceable against the bidder. The
  bidder meets the escrow threshold alone and can withdraw the whole
  deposit (`leave`).
- A refund preview requires the bidder to be a pending loser (or any
  bidder with a counted sum when the auction is `failed`), not already
  refunded, not absent, and to have an outer session.
- The view reports `refundDueZat` per counted bidder with the same formula.

### Artist payment

For a winner with counted sum `sum`:

- artist leg = `sum - engineFeeZat`;
- engine leg = `engineFeeZat`, present only when `engineFeeZat > 0`;
- `sum <= engineFeeZat` is refused with `fee_exceeds_balance`.

The payout preview requires `payout = transferApproved`, the height at or
before `untilHeight`, and the winner's balance present.

### Spend previews

`refund`, `refund-note`, and `pay` compute a preview and then return:

```json
{"ok": false, "error": "chain_unavailable", "preview": {...}, "auction": {...}}
```

The preview carries `kind` (`countedRefund`, `uncountedRefund`,
`artistPayment`), `amountZat`, `gasZat`, the seat fields, `legs`,
`statementId`, and `rail: "shielded"`. `statementId` is a length-prefixed
SHA-256 commitment to the kind, auction, bidder, amounts, sorted note
txids, and designated legs. It is **not** a ZIP-244 sighash, binds no
nullifier or recipient, and does not authorize a broadcast. The book is not
persisted by these calls.

### Auction view (lead-published JSON)

`GET /sezs/auctions/:id` and every successful action return
`{"ok": true, "auction": <view>}`. The coordinator UI reads this view as
the lead's published JSON (`feat/auctions-frontend`). Fields:

`id`, `eventId`, `artistParticipantId`, `closeHeight`, `windowLen`,
`engineFeeZat`, `height`, `absent`, `phase`, `registered`, `paidAmount`,
`refundPaid`, `bids[] {bidderTag, countedZat, notes, refundDueZat}`,
`notes[] {txid, bidder, zat, height, class}`, `inner`, `outers` (a map from
bidder tag to outer session), `uncountedDone`, and
`custody {shares: "not-stored", signer: "zafu-frostd", chain: "unavailable"}`.

The UI client accepts a view only when `custody` has exactly those values,
and accepts a preview only with the seat fields above. The authorization
deadline appears only as `phase.untilHeight`.

### Custody and frostd PCZT status

| Item | Status |
| --- | --- |
| Auction book, routes, memo, refund math, UI | Implemented |
| Key generation, share distribution, DKG | Not implemented. The book stores seat and session ids only. |
| Escrow address and deposit custody | Not implemented in this tree. |
| frostd PCZT for refunds and payout | Not wired. All spend routes return `chain_unavailable`. |
| Watcher posting bid notes | Not wired. The watcher parses the tag only. |
| `POST /sezs/payroll/batches/frost` | Stays as the simulated in-process payroll ceremony until the PCZT exists ([SEZS-0022](sezs-0022-frost-payroll.md)). |

## Rationale

Splitting attendee raffles ([SEZS-0005](sezs-0005-attendee-raffles.md)) from
artist raffles avoids collapsing two entry sets (paid leaves versus raffle
tickets on `nftfi-raffle`) into one contract. Keeping the auction as a
book that previews spends, and refusing the chain send until a real PCZT
exists, keeps the book honest: it never reports a payment that did not
happen. Giving the bidder two of three shares means settlement needs the
bidder's authorization, which is why `approve` is refused and `authorize`
is a bidder flag.

## Reference Implementation

- Auction book and routes: `crates/sezs-server/src/auction/{machine,service}.rs`,
  mounted in `crates/sezs-server/src/app.rs`
- HTTP test: `crates/sezs-server/tests/auction_http.rs`
- Coordinator UI: `apps/sezs/src/auction/{AuctionDesk.tsx,client.ts,types.ts}`
- Watcher memo parser: `crates/sezs-zec-watcher/src/memo.rs`
- Models: `docs/specs/quint/auction_lifecycle.qnt`,
  `docs/specs/quint/escrow_keys.qnt`, `docs/specs/quint/spend_request.qnt`
  (admin inbox; not the bid escrow)
- Artist raffle contract: [`nftfi-raffle`](https://github.com/permissionlessweb/terp-rs/tree/main/contracts/nfts/raffle)
- Beacon: [`terp-beacon`](https://github.com/permissionlessweb/terp-rs/tree/main/contracts/nfts/terp-beacon)
- Gallery and escrow context: [SEZS-0006](sezs-0006-virtual-gallery.md)
- FROST payroll: [SEZS-0022](sezs-0022-frost-payroll.md)

## Open Issues

- The frostd PCZT for bidder-majority 2-of-3 spends is not designed in
  code. How shares are generated and delivered to bidders, and how the
  bidder's authorization is proven to the co-signer, is not specified.
- The tie-break for equal bids (lower bidder tag first) is a book
  convention, not a recorded decision.
- `windowLen` and `engineFeeZat` are set per auction. No default window or
  fee schedule is decided.
- Bid notes are entered by the coordinator. Automatic posting from the
  watcher is not wired.
- Anti-sniping is not modeled (`SNIPE_WINDOW` stays 0 in the Quint model).
- `POST /sezs/auctions` returns HTTP 200 with `ok: false` when the store
  write fails.
- Whether attendee raffles and artist raffles may share a single beacon
  instance, or MUST use distinct instances, is not decided.
- How an artist raffle or a winning bid is released through
  `sezs-art-escrow` is not decided; that escrow is itself Draft
  ([SEZS-0006](sezs-0006-virtual-gallery.md)).
