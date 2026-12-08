// Auction escrow is a 2-of-2 (Austin, 2026-12-08). This replaces the t30u
// 2-of-3, including the idle-artist refund.
//
// Key 1 is a 2-of-2 between the auction runtime and the artist. The artist
// generates one key for the auction and does not enroll it in a second DKG.
// Key 2 is the bidder, fresh per bidder. A refund of that bidder's notes and
// the artist payout each need both keys. There is no backend-outer seat.
//
// `nestedLabel` is a name for the key-1 role. It is not a verifying key.
// `signKey1` and `signKey2` set online-for-purpose bits. A bit is not a
// signature. It does not bind a statement id, an amount, or a note set.
// Amounts live in `auction_lifecycle.qnt`. A refund bit does not satisfy a
// payout. This module does not authorize a spend.
//
// Liveness, which is the cost of closing both collusion paths:
//   - Producing key 1 requires the artist and the runtime online together.
//     Either one offline blocks every refund and the payout that is not yet
//     signed.
//   - Producing key 2 requires that bidder online. A losing bidder offline
//     blocks only their own refund. The winning bidder can refuse key 2 and
//     freeze the artist's payment. That is an availability cost. It does not
//     let the winner take the funds.
//   - Runtime plus bidder, with the artist offline, cannot sign key 1.
//   - Runtime plus artist, with the bidder offline, cannot sign key 2.
// A bit, once set, stays. The party does not have to remain online. The bit
// still does not name an amount. There is no expiry and no single-party settle.
//
// Quint 0.32 executes a `run` only when its name ends in `Test`.
module escrow_keys {
  var artistKeys: int
  var innerReady: bool
  var nestedLabel: str
  var innerSession: str
  var runtimeKey: str
  var artistOnline: bool
  var runtimeOnline: bool
  var outerOpen: str -> bool
  var bidderKey: str -> str
  var bidderOnline: str -> bool
  var outerSession: str -> str
  var key1Refund: str -> bool
  var key1Payout: str -> bool
  var key2Refund: str -> bool
  var key2Payout: str -> bool
  var refundSealed: str -> bool
  var payoutSealed: str -> bool

  pure def bidOk(b: str): bool = b == "d1" or b == "d2"
  pure def purposeOk(p: str): bool = p == "refund" or p == "payout"

  val inv_artist_once: bool = artistKeys <= 1

  val inv_outer_after_inner: bool =
    and {
      not(outerOpen.get("d1")) or innerReady,
      not(outerOpen.get("d2")) or innerReady,
    }

  // The label is one per auction and is not any signing key.
  val inv_label_not_a_key: bool =
    not(innerReady) or and {
      nestedLabel == "label-auction",
      nestedLabel != runtimeKey,
      nestedLabel != "k-bidder-d1",
      nestedLabel != "k-bidder-d2",
    }

  val inv_distinct_sessions: bool =
    and {
      not(outerOpen.get("d1")) or and {
        outerSession.get("d1") != innerSession,
        bidderKey.get("d1") != runtimeKey,
        bidderKey.get("d1") == "k-bidder-d1",
      },
      not(outerOpen.get("d2")) or and {
        outerSession.get("d2") != innerSession,
        outerSession.get("d2") != outerSession.get("d1"),
        bidderKey.get("d2") != runtimeKey,
        bidderKey.get("d2") != bidderKey.get("d1"),
      },
    }

  // A sealed spend has both keys, on the matching statement.
  val inv_both_keys: bool =
    and {
      not(refundSealed.get("d1")) or and { key1Refund.get("d1"), key2Refund.get("d1") },
      not(refundSealed.get("d2")) or and { key1Refund.get("d2"), key2Refund.get("d2") },
      not(payoutSealed.get("d1")) or and { key1Payout.get("d1"), key2Payout.get("d1") },
      not(payoutSealed.get("d2")) or and { key1Payout.get("d2"), key2Payout.get("d2") },
    }

  val inv_key_stable: bool =
    and {
      not(key1Refund.get("d1") or key1Payout.get("d1")) or artistKeys == 1,
      not(key1Refund.get("d2") or key1Payout.get("d2")) or artistKeys == 1,
    }

  action initKeys: bool = all {
    artistKeys' = 0,
    innerReady' = false,
    nestedLabel' = "",
    innerSession' = "",
    runtimeKey' = "",
    artistOnline' = false,
    runtimeOnline' = false,
    outerOpen' = Map("d1" -> false, "d2" -> false),
    bidderKey' = Map("d1" -> "", "d2" -> ""),
    bidderOnline' = Map("d1" -> false, "d2" -> false),
    outerSession' = Map("d1" -> "", "d2" -> ""),
    key1Refund' = Map("d1" -> false, "d2" -> false),
    key1Payout' = Map("d1" -> false, "d2" -> false),
    key2Refund' = Map("d1" -> false, "d2" -> false),
    key2Payout' = Map("d1" -> false, "d2" -> false),
    refundSealed' = Map("d1" -> false, "d2" -> false),
    payoutSealed' = Map("d1" -> false, "d2" -> false),
  }

  action stutterK: bool = all {
    artistKeys' = artistKeys,
    innerReady' = innerReady,
    nestedLabel' = nestedLabel,
    innerSession' = innerSession,
    runtimeKey' = runtimeKey,
    artistOnline' = artistOnline,
    runtimeOnline' = runtimeOnline,
    outerOpen' = outerOpen,
    bidderKey' = bidderKey,
    bidderOnline' = bidderOnline,
    outerSession' = outerSession,
    key1Refund' = key1Refund,
    key1Payout' = key1Payout,
    key2Refund' = key2Refund,
    key2Payout' = key2Payout,
    refundSealed' = refundSealed,
    payoutSealed' = payoutSealed,
  }

  action generateArtist: bool = all {
    artistKeys == 0,
    artistKeys' = 1,
    innerReady' = innerReady,
    nestedLabel' = nestedLabel,
    innerSession' = innerSession,
    runtimeKey' = runtimeKey,
    artistOnline' = artistOnline,
    runtimeOnline' = runtimeOnline,
    outerOpen' = outerOpen,
    bidderKey' = bidderKey,
    bidderOnline' = bidderOnline,
    outerSession' = outerSession,
    key1Refund' = key1Refund,
    key1Payout' = key1Payout,
    key2Refund' = key2Refund,
    key2Payout' = key2Payout,
    refundSealed' = refundSealed,
    payoutSealed' = payoutSealed,
  }

  action establishInner: bool = all {
    artistKeys == 1,
    not(innerReady),
    artistKeys' = artistKeys,
    innerReady' = true,
    nestedLabel' = "label-auction",
    innerSession' = "sess-inner",
    runtimeKey' = "k-runtime",
    artistOnline' = true,
    runtimeOnline' = true,
    outerOpen' = outerOpen,
    bidderKey' = bidderKey,
    bidderOnline' = bidderOnline,
    outerSession' = outerSession,
    key1Refund' = key1Refund,
    key1Payout' = key1Payout,
    key2Refund' = key2Refund,
    key2Payout' = key2Payout,
    refundSealed' = refundSealed,
    payoutSealed' = payoutSealed,
  }

  action openOuter(bid: str): bool = all {
    bidOk(bid),
    innerReady,
    not(outerOpen.get(bid)),
    artistKeys' = artistKeys,
    innerReady' = innerReady,
    nestedLabel' = nestedLabel,
    innerSession' = innerSession,
    runtimeKey' = runtimeKey,
    artistOnline' = artistOnline,
    runtimeOnline' = runtimeOnline,
    outerOpen' = outerOpen.put(bid, true),
    bidderKey' = bidderKey.put(bid, if (bid == "d1") "k-bidder-d1" else "k-bidder-d2"),
    bidderOnline' = bidderOnline.put(bid, true),
    outerSession' = outerSession.put(bid, if (bid == "d1") "sess-d1" else "sess-d2"),
    key1Refund' = key1Refund,
    key1Payout' = key1Payout,
    key2Refund' = key2Refund,
    key2Payout' = key2Payout,
    refundSealed' = refundSealed,
    payoutSealed' = payoutSealed,
  }

  // Artist and runtime are both online for this purpose. Not a signature.
  action signKey1(bid: str, purpose: str): bool = all {
    bidOk(bid),
    purposeOk(purpose),
    innerReady,
    artistOnline,
    runtimeOnline,
    outerOpen.get(bid),
    artistKeys' = artistKeys,
    innerReady' = innerReady,
    nestedLabel' = nestedLabel,
    innerSession' = innerSession,
    runtimeKey' = runtimeKey,
    artistOnline' = artistOnline,
    runtimeOnline' = runtimeOnline,
    outerOpen' = outerOpen,
    bidderKey' = bidderKey,
    bidderOnline' = bidderOnline,
    outerSession' = outerSession,
    key1Refund' = if (purpose == "refund") key1Refund.put(bid, true) else key1Refund,
    key1Payout' = if (purpose == "payout") key1Payout.put(bid, true) else key1Payout,
    key2Refund' = key2Refund,
    key2Payout' = key2Payout,
    refundSealed' = refundSealed,
    payoutSealed' = payoutSealed,
  }

  // That bidder is online for this purpose. Not a signature.
  action signKey2(bid: str, purpose: str): bool = all {
    bidOk(bid),
    purposeOk(purpose),
    outerOpen.get(bid),
    bidderOnline.get(bid),
    artistKeys' = artistKeys,
    innerReady' = innerReady,
    nestedLabel' = nestedLabel,
    innerSession' = innerSession,
    runtimeKey' = runtimeKey,
    artistOnline' = artistOnline,
    runtimeOnline' = runtimeOnline,
    outerOpen' = outerOpen,
    bidderKey' = bidderKey,
    bidderOnline' = bidderOnline,
    outerSession' = outerSession,
    key1Refund' = key1Refund,
    key1Payout' = key1Payout,
    key2Refund' = if (purpose == "refund") key2Refund.put(bid, true) else key2Refund,
    key2Payout' = if (purpose == "payout") key2Payout.put(bid, true) else key2Payout,
    refundSealed' = refundSealed,
    payoutSealed' = payoutSealed,
  }

  action sealRefund(bid: str): bool = all {
    bidOk(bid),
    key1Refund.get(bid),
    key2Refund.get(bid),
    not(refundSealed.get(bid)),
    artistKeys' = artistKeys,
    innerReady' = innerReady,
    nestedLabel' = nestedLabel,
    innerSession' = innerSession,
    runtimeKey' = runtimeKey,
    artistOnline' = artistOnline,
    runtimeOnline' = runtimeOnline,
    outerOpen' = outerOpen,
    bidderKey' = bidderKey,
    bidderOnline' = bidderOnline,
    outerSession' = outerSession,
    key1Refund' = key1Refund,
    key1Payout' = key1Payout,
    key2Refund' = key2Refund,
    key2Payout' = key2Payout,
    refundSealed' = refundSealed.put(bid, true),
    payoutSealed' = payoutSealed,
  }

  action sealPayout(bid: str): bool = all {
    bidOk(bid),
    key1Payout.get(bid),
    key2Payout.get(bid),
    not(payoutSealed.get(bid)),
    artistKeys' = artistKeys,
    innerReady' = innerReady,
    nestedLabel' = nestedLabel,
    innerSession' = innerSession,
    runtimeKey' = runtimeKey,
    artistOnline' = artistOnline,
    runtimeOnline' = runtimeOnline,
    outerOpen' = outerOpen,
    bidderKey' = bidderKey,
    bidderOnline' = bidderOnline,
    outerSession' = outerSession,
    key1Refund' = key1Refund,
    key1Payout' = key1Payout,
    key2Refund' = key2Refund,
    key2Payout' = key2Payout,
    refundSealed' = refundSealed,
    payoutSealed' = payoutSealed.put(bid, true),
  }

  action goOffline(who: str): bool = all {
    or { who == "artist", who == "runtime", who == "d1", who == "d2" },
    artistKeys' = artistKeys,
    innerReady' = innerReady,
    nestedLabel' = nestedLabel,
    innerSession' = innerSession,
    runtimeKey' = runtimeKey,
    artistOnline' = if (who == "artist") false else artistOnline,
    runtimeOnline' = if (who == "runtime") false else runtimeOnline,
    outerOpen' = outerOpen,
    bidderKey' = bidderKey,
    bidderOnline' = if (who == "d1" or who == "d2") bidderOnline.put(who, false) else bidderOnline,
    outerSession' = outerSession,
    key1Refund' = key1Refund,
    key1Payout' = key1Payout,
    key2Refund' = key2Refund,
    key2Payout' = key2Payout,
    refundSealed' = refundSealed,
    payoutSealed' = payoutSealed,
  }

  // A second DKG of the artist key is not a transition.
  action reuseShard: bool = all {
    false,
    artistKeys' = artistKeys,
    innerReady' = innerReady,
    nestedLabel' = nestedLabel,
    innerSession' = innerSession,
    runtimeKey' = runtimeKey,
    artistOnline' = artistOnline,
    runtimeOnline' = runtimeOnline,
    outerOpen' = outerOpen,
    bidderKey' = bidderKey,
    bidderOnline' = bidderOnline,
    outerSession' = outerSession,
    key1Refund' = key1Refund,
    key1Payout' = key1Payout,
    key2Refund' = key2Refund,
    key2Payout' = key2Payout,
    refundSealed' = refundSealed,
    payoutSealed' = payoutSealed,
  }

  action stepKeys: bool =
    nondet bid = oneOf(Set("d1", "d2"))
    nondet purpose = oneOf(Set("refund", "payout"))
    nondet who = oneOf(Set("artist", "runtime", "d1", "d2"))
    any {
      generateArtist,
      establishInner,
      openOuter(bid),
      signKey1(bid, purpose),
      signKey2(bid, purpose),
      sealRefund(bid),
      sealPayout(bid),
      goOffline(who),
      stutterK,
    }

  run secondKeyFailsTest = initKeys
    .then(generateArtist)
    .expect(artistKeys == 1 and inv_artist_once)
    .then(generateArtist)
    .fail()

  run outerBeforeInnerFailsTest = initKeys
    .then(generateArtist)
    .then(openOuter("d1"))
    .fail()

  // The t30u refund sealed with the artist idle. That transition is gone.
  run refundWithoutArtistTest = initKeys
    .then(generateArtist)
    .then(establishInner)
    .then(openOuter("d1"))
    .then(signKey2("d1", "refund"))
    .then(sealRefund("d1"))
    .fail()

  run artistOfflineBlocksKey1Test = initKeys
    .then(generateArtist)
    .then(establishInner)
    .then(openOuter("d1"))
    .then(goOffline("artist"))
    .then(signKey1("d1", "refund"))
    .fail()

  run runtimeOfflineBlocksKey1Test = initKeys
    .then(generateArtist)
    .then(establishInner)
    .then(openOuter("d1"))
    .then(goOffline("runtime"))
    .then(signKey1("d1", "payout"))
    .fail()

  run bidderOfflineBlocksKey2Test = initKeys
    .then(generateArtist)
    .then(establishInner)
    .then(openOuter("d1"))
    .then(goOffline("d1"))
    .then(signKey2("d1", "refund"))
    .fail()

  run refundWithoutBidderTest = initKeys
    .then(generateArtist)
    .then(establishInner)
    .then(openOuter("d1"))
    .then(signKey1("d1", "refund"))
    .then(sealRefund("d1"))
    .fail()

  run refundSigIsNotPayoutTest = initKeys
    .then(generateArtist)
    .then(establishInner)
    .then(openOuter("d1"))
    .then(signKey1("d1", "refund"))
    .then(signKey2("d1", "refund"))
    .then(sealPayout("d1"))
    .fail()

  run bothKeysSealRefundTest = initKeys
    .then(generateArtist)
    .then(establishInner)
    .then(openOuter("d1"))
    .then(signKey1("d1", "refund"))
    .then(signKey2("d1", "refund"))
    .then(sealRefund("d1"))
    .expect(refundSealed.get("d1") and not(payoutSealed.get("d1")) and inv_both_keys and inv_label_not_a_key and inv_distinct_sessions)

  run sameKeyTwoPayoutsTest = initKeys
    .then(generateArtist)
    .then(establishInner)
    .then(openOuter("d1"))
    .then(openOuter("d2"))
    .then(signKey1("d1", "payout"))
    .then(signKey2("d1", "payout"))
    .then(signKey1("d2", "payout"))
    .then(signKey2("d2", "payout"))
    .then(sealPayout("d1"))
    .then(sealPayout("d2"))
    .expect(artistKeys == 1 and payoutSealed.get("d1") and payoutSealed.get("d2") and inv_key_stable and inv_both_keys and inv_outer_after_inner)

  run reuseShardFailsTest = initKeys
    .then(generateArtist)
    .then(establishInner)
    .then(reuseShard)
    .fail()
}
