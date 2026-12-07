// Static inner 2-of-2 as one key of each bid's outer 2-of-3 (Austin, t30u).
//
// The artist generates one key for the auction. That key and the backend's
// inner key form a static 2-of-2. The 2-of-2's verifying key is the nested
// position in every bid's outer 2-of-3. The other two outer keys are fresh:
// the bidder, and backend_outer. The backend keeps two sessions (inner with
// the artist, outer with the nested position and the bidder). The same artist
// key signs every inner session of this auction. It is not enrolled in a
// second key set. This module records who must sign. It does not hold shares.
//
// Quint 0.32 executes a `run` only when its name ends in `Test`.
module escrow_keys {
  var artistKeys: int
  var innerReady: bool
  var nestedVk: str
  var innerSession: str
  var backendInnerKey: str
  var outerOpen: str -> bool
  var bidderKey: str -> str
  var backendOuterKey: str -> str
  var outerSession: str -> str
  var outerNested: str -> str
  var refundSealed: str -> bool
  var innerSigned: str -> bool
  var payoutSealed: str -> bool
  var artistOnRefund: str -> bool

  pure def bidOk(b: str): bool = b == "d1" or b == "d2"

  val inv_artist_once: bool = artistKeys <= 1

  val inv_outer_after_inner: bool =
    and {
      not(outerOpen.get("d1")) or innerReady,
      not(outerOpen.get("d2")) or innerReady,
    }

  val inv_same_nested_vk: bool =
    and {
      not(innerReady) or nestedVk == "vk-auction",
      not(outerOpen.get("d1")) or outerNested.get("d1") == nestedVk,
      not(outerOpen.get("d2")) or outerNested.get("d2") == nestedVk,
    }

  val inv_distinct_keys: bool =
    and {
      not(outerOpen.get("d1")) or and {
        bidderKey.get("d1") != backendOuterKey.get("d1"),
        backendOuterKey.get("d1") != backendInnerKey,
        bidderKey.get("d1") != backendInnerKey,
        outerSession.get("d1") != innerSession,
      },
      not(outerOpen.get("d2")) or and {
        bidderKey.get("d2") != backendOuterKey.get("d2"),
        backendOuterKey.get("d2") != backendInnerKey,
        outerSession.get("d2") != innerSession,
        bidderKey.get("d1") != bidderKey.get("d2"),
        backendOuterKey.get("d1") != backendOuterKey.get("d2"),
      },
    }

  // The backend's inner session is a different record from every outer session.
  val inv_two_backend_states: bool =
    and {
      not(innerReady) or and { innerSession == "sess-inner", backendInnerKey == "k-inner" },
      not(outerOpen.get("d1")) or outerSession.get("d1") != innerSession,
      not(outerOpen.get("d2")) or outerSession.get("d2") != innerSession,
    }

  // A loser refund is bidder + backend_outer. The artist inner session stays idle.
  val inv_refund_artist_idle: bool =
    and {
      not(refundSealed.get("d1")) or not(artistOnRefund.get("d1")),
      not(refundSealed.get("d2")) or not(artistOnRefund.get("d2")),
    }

  // The artist payout needs the inner 2-of-2 on the nested position, then backend_outer.
  val inv_payout_needs_inner: bool =
    and {
      not(payoutSealed.get("d1")) or innerSigned.get("d1"),
      not(payoutSealed.get("d2")) or innerSigned.get("d2"),
    }

  // Two payouts of this auction still use the one artist key.
  val inv_key_stable: bool =
    and {
      not(innerSigned.get("d1")) or artistKeys == 1,
      not(innerSigned.get("d2")) or artistKeys == 1,
    }

  action initKeys: bool = all {
    artistKeys' = 0,
    innerReady' = false,
    nestedVk' = "",
    innerSession' = "",
    backendInnerKey' = "",
    outerOpen' = Map("d1" -> false, "d2" -> false),
    bidderKey' = Map("d1" -> "", "d2" -> ""),
    backendOuterKey' = Map("d1" -> "", "d2" -> ""),
    outerSession' = Map("d1" -> "", "d2" -> ""),
    outerNested' = Map("d1" -> "", "d2" -> ""),
    refundSealed' = Map("d1" -> false, "d2" -> false),
    innerSigned' = Map("d1" -> false, "d2" -> false),
    payoutSealed' = Map("d1" -> false, "d2" -> false),
    artistOnRefund' = Map("d1" -> false, "d2" -> false),
  }

  action stutterK: bool = all {
    artistKeys' = artistKeys,
    innerReady' = innerReady,
    nestedVk' = nestedVk,
    innerSession' = innerSession,
    backendInnerKey' = backendInnerKey,
    outerOpen' = outerOpen,
    bidderKey' = bidderKey,
    backendOuterKey' = backendOuterKey,
    outerSession' = outerSession,
    outerNested' = outerNested,
    refundSealed' = refundSealed,
    innerSigned' = innerSigned,
    payoutSealed' = payoutSealed,
    artistOnRefund' = artistOnRefund,
  }

  action generateArtist: bool = all {
    artistKeys == 0,
    artistKeys' = 1,
    innerReady' = innerReady,
    nestedVk' = nestedVk,
    innerSession' = innerSession,
    backendInnerKey' = backendInnerKey,
    outerOpen' = outerOpen,
    bidderKey' = bidderKey,
    backendOuterKey' = backendOuterKey,
    outerSession' = outerSession,
    outerNested' = outerNested,
    refundSealed' = refundSealed,
    innerSigned' = innerSigned,
    payoutSealed' = payoutSealed,
    artistOnRefund' = artistOnRefund,
  }

  action establishInner: bool = all {
    artistKeys == 1,
    not(innerReady),
    artistKeys' = artistKeys,
    innerReady' = true,
    nestedVk' = "vk-auction",
    innerSession' = "sess-inner",
    backendInnerKey' = "k-inner",
    outerOpen' = outerOpen,
    bidderKey' = bidderKey,
    backendOuterKey' = backendOuterKey,
    outerSession' = outerSession,
    outerNested' = outerNested,
    refundSealed' = refundSealed,
    innerSigned' = innerSigned,
    payoutSealed' = payoutSealed,
    artistOnRefund' = artistOnRefund,
  }

  action openOuter(bid: str): bool = all {
    bidOk(bid),
    innerReady,
    not(outerOpen.get(bid)),
    artistKeys' = artistKeys,
    innerReady' = innerReady,
    nestedVk' = nestedVk,
    innerSession' = innerSession,
    backendInnerKey' = backendInnerKey,
    outerOpen' = outerOpen.put(bid, true),
    bidderKey' = bidderKey.put(bid, if (bid == "d1") "k-bidder-d1" else "k-bidder-d2"),
    backendOuterKey' = backendOuterKey.put(bid, if (bid == "d1") "k-outer-d1" else "k-outer-d2"),
    outerSession' = outerSession.put(bid, if (bid == "d1") "sess-outer-d1" else "sess-outer-d2"),
    outerNested' = outerNested.put(bid, nestedVk),
    refundSealed' = refundSealed,
    innerSigned' = innerSigned,
    payoutSealed' = payoutSealed,
    artistOnRefund' = artistOnRefund,
  }

  // Bidder + backend_outer. Does not set artistOnRefund or innerSigned.
  action sealRefund(bid: str): bool = all {
    bidOk(bid),
    outerOpen.get(bid),
    not(refundSealed.get(bid)),
    artistKeys' = artistKeys,
    innerReady' = innerReady,
    nestedVk' = nestedVk,
    innerSession' = innerSession,
    backendInnerKey' = backendInnerKey,
    outerOpen' = outerOpen,
    bidderKey' = bidderKey,
    backendOuterKey' = backendOuterKey,
    outerSession' = outerSession,
    outerNested' = outerNested,
    refundSealed' = refundSealed.put(bid, true),
    innerSigned' = innerSigned,
    payoutSealed' = payoutSealed,
    artistOnRefund' = artistOnRefund,
  }

  // The static 2-of-2 signs this bid's nested position. The artist key count stays 1.
  action signInner(bid: str): bool = all {
    bidOk(bid),
    innerReady,
    outerOpen.get(bid),
    not(innerSigned.get(bid)),
    artistKeys' = artistKeys,
    innerReady' = innerReady,
    nestedVk' = nestedVk,
    innerSession' = innerSession,
    backendInnerKey' = backendInnerKey,
    outerOpen' = outerOpen,
    bidderKey' = bidderKey,
    backendOuterKey' = backendOuterKey,
    outerSession' = outerSession,
    outerNested' = outerNested,
    refundSealed' = refundSealed,
    innerSigned' = innerSigned.put(bid, true),
    payoutSealed' = payoutSealed,
    artistOnRefund' = artistOnRefund,
  }

  action sealPayout(bid: str): bool = all {
    bidOk(bid),
    innerSigned.get(bid),
    outerOpen.get(bid),
    not(payoutSealed.get(bid)),
    artistKeys' = artistKeys,
    innerReady' = innerReady,
    nestedVk' = nestedVk,
    innerSession' = innerSession,
    backendInnerKey' = backendInnerKey,
    outerOpen' = outerOpen,
    bidderKey' = bidderKey,
    backendOuterKey' = backendOuterKey,
    outerSession' = outerSession,
    outerNested' = outerNested,
    refundSealed' = refundSealed,
    innerSigned' = innerSigned,
    payoutSealed' = payoutSealed.put(bid, true),
    artistOnRefund' = artistOnRefund,
  }

  // A second DKG of the artist shard is not a transition.
  action reuseShard: bool = all {
    false,
    artistKeys' = artistKeys,
    innerReady' = innerReady,
    nestedVk' = nestedVk,
    innerSession' = innerSession,
    backendInnerKey' = backendInnerKey,
    outerOpen' = outerOpen,
    bidderKey' = bidderKey,
    backendOuterKey' = backendOuterKey,
    outerSession' = outerSession,
    outerNested' = outerNested,
    refundSealed' = refundSealed,
    innerSigned' = innerSigned,
    payoutSealed' = payoutSealed,
    artistOnRefund' = artistOnRefund,
  }

  action stepKeys: bool =
    nondet bid = oneOf(Set("d1", "d2"))
    any {
      generateArtist,
      establishInner,
      openOuter(bid),
      sealRefund(bid),
      signInner(bid),
      sealPayout(bid),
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

  run refundWithoutArtistTest = initKeys
    .then(generateArtist)
    .then(establishInner)
    .then(openOuter("d1"))
    .then(sealRefund("d1"))
    .expect(refundSealed.get("d1") and not(artistOnRefund.get("d1")) and not(innerSigned.get("d1")) and inv_refund_artist_idle and inv_two_backend_states)

  run payoutNeedsInnerTest = initKeys
    .then(generateArtist)
    .then(establishInner)
    .then(openOuter("d1"))
    .then(sealPayout("d1"))
    .fail()

  run sameKeyTwoPayoutsTest = initKeys
    .then(generateArtist)
    .then(establishInner)
    .then(openOuter("d1"))
    .then(openOuter("d2"))
    .then(signInner("d1"))
    .then(signInner("d2"))
    .then(sealPayout("d1"))
    .then(sealPayout("d2"))
    .expect(artistKeys == 1 and payoutSealed.get("d1") and payoutSealed.get("d2") and inv_key_stable and inv_same_nested_vk and inv_distinct_keys and inv_payout_needs_inner)

  run reuseShardFailsTest = initKeys
    .then(generateArtist)
    .then(establishInner)
    .then(reuseShard)
    .fail()
}
