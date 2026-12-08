// Ragu epoch admission. Austin, 2026-12-08.
//
// This file checks its own definitions. It does not run Ragu.
//
// Partition: discard invalid ids before the fuse. The epoch verifies and
// includes every valid id.
// AbortBatch: what accumulate_guests does. No bad id, same as Partition.
// Any bad id, nothing is published, so the drop is not a public record.
// PoisonFuse: every id is included. The epoch verifies only when no included
// id is invalid.
//
// Byte constants are pasted from the 2026-12-05 bench file and from the
// measured on-chain envelope (6346). 65536 is not a measured cap.
//
// AustinFlow (below) is his door path on one backend. The insert into
// `pending` is one action. It does not model two backends, a lost list,
// a batch that omits a yes, or secrecy. Id 2 is not a real ticket.
module ragu_epoch {
  pure val COMPRESSED_EPOCH_BYTES: int = 6208
  pure val UNCOMPRESSED_SEED_BYTES: int = 34081184
  pure val MEASURED_ENVELOPE_BYTES: int = 6346

  type Ticket = { id: int, valid: bool }

  type Fold =
    | Partition
    | AbortBatch
    | PoisonFuse

  type Epoch = {
    committed: Set[int],
    included: Set[int],
    verifies: bool,
    censored: Set[int],
    published: bool,
  }

  pure def ids(ts: Set[Ticket]): Set[int] = ts.map(t => t.id)

  pure def goodIds(ts: Set[Ticket]): Set[int] =
    ids(ts.filter(t => t.valid))

  pure def badIds(ts: Set[Ticket]): Set[int] =
    ids(ts.filter(t => not(t.valid)))

  pure def seal(ts: Set[Ticket], mode: Fold): Epoch = {
    val committed = ids(ts)
    val good = goodIds(ts)
    val bad = badIds(ts)
    if (mode == AbortBatch and size(bad) > 0)
      {
        committed: committed,
        included: Set(),
        verifies: false,
        censored: Set(),
        published: false,
      }
    else if (mode == PoisonFuse)
      {
        committed: committed,
        included: committed,
        verifies: size(bad) == 0,
        censored: Set(),
        published: true,
      }
    else
      {
        committed: committed,
        included: good,
        verifies: true,
        censored: Set(),
        published: true,
      }
  }

  // Detection, not inclusion. The caller names an id the commitment carried
  // and the published list omitted. seal(Partition) does not emit this.
  pure def omitted(epoch: Epoch, id: int): Epoch = {
    {
      committed: epoch.committed,
      included: epoch.included.exclude(Set(id)),
      verifies: epoch.verifies,
      censored: Set(id),
      published: epoch.published,
    }
  }

  run badDoesNotBlockTest = {
    val ts = Set({ id: 1, valid: true }, { id: 2, valid: false })
    val epoch = seal(ts, Partition)
    all {
      assert(2.in(epoch.committed)),
      assert(not(2.in(epoch.included))),
      assert(1.in(epoch.included)),
      assert(epoch.verifies),
      assert(epoch.published),
      assert(size(epoch.censored) == 0),
    }
  }

  run abortPublishesNothingTest = {
    val ts = Set({ id: 1, valid: true }, { id: 2, valid: false })
    val epoch = seal(ts, AbortBatch)
    all {
      assert(not(epoch.published)),
      assert(not(epoch.verifies)),
      assert(size(epoch.included) == 0),
      assert(size(epoch.censored) == 0),
    }
  }

  run cleanAbortMatchesPartitionTest = {
    val ts = Set({ id: 1, valid: true }, { id: 3, valid: true })
    val aborted = seal(ts, AbortBatch)
    val parted = seal(ts, Partition)
    all {
      assert(aborted.published),
      assert(aborted.verifies),
      assert(aborted.included == parted.included),
    }
  }

  run poisonNeedsABadIdTest = {
    val mixed = seal(Set({ id: 1, valid: true }, { id: 2, valid: false }), PoisonFuse)
    val clean = seal(Set({ id: 1, valid: true }), PoisonFuse)
    all {
      assert(1.in(mixed.included)),
      assert(2.in(mixed.included)),
      assert(not(mixed.verifies)),
      assert(clean.verifies),
    }
  }

  run omittedIdIsDetectionTest = {
    val honest = seal(Set({ id: 1, valid: true }, { id: 3, valid: true }), Partition)
    val dropped = omitted(honest, 3)
    all {
      assert(honest.verifies),
      assert(dropped.verifies),
      assert(3.in(dropped.committed)),
      assert(not(3.in(dropped.included))),
      assert(3.in(dropped.censored)),
      assert(dropped.published),
    }
  }

  run capacityTest = all {
    assert(COMPRESSED_EPOCH_BYTES == 6208),
    assert(UNCOMPRESSED_SEED_BYTES > MEASURED_ENVELOPE_BYTES),
    assert(COMPRESSED_EPOCH_BYTES < MEASURED_ENVELOPE_BYTES),
  }

  // Instant admission. `held` is pending + mempool + chain.
  // `doors` keeps the usher. A map would hide a second usher.
  type Door = { id: int, usher: int }
  pure val OK: Set[int] = Set(1, 3)

  var pending: Set[int]
  var mempool: Set[int]
  var chain: Set[int]
  var doors: Set[Door]

  def held: Set[int] = pending.union(mempool).union(chain)

  val noDoubleAdmission: bool =
    doors.forall(a => size(doors.filter(b => b.id == a.id)) <= 1)

  val noValidDropped: bool =
    doors.forall(a => a.id.in(held))

  val noBadPosted: bool =
    held.forall(id => id.in(OK))

  action initAustin: bool = all {
    pending' = Set(),
    mempool' = Set(),
    chain' = Set(),
    doors' = Set(),
  }

  action scan(usher: int, id: int): bool = all {
    id.in(OK),
    not(id.in(held)),
    pending' = pending.union(Set(id)),
    doors' = doors.union(Set({ id: id, usher: usher })),
    mempool' = mempool,
    chain' = chain,
  }

  action rejectBad(id: int): bool = all {
    not(id.in(OK)),
    pending' = pending,
    mempool' = mempool,
    chain' = chain,
    doors' = doors,
  }

  action postEpoch: bool = all {
    not(pending == Set()),
    mempool == Set(),
    mempool' = pending,
    pending' = Set(),
    chain' = chain,
    doors' = doors,
  }

  action commitEpoch: bool = all {
    not(mempool == Set()),
    chain' = chain.union(mempool),
    mempool' = Set(),
    pending' = pending,
    doors' = doors,
  }

  action stepAustin: bool =
    nondet id = oneOf(Set(1, 2, 3))
    nondet usher = oneOf(Set(10, 20))
    any {
      scan(usher, id),
      rejectBad(id),
      postEpoch,
      commitEpoch,
    }

  run pendingNotOnChainTest = initAustin
    .then(scan(10, 1))
    .expect(1.in(pending) and not(1.in(chain)) and not(1.in(mempool)))

  run secondUsherRejectedTest = initAustin
    .then(scan(10, 1))
    .then(scan(20, 1))
    .fail()

  run sameUsherRejectedTest = initAustin
    .then(scan(10, 1))
    .then(scan(10, 1))
    .fail()

  run badScanKeepsTheGoodTicketTest = initAustin
    .then(scan(10, 1))
    .then(rejectBad(2))
    .then(postEpoch)
    .then(commitEpoch)
    .expect(1.in(chain) and not(2.in(chain)) and noValidDropped and noBadPosted and noDoubleAdmission)

  run badIdCannotBeAdmittedTest = initAustin
    .then(scan(10, 2))
    .fail()

  run mempoolRejectsWhileBroadcastTest = initAustin
    .then(scan(10, 1))
    .then(postEpoch)
    .then(scan(20, 1))
    .fail()

  run chainRejectsAfterPostTest = initAustin
    .then(scan(10, 1))
    .then(postEpoch)
    .then(commitEpoch)
    .then(scan(20, 1))
    .fail()

  run newGuestWhileBroadcastTest = initAustin
    .then(scan(10, 1))
    .then(postEpoch)
    .then(scan(20, 3))
    .expect(3.in(pending) and 1.in(mempool) and noValidDropped and noBadPosted)
}
