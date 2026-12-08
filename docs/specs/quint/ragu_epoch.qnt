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
// AustinFlow (below) is the 2026-12-08 06:52 door path on one backend.
// `scan` checks the chain set and the backend pool, and inserts, in one
// action. `restart` keeps the names of a lost pool in `record` and `scan`
// refuses those names. `restartSilent` does not, and it is not in
// `stepAustin`. The record is assumed to survive the restart that lost the
// proofs. If that log is lost too, this model does not see the first
// admission. Actions are serial. This does not prove compare-and-set, two
// backends, or Bonsai. Id 2 is not a real ticket. `EVENT_KEY` is the key
// print designated. `SECRET_ONLY` holds a ticket secret and nothing else.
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

  // Two sets: `onChain` is nullifiers plus the chain mempool. `pool` is the
  // backend's pending proofs. `record` is the names of a pool lost on
  // restart. It is not a third pending set. `doors` keeps the usher. A map
  // would hide a second usher. A set of pairs also hides a second scan by
  // the same usher, so `doors` is a list.
  type Door = { id: int, usher: int }
  type Consent = { id: int, signer: int }
  pure val OK: Set[int] = Set(1, 3)
  pure val EVENT_KEY: int = 7
  pure val SECRET_ONLY: int = 8

  var pool: Set[int]
  var mempool: Set[int]
  var chain: Set[int]
  var record: Set[int]
  var doors: List[Door]
  var consent: Set[Consent]

  def onChain: Set[int] = chain.union(mempool)
  def live: Set[int] = onChain.union(pool)

  val noDoubleAdmission: bool =
    length(doors.select(a => length(doors.select(b => b.id == a.id)) > 1)) == 0

  val noSilentDrop: bool =
    length(doors.select(a => not(a.id.in(live.union(record))))) == 0

  val noBadPosted: bool =
    live.union(record).forall(id => id.in(OK))

  val secretIsNotConsent: bool =
    consent.forall(c => c.signer == EVENT_KEY)

  action initAustin: bool = all {
    pool' = Set(),
    mempool' = Set(),
    chain' = Set(),
    record' = Set(),
    doors' = [],
    consent' = Set(),
  }

  action scan(usher: int, id: int, signed: bool): bool = all {
    signed,
    id.in(OK),
    not(id.in(live.union(record))),
    pool' = pool.union(Set(id)),
    doors' = doors.append({ id: id, usher: usher }),
    mempool' = mempool,
    chain' = chain,
    record' = record,
    consent' = consent,
  }

  action rejectBad(id: int): bool = all {
    not(id.in(OK)),
    pool' = pool,
    mempool' = mempool,
    chain' = chain,
    record' = record,
    doors' = doors,
    consent' = consent,
  }

  action postEpoch: bool = all {
    not(pool == Set()),
    mempool == Set(),
    mempool' = pool,
    pool' = Set(),
    chain' = chain,
    record' = record,
    doors' = doors,
    consent' = consent,
  }

  action commitEpoch: bool = all {
    not(mempool == Set()),
    chain' = chain.union(mempool),
    mempool' = Set(),
    pool' = pool,
    record' = record,
    doors' = doors,
    consent' = consent,
  }

  action restart: bool = all {
    not(pool == Set()),
    record' = record.union(pool),
    pool' = Set(),
    mempool' = mempool,
    chain' = chain,
    doors' = doors,
    consent' = consent,
  }

  // Not in stepAustin. Clears the pool and writes nothing.
  action restartSilent: bool = all {
    not(pool == Set()),
    pool' = Set(),
    record' = record,
    mempool' = mempool,
    chain' = chain,
    doors' = doors,
    consent' = consent,
  }

  action signConsent(who: int, id: int): bool = all {
    who == EVENT_KEY,
    id.in(OK),
    consent' = consent.union(Set({ id: id, signer: who })),
    pool' = pool,
    mempool' = mempool,
    chain' = chain,
    record' = record,
    doors' = doors,
  }

  action stepAustin: bool =
    nondet id = oneOf(Set(1, 2, 3))
    nondet usher = oneOf(Set(10, 20))
    nondet signed = oneOf(Set(false, true))
    nondet who = oneOf(Set(EVENT_KEY, SECRET_ONLY))
    any {
      scan(usher, id, signed),
      rejectBad(id),
      postEpoch,
      commitEpoch,
      restart,
      signConsent(who, id),
    }

  run pendingNotOnChainTest = initAustin
    .then(scan(10, 1, true))
    .expect(1.in(pool) and not(1.in(chain)) and not(1.in(mempool)))

  run secondUsherRejectedTest = initAustin
    .then(scan(10, 1, true))
    .then(scan(20, 1, true))
    .fail()

  run sameUsherRejectedTest = initAustin
    .then(scan(10, 1, true))
    .then(scan(10, 1, true))
    .fail()

  run badScanKeepsTheGoodTicketTest = initAustin
    .then(scan(10, 1, true))
    .then(rejectBad(2))
    .then(postEpoch)
    .then(commitEpoch)
    .expect(1.in(chain) and not(2.in(chain)) and noSilentDrop and noBadPosted and noDoubleAdmission)

  run badDoesNotBlockASecondGoodTicketTest = initAustin
    .then(scan(10, 1, true))
    .then(rejectBad(2))
    .then(scan(20, 3, true))
    .expect(1.in(pool) and 3.in(pool) and not(2.in(live)) and noBadPosted)

  run badIdCannotBeAdmittedTest = initAustin
    .then(scan(10, 2, true))
    .fail()

  run unsignedNeverEntersTest = initAustin
    .then(scan(10, 1, false))
    .fail()

  run twoUshersTwoTicketsTest = initAustin
    .then(scan(10, 1, true))
    .then(scan(20, 3, true))
    .expect(length(doors) == 2 and noDoubleAdmission and noSilentDrop)

  run mempoolRejectsWhileBroadcastTest = initAustin
    .then(scan(10, 1, true))
    .then(postEpoch)
    .then(scan(20, 1, true))
    .fail()

  run chainRejectsAfterPostTest = initAustin
    .then(scan(10, 1, true))
    .then(postEpoch)
    .then(commitEpoch)
    .then(scan(20, 1, true))
    .fail()

  run newGuestWhileBroadcastTest = initAustin
    .then(scan(10, 1, true))
    .then(postEpoch)
    .then(scan(20, 3, true))
    .expect(3.in(pool) and 1.in(mempool) and noSilentDrop and noBadPosted)

  run restartWritesRecordTest = initAustin
    .then(scan(10, 1, true))
    .then(restart)
    .expect(1.in(record) and not(1.in(pool)) and noSilentDrop and noDoubleAdmission)

  run recordedRestartBlocksSecondUsherTest = initAustin
    .then(scan(10, 1, true))
    .then(restart)
    .then(scan(20, 1, true))
    .fail()

  run silentRestartIsUnrecordedTest = initAustin
    .then(scan(10, 1, true))
    .then(restartSilent)
    .expect(not(noSilentDrop) and length(doors) == 1 and not(1.in(pool)) and not(1.in(record)))

  run silentRestartThenSecondUsherTest = initAustin
    .then(scan(10, 1, true))
    .then(restartSilent)
    .then(scan(20, 1, true))
    .expect(not(noDoubleAdmission) and length(doors) == 2)

  run silentRestartThenSameUsherTest = initAustin
    .then(scan(10, 1, true))
    .then(restartSilent)
    .then(scan(10, 1, true))
    .expect(not(noDoubleAdmission) and length(doors) == 2)

  run secretCannotSignTest = initAustin
    .then(signConsent(SECRET_ONLY, 1))
    .fail()

  run eventKeyCanSignTest = initAustin
    .then(signConsent(EVENT_KEY, 1))
    .expect(secretIsNotConsent and size(consent) == 1)
}
