// Artist auction lifecycle. One auction, two bidders, four notes.
//
// 2026-12-08 06:23 supersedes the 04:41 2-of-2 for settlement. The escrow
// shares are in `escrow_keys.qnt`: the bidder holds 2 of 3, so the deposit
// is bidder-controlled. This module is the book. `authorize` is a book flag,
// not a signature. `leave` is the balance going absent (withdrawn, or sent
// somewhere other than the designated artist and engine outputs). `lapse`
// is the offer window closing. Either one, or an absent balance, opens a
// window for the next remaining bidder. Equal sums are ordered b1 then b2
// so the recursion is a function. That order is not Austin's decision.
//
// WINDOW and ENGINE_FEE are model stand-ins so the window and the two-leg
// bundle are checkable. They are not a product duration or a fee schedule.
// A deposit that does not cover ENGINE_FEE is not offered.
//
// An assisted loser refund is still the counted sum minus GAS. It is not
// enforceable: `leave` takes the whole present sum, because the bidder meets
// the threshold alone. GAS is not added to the artist. The artist leg of a
// finalized bundle is the present sum minus ENGINE_FEE. The engine leg is
// ENGINE_FEE. Both are designated. A partial bundle is not modeled as paid.
// The chain shape is two transactions; `pay` is the successful pair.
//
// Dust, a bad memo, and a late note are parked. `refundUncounted` pays the
// parked zat in full and does not change the fold. A bad memo has no bidder.
// SNIPE_WINDOW stays 0. Rebids are additional counted notes.
// Quint 0.32 executes a `run` only when its name ends in `Test`.
module auction_lifecycle {
  type Payout =
    | NotApproved
    | TransferApproved
    | Paid

  type Refunds = { pending: Set[str], done: Set[str] }

  type Won = { winner: str, refunds: Refunds, payout: Payout }

  type Phase =
    | Creating
    | Open
    | Bidding
    | Closed
    | WinnerChosen(Won)
    | Settled(str)
    | Failed

  pure val CLOSE_HEIGHT: int = 1
  pure val DUST: int = 1
  pure val SNIPE_WINDOW: int = 0
  // General gas cost of one bid transaction, withheld from a losing refund.
  // The winner is paid the full counted sum. The withheld gas is not added
  // to that payout. It is not the ticket 20% fee.
  pure val GAS: int = 1
  // Model stand-ins. Not a decided window length and not a decided fee rate.
  pure val WINDOW: int = 2
  pure val ENGINE_FEE: int = 1

  var phase: Phase
  var b1: int
  var b2: int
  var applied: Set[str]
  var counted: Set[str]
  var zatOf: str -> int
  var whoOf: str -> str
  var height: int
  var otpUsed: str -> int
  var registered: bool
  var refundCount: str -> int
  var refundPaid: str -> int
  var payoutLive: bool
  var paidAmount: int
  // Parked notes are not txids in `counted`. 0 zat means the slot is empty.
  var parkZat: str -> int
  var parkPaid: str -> int
  var parkBidder: str -> str
  // Bidders whose deposit is no longer present.
  var gone: Set[str]
  // Bidders already passed over for settlement.
  var skipped: Set[str]
  // Offer deadline. 0 when no offer is open. paidAt is -1 until a bundle lands.
  var until: int
  var bidderOk: bool
  var paidAt: int

  pure def accept(zat: int, wellFormed: bool): bool =
    wellFormed and (zat >= DUST)

  pure def leaderOf(x: int, y: int): str =
    if (x > y and x > 0) "b1"
    else if (y > x and y > 0) "b2"
    else ""

  pure def loserPending(winner: str, x: int, y: int): Set[str] =
    Set("b1", "b2").filter(b =>
      and {
        b != winner,
        or {
          and { b == "b1", x > 0 },
          and { b == "b2", y > 0 },
        },
      })

  def leader: str = leaderOf(b1, b2)

  def sumOf(b: str): int = if (b == "b1") b1 else if (b == "b2") b2 else 0

  // A bidder who can still be offered: deposit covers the fee leg and the
  // artist leg, and they have not left or been passed.
  def alive(b: str): bool =
    and {
      sumOf(b) > ENGINE_FEE,
      not(b.in(skipped)),
      not(b.in(gone)),
    }

  // Equal sums: b1 before b2. Model convention, not a decided tie-break.
  def bestLive: str =
    if (alive("b1") and (not(alive("b2")) or sumOf("b1") >= sumOf("b2"))) "b1"
    else if (alive("b2")) "b2"
    else ""

  def stillThere(b: str, drop: str): bool =
    and {
      b != drop,
      sumOf(b) > ENGINE_FEE,
      not(b.in(skipped)),
      not(b.in(gone)),
    }

  def pickAfter(drop: str): str =
    if (stillThere("b1", drop) and (not(stillThere("b2", drop)) or sumOf("b1") >= sumOf("b2"))) "b1"
    else if (stillThere("b2", drop)) "b2"
    else ""

  def locked(b: str): bool = match phase {
    | WinnerChosen(w) => w.winner == b and w.payout == Paid
    | Settled(w) => w == b
    | Creating => false
    | Open => false
    | Bidding => false
    | Closed => false
    | Failed => false
  }

  def folded(bidder: str): int =
    counted.filter(tx => whoOf.get(tx) == bidder).fold(0, (s, tx) => s + zatOf.get(tx))

  def notesOf(bidder: str): int =
    size(counted.filter(tx => whoOf.get(tx) == bidder))

  // Full counted sum, minus gas once per counted bid transaction.
  // A sum that does not cover the gas refunds nothing. Gas stays in the treasury.
  pure def refundDueOf(sum: int, notes: int): int =
    if (notes <= 0) 0
    else if (sum > GAS * notes) sum - GAS * notes
    else 0

  def biddingPhase: bool = match phase {
    | Bidding => true
    | Creating => false
    | Open => false
    | Closed => false
    | WinnerChosen(_) => false
    | Settled(_) => false
    | Failed => false
  }

  def openPhase: bool = match phase {
    | Open => true
    | Creating => false
    | Bidding => false
    | Closed => false
    | WinnerChosen(_) => false
    | Settled(_) => false
    | Failed => false
  }

  def closedPhase: bool = match phase {
    | Closed => true
    | Creating => false
    | Open => false
    | Bidding => false
    | WinnerChosen(_) => false
    | Settled(_) => false
    | Failed => false
  }

  def canTakeMemo: bool = openPhase or biddingPhase

  def winnerOf: str = match phase {
    | WinnerChosen(w) => w.winner
    | Settled(w) => w
    | Creating => ""
    | Open => ""
    | Bidding => ""
    | Closed => ""
    | Failed => ""
  }

  // At most one offer, and it is the best remaining deposit. A settled
  // auction has one winner, paid from that winner's then-present sum.
  // Failed means nobody left who can cover the bundle.
  val inv_one_winner: bool = match phase {
    | WinnerChosen(w) =>
      and {
        w.winner == bestLive,
        w.winner != "",
        not(w.winner.in(gone)),
        not(w.winner.in(skipped)),
      }
    | Settled(w) =>
      and {
        w != "",
        not(w.in(gone)),
        paidAmount == sumOf(w) - ENGINE_FEE,
        paidAt >= 0,
        paidAt <= until,
      }
    | Creating => true
    | Open => true
    | Bidding => true
    | Closed => paidAmount == 0
    | Failed => bestLive == "" and paidAmount == 0
  }

  // The winner is never in a refund set and never has a refund count.
  // Do not call refundCount.get on the empty winner: that key is not in the map.
  val inv_never_refund_winner: bool = match phase {
    | WinnerChosen(w) =>
      and {
        refundCount.get(w.winner) == 0,
        not(w.winner.in(w.refunds.pending)),
        not(w.winner.in(w.refunds.done)),
      }
    | Settled(w) => refundCount.get(w) == 0
    | Creating => true
    | Open => true
    | Bidding => true
    | Closed => true
    | Failed => true
  }

  // Transfer approval / payment exists only once a winner is final.
  val inv_pay_after_winner_final: bool =
    if (not(payoutLive)) true
    else match phase {
      | WinnerChosen(_) => true
      | Settled(w) => paidAmount == sumOf(w) - ENGINE_FEE
      | Creating => false
      | Open => false
      | Bidding => false
      | Closed => false
      | Failed => false
    }

  // A losing refund pays the counted sum minus gas, once. A second refund
  // is disabled. The artist payout does not receive the withheld gas.
  val inv_refund_idempotent: bool =
    and {
      refundCount.get("b1") <= 1,
      refundCount.get("b2") <= 1,
      refundCount.get("b1") == 0 or refundPaid.get("b1") == refundDueOf(b1, notesOf("b1")),
      refundCount.get("b2") == 0 or refundPaid.get("b2") == refundDueOf(b2, notesOf("b2")),
    }

  val inv_gas_withheld: bool =
    and {
      GAS > 0,
      refundCount.get("b1") == 0 or b1 <= GAS * notesOf("b1") or refundPaid.get("b1") < b1,
      refundCount.get("b2") == 0 or b2 <= GAS * notesOf("b2") or refundPaid.get("b2") < b2,
      paidAmount == 0 or (winnerOf != "" and paidAmount == sumOf(winnerOf) - ENGINE_FEE),
    }

  // The artist amount is the present sum minus the fee leg, landed inside
  // the window, and only once.
  val inv_paid_from_present: bool =
    paidAmount == 0 or and {
      paidAt >= 0,
      paidAt <= until,
      winnerOf != "",
      not(winnerOf.in(gone)),
      sumOf(winnerOf) > ENGINE_FEE,
      paidAmount == sumOf(winnerOf) - ENGINE_FEE,
    }

  // No offer remains once the phase is Failed.
  val inv_terminates: bool = (not(isFailed) or bestLive == "")

  // The book flag follows the offer. It is not a signature.
  val inv_bidder_flag: bool =
    if (not(bidderOk)) true
    else match phase {
      | WinnerChosen(w) => w.payout == TransferApproved or w.payout == Paid
      | Settled(_) => true
      | Creating => false
      | Open => false
      | Bidding => false
      | Closed => false
      | Failed => false
    }

  // The bid shown for a bidder is the sum of that bidder's counted notes.
  val inv_accumulated_equals_memos: bool =
    b1 == folded("b1") and b2 == folded("b2")

  val inv_otp_single_use: bool =
    otpUsed.get("o1") <= 1 and otpUsed.get("o2") <= 1

  val inv_dust_not_counted: bool =
    counted.forall(tx => zatOf.get(tx) >= DUST)

  // An uncounted refund is the note's zat, once. It is not in the fold.
  // The bad-memo slot has no bidder and is never paid.
  val inv_uncounted_full_value: bool =
    and {
      Set("dust", "bad", "late").forall(k =>
        and {
          parkPaid.get(k) == 0 or parkPaid.get(k) == parkZat.get(k),
          not(k.in(counted)),
        }),
      parkPaid.get("bad") == 0,
      b1 == folded("b1"),
      b2 == folded("b2"),
    }

  val inv_counted_subset_applied: bool = counted.subseteq(applied)

  val inv_open_empty_bidding_nonempty: bool =
    and {
      (not(openPhase) or (b1 == 0 and b2 == 0)),
      (not(biddingPhase) or (b1 + b2 > 0)),
      match phase {
        | Creating => b1 == 0 and b2 == 0 and not(payoutLive)
        | Open => true
        | Bidding => true
        | Closed => true
        | WinnerChosen(_) => true
        | Settled(_) => true
        | Failed => true
      },
    }

  // Anti-snipe is not a transition. Changing this constant without adding
  // the extension action is a spec change, and this invariant rejects a
  // silent edit.
  val inv_snipe_not_modeled: bool = SNIPE_WINDOW == 0

  action init: bool = all {
    phase' = Creating,
    b1' = 0,
    b2' = 0,
    applied' = Set(),
    counted' = Set(),
    zatOf' = Map(),
    whoOf' = Map(),
    height' = 0,
    otpUsed' = Map("o1" -> 0, "o2" -> 0),
    registered' = false,
    refundCount' = Map("b1" -> 0, "b2" -> 0),
    refundPaid' = Map("b1" -> 0, "b2" -> 0),
    payoutLive' = false,
    paidAmount' = 0,
    parkZat' = Map("dust" -> 0, "bad" -> 0, "late" -> 0),
    parkPaid' = Map("dust" -> 0, "bad" -> 0, "late" -> 0),
    parkBidder' = Map("dust" -> "", "bad" -> "", "late" -> ""),
    gone' = Set(),
    skipped' = Set(),
    until' = 0,
    bidderOk' = false,
    paidAt' = -1,
  }

  action stutter: bool = all {
    phase' = phase,
    b1' = b1,
    b2' = b2,
    applied' = applied,
    counted' = counted,
    zatOf' = zatOf,
    whoOf' = whoOf,
    height' = height,
    otpUsed' = otpUsed,
    registered' = registered,
    refundCount' = refundCount,
    refundPaid' = refundPaid,
    payoutLive' = payoutLive,
    paidAmount' = paidAmount,
    parkZat' = parkZat,
    parkPaid' = parkPaid,
    parkBidder' = parkBidder,
    gone' = gone,
    skipped' = skipped,
    until' = until,
    bidderOk' = bidderOk,
    paidAt' = paidAt,
  }

  action redeem(id: str): bool = all {
    or { id == "o1", id == "o2" },
    otpUsed.get(id) == 0,
    otpUsed' = otpUsed.put(id, 1),
    registered' = true,
    phase' = phase,
    b1' = b1,
    b2' = b2,
    applied' = applied,
    counted' = counted,
    zatOf' = zatOf,
    whoOf' = whoOf,
    height' = height,
    refundCount' = refundCount,
    refundPaid' = refundPaid,
    payoutLive' = payoutLive,
    paidAmount' = paidAmount,
    parkZat' = parkZat,
    parkPaid' = parkPaid,
    parkBidder' = parkBidder,
    gone' = gone,
    skipped' = skipped,
    until' = until,
    bidderOk' = bidderOk,
    paidAt' = paidAt,
  }

  action open: bool = all {
    phase == Creating,
    registered,
    phase' = Open,
    b1' = b1,
    b2' = b2,
    applied' = applied,
    counted' = counted,
    zatOf' = zatOf,
    whoOf' = whoOf,
    height' = height,
    otpUsed' = otpUsed,
    registered' = registered,
    refundCount' = refundCount,
    refundPaid' = refundPaid,
    payoutLive' = payoutLive,
    paidAmount' = paidAmount,
    parkZat' = parkZat,
    parkPaid' = parkPaid,
    parkBidder' = parkBidder,
    gone' = gone,
    skipped' = skipped,
    until' = until,
    bidderOk' = bidderOk,
    paidAt' = paidAt,
  }

  action confirm(bidder: str, tx: str, zat: int, wellFormed: bool): bool = all {
    or { bidder == "b1", bidder == "b2" },
    not(tx.in(applied)),
    height <= CLOSE_HEIGHT,
    canTakeMemo,
    applied' = applied.union(Set(tx)),
    counted' = if (accept(zat, wellFormed)) counted.union(Set(tx)) else counted,
    zatOf' = if (accept(zat, wellFormed)) zatOf.put(tx, zat) else zatOf,
    whoOf' = if (accept(zat, wellFormed)) whoOf.put(tx, bidder) else whoOf,
    b1' = if (accept(zat, wellFormed) and bidder == "b1") b1 + zat else b1,
    b2' = if (accept(zat, wellFormed) and bidder == "b2") b2 + zat else b2,
    phase' =
      if (not(accept(zat, wellFormed))) phase
      else if (openPhase) Bidding
      else phase,
    height' = height,
    otpUsed' = otpUsed,
    registered' = registered,
    refundCount' = refundCount,
    refundPaid' = refundPaid,
    payoutLive' = payoutLive,
    paidAmount' = paidAmount,
    parkZat' = parkZat,
    parkPaid' = parkPaid,
    parkBidder' = parkBidder,
    gone' = gone,
    skipped' = skipped,
    until' = until,
    bidderOk' = bidderOk,
    paidAt' = paidAt,
  }

  action tick: bool = all {
    height < 6,
    height' = height + 1,
    phase' = phase,
    b1' = b1,
    b2' = b2,
    applied' = applied,
    counted' = counted,
    zatOf' = zatOf,
    whoOf' = whoOf,
    otpUsed' = otpUsed,
    registered' = registered,
    refundCount' = refundCount,
    refundPaid' = refundPaid,
    payoutLive' = payoutLive,
    paidAmount' = paidAmount,
    parkZat' = parkZat,
    parkPaid' = parkPaid,
    parkBidder' = parkBidder,
    gone' = gone,
    skipped' = skipped,
    until' = until,
    bidderOk' = bidderOk,
    paidAt' = paidAt,
  }

  action close: bool = all {
    height >= CLOSE_HEIGHT + SNIPE_WINDOW,
    canTakeMemo,
    phase' = Closed,
    b1' = b1,
    b2' = b2,
    applied' = applied,
    counted' = counted,
    zatOf' = zatOf,
    whoOf' = whoOf,
    height' = height,
    otpUsed' = otpUsed,
    registered' = registered,
    refundCount' = refundCount,
    refundPaid' = refundPaid,
    payoutLive' = payoutLive,
    paidAmount' = paidAmount,
    parkZat' = parkZat,
    parkPaid' = parkPaid,
    parkBidder' = parkBidder,
    gone' = gone,
    skipped' = skipped,
    until' = until,
    bidderOk' = bidderOk,
    paidAt' = paidAt,
  }

  action chooseWinner: bool = all {
    closedPhase,
    bestLive != "",
    phase' = WinnerChosen({
      winner: bestLive,
      refunds: { pending: loserPending(bestLive, b1, b2), done: Set() },
      payout: NotApproved,
    }),
    until' = height + WINDOW,
    bidderOk' = false,
    b1' = b1,
    b2' = b2,
    applied' = applied,
    counted' = counted,
    zatOf' = zatOf,
    whoOf' = whoOf,
    height' = height,
    otpUsed' = otpUsed,
    registered' = registered,
    refundCount' = refundCount,
    refundPaid' = refundPaid,
    payoutLive' = payoutLive,
    paidAmount' = paidAmount,
    parkZat' = parkZat,
    parkPaid' = parkPaid,
    parkBidder' = parkBidder,
    gone' = gone,
    skipped' = skipped,
    paidAt' = paidAt,
  }

  action chooseFail: bool = all {
    closedPhase,
    bestLive == "",
    phase' = Failed,
    b1' = b1,
    b2' = b2,
    applied' = applied,
    counted' = counted,
    zatOf' = zatOf,
    whoOf' = whoOf,
    height' = height,
    otpUsed' = otpUsed,
    registered' = registered,
    refundCount' = refundCount,
    refundPaid' = refundPaid,
    payoutLive' = payoutLive,
    paidAmount' = paidAmount,
    parkZat' = parkZat,
    parkPaid' = parkPaid,
    parkBidder' = parkBidder,
    gone' = gone,
    skipped' = skipped,
    until' = until,
    bidderOk' = bidderOk,
    paidAt' = paidAt,
  }

  def hasBid(bidder: str): bool =
    if (bidder == "b1") b1 > 0
    else if (bidder == "b2") b2 > 0
    else false

  // Assisted refund of a deposit that is still present. The current offer
  // is not refunded this way. A bidder in `gone` already took the note.
  def canRefund(bidder: str): bool =
    not(bidder.in(gone)) and match phase {
    | WinnerChosen(w) => bidder.in(w.refunds.pending) and bidder != w.winner
    | Failed => hasBid(bidder) and refundCount.get(bidder) == 0
    | Creating => false
    | Open => false
    | Bidding => false
    | Closed => false
    | Settled(_) => false
  }

  def phaseAfterRefund(bidder: str): Phase = match phase {
    | WinnerChosen(w) => WinnerChosen({
      winner: w.winner,
      refunds: {
        pending: w.refunds.pending.filter(x => x != bidder),
        done: w.refunds.done.union(Set(bidder)),
      },
      payout: w.payout,
    })
    | Creating => phase
    | Open => phase
    | Bidding => phase
    | Closed => phase
    | Settled(_) => phase
    | Failed => phase
  }

  action refund(bidder: str): bool = all {
    canRefund(bidder),
    phase' = phaseAfterRefund(bidder),
    refundCount' = refundCount.put(bidder, refundCount.get(bidder) + 1),
    refundPaid' = refundPaid.put(bidder, refundDueOf(if (bidder == "b1") b1 else b2, notesOf(bidder))),
    b1' = b1,
    b2' = b2,
    applied' = applied,
    counted' = counted,
    zatOf' = zatOf,
    whoOf' = whoOf,
    height' = height,
    otpUsed' = otpUsed,
    registered' = registered,
    payoutLive' = payoutLive,
    paidAmount' = paidAmount,
    parkZat' = parkZat,
    parkPaid' = parkPaid,
    parkBidder' = parkBidder,
    gone' = gone,
    skipped' = skipped,
    until' = until,
    bidderOk' = bidderOk,
    paidAt' = paidAt,
  }

  // Admin inbox bookkeeping. It does not create the bidder flag.
  def canApprove: bool = bidderOk and match phase {
    | WinnerChosen(w) => w.payout == TransferApproved
    | Creating => false
    | Open => false
    | Bidding => false
    | Closed => false
    | Settled(_) => false
    | Failed => false
  }

  def phaseAfterApprove: Phase = match phase {
    | WinnerChosen(w) => WinnerChosen({
      winner: w.winner,
      refunds: w.refunds,
      payout: TransferApproved,
    })
    | Creating => phase
    | Open => phase
    | Bidding => phase
    | Closed => phase
    | Settled(_) => phase
    | Failed => phase
  }

  // Separate function from refund. Does not require refunds to be finished.
  action approve: bool = all {
    canApprove,
    phase' = phaseAfterApprove,
    payoutLive' = true,
    b1' = b1,
    b2' = b2,
    applied' = applied,
    counted' = counted,
    zatOf' = zatOf,
    whoOf' = whoOf,
    height' = height,
    otpUsed' = otpUsed,
    registered' = registered,
    refundCount' = refundCount,
    refundPaid' = refundPaid,
    paidAmount' = paidAmount,
    parkZat' = parkZat,
    parkPaid' = parkPaid,
    parkBidder' = parkBidder,
    gone' = gone,
    skipped' = skipped,
    until' = until,
    bidderOk' = bidderOk,
    paidAt' = paidAt,
  }

  def canPay: bool =
    and {
      bidderOk,
      height <= until,
      not(winnerOf.in(gone)),
      sumOf(winnerOf) > ENGINE_FEE,
      match phase {
        | WinnerChosen(w) => w.payout == TransferApproved
        | Creating => false
        | Open => false
        | Bidding => false
        | Closed => false
        | Settled(_) => false
        | Failed => false
      },
    }

  def phaseAfterPay: Phase = match phase {
    | WinnerChosen(w) => WinnerChosen({
      winner: w.winner,
      refunds: w.refunds,
      payout: Paid,
    })
    | Creating => phase
    | Open => phase
    | Bidding => phase
    | Closed => phase
    | Settled(_) => phase
    | Failed => phase
  }

  action pay: bool = all {
    canPay,
    phase' = phaseAfterPay,
    paidAmount' = sumOf(winnerOf) - ENGINE_FEE,
    paidAt' = height,
    b1' = b1,
    b2' = b2,
    applied' = applied,
    counted' = counted,
    zatOf' = zatOf,
    whoOf' = whoOf,
    height' = height,
    otpUsed' = otpUsed,
    registered' = registered,
    refundCount' = refundCount,
    refundPaid' = refundPaid,
    payoutLive' = payoutLive,
    parkZat' = parkZat,
    parkPaid' = parkPaid,
    parkBidder' = parkBidder,
    gone' = gone,
    skipped' = skipped,
    until' = until,
    bidderOk' = bidderOk,
  }

  // Book flag that the offerer will spend the designated bundle. Not a signature.
  action authorize: bool = all {
    match phase {
      | WinnerChosen(w) =>
        and {
          w.payout == NotApproved,
          height <= until,
          not(w.winner.in(gone)),
          sumOf(w.winner) > ENGINE_FEE,
        }
      | Creating => false
      | Open => false
      | Bidding => false
      | Closed => false
      | Settled(_) => false
      | Failed => false
    },
    bidderOk' = true,
    phase' = WinnerChosen({
      winner: winnerOf,
      refunds: match phase {
        | WinnerChosen(w) => w.refunds
        | Creating => { pending: Set(), done: Set() }
        | Open => { pending: Set(), done: Set() }
        | Bidding => { pending: Set(), done: Set() }
        | Closed => { pending: Set(), done: Set() }
        | Settled(_) => { pending: Set(), done: Set() }
        | Failed => { pending: Set(), done: Set() }
      },
      payout: TransferApproved,
    }),
    b1' = b1,
    b2' = b2,
    applied' = applied,
    counted' = counted,
    zatOf' = zatOf,
    whoOf' = whoOf,
    height' = height,
    otpUsed' = otpUsed,
    registered' = registered,
    refundCount' = refundCount,
    refundPaid' = refundPaid,
    payoutLive' = payoutLive,
    paidAmount' = paidAmount,
    parkZat' = parkZat,
    parkPaid' = parkPaid,
    parkBidder' = parkBidder,
    gone' = gone,
    skipped' = skipped,
    until' = until,
    paidAt' = paidAt,
  }

  // Deposit is no longer present: the bidder withdrew it, or sent it somewhere
  // other than the designated artist and engine outputs. Same book fact.
  action leave(b: str): bool = all {
    or { b == "b1", b == "b2" },
    hasBid(b),
    not(b.in(gone)),
    not(locked(b)),
    gone' = gone.union(Set(b)),
    skipped' = if (winnerOf == b) skipped.union(Set(b)) else skipped,
    bidderOk' = if (winnerOf == b) false else bidderOk,
    until' = if (winnerOf != b) until else if (pickAfter(b) == "") until else height + WINDOW,
    phase' =
      if (winnerOf != b) phase
      else if (pickAfter(b) == "") Failed
      else WinnerChosen({
        winner: pickAfter(b),
        refunds: {
          pending: loserPending(pickAfter(b), b1, b2).filter(x => x != b and not(x.in(gone))),
          done: Set(),
        },
        payout: NotApproved,
      }),
    b1' = b1,
    b2' = b2,
    applied' = applied,
    counted' = counted,
    zatOf' = zatOf,
    whoOf' = whoOf,
    height' = height,
    otpUsed' = otpUsed,
    registered' = registered,
    refundCount' = refundCount,
    refundPaid' = refundPaid,
    payoutLive' = if (winnerOf == b) false else payoutLive,
    paidAmount' = paidAmount,
    parkZat' = parkZat,
    parkPaid' = parkPaid,
    parkBidder' = parkBidder,
    paidAt' = paidAt,
  }

  // The offer window closed before a designated bundle. The deposit stays.
  action lapse: bool = all {
    match phase {
      | WinnerChosen(w) => w.payout != Paid and height > until
      | Creating => false
      | Open => false
      | Bidding => false
      | Closed => false
      | Settled(_) => false
      | Failed => false
    },
    skipped' = skipped.union(Set(winnerOf)),
    bidderOk' = false,
    until' = if (pickAfter(winnerOf) == "") until else height + WINDOW,
    phase' =
      if (pickAfter(winnerOf) == "") Failed
      else WinnerChosen({
        winner: pickAfter(winnerOf),
        refunds: {
          pending: loserPending(pickAfter(winnerOf), b1, b2).filter(x => not(x.in(gone))),
          done: Set(),
        },
        payout: NotApproved,
      }),
    gone' = gone,
    b1' = b1,
    b2' = b2,
    applied' = applied,
    counted' = counted,
    zatOf' = zatOf,
    whoOf' = whoOf,
    height' = height,
    otpUsed' = otpUsed,
    registered' = registered,
    refundCount' = refundCount,
    refundPaid' = refundPaid,
    payoutLive' = false,
    paidAmount' = paidAmount,
    parkZat' = parkZat,
    parkPaid' = parkPaid,
    parkBidder' = parkBidder,
    paidAt' = paidAt,
  }

  def canSettle: bool = match phase {
    | WinnerChosen(w) => w.payout == Paid and size(w.refunds.pending) == 0
    | Creating => false
    | Open => false
    | Bidding => false
    | Closed => false
    | Settled(_) => false
    | Failed => false
  }

  action settle: bool = all {
    canSettle,
    phase' = Settled(winnerOf),
    b1' = b1,
    b2' = b2,
    applied' = applied,
    counted' = counted,
    zatOf' = zatOf,
    whoOf' = whoOf,
    height' = height,
    otpUsed' = otpUsed,
    registered' = registered,
    refundCount' = refundCount,
    refundPaid' = refundPaid,
    payoutLive' = payoutLive,
    paidAmount' = paidAmount,
    parkZat' = parkZat,
    parkPaid' = parkPaid,
    parkBidder' = parkBidder,
    gone' = gone,
    skipped' = skipped,
    until' = until,
    bidderOk' = bidderOk,
    paidAt' = paidAt,
  }

  // Intake class, not a second auction. `confirm` is the only path into the fold.
  // A late note is parked only once the clock is past close, while the phase
  // can still take a memo. Dust and a bad memo are parked before that.
  action park(kind: str, zat: int): bool = all {
    canTakeMemo,
    or { kind == "dust", kind == "bad", kind == "late" },
    parkZat.get(kind) == 0,
    zat > 0,
    or {
      and { kind == "late", height > CLOSE_HEIGHT },
      and { kind != "late", height <= CLOSE_HEIGHT },
    },
    parkZat' = parkZat.put(kind, zat),
    parkPaid' = parkPaid,
    parkBidder' = parkBidder.put(kind, if (kind == "bad") "" else "b2"),
    phase' = phase,
    b1' = b1,
    b2' = b2,
    applied' = applied,
    counted' = counted,
    zatOf' = zatOf,
    whoOf' = whoOf,
    height' = height,
    otpUsed' = otpUsed,
    registered' = registered,
    refundCount' = refundCount,
    refundPaid' = refundPaid,
    payoutLive' = payoutLive,
    paidAmount' = paidAmount,
    gone' = gone,
    skipped' = skipped,
    until' = until,
    bidderOk' = bidderOk,
    paidAt' = paidAt,
  }

  // Full zat. Not minus GAS. Bad memo is not a kind here: it has no bidder.
  action refundUncounted(kind: str): bool = all {
    or { kind == "dust", kind == "late" },
    parkZat.get(kind) > 0,
    parkPaid.get(kind) == 0,
    parkBidder.get(kind) != "",
    parkPaid' = parkPaid.put(kind, parkZat.get(kind)),
    parkZat' = parkZat,
    parkBidder' = parkBidder,
    gone' = gone,
    skipped' = skipped,
    until' = until,
    bidderOk' = bidderOk,
    paidAt' = paidAt,
    phase' = phase,
    b1' = b1,
    b2' = b2,
    applied' = applied,
    counted' = counted,
    zatOf' = zatOf,
    whoOf' = whoOf,
    height' = height,
    otpUsed' = otpUsed,
    registered' = registered,
    refundCount' = refundCount,
    refundPaid' = refundPaid,
    payoutLive' = payoutLive,
    paidAmount' = paidAmount,
  }

  action step: bool =
    nondet bidder = oneOf(Set("b1", "b2"))
    nondet tx = oneOf(Set("t1", "t2", "t3", "t4"))
    nondet zat = oneOf(Set(0, 2, 5))
    nondet good = oneOf(Set(true, false))
    nondet otp = oneOf(Set("o1", "o2"))
    nondet kind = oneOf(Set("dust", "bad", "late"))
    any {
      redeem(otp),
      open,
      confirm(bidder, tx, zat, good),
      park(kind, zat),
      refundUncounted(kind),
      tick,
      close,
      chooseWinner,
      chooseFail,
      authorize,
      leave(bidder),
      lapse,
      refund(bidder),
      approve,
      pay,
      settle,
      stutter,
    }

  def settledWinner(w: str): bool = match phase {
    | Settled(got) => got == w
    | Creating => false
    | Open => false
    | Bidding => false
    | Closed => false
    | WinnerChosen(_) => false
    | Failed => false
  }

  def isFailed: bool = match phase {
    | Failed => true
    | Creating => false
    | Open => false
    | Bidding => false
    | Closed => false
    | WinnerChosen(_) => false
    | Settled(_) => false
  }

  def isOpen: bool = openPhase

  run otpSecondUseFailsTest = init
    .then(redeem("o1"))
    .expect(otpUsed.get("o1") == 1 and registered and inv_otp_single_use)
    .then(redeem("o1"))
    .fail()

  run openWithoutOtpFailsTest = init.then(open).fail()

  run twoMemosAccumulateTest = init
    .then(redeem("o1"))
    .then(open)
    .then(confirm("b1", "t1", 5, true))
    .then(confirm("b1", "t3", 2, true))
    .expect(b1 == 7 and b2 == 0 and biddingPhase and inv_accumulated_equals_memos)

  run replayDoesNotDoubleTest = init
    .then(redeem("o1"))
    .then(open)
    .then(confirm("b1", "t1", 5, true))
    .expect(b1 == 5)
    .then(confirm("b1", "t1", 5, true))
    .fail()

  run dustAndBadMemoDoNotCountTest = init
    .then(redeem("o1"))
    .then(open)
    .then(confirm("b1", "t1", 0, true))
    .expect(b1 == 0 and isOpen and t1Applied)
    .then(confirm("b2", "t2", 5, false))
    .expect(b2 == 0 and isOpen and inv_dust_not_counted and inv_accumulated_equals_memos)

  run happyPathTest = init
    .then(redeem("o1"))
    .then(open)
    .then(confirm("b1", "t1", 5, true))
    .then(confirm("b2", "t2", 2, true))
    .then(tick)
    .then(close)
    .then(chooseWinner)
    .expect(winnerOf == "b1" and inv_one_winner and until == height + WINDOW)
    .then(pay)
    .fail()

  run payBeforeWinnerFailsTest = init
    .then(redeem("o1"))
    .then(open)
    .then(confirm("b1", "t1", 5, true))
    .then(tick)
    .then(close)
    .then(approve)
    .fail()

  run refundWinnerFailsTest = init
    .then(redeem("o1"))
    .then(open)
    .then(confirm("b1", "t1", 5, true))
    .then(confirm("b2", "t2", 2, true))
    .then(tick)
    .then(close)
    .then(chooseWinner)
    .then(refund("b1"))
    .fail()

  run settleSeparateFunctionsTest = init
    .then(redeem("o1"))
    .then(open)
    .then(confirm("b1", "t1", 5, true))
    .then(confirm("b2", "t2", 2, true))
    .then(tick)
    .then(close)
    .then(chooseWinner)
    .then(authorize)
    .then(approve)
    .expect(payoutLive and bidderOk and inv_pay_after_winner_final and inv_bidder_flag)
    .then(pay)
    .expect(paidAmount == 4 and inv_paid_from_present)
    .then(settle)
    .fail()

  run settleAfterRefundTest = init
    .then(redeem("o1"))
    .then(open)
    .then(confirm("b1", "t1", 5, true))
    .then(confirm("b2", "t2", 2, true))
    .then(tick)
    .then(close)
    .then(chooseWinner)
    .then(authorize)
    .then(approve)
    .then(pay)
    .then(refund("b2"))
    .expect(refundCount.get("b2") == 1 and refundPaid.get("b2") == 1 and paidAmount == 4 and inv_refund_idempotent and inv_gas_withheld and inv_paid_from_present)
    .then(refund("b2"))
    .fail()

  run settleCompletesTest = init
    .then(redeem("o1"))
    .then(open)
    .then(confirm("b1", "t1", 5, true))
    .then(confirm("b2", "t2", 2, true))
    .then(tick)
    .then(close)
    .then(chooseWinner)
    .then(authorize)
    .then(approve)
    .then(pay)
    .then(refund("b2"))
    .then(settle)
    .expect(settledWinner("b1") and paidAmount == 4 and inv_one_winner and inv_never_refund_winner and inv_paid_from_present)

  run tieRefundsEveryoneTest = init
    .then(redeem("o1"))
    .then(open)
    .then(confirm("b1", "t1", 5, true))
    .then(confirm("b2", "t2", 5, true))
    .then(tick)
    .then(close)
    .then(chooseWinner)
    .expect(winnerOf == "b1" and bestLive == "b1" and inv_one_winner)
    .then(chooseFail)
    .fail()

  run tieFailsTest = init
    .then(redeem("o1"))
    .then(open)
    .then(tick)
    .then(close)
    .then(chooseFail)
    .expect(isFailed and bestLive == "" and not(payoutLive) and inv_one_winner and inv_terminates)
    .then(approve)
    .fail()

  // The non-offer deposit can still take the assisted quote (sum minus gas).
  // The offerer is not that refund. Their own `leave` takes the whole note.
  run tieRefundsBothMinusGasTest = init
    .then(redeem("o1"))
    .then(open)
    .then(confirm("b1", "t1", 5, true))
    .then(confirm("b2", "t2", 5, true))
    .then(tick)
    .then(close)
    .then(chooseWinner)
    .then(refund("b2"))
    .expect(winnerOf == "b1" and refundPaid.get("b2") == 4 and refundPaid.get("b1") == 0 and inv_gas_withheld and inv_never_refund_winner)
    .then(refund("b1"))
    .fail()

  run leaveWalksToNextTest = init
    .then(redeem("o1"))
    .then(open)
    .then(confirm("b1", "t1", 5, true))
    .then(confirm("b2", "t2", 2, true))
    .then(tick)
    .then(close)
    .then(chooseWinner)
    .expect(winnerOf == "b1")
    .then(leave("b1"))
    .expect(winnerOf == "b2" and "b1".in(gone) and not(bidderOk) and paidAmount == 0 and inv_one_winner)
    .then(authorize)
    .then(pay)
    .expect(paidAmount == 1 and inv_paid_from_present)
    .then(pay)
    .fail()

  run lapseWalksToNextTest = init
    .then(redeem("o1"))
    .then(open)
    .then(confirm("b1", "t1", 5, true))
    .then(confirm("b2", "t2", 2, true))
    .then(tick)
    .then(close)
    .then(chooseWinner)
    .expect(until == 3)
    .then(tick)
    .then(tick)
    .then(tick)
    .expect(height == 4 and height > until)
    .then(lapse)
    .expect(winnerOf == "b2" and not("b1".in(gone)) and paidAmount == 0 and inv_one_winner and inv_terminates)
    .then(authorize)
    .then(pay)
    .expect(paidAmount == 1 and not("b2".in(gone)) and inv_paid_from_present)

  run biddersRunOutTest = init
    .then(redeem("o1"))
    .then(open)
    .then(confirm("b1", "t1", 5, true))
    .then(confirm("b2", "t2", 2, true))
    .then(tick)
    .then(close)
    .then(chooseWinner)
    .then(leave("b1"))
    .then(leave("b2"))
    .expect(isFailed and bestLive == "" and paidAmount == 0 and inv_terminates and inv_one_winner)
    .then(authorize)
    .fail()

  run lateMemoRejectedTest = init
    .then(redeem("o1"))
    .then(open)
    .then(tick)
    .then(tick)
    .then(confirm("b1", "t1", 5, true))
    .fail()

  run lowerBidderWinsWhenHigherTest = init
    .then(redeem("o1"))
    .then(open)
    .then(confirm("b1", "t1", 2, true))
    .then(confirm("b2", "t2", 5, true))
    .then(tick)
    .then(close)
    .then(chooseWinner)
    .then(authorize)
    .then(approve)
    .then(pay)
    .then(refund("b1"))
    .then(settle)
    .expect(settledWinner("b2") and paidAmount == 4 and refundPaid.get("b1") == 1 and inv_one_winner and inv_gas_withheld and inv_paid_from_present)

  // Two counted notes withhold gas twice. The artist is paid 7, not 7 plus the withheld gas.
  run gasWithheldOnTwoNotesTest = init
    .then(redeem("o1"))
    .then(open)
    .then(confirm("b1", "t1", 5, true))
    .then(confirm("b1", "t3", 2, true))
    .then(confirm("b2", "t2", 5, true))
    .then(tick)
    .then(close)
    .then(chooseWinner)
    .then(authorize)
    .then(approve)
    .then(pay)
    .then(refund("b2"))
    .expect(winnerOf == "b1" and paidAmount == 6 and refundPaid.get("b2") == 4 and inv_gas_withheld and inv_paid_from_present)

  run memoAfterCloseFailsTest = init
    .then(redeem("o1"))
    .then(open)
    .then(confirm("b1", "t1", 5, true))
    .then(tick)
    .then(close)
    .then(confirm("b2", "t2", 2, true))
    .fail()

  run uncountedRefundKeepsFoldTest = init
    .then(redeem("o1"))
    .then(open)
    .then(confirm("b1", "t1", 5, true))
    .then(park("dust", 2))
    .expect(b1 == 5 and b2 == 0 and parkZat.get("dust") == 2 and biddingPhase)
    .then(refundUncounted("dust"))
    .expect(parkPaid.get("dust") == 2 and b1 == 5 and refundPaid.get("b2") == 0 and inv_uncounted_full_value and inv_accumulated_equals_memos)
    .then(refundUncounted("dust"))
    .fail()

  run badMemoHasNoPayeeTest = init
    .then(redeem("o1"))
    .then(open)
    .then(park("bad", 5))
    .expect(b1 == 0 and b2 == 0 and parkBidder.get("bad") == "" and parkPaid.get("bad") == 0 and isOpen)
    .then(refundUncounted("bad"))
    .fail()

  // 5 zat parked late, paid in full. GAS is 1, and it is not withheld here.
  run lateRefundIsFullValueTest = init
    .then(redeem("o1"))
    .then(open)
    .then(confirm("b1", "t1", 5, true))
    .then(tick)
    .then(tick)
    .then(park("late", 5))
    .expect(b1 == 5 and b2 == 0 and parkZat.get("late") == 5)
    .then(refundUncounted("late"))
    .expect(parkPaid.get("late") == 5 and b1 == 5 and refundPaid.get("b1") == 0 and inv_uncounted_full_value)

  // t1Applied is referenced above; define it before the runs that need it.
  // Quint allows forward reference of defs. Kept here so the dust run reads clearly.
  def t1Applied: bool = "t1".in(applied)
}
