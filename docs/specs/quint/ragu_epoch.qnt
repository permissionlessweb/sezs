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
}
