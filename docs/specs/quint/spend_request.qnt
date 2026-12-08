// FROST inbox for auction spends (SZ-03 spend_request, instantiated on the auction).
//
// Kinds: refund, artist payment, vendor payment.
// Status: Absent -> Proposed -> Collecting -> ThresholdMet -> Signed
//         -> Broadcast -> Confirmed, or Cancelled before the threshold.
// Threshold is 2 of 3 admins. An admin is counted once.
//
// Artist payment and a counted-loser refund call the auction actions. They
// are different requests. Vendor payment never calls them. The admin 2-of-3
// is this inbox, not the bid escrow. The escrow is the 2-of-3 in
// escrow_keys.qnt: the bidder holds two shares. `authorize` is the bidder's
// book flag and is not an admin signature. An uncounted refund is `refundUncounted` on the auction
// and is not an inbox kind.
// Quint 0.32 executes a `run` only when its name ends in `Test`.
module spend_request {
  import auction_lifecycle.* from "./auction_lifecycle"

  type Inbox =
    | Absent
    | Proposed
    | Collecting
    | ThresholdMet
    | Signed
    | Broadcast
    | Confirmed
    | Cancelled

  pure val THRESHOLD: int = 2

  var payStatus: Inbox
  var payApprovals: Set[str]
  var refundStatus: Inbox
  var refundApprovals: Set[str]
  var refundTarget: str
  var vendorStatus: Inbox
  var vendorApprovals: Set[str]
  var vendorListed: bool

  pure def isAdmin(a: str): bool = or { a == "m1", a == "m2", a == "m3" }

  def payAdvanced: bool = match payStatus {
    | ThresholdMet => true
    | Signed => true
    | Broadcast => true
    | Confirmed => true
    | Absent => false
    | Proposed => false
    | Collecting => false
    | Cancelled => false
  }

  def refundAdvanced: bool = match refundStatus {
    | ThresholdMet => true
    | Signed => true
    | Broadcast => true
    | Confirmed => true
    | Absent => false
    | Proposed => false
    | Collecting => false
    | Cancelled => false
  }

  def vendorAdvanced: bool = match vendorStatus {
    | ThresholdMet => true
    | Signed => true
    | Broadcast => true
    | Confirmed => true
    | Absent => false
    | Proposed => false
    | Collecting => false
    | Cancelled => false
  }

  // A sealed artist-payment request exists only after the winner is final
  // and the transfer has been approved. Two admins were required.
  val inv_inbox_pay_after_winner: bool =
    if (not(payAdvanced)) true
    else and {
      size(payApprovals) >= THRESHOLD,
      payoutLive,
      match phase {
        | WinnerChosen(_) => true
        | Settled(_) => true
        | Creating => false
        | Open => false
        | Bidding => false
        | Closed => false
        | Failed => false
      },
    }

  // A sealed refund names a loser and has been applied once, for the sum minus gas.
  val inv_inbox_refund_not_winner: bool =
    if (not(refundAdvanced)) true
    else and {
      size(refundApprovals) >= THRESHOLD,
      refundTarget == "b1" or refundTarget == "b2",
      refundTarget != winnerOf,
      or { winnerOf != "", isFailed },
      refundCount.get(refundTarget) == 1,
      refundPaid.get(refundTarget) == refundDueOf(if (refundTarget == "b1") b1 else b2, notesOf(refundTarget)),
    }

  // Vendor threshold is the same 2-of-3, and listing is required first.
  // Vendor actions only stutter the auction, so sealing a vendor does not
  // set payoutLive. A later artist payment may. That is why this invariant
  // does not say "payoutLive is false".
  val inv_vendor_threshold: bool =
    (not(vendorAdvanced)) or (vendorListed and size(vendorApprovals) >= THRESHOLD)

  // payoutLive is set only by sealPay, which also advances the pay inbox.
  val inv_pay_only_through_inbox: bool =
    if (not(payoutLive)) true else payAdvanced

  val inv_approval_once: bool =
    and {
      size(payApprovals) <= 3,
      size(refundApprovals) <= 3,
      size(vendorApprovals) <= 3,
    }

  val inv_auction_still_holds: bool =
    and {
      inv_one_winner,
      inv_never_refund_winner,
      inv_pay_after_winner_final,
      inv_refund_idempotent,
      inv_accumulated_equals_memos,
      inv_uncounted_full_value,
      inv_otp_single_use,
    }

  action initInbox: bool = all {
    init,
    payStatus' = Absent,
    payApprovals' = Set(),
    refundStatus' = Absent,
    refundApprovals' = Set(),
    refundTarget' = "",
    vendorStatus' = Absent,
    vendorApprovals' = Set(),
    vendorListed' = false,
  }

  // Proposing does not require the bidder flag. Sealing does.
  def canProposePay: bool = match phase {
    | WinnerChosen(_) => true
    | Creating => false
    | Open => false
    | Bidding => false
    | Closed => false
    | Settled(_) => false
    | Failed => false
  }

  action proposePay: bool = all {
    stutter,
    payStatus == Absent,
    canProposePay,
    payStatus' = Proposed,
    payApprovals' = payApprovals,
    refundStatus' = refundStatus,
    refundApprovals' = refundApprovals,
    refundTarget' = refundTarget,
    vendorStatus' = vendorStatus,
    vendorApprovals' = vendorApprovals,
    vendorListed' = vendorListed,
  }

  action approvePay(admin: str): bool = all {
    stutter,
    isAdmin(admin),
    or { payStatus == Proposed, payStatus == Collecting },
    not(admin.in(payApprovals)),
    payApprovals' = payApprovals.union(Set(admin)),
    payStatus' = Collecting,
    refundStatus' = refundStatus,
    refundApprovals' = refundApprovals,
    refundTarget' = refundTarget,
    vendorStatus' = vendorStatus,
    vendorApprovals' = vendorApprovals,
    vendorListed' = vendorListed,
  }

  action sealPay: bool = all {
    approve,
    payStatus == Collecting,
    size(payApprovals) >= THRESHOLD,
    payStatus' = ThresholdMet,
    payApprovals' = payApprovals,
    refundStatus' = refundStatus,
    refundApprovals' = refundApprovals,
    refundTarget' = refundTarget,
    vendorStatus' = vendorStatus,
    vendorApprovals' = vendorApprovals,
    vendorListed' = vendorListed,
  }

  action signPay: bool = all {
    stutter,
    payStatus == ThresholdMet,
    payStatus' = Signed,
    payApprovals' = payApprovals,
    refundStatus' = refundStatus,
    refundApprovals' = refundApprovals,
    refundTarget' = refundTarget,
    vendorStatus' = vendorStatus,
    vendorApprovals' = vendorApprovals,
    vendorListed' = vendorListed,
  }

  action broadcastPay: bool = all {
    pay,
    payStatus == Signed,
    payStatus' = Broadcast,
    payApprovals' = payApprovals,
    refundStatus' = refundStatus,
    refundApprovals' = refundApprovals,
    refundTarget' = refundTarget,
    vendorStatus' = vendorStatus,
    vendorApprovals' = vendorApprovals,
    vendorListed' = vendorListed,
  }

  action confirmPay: bool = all {
    stutter,
    payStatus == Broadcast,
    payStatus' = Confirmed,
    payApprovals' = payApprovals,
    refundStatus' = refundStatus,
    refundApprovals' = refundApprovals,
    refundTarget' = refundTarget,
    vendorStatus' = vendorStatus,
    vendorApprovals' = vendorApprovals,
    vendorListed' = vendorListed,
  }

  action proposeRefund(bidder: str): bool = all {
    stutter,
    refundStatus == Absent,
    canRefund(bidder),
    refundTarget' = bidder,
    refundStatus' = Proposed,
    payStatus' = payStatus,
    payApprovals' = payApprovals,
    refundApprovals' = refundApprovals,
    vendorStatus' = vendorStatus,
    vendorApprovals' = vendorApprovals,
    vendorListed' = vendorListed,
  }

  action approveRefund(admin: str): bool = all {
    stutter,
    isAdmin(admin),
    or { refundStatus == Proposed, refundStatus == Collecting },
    not(admin.in(refundApprovals)),
    refundApprovals' = refundApprovals.union(Set(admin)),
    refundStatus' = Collecting,
    payStatus' = payStatus,
    payApprovals' = payApprovals,
    refundTarget' = refundTarget,
    vendorStatus' = vendorStatus,
    vendorApprovals' = vendorApprovals,
    vendorListed' = vendorListed,
  }

  action sealRefund: bool = all {
    refund(refundTarget),
    refundStatus == Collecting,
    size(refundApprovals) >= THRESHOLD,
    refundStatus' = ThresholdMet,
    refundApprovals' = refundApprovals,
    payStatus' = payStatus,
    payApprovals' = payApprovals,
    refundTarget' = refundTarget,
    vendorStatus' = vendorStatus,
    vendorApprovals' = vendorApprovals,
    vendorListed' = vendorListed,
  }

  action broadcastRefund: bool = all {
    stutter,
    refundStatus == ThresholdMet,
    refundStatus' = Broadcast,
    payStatus' = payStatus,
    payApprovals' = payApprovals,
    refundApprovals' = refundApprovals,
    refundTarget' = refundTarget,
    vendorStatus' = vendorStatus,
    vendorApprovals' = vendorApprovals,
    vendorListed' = vendorListed,
  }

  action listVendor: bool = all {
    stutter,
    not(vendorListed),
    vendorListed' = true,
    payStatus' = payStatus,
    payApprovals' = payApprovals,
    refundStatus' = refundStatus,
    refundApprovals' = refundApprovals,
    refundTarget' = refundTarget,
    vendorStatus' = vendorStatus,
    vendorApprovals' = vendorApprovals,
  }

  action proposeVendor: bool = all {
    stutter,
    vendorListed,
    vendorStatus == Absent,
    vendorStatus' = Proposed,
    payStatus' = payStatus,
    payApprovals' = payApprovals,
    refundStatus' = refundStatus,
    refundApprovals' = refundApprovals,
    refundTarget' = refundTarget,
    vendorApprovals' = vendorApprovals,
    vendorListed' = vendorListed,
  }

  action approveVendor(admin: str): bool = all {
    stutter,
    isAdmin(admin),
    or { vendorStatus == Proposed, vendorStatus == Collecting },
    not(admin.in(vendorApprovals)),
    vendorApprovals' = vendorApprovals.union(Set(admin)),
    vendorStatus' = Collecting,
    payStatus' = payStatus,
    payApprovals' = payApprovals,
    refundStatus' = refundStatus,
    refundApprovals' = refundApprovals,
    refundTarget' = refundTarget,
    vendorListed' = vendorListed,
  }

  action sealVendor: bool = all {
    stutter,
    vendorStatus == Collecting,
    size(vendorApprovals) >= THRESHOLD,
    vendorStatus' = ThresholdMet,
    payStatus' = payStatus,
    payApprovals' = payApprovals,
    refundStatus' = refundStatus,
    refundApprovals' = refundApprovals,
    refundTarget' = refundTarget,
    vendorApprovals' = vendorApprovals,
    vendorListed' = vendorListed,
  }

  action holdInbox: bool = all {
    payStatus' = payStatus,
    payApprovals' = payApprovals,
    refundStatus' = refundStatus,
    refundApprovals' = refundApprovals,
    refundTarget' = refundTarget,
    vendorStatus' = vendorStatus,
    vendorApprovals' = vendorApprovals,
    vendorListed' = vendorListed,
  }

  action chooseFailI: bool = all { chooseFail, holdInbox }
  action settleI: bool = all { settle, holdInbox }

  // Auction approve/pay/refund are not in this step. Those transitions happen
  // only inside sealPay, broadcastPay, and sealRefund. The simulator run that
  // included the raw auction step could approve a payout with an empty inbox.
  action stepInbox: bool =
    nondet admin = oneOf(Set("m1", "m2", "m3"))
    nondet bidder = oneOf(Set("b1", "b2"))
    nondet tx = oneOf(Set("t1", "t2", "t3", "t4"))
    nondet zat = oneOf(Set(0, 2, 5))
    nondet good = oneOf(Set(true, false))
    nondet otp = oneOf(Set("o1", "o2"))
    any {
      redeemI(otp),
      openI,
      confirmI(bidder, tx, zat, good),
      tickI,
      closeI,
      chooseI,
      chooseFailI,
      authorizeI,
      leaveI(bidder),
      lapseI,
      settleI,
      proposePay,
      approvePay(admin),
      sealPay,
      signPay,
      broadcastPay,
      confirmPay,
      proposeRefund(bidder),
      approveRefund(admin),
      sealRefund,
      broadcastRefund,
      listVendor,
      proposeVendor,
      approveVendor(admin),
      sealVendor,
    }

  action redeemI(id: str): bool = all { redeem(id), holdInbox }
  action openI: bool = all { open, holdInbox }
  action confirmI(bidder: str, tx: str, zat: int, wellFormed: bool): bool =
    all { confirm(bidder, tx, zat, wellFormed), holdInbox }
  action tickI: bool = all { tick, holdInbox }
  action closeI: bool = all { close, holdInbox }
  action chooseI: bool = all { chooseWinner, holdInbox }
  // A pay job that has not been broadcast is for the current offer only.
  def payOpen: bool =
    or {
      payStatus == Proposed,
      payStatus == Collecting,
      payStatus == ThresholdMet,
      payStatus == Signed,
    }

  action authorizeI: bool = all { authorize, holdInbox }

  action leaveI(b: str): bool = all {
    leave(b),
    payStatus' = if (winnerOf == b and payOpen) Cancelled else payStatus,
    payApprovals' = payApprovals,
    refundStatus' = refundStatus,
    refundApprovals' = refundApprovals,
    refundTarget' = refundTarget,
    vendorStatus' = vendorStatus,
    vendorApprovals' = vendorApprovals,
    vendorListed' = vendorListed,
  }

  action lapseI: bool = all {
    lapse,
    payStatus' = if (payOpen) Cancelled else payStatus,
    payApprovals' = payApprovals,
    refundStatus' = refundStatus,
    refundApprovals' = refundApprovals,
    refundTarget' = refundTarget,
    vendorStatus' = vendorStatus,
    vendorApprovals' = vendorApprovals,
    vendorListed' = vendorListed,
  }

  def reachedWinner: bool = match phase {
    | WinnerChosen(w) => w.payout == NotApproved
    | Creating => false
    | Open => false
    | Bidding => false
    | Closed => false
    | Settled(_) => false
    | Failed => false
  }

  run proposePayBeforeWinnerFailsTest =
    initInbox.then(proposePay).fail()

  run doubleApproveFailsTest =
    initInbox
      .then(redeemI("o1"))
      .then(openI)
      .then(confirmI("b1", "t1", 5, true))
      .then(confirmI("b2", "t2", 2, true))
      .then(tickI)
      .then(closeI)
      .then(chooseI)
      .expect(reachedWinner)
      .then(proposePay)
      .then(approvePay("m1"))
      .then(approvePay("m1"))
      .fail()

  run artistPayNeedsTwoAdminsTest =
    initInbox
      .then(redeemI("o1"))
      .then(openI)
      .then(confirmI("b1", "t1", 5, true))
      .then(confirmI("b2", "t2", 2, true))
      .then(tickI)
      .then(closeI)
      .then(chooseI)
      .then(proposePay)
      .then(approvePay("m1"))
      .then(sealPay)
      .fail()

  run artistPayInboxTest =
    initInbox
      .then(redeemI("o1"))
      .then(openI)
      .then(confirmI("b1", "t1", 5, true))
      .then(confirmI("b2", "t2", 2, true))
      .then(tickI)
      .then(closeI)
      .then(chooseI)
      .then(authorizeI)
      .then(proposePay)
      .then(approvePay("m1"))
      .then(approvePay("m2"))
      .then(sealPay)
      .expect(payoutLive and inv_inbox_pay_after_winner and paidAmount == 0)
      .then(signPay)
      .then(broadcastPay)
      .then(confirmPay)
      .expect(paidAmount == 4 and inv_inbox_pay_after_winner and inv_auction_still_holds and inv_paid_from_present)

  run refundWinnerProposeFailsTest =
    initInbox
      .then(redeemI("o1"))
      .then(openI)
      .then(confirmI("b1", "t1", 5, true))
      .then(confirmI("b2", "t2", 2, true))
      .then(tickI)
      .then(closeI)
      .then(chooseI)
      .then(proposeRefund("b1"))
      .fail()

  run refundLoserInboxTest =
    initInbox
      .then(redeemI("o1"))
      .then(openI)
      .then(confirmI("b1", "t1", 5, true))
      .then(confirmI("b2", "t2", 2, true))
      .then(tickI)
      .then(closeI)
      .then(chooseI)
      .then(proposeRefund("b2"))
      .then(approveRefund("m1"))
      .then(approveRefund("m3"))
      .then(sealRefund)
      .expect(refundCount.get("b2") == 1 and inv_inbox_refund_not_winner)
      .then(broadcastRefund)
      .expect(inv_refund_idempotent and inv_never_refund_winner)

  run vendorNeedsListingTest =
    initInbox.then(proposeVendor).fail()

  run vendorDoesNotPayAuctionTest =
    initInbox
      .then(listVendor)
      .then(proposeVendor)
      .then(approveVendor("m1"))
      .then(approveVendor("m2"))
      .then(sealVendor)
      .expect(vendorAdvanced and not(payoutLive) and inv_vendor_threshold and inv_pay_only_through_inbox and b1 == 0)
}
