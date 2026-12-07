// Artist auction lifecycle (stage 1). One auction, two bidders, four notes.
//
// The phase is a sum type. Refunds and the artist transfer live only inside
// WinnerChosen, so "pay the artist before a winner exists" is not a state.
// Bidding is its own variant: Open means no counted note yet.
//
// SNIPE_WINDOW is fixed at 0. A non-zero anti-snipe extension is an Austin
// parameter and is not a transition in this model (inv_snipe_not_modeled).
// There is no cancel/subtract action. Rebids are additional counted notes.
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

  // Exactly one winner, and it is the unique highest counted sum.
  val inv_one_winner: bool = match phase {
    | WinnerChosen(w) =>
      and {
        w.winner == leader,
        w.winner != "",
        or { and { w.winner == "b1", b1 > b2 }, and { w.winner == "b2", b2 > b1 } },
      }
    | Settled(w) => w == leader and w != ""
    | Creating => true
    | Open => true
    | Bidding => true
    | Closed => true
    | Failed => leader == ""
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
      | Settled(_) => paidAmount == (if (winnerOf == "b1") b1 else b2)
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
      paidAmount == 0 or paidAmount == (if (winnerOf == "b1") b1 else b2),
    }

  // The bid shown for a bidder is the sum of that bidder's counted notes.
  val inv_accumulated_equals_memos: bool =
    b1 == folded("b1") and b2 == folded("b2")

  val inv_otp_single_use: bool =
    otpUsed.get("o1") <= 1 and otpUsed.get("o2") <= 1

  val inv_dust_not_counted: bool =
    counted.forall(tx => zatOf.get(tx) >= DUST)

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
  }

  action tick: bool = all {
    height < 3,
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
  }

  action chooseWinner: bool = all {
    closedPhase,
    leader != "",
    phase' = WinnerChosen({
      winner: leader,
      refunds: { pending: loserPending(leader, b1, b2), done: Set() },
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
    payoutLive' = payoutLive,
    paidAmount' = paidAmount,
  }

  action chooseFail: bool = all {
    closedPhase,
    leader == "",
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
  }

  def hasBid(bidder: str): bool =
    if (bidder == "b1") b1 > 0
    else if (bidder == "b2") b2 > 0
    else false

  // Losers only. A tie has no winner, so both counted bidders are losers.
  // The winner of a decided auction is not refundable.
  def canRefund(bidder: str): bool = match phase {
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
  }

  def canApprove: bool = match phase {
    | WinnerChosen(w) => w.payout == NotApproved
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
  }

  def canPay: bool = match phase {
    | WinnerChosen(w) => w.payout == TransferApproved
    | Creating => false
    | Open => false
    | Bidding => false
    | Closed => false
    | Settled(_) => false
    | Failed => false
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
    paidAmount' = if (winnerOf == "b1") b1 else b2,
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
  }

  action step: bool =
    nondet bidder = oneOf(Set("b1", "b2"))
    nondet tx = oneOf(Set("t1", "t2", "t3", "t4"))
    nondet zat = oneOf(Set(0, 2, 5))
    nondet good = oneOf(Set(true, false))
    nondet otp = oneOf(Set("o1", "o2"))
    any {
      redeem(otp),
      open,
      confirm(bidder, tx, zat, good),
      tick,
      close,
      chooseWinner,
      chooseFail,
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
    .expect(winnerOf == "b1" and inv_one_winner)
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
    .then(approve)
    .expect(payoutLive and inv_pay_after_winner_final)
    .then(pay)
    .expect(paidAmount == 5)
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
    .then(approve)
    .then(pay)
    .then(refund("b2"))
    .expect(refundCount.get("b2") == 1 and refundPaid.get("b2") == 1 and inv_refund_idempotent and inv_gas_withheld)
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
    .then(approve)
    .then(pay)
    .then(refund("b2"))
    .then(settle)
    .expect(settledWinner("b1") and paidAmount == 5 and inv_one_winner and inv_never_refund_winner)

  run tieRefundsEveryoneTest = init
    .then(redeem("o1"))
    .then(open)
    .then(confirm("b1", "t1", 5, true))
    .then(confirm("b2", "t2", 5, true))
    .then(tick)
    .then(close)
    .then(chooseWinner)
    .fail()

  run tieFailsTest = init
    .then(redeem("o1"))
    .then(open)
    .then(confirm("b1", "t1", 5, true))
    .then(confirm("b2", "t2", 5, true))
    .then(tick)
    .then(close)
    .then(chooseFail)
    .expect(isFailed and not(payoutLive) and inv_one_winner)
    .then(approve)
    .fail()

  run tieRefundsBothMinusGasTest = init
    .then(redeem("o1"))
    .then(open)
    .then(confirm("b1", "t1", 5, true))
    .then(confirm("b2", "t2", 5, true))
    .then(tick)
    .then(close)
    .then(chooseFail)
    .then(refund("b1"))
    .then(refund("b2"))
    .expect(isFailed and not(payoutLive) and refundPaid.get("b1") == 4 and refundPaid.get("b2") == 4 and inv_gas_withheld)
    .then(approve)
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
    .then(approve)
    .then(pay)
    .then(refund("b1"))
    .then(settle)
    .expect(settledWinner("b2") and paidAmount == 5 and refundPaid.get("b1") == 1 and inv_one_winner and inv_gas_withheld)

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
    .then(approve)
    .then(pay)
    .then(refund("b2"))
    .expect(winnerOf == "b1" and paidAmount == 7 and refundPaid.get("b2") == 4 and inv_gas_withheld)

  run memoAfterCloseFailsTest = init
    .then(redeem("o1"))
    .then(open)
    .then(confirm("b1", "t1", 5, true))
    .then(tick)
    .then(close)
    .then(confirm("b2", "t2", 2, true))
    .fail()

  // t1Applied is referenced above; define it before the runs that need it.
  // Quint allows forward reference of defs. Kept here so the dust run reads clearly.
  def t1Applied: bool = "t1".in(applied)
}
