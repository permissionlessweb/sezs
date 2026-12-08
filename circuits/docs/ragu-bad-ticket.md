# Ragu and a bad ticket (2026-12-08)

Austin's question: one bad ticket bundled into an epoch could stop valid tickets from being included, and guests need censorship resistance. His direction: ushers commit to every ticket they receive, and the ticketing server attached to the usher's Bluetooth device discards an invalid proof before recursion.

Reviewed against the code and against `circuits/tachyon-pcd/tests/flow.rs`. The Quint file checks its own definitions. It does not run Ragu.

## The premise

The cryptographic premise is right for a child that is actually fused. Ragu does not check satisfiability inside `fuse`. A poisoned PCD fails at `compress` / `verify_compressed`. One invalid child inside a fused proof makes that epoch proof fail, so the valid tickets in that same bundle are not includable.

This pin does return that PCD. Release test `invalid_guest_is_caught_client_side_and_cannot_be_merged` passed in 6.55 s (the release build finished in 9 m 08 s). The test used to `return` on `Err` from `merge` and skip the epoch when `seal` returned `Err`. Those branches are gone. `merge` and `seal` both returned a PCD, and `compress` or `verify_compressed` rejected it, for the batch and for the sealed epoch.

The operational claim "a bad proof never blocks the others" is false of this code. `accumulate_guests` (`circuits/tachyon-pcd/src/fixture.rs`) returns `Err` on the first failed `usher_accepts` or the first failed `verify_compressed`. It does not drop that guest and continue. The valid witnesses in the same call are not published. The test does not call `accumulate_guests`. `circuits/tachyon-pcd/src/lib.rs` used to say a fuse cannot be proved over an invalid child. That sentence was the opposite of the Ragu fact and has been replaced.

What the chain measured is `ragu_verify` of one envelope. Tag 1 and tag 2 were each 890456 SDK gas (env `20261207113341-4548cc`). The metered call does not receive the nullifier list and does not run `check_epoch`. `check_epoch` is native.

Austin's "discard before recursion" is the right place to decide. It is not what `accumulate_guests` does. A commitment the chain never sees is not censorship resistance.

## What a commitment actually gives

Detection after the fact, and only then. An epoch can still verify while omitting a valid ticket. Inclusion is not forced. The chain does not check a commitment. An id the usher never commits is invisible. An id set alone does not show that the omitted proof was valid: an observer has to re-verify the omitted proof. The published chain data are nullifiers, not proof ids, so the commitment has to be of nullifiers or the two sets cannot be compared.

That is detection. It is not censorship resistance. Resistance would mean a valid ticket cannot be left out. The chain cannot enforce that without verifying the omitted proof itself, which is the per-guest check aggregation was meant to avoid.

## Flow

The fold stays GuestSeed, Accept, Merge, Genesis, Seal. C4 is unchanged: 10-minute epochs plus a final aggregate at door close. Decompress is not built. Fractal aggregation is not built.

`accumulate_guests` takes a `TicketWitness`, including the secret, and re-seeds. A received compressed proof is not an input. The compressed guest size was not measured separately (`SPEC.md`). The measured compressed epoch envelope is 6346 bytes. The uncompressed seed is 34081184 bytes. 34081184 is larger than 6346, so the seed is not that envelope. There is no 65536-byte cap in the bench file.

Two ways a server can discard before the fuse. They are not the same change, and neither is "skip the `Err` and keep going" on the current function, because the current function's input is a witness list, not a list of proofs.

1. The server holds the witness and re-seeds, then verifies, then fuses the uncompressed PCD it just built. It learns the ticket secret. A compressed proof never arrives.
2. The guest or the usher session transfers the 34081184-byte uncompressed PCD to the server outside the measured envelope. The server verifies and fuses. It does not need the secret. Decompress is not a third option. Austin closed it.

The Bluetooth device is neither machine. It does not hold a 34 MB PCD per guest, and a compressed proof cannot be fused. Aggregation stays on the server beside the usher. That part of the direction matches the sizes.

A bad id discarded before the fuse is absent from the epoch, and the epoch can still verify. A valid nullifier in a published commitment and absent from the published list is a visible omission. The epoch still verifies. `docs/specs/quint/ragu_epoch.qnt` is those three folds: `Partition`, `AbortBatch` (clean batch matches `Partition`; any bad id publishes nothing), `PoisonFuse` (verifies only when no included id is invalid). `quint test docs/specs/quint/ragu_epoch.qnt` passed 6 runs in 155 ms (`badDoesNotBlockTest`, `abortPublishesNothingTest`, `cleanAbortMatchesPartitionTest`, `poisonNeedsABadIdTest`, `omittedIdIsDetectionTest`, `capacityTest`). The runs do not execute Ragu.

## Capacity

Bench file `circuits/docs/bench/tachyon-pcd.json`, M1 Pro, 10 threads, 2026-12-05. On-chain numbers are one guest envelope and one epoch envelope.

| Step | Measured |
|---|---|
| Guest seed prove | 2219.875 ms (3616.43 ms, one thread) |
| Accept / merge / seal fuse | 643.563 / 534.8 / 733.393 ms |
| Compress epoch | 715.287 ms |
| `verify_compressed`, bench | 96.241 ms |
| Same host call on the image, guest / epoch | 89.424 ms / 74.784 ms |
| Compressed epoch proof | 6208 bytes |
| Measured envelope | 6346 bytes |
| Uncompressed seed | 34081184 bytes |
| On-chain `ragu_verify`, tag 1 and tag 2 | 890456 SDK gas each |

Eight guests in that json: seeds 9342.927 ms total, usher accept/merge/seal 10489.183 ms total. Halo2 `ConsumeTicket` on the same image was 320796 SDK gas. 890456/320796 is about 2.78 for those measured calls. It is not a result for every guest count.

## Viable paths

**Re-seed on the server, or carry the uncompressed PCD there, and fuse only the valid ones.** This is the path that matches the sizes and the API. The server is the machine that can hold either the witness or the 34081184-byte PCD. Publish a commitment to the nullifiers received, and publish the nullifiers included. An observer who re-verifies an omitted proof can name the omission. That is detection. The epoch is not forced to include the ticket.

**Poison the fuse.** `merge` returned a PCD over the bad child, and `compress` or `verify_compressed` rejected it. Every valid ticket in that bundle fails with it. That is Austin's premise, and it is the case to avoid. The release test showed it on this pin.

**Abort the batch.** This is `accumulate_guests` today. One bad witness publishes nothing. Valid tickets in that call are dropped, and the drop is not a public record.

**Fuse on the Bluetooth device.** Not viable. The device would need every 34081184-byte uncompressed seed, or a decompress path that was not built. A compressed proof verifies. It does not fuse.

**Fractal aggregation.** Not built. A later hop has the same detection rule: the commitment is the set of children, the aggregate includes a subset, and the difference is public only if both sets are published.
