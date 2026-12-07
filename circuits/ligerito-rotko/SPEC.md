# `circuits/ligerito-rotko`: rotkonetworks/ligerito as the ticket PCS

Status: **prototype**. The PCS is real. The BLAKE3 ticket relation is not proved.
SZ-25. Not audited. Not the on-chain verifier.

## Pin

Local clone, not a fork: `~/abstract/_agent-tmp/circuits-refs/ligerito`, detached at
`88edd7bb95267aaf149d74493e6f0bb921e71313` (`v0.9.0`, 2026-12-06). The crate
depends on that git revision. Nothing from this repo is pushed there.

## What one proof is

`hardcoded_config_12` commits a length-`2^12` polynomial over `GF(2^32)`.
The first 36 coefficients are the public ticket words: event, domain, nonce,
nullifier, consent key, root. Private coefficients (secret, sku, Bonsai key
words, index, siblings) are committed and not opened. `prove_with_evaluations`
/ `verify_with_evaluations` bind those 36 claims under the BLAKE3 transcript
domain `sezs-ticket-rotko-ligerito-v0`. The verifier passes the statement in.
A flipped root word fails.

That is an opening of words the prover chose to commit. It is not a proof
that the root is the QMDB-BLAKE3 path of the secret. `circuits/ligerito-tree`
is the proof of that relation.

## API, field, and the Flock PCS

| | rotkonetworks/ligerito @ `88edd7b` | Flock Ligerito @ `b684b12` |
|---|---|---|
| Call | `ProverConfig` from `hardcoded_config_12` / `_20`, `prove_with_evaluations`, `VerifierConfig`, `verify_with_evaluations` | `PcsParams` (`LigeritoProfile::Fast`) inside `prove_fast_ligerito_union_circuit` / `verify_ligerito_union_circuit` |
| Object | One multilinear polynomial, plus optional evaluation claims | R1CS union (BLAKE3 table + swap table in `ligerito-tree`) |
| Field | Coefficients `GF(2^32)` (`BinaryElem32`). Sumcheck and recursive rounds `GF(2^128)` (`BinaryElem128`) | The constraint field and the PCS are `F128` (`GF(2^128)`) |
| Transcript | Bare-metal BLAKE3 sponge, domain label set by the caller | `FsChallenger` seeded with `b"sezs-ticket-ligerito-v0"` |
| Proof type | `FinalizedLigeritoProof<BinaryElem32, BinaryElem128>` (Ligero rows, Merkle openings, sumcheck, eval rounds) | `R1csProofCircuitMerged` plus `pcs::Commitment` and the public `F128` words |
| Queries | 148 (the paper's 100-bit figure), capped by the row count | Profile, rate, and lanes come from `PcsParams`, not from this table |

`ligerito-tree` uses the Flock column. The BitZ-style variant Austin asked for
on 2026-12-07 (t26u) uses that same Flock column: a bit-decomposed witness
packed over `F2^128`, committed with Flock Ligerito. There is no BitZ crate
in this workspace yet, so this comparison does not invent BitZ prove time,
proof size, or memory. Its PCS is the one `ligerito-tree` already measures.

## Host and footer

The generic host on `feat/ligerito-host-generic` verifies a registered Flock
circuit. Footer `param_bytes` are Flock `PcsParams`. Footer `cs` bytes are the
registry plus `k_skip`, layout, domain, and wiring. Proof version 3 is
`R1csProofCircuitMerged`. Public words are `F128` instances.

`FinalizedLigeritoProof<BinaryElem32, BinaryElem128>` is none of those types.
A rotko proof cannot be registered in that footer, and `RegisteredProofSystem`
has no arm for it. Flock is the PCS that fits the host. That covers
`ligerito-tree` today and the BitZ plan, which names Flock over `F2^128`.
rotko would be a new proof system, not a footer entry.

`hardware-accel` does not build on the workspace compiler. rustc 1.97.1
rejects `#[inline(always)]` together with `#[target_feature]` in
`ligerito-binary-fields` `simd/neon.rs` at this pin. The crate leaves that
feature off. Times below are the portable field backend. Proof bytes do not
depend on the backend. This is not a patch to the pinned checkout.

## Measured (Apple M1 Pro, rustc 1.97.1, 2026-12-07)

`just circuits-bench ligerito-rotko`. Portable field backend. Five samples
for the ticket opening. One sample for the raw `2^20` commitment.

| | rotko ticket opening (`config_12`) | rotko raw `2^20` | Flock `ligerito-tree` depth 10 |
|---|---:|---:|---:|
| Proves | public words only | the commitment, no claims | the BLAKE3 relation |
| Prove | 13.25 ms | 306.917 ms | 18.56 ms after a 942.951 ms cached build |
| Verify | 1.485 ms | 6.038 ms | 6.29 ms |
| Proof | 35754 bytes (33312 structured) | 152106 bytes | 116547 bytes |
| Peak RSS | 4.2 MiB | 31.8 MiB | 712 MiB |

One thread on the ticket opening: 16.418 ms. A flipped root word was rejected.
The `2^20` figure is not a ticket proof. Upstream's NEON number for that
shape is about 12 ms and 149 KB; this run is the portable backend, which
rustc 1.97.1 can compile at this pin.

`circuits/docs/bench/ligerito-rotko.json` is the source. Do not hand-edit
`circuits/docs/bench-results.md`.
