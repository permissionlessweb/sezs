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

A bad id discarded before the fuse is absent from the epoch, and the epoch can still verify. A valid nullifier in a published commitment and absent from the published list is a visible omission. The epoch still verifies. `docs/specs/quint/ragu_epoch.qnt` still has those three folds: `Partition`, `AbortBatch` (clean batch matches `Partition`; any bad id publishes nothing), `PoisonFuse` (verifies only when no included id is invalid). The 2026-12-08 06:52 door path is below. The runs do not execute Ragu.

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

## Consent, two pools, two provers (2026-12-08 06:52)

Austin's four decisions. The 06:23 note said the spend secret derives the guest's consent key. That derivation is the leak these decisions close.

### Printed ticket, and the event key

The QR on the paper is the spend secret. It opens one note: `C = Poseidon(secret, sku, event)`. It is not a signing key. The guest does not have to do anything at the door.

At print, the event operator designates one Bonsai public key for the whole run. The same key for every ticket. Not an usher's key. The paper does not carry that private key. `message()` is the tag, the public key, the nullifier, the event, the domain, and the root. A signature over that root does not verify after the root changes. The circuit commits the public-key halves it is given into `ck` and does not verify the 7,812-byte signature. `GuestSeed` does not read the key. `BindConsent` was not given new gates. `usher_accepts` returns true when field 4 equals `consent(N, domain, event_pk)` for the key argument it was passed. It does not look up a stored key. `usher_refuses_a_header_bound_to_another_key` passed in 0.01 s. The flow tests compiled and were not re-run. `cargo test --offline -p sezs-circuit-consent-bonsai` passed in 2.22 s. The contract still has to store the print-time key and pass that key in. `sezs-bonsai-cosmwasm` still owns `bonsai_verify`.

The QR alone is not a membership proof. Proving the note also needs the tree. `EventKey::from_seeds` signs whatever three 20-byte seeds it is given. It does not take a spend secret, and it does not reject seeds that were hashed from one. `TicketKey::from_ticket_secret` is gone. A derived key verifies if the host passes that derived key to `verify`. The host stops it only by checking the 40 bytes stored at print.

If the event key leaks, the holder can sign any consent message under that key. The key is not itself a spend secret. It reveals one only if a spend secret was copied into the seeds. The regular-mode budget of about 2^21 signatures is that one key's budget. If one ticket secret leaks, that ticket can be spent once the holder also has the tree. The event key does not follow from the ticket secret.

`sezs_consume_v2` still derives a RedPallas spend-auth key from the secret (`ask = Poseidon(AK_TAG, secret, domain)`). Its wasm `signLive` and `signPrinted` still sign with that secret. That is the old circuit. This decision does not rewrite it. Guest consent for these tracks is the event key.

### Two pools, and a lost one

Admission reads two sets, in the same step as the yes. One is the chain: committed nullifiers, plus the chain's waiting transactions (the mempool). The other is the ticketing backend's pool of proofs waiting for the epoch. `scan` in `docs/specs/quint/ragu_epoch.qnt` checks both and inserts into the pool in one action. It also requires the bool `signed`. That bool is not a checked signature. An unsigned scan does not enter the pool, and the door row stores an usher id. The ticket circuit does not check a signature. A real egress check is not in this model.

A bad id is refused and the accepted ids stay. `rejectBad` does not touch the pool.

`restart` drops the proofs and writes every dropped id into `record`. `scan` then refuses those ids, so a second usher does not get a yes from this backend. `restartSilent` writes nothing. It is not in `stepAustin`. After it, the admission is unrecorded, and the next usher is admitted. A recorded restart does not put the lost proofs on chain. The guests are already inside. This backend will not scan them again. Another backend that never saw the record will.

The model is one backend. The record is assumed to outlive the lost proofs. If the same disk holds both, the model does not see the first admission. Quint actions are serial. `doors` is a list, because a set of pairs would hide a second scan by the same usher. 24 passing runs, 452 ms, do not prove compare-and-set, two backends, or Bonsai. `quint run` on `noDoubleAdmission`, `noSilentDrop`, `noBadPosted`, and `secretIsNotConsent`, 30 steps, found no violation (623 ms, seed `0x9c386c9fcb7288b4`). `secretIsNotConsent` is a capability check: only `EVENT_KEY` can add a consent row. It is not a proof about Bonsai. The chain mempool stays a separate set from the committed nullifiers. Collapsing them would hide a guest admitted while a batch is in flight.

### The two provers

Both stay in the stack.

**(b) The backend proves from the secret.** Already measured. Bench file `circuits/docs/bench/tachyon-pcd.json`, Apple M1 Pro, 10 threads, 2026-12-05. Guest seed prove 2219.875 ms (3616.43 ms, one thread). Compressed epoch proof 6208 bytes. Envelope 6346. Uncompressed seed 34081184. The secret leaves the device. It still does not yield the event key, unless the backend also holds that key. This path is not under one second on that machine.

**(a) The usher device proves knowledge of the note opening, and the secret stays there.** Not built. No proof length. No phone time. No emulator was started.

What sezs-bonsai-wallets and sezs-relay-sim can build against:

- Relation: `C = Poseidon(secret, sku, event)`, Orchard P128Pow5T3, `ConstantLength<3>`, the function `sezs_ticket_v2::commitment`.
- Public: `C`, `sku`, `event`, 32 bytes little-endian each.
- Private: the 32-byte spend secret. It must not be in the proof or on the wire.
- The nullifier is not part of this statement.
- Do not ship the 34081184-byte seed, or the 6208-byte epoch proof, as this object.

The nearest wasm runs are a different circuit, `sezs_consume_v2`: membership, the nullifier, and a RedPallas key derived from the secret. This session, Node v26.7.0, Apple M1 Pro, 10 cores, 16 GB, arm64, single-threaded, the prebuilt 2.1 MB wasm: keygen 4333 ms, proves 2872 ms, 2625 ms, 2610 ms, bundle 4321 bytes, verify 51 ms. An earlier note in `ticket-circuits.md` (2026-12-05, optimized wasm, same bundle size) recorded keygen 6734 ms and proves 4001 ms, 3679 ms, 3889 ms, and a Headless Chrome 151 median of 2573 ms. Neither run is variant (a). Neither is a phone. Neither is under one second. A phone was not measured, so the sub-1 s question for the small proof is unanswered. Native Halo2 consume on the same class of machine, 10 threads, 2026-12-05, was 250 ms and a 4192-byte proof. That is also the full consume circuit, not variant (a).

The usher signature checked at egress is separate. The relay-sim model of that signature is 7812 bytes plus a 40-byte key. Batch throughput waits on a real proof length. Circuits did not measure Bluetooth.

sezs-bonsai-wallets asked to ship `sezs-circuit-ligerito-tree` as this proof. That is the full membership statement: depth 10, ten siblings, a root. Its measured proof is 116547 bytes (`circuits/docs/bench-results.md`, M1 Pro, 2026-12-05). It is not variant (a). `Word` is `[u32; 4]`. `word_bytes` returns 32 bytes and leaves the last 16 zero. `message()` still covers the tag, the public key, the nullifier, the event, the domain, and the root, and the driver passes those padded words. A 16-byte event, or a message with no domain and no root, does not verify under it. A signature over the root does not survive a later root. The key stored at print does. `message()` was not shortened. Track B's `ck` is `B3(N || B3(pk || 0, flag 12), flag 11)`. The secret is not a public input of that proof. This session did not show that the proof bytes hide it. Flock in this tree has no wasm32 target.

## Egress signature and a durable pool (2026-12-08 13:28)

The 06:52 model stored a bool named `signed`. `admit` now inserts a ticket only when `issued` contains a record of that usher, that ticket, event `9`, and that body. A claim that fails this check is skipped. The other claims in the same action are inserted. `restart` assigns the pool to itself. There is no action that deletes an admission except `postEpoch`, which moves the ids into the chain mempool. `quint test`: 25 passing, 1026 ms. `quint run` on `noDoubleAdmission`, `noSilentDrop`, `noBadPosted`, `signatureVerified`, and `secretIsNotConsent`, 30 steps: no violation, 379 ms, seed `0x8244ba341a8ed434`. No violation is not a proof. Quint actions are still serial. This does not prove compare-and-set or two backends.

The ticketing service is `Ledger` in `crates/sezs-server/src/ticketing/egress.rs`. The signed bytes are `[context.len() as u8] || b"sezs-usher-egress-v1" || ticket || event || body`. `ticket` and `event` are 32 bytes. `body` is the scan contents and must be non-empty. The context is not Zigner's `sezs-ticket-scan-v1`. Zigner frames `statement || event_pk || proof`, and `event_pk` there is 40 bytes, so a signature from `sign_scan` does not verify here. A guest-consent signature does not verify as a scan. The guest message was not shortened. An unregistered key is refused before `verify`. A bad signature does not roll back a ticket already committed in the same call.

The pool is a sqlite file (`synchronous = FULL`). The caller-supplied chain nullifiers, the caller-supplied mempool, and the pending table are checked after `BEGIN IMMEDIATE` and before commit. `Admitted` is returned after commit. The lock does not cover the chain process. A new `Ledger` on the same path still has the row, including the usher key that verified, and a second scan of that ticket is `Seen`. `cargo test --offline -p sezs-server --lib ticketing::egress` passed, 2 tests, 12.00 s. `usher_scan_is_bound_and_is_not_guest_consent` passed in 4.45 s.

`EventKey::from_seeds` still signs any three 20-byte seeds. The egress admits that key when the caller put it in the usher set. The spend secret is not an argument of the scan message.

`feat/unified` at `476a1e79c8735eea00069b6aec93bb5c89926912` has `crates/sezs-outpost/src/batch.rs`. `signature_unlinked` returns false, and `restart_lost_pool` clears the in-memory set. That file was not edited. The Halo2 `/door/consume` route was not changed.
