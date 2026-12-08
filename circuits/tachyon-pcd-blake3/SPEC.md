# Track A variant: `circuits/tachyon-pcd-blake3`

Status: **prototype**. Austin, 2026-12-05: Track A keeps the Poseidon Ragu crate and gains this crate beside it, with BLAKE3 in place of Poseidon, benched against Halo2 and `tachyon-pcd`.

## What changed relative to `tachyon-pcd`

| | Poseidon track | This crate |
|---|---|---|
| Guest membership | Ragu `GuestSeed` over the production Orchard tree | Ligerito proof from `ligerito-tree` (BLAKE3 commitment, nullifier, QMDB node hash) |
| Usher rule | Verify the compressed guest proof, then the event runtime fuses | Verify the Ligerito proof. A failed verify is a refusal and is not folded |
| Epoch accumulator | Ragu seal + compress, Poseidon accumulator | `fold_epoch`: one BLAKE3 of the accepted nullifiers, in the event runtime |
| Consent | Poseidon binding of the Bonsai public key | The Ligerito `ck` binding of the same key |

Ragu is not reimplemented over BLAKE3. A BLAKE3 row already exists in Flock and is tested. Putting the same compression into a Pasta PCD would be a second implementation of a hash Austin can already compare through this crate's bench.

## Placement

Epoch aggregation runs in the event runtime (`fold_epoch`). The function takes already-accepted nullifiers, so a later build can run it on an usher device without changing the hash. Fractal aggregation across event runtimes (folding epoch digests) is the same shape and is not built.

## Not in this crate

Ragu decompress. Ticket rotation. On-chain Ligerito gas (the proof size is accepted; the host is `feat/ligerito-host-generic`, and gas waits until that host is in the chain image).
