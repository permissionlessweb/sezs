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
// AustinFlow (below) is the 2026-12-08 door path on one backend.
// `admit` checks an issued usher signature, the chain set, and the backend
// pool, and inserts, in one action. The signature binds usher, ticket, event,
// and body. `pool` is the durable set: `restart` does not delete it. There
// is no wipe that forgets an admission. `commitEpoch` advances `root`.
// The guest proof on this path is the depth-10 Flock circuit. Ragu and
// Halo2 are not that path. This file does not run a verifier.
// Actions are serial. This does not prove compare-and-set, two backends,
// Bonsai, or zero knowledge. Id 2 is not a real ticket.
// `EVENT_KEY` is the key print designated. `SECRET_ONLY` holds a ticket
// secret and nothing else. Neither is an usher.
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

  // `onChain` is nullifiers plus the chain mempool. `pool` is the durable
  // backend set. `issued` is the usher signatures. `doors` is a list: a set
  // of pairs would hide a second scan by the same usher.
  type Claim = { usher: int, id: int, body: int }
  type Issued = { usher: int, id: int, event: int, body: int }
  type Consent = { id: int, signer: int }
  pure val OK: Set[int] = Set(1, 3)
  pure val USHERS: Set[int] = Set(10, 20)
  pure val EVENT: int = 9
  pure val EVENT_KEY: int = 7
  pure val SECRET_ONLY: int = 8
  pure val NONE: Set[int] = Set()

  var pool: Set[int]
  var mempool: Set[int]
  var chain: Set[int]
  var doors: List[Claim]
  var issued: Set[Issued]
  var consent: Set[Consent]
  var root: int

  def onChain: Set[int] = chain.union(mempool)
  def live: Set[int] = onChain.union(pool)

  val noDoubleAdmission: bool =
    length(doors.select(a => length(doors.select(b => b.id == a.id)) > 1)) == 0

  val noSilentDrop: bool =
    length(doors.select(a => not(a.id.in(live)))) == 0

  val noBadPosted: bool =
    live.forall(id => id.in(OK))

  val signatureVerified: bool =
    length(doors.select(d =>
      not({ usher: d.usher, id: d.id, event: EVENT, body: d.body }.in(issued))
    )) == 0

  val secretIsNotConsent: bool =
    consent.forall(c => c.signer == EVENT_KEY)

  val rootTracksChain: bool =
    (root == 0) iff (chain == Set())

  def take(acc: List[Claim], c: Claim): List[Claim] =
    if (length(acc.select(a => a.id == c.id)) > 0) acc
    else if (not(c.usher.in(USHERS))) acc
    else if (not(c.id.in(OK))) acc
    else if (not({ usher: c.usher, id: c.id, event: EVENT, body: c.body }.in(issued))) acc
    else if (c.id.in(live)) acc
    else acc.append(c)

  def idsOf(rows: List[Claim]): Set[int] =
    rows.foldl(NONE, (s, c) => s.union(Set(c.id)))

  action initAustin: bool = all {
    pool' = Set(),
    mempool' = Set(),
    chain' = Set(),
    doors' = [],
    issued' = Set(),
    consent' = Set(),
    root' = 0,
  }

  action sign(usher: int, id: int, event: int, body: int): bool = all {
    usher.in(USHERS),
    issued' = issued.union(Set({ usher: usher, id: id, event: event, body: body })),
    pool' = pool,
    mempool' = mempool,
    chain' = chain,
    doors' = doors,
    consent' = consent,
    root' = root,
  }

  // One step. A claim that fails the signature, the usher set, or the
  // spent check is skipped. The others are inserted.
  action admit(batch: List[Claim]): bool = {
    val accepted = batch.foldl([], (acc, c) => take(acc, c))
    all {
      length(accepted) > 0,
      pool' = pool.union(idsOf(accepted)),
      doors' = doors.concat(accepted),
      mempool' = mempool,
      chain' = chain,
      issued' = issued,
      consent' = consent,
      root' = root,
    }
  }

  action postEpoch: bool = all {
    not(pool == Set()),
    mempool == Set(),
    mempool' = pool,
    pool' = Set(),
    chain' = chain,
    doors' = doors,
    issued' = issued,
    consent' = consent,
    root' = root,
  }

  action commitEpoch: bool = all {
    not(mempool == Set()),
    chain' = chain.union(mempool),
    mempool' = Set(),
    pool' = pool,
    doors' = doors,
    issued' = issued,
    consent' = consent,
    root' = root + 1,
  }

  // The pool is the durable set. Restart deletes nothing.
  // Quint 0.32 requires every state variable on the left of `then`.
  action restart: bool = all {
    pool' = pool,
    mempool' = mempool,
    chain' = chain,
    doors' = doors,
    issued' = issued,
    consent' = consent,
    root' = root,
  }

  action signConsent(who: int, id: int): bool = all {
    who == EVENT_KEY,
    id.in(OK),
    consent' = consent.union(Set({ id: id, signer: who })),
    pool' = pool,
    mempool' = mempool,
    chain' = chain,
    doors' = doors,
    issued' = issued,
    root' = root,
  }

  action stepAustin: bool =
    nondet id = oneOf(Set(1, 2, 3))
    nondet usher = oneOf(Set(10, 20, SECRET_ONLY))
    nondet body = oneOf(Set(1, 2))
    nondet event = oneOf(Set(EVENT, 4))
    nondet who = oneOf(Set(EVENT_KEY, SECRET_ONLY))
    any {
      sign(usher, id, event, body),
      admit([{ usher: usher, id: id, body: body }]),
      postEpoch,
      commitEpoch,
      restart,
      signConsent(who, id),
    }

  run pendingNotOnChainTest = initAustin
    .then(sign(10, 1, EVENT, 1))
    .then(admit([{ usher: 10, id: 1, body: 1 }]))
    .expect(1.in(pool) and not(1.in(chain)) and not(1.in(mempool)) and signatureVerified)

  run secondUsherRejectedTest = initAustin
    .then(sign(10, 1, EVENT, 1))
    .then(admit([{ usher: 10, id: 1, body: 1 }]))
    .then(sign(20, 1, EVENT, 1))
    .then(admit([{ usher: 20, id: 1, body: 1 }]))
    .fail()

  run sameUsherRejectedTest = initAustin
    .then(sign(10, 1, EVENT, 1))
    .then(admit([{ usher: 10, id: 1, body: 1 }]))
    .then(admit([{ usher: 10, id: 1, body: 1 }]))
    .fail()

  run badScanKeepsTheGoodTicketTest = initAustin
    .then(sign(10, 1, EVENT, 1))
    .then(admit([{ usher: 10, id: 1, body: 1 }]))
    .then(postEpoch)
    .then(commitEpoch)
    .expect(1.in(chain) and not(2.in(chain)) and noSilentDrop and noBadPosted and noDoubleAdmission and signatureVerified)

  run badDoesNotBlockASecondGoodTicketTest = initAustin
    .then(sign(10, 1, EVENT, 1))
    .then(sign(20, 3, EVENT, 1))
    .then(admit([
      { usher: 10, id: 2, body: 1 },
      { usher: 20, id: 3, body: 1 },
    ]))
    .expect(3.in(pool) and not(2.in(live)) and noBadPosted and signatureVerified)

  run badIdCannotBeAdmittedTest = initAustin
    .then(sign(10, 2, EVENT, 1))
    .then(admit([{ usher: 10, id: 2, body: 1 }]))
    .fail()

  run unsignedNeverEntersTest = initAustin
    .then(admit([{ usher: 10, id: 1, body: 1 }]))
    .fail()

  run wrongBodyNeverEntersTest = initAustin
    .then(sign(10, 1, EVENT, 1))
    .then(admit([{ usher: 10, id: 1, body: 2 }]))
    .fail()

  run wrongEventNeverEntersTest = initAustin
    .then(sign(10, 1, 4, 1))
    .then(admit([{ usher: 10, id: 1, body: 1 }]))
    .fail()

  run secretCannotSignAsUsherTest = initAustin
    .then(sign(SECRET_ONLY, 1, EVENT, 1))
    .fail()

  run twoUshersTwoTicketsTest = initAustin
    .then(sign(10, 1, EVENT, 1))
    .then(sign(20, 3, EVENT, 1))
    .then(admit([{ usher: 10, id: 1, body: 1 }]))
    .then(admit([{ usher: 20, id: 3, body: 1 }]))
    .expect(length(doors) == 2 and noDoubleAdmission and noSilentDrop and signatureVerified)

  run mempoolRejectsWhileBroadcastTest = initAustin
    .then(sign(10, 1, EVENT, 1))
    .then(admit([{ usher: 10, id: 1, body: 1 }]))
    .then(postEpoch)
    .then(sign(20, 1, EVENT, 1))
    .then(admit([{ usher: 20, id: 1, body: 1 }]))
    .fail()

  run chainRejectsAfterPostTest = initAustin
    .then(sign(10, 1, EVENT, 1))
    .then(admit([{ usher: 10, id: 1, body: 1 }]))
    .then(postEpoch)
    .then(commitEpoch)
    .then(sign(20, 1, EVENT, 1))
    .then(admit([{ usher: 20, id: 1, body: 1 }]))
    .fail()

  run newGuestWhileBroadcastTest = initAustin
    .then(sign(10, 1, EVENT, 1))
    .then(admit([{ usher: 10, id: 1, body: 1 }]))
    .then(postEpoch)
    .then(sign(20, 3, EVENT, 1))
    .then(admit([{ usher: 20, id: 3, body: 1 }]))
    .expect(3.in(pool) and 1.in(mempool) and noSilentDrop and noBadPosted and signatureVerified)

  run restartKeepsThePoolTest = initAustin
    .then(sign(10, 1, EVENT, 1))
    .then(admit([{ usher: 10, id: 1, body: 1 }]))
    .then(restart)
    .expect(1.in(pool) and noSilentDrop and noDoubleAdmission and signatureVerified)

  run restartBlocksSameUsherTest = initAustin
    .then(sign(10, 1, EVENT, 1))
    .then(admit([{ usher: 10, id: 1, body: 1 }]))
    .then(restart)
    .then(admit([{ usher: 10, id: 1, body: 1 }]))
    .fail()

  run restartBlocksSecondUsherTest = initAustin
    .then(sign(10, 1, EVENT, 1))
    .then(admit([{ usher: 10, id: 1, body: 1 }]))
    .then(restart)
    .then(sign(20, 1, EVENT, 1))
    .then(admit([{ usher: 20, id: 1, body: 1 }]))
    .fail()

  run secretCannotSignTest = initAustin
    .then(signConsent(SECRET_ONLY, 1))
    .fail()

  run eventKeyCanSignTest = initAustin
    .then(signConsent(EVENT_KEY, 1))
    .expect(secretIsNotConsent and size(consent) == 1)

  run rootAdvancesWhenTheEpochCommitsTest = initAustin
    .then(sign(10, 1, EVENT, 1))
    .then(admit([{ usher: 10, id: 1, body: 1 }]))
    .then(postEpoch)
    .then(commitEpoch)
    .expect(root == 1 and 1.in(chain) and rootTracksChain and signatureVerified)
}
