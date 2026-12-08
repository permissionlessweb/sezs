// Auction escrow shares (Austin, 2026-12-08 06:23). This supersedes the 04:41
// 2-of-2.
//
// One FROST group, threshold 2, three shares. The bidder holds two shares, so
// the bidder alone meets the threshold. The third share is a 2-of-2 of the
// auction runtime and the artist. That share is one vote. It cannot move
// funds alone. A bid cancel therefore does not require the artist or the
// runtime to be online.
//
// `nestedLabel` names the co-signer role. It is not a verifying key and not
// a curve point. `bidderSpend` sets a bit. A bit is not a signature, it does
// not bind a statement, an amount, a destination, or a note set, and it does
// not authorize a broadcast. Destinations and the offer window live in
// `auction_lifecycle.qnt`.
//
// What this group does not do: the runtime and the artist cannot freeze a
// cancel, and they cannot force the transfer. Settlement still needs the
// bidder to spend to the designated addresses inside the window. That is an
// availability fact, not a custody fact. The deposit is bidder-controlled.
//
// Quint 0.32 executes a `run` only when its name ends in `Test`.
module escrow_keys {
  pure val THRESHOLD: int = 2
  pure val BIDDER_SHARES: int = 2
  pure val COSIGNER_SHARES: int = 1

  var artistKeys: int
  var artistOnline: bool
  var runtimeOnline: bool
  var coReady: bool
  var nestedLabel: str
  var bidderShares: str -> int
  var bidderSealed: str -> bool

  pure def bidOk(b: str): bool = b == "d1" or b == "d2"

  val inv_artist_once: bool = artistKeys <= 1

  val inv_threshold: bool =
    and {
      THRESHOLD == 2,
      BIDDER_SHARES >= THRESHOLD,
      COSIGNER_SHARES < THRESHOLD,
      BIDDER_SHARES + COSIGNER_SHARES == 3,
    }

  // The label is one per auction and is not a signing key.
  val inv_label_not_a_key: bool =
    not(coReady) or and {
      nestedLabel == "label-auction",
      nestedLabel != "k-bidder-d1",
      nestedLabel != "k-bidder-d2",
    }

  val inv_share_count: bool =
    and {
      bidderShares.get("d1") == 0 or bidderShares.get("d1") == BIDDER_SHARES,
      bidderShares.get("d2") == 0 or bidderShares.get("d2") == BIDDER_SHARES,
    }

  // A sealed spend is the bidder's two shares. The co-signer share is not
  // required, and it is not sufficient.
  val inv_bidder_threshold: bool =
    and {
      not(bidderSealed.get("d1")) or bidderShares.get("d1") >= THRESHOLD,
      not(bidderSealed.get("d2")) or bidderShares.get("d2") >= THRESHOLD,
    }

  action initKeys: bool = all {
    artistKeys' = 0,
    artistOnline' = false,
    runtimeOnline' = false,
    coReady' = false,
    nestedLabel' = "",
    bidderShares' = Map("d1" -> 0, "d2" -> 0),
    bidderSealed' = Map("d1" -> false, "d2" -> false),
  }

  action stutterK: bool = all {
    artistKeys' = artistKeys,
    artistOnline' = artistOnline,
    runtimeOnline' = runtimeOnline,
    coReady' = coReady,
    nestedLabel' = nestedLabel,
    bidderShares' = bidderShares,
    bidderSealed' = bidderSealed,
  }

  action generateArtist: bool = all {
    artistKeys == 0,
    artistKeys' = 1,
    artistOnline' = true,
    runtimeOnline' = runtimeOnline,
    coReady' = coReady,
    nestedLabel' = nestedLabel,
    bidderShares' = bidderShares,
    bidderSealed' = bidderSealed,
  }

  // Both co-signers online produces the one nested share. It is still one share.
  action armCoSigner: bool = all {
    artistKeys == 1,
    artistOnline,
    runtimeOnline,
    not(coReady),
    coReady' = true,
    nestedLabel' = "label-auction",
    artistKeys' = artistKeys,
    artistOnline' = artistOnline,
    runtimeOnline' = runtimeOnline,
    bidderShares' = bidderShares,
    bidderSealed' = bidderSealed,
  }

  action giveShares(b: str): bool = all {
    bidOk(b),
    coReady,
    bidderShares.get(b) == 0,
    bidderShares' = bidderShares.put(b, BIDDER_SHARES),
    artistKeys' = artistKeys,
    artistOnline' = artistOnline,
    runtimeOnline' = runtimeOnline,
    coReady' = coReady,
    nestedLabel' = nestedLabel,
    bidderSealed' = bidderSealed,
  }

  // The bidder's two shares seal a spend with both co-signers offline.
  action bidderSpend(b: str): bool = all {
    bidOk(b),
    bidderShares.get(b) >= THRESHOLD,
    bidderSealed' = bidderSealed.put(b, true),
    artistKeys' = artistKeys,
    artistOnline' = artistOnline,
    runtimeOnline' = runtimeOnline,
    coReady' = coReady,
    nestedLabel' = nestedLabel,
    bidderShares' = bidderShares,
  }

  // One co-signer share is under the threshold. This action is disabled.
  action coSignAlone: bool = all {
    coReady,
    COSIGNER_SHARES >= THRESHOLD,
    artistKeys' = artistKeys,
    artistOnline' = artistOnline,
    runtimeOnline' = runtimeOnline,
    coReady' = coReady,
    nestedLabel' = nestedLabel,
    bidderShares' = bidderShares,
    bidderSealed' = bidderSealed,
  }

  action comeOnline(who: str): bool = all {
    or { who == "artist", who == "runtime" },
    artistOnline' = if (who == "artist") true else artistOnline,
    runtimeOnline' = if (who == "runtime") true else runtimeOnline,
    artistKeys' = artistKeys,
    coReady' = coReady,
    nestedLabel' = nestedLabel,
    bidderShares' = bidderShares,
    bidderSealed' = bidderSealed,
  }

  action goOffline(who: str): bool = all {
    or { who == "artist", who == "runtime", who == "d1", who == "d2" },
    artistOnline' = if (who == "artist") false else artistOnline,
    runtimeOnline' = if (who == "runtime") false else runtimeOnline,
    artistKeys' = artistKeys,
    coReady' = coReady,
    nestedLabel' = nestedLabel,
    bidderShares' = bidderShares,
    bidderSealed' = bidderSealed,
  }

  // A second DKG of the artist key is not a transition.
  action reuseShard: bool = all {
    false,
    artistKeys' = artistKeys,
    artistOnline' = artistOnline,
    runtimeOnline' = runtimeOnline,
    coReady' = coReady,
    nestedLabel' = nestedLabel,
    bidderShares' = bidderShares,
    bidderSealed' = bidderSealed,
  }

  action stepKeys: bool =
    nondet b = oneOf(Set("d1", "d2"))
    nondet who = oneOf(Set("artist", "runtime", "d1", "d2"))
    any {
      generateArtist,
      comeOnline("runtime"),
      armCoSigner,
      giveShares(b),
      bidderSpend(b),
      coSignAlone,
      goOffline(who),
      stutterK,
    }

  run secondKeyFailsTest = initKeys
    .then(generateArtist)
    .expect(artistKeys == 1 and inv_artist_once and inv_threshold)
    .then(generateArtist)
    .fail()

  run sharesBeforeCoSignerFailTest = initKeys
    .then(generateArtist)
    .then(giveShares("d1"))
    .fail()

  run bidderSpendsWhileCoSignersOfflineTest = initKeys
    .then(generateArtist)
    .then(goOffline("artist"))
    .then(goOffline("runtime"))
    .expect(not(artistOnline) and not(runtimeOnline))
    .then(armCoSigner)
    .fail()

  // Arm while both are online, then both go offline, then the bidder seals.
  run cancelDoesNotNeedCoSignersTest = initKeys
    .then(generateArtist)
    .then(comeOnline("runtime"))
    .then(armCoSigner)
    .then(giveShares("d1"))
    .then(goOffline("artist"))
    .then(goOffline("runtime"))
    .then(bidderSpend("d1"))
    .expect(bidderSealed.get("d1") and not(artistOnline) and not(runtimeOnline) and inv_bidder_threshold and inv_label_not_a_key)

  run coSignerAloneDoesNotSealTest = initKeys
    .then(generateArtist)
    .then(comeOnline("runtime"))
    .then(armCoSigner)
    .then(coSignAlone)
    .fail()

  run zeroSharesDoNotSealTest = initKeys
    .then(generateArtist)
    .then(comeOnline("runtime"))
    .then(armCoSigner)
    .then(bidderSpend("d1"))
    .fail()

  run reuseShardFailsTest = initKeys
    .then(generateArtist)
    .then(comeOnline("runtime"))
    .then(armCoSigner)
    .then(reuseShard)
    .fail()
}
