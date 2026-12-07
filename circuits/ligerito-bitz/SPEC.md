# `circuits/ligerito-bitz`: packed bit witness, Flock Ligerito

Status: **prototype**. The packing and the AND relation are real. The BLAKE3
ticket relation is not proved. Not a footer registration. Not audited.

## What one proof is

Native ring F<sub>2</sub>. `pack_witness` (Flock @ `b684b12`, `LOG_PACKING = 7`)
lays 128 witness bits into one `F128`. That is the inclusion of F<sub>2</sub>
into F<sub>2</sub><sup>128</sup>, the checking field. The commitment is a
Ligerito Merkle cap. The commitment alphabet is bits.

`m = 22` is the smallest embedded `LigeritoProfile::Fast` config at this pin
(`configs/ligerito/m22_fast.toml`, `log_batch_size = 6`). The witness is
`2^22` bits, packed to `2^15` field elements. The relation does not need
that width. The PCS floor does.

`verify_ligerito` accepts only `C = I`: the product of row `i` is witness
bit `i`. A variable AND of two private bits would make that product a
private bit, and there is no second row with which to pin it to the
nullifier. The gates that do fit are:

```text
nullifier[i] = 1 * 1          when the public bit is set
nullifier[i] = 0 * 1          when it is clear
secret[i]    = secret[i] * 1  committed, not related to a hash
```

The constant-one column is pinned. The same base matrix is tiled across
every block, which is how `BlockR1cs` is shaped. Kishu's model prices one
BLAKE3 compression at 11,344 digits and 86,456 doodads, and prices an AND
of two variable bits as one product. This crate does not build that
compression, and those figures are not measurements. The public pin is the
degree-2 gate the `C = I` verifier can check against a statement bit.

Event, domain, nonce, consent key, and root are absorbed into the
Fiat-Shamir transcript (`sezs-ticket-bitz-v0`) before Flock binds the R1CS
digest and the commitment. A flipped root fails. Those words are not rows.
The matrices depend on the nullifier, so each statement is a different
circuit.

## Why this is not the fingerprint route

The naming survey lists four maps from the native ring into the checking
field. This crate uses the inclusion of a small field into an extension.
Zinc, BitZ, and Kishu's fingerprint route are a different map: reduce
integers modulo random primes. That map is for a statement whose own
arithmetic is outside the native ring (a Pasta product inside a binary
circuit). The ticket words are bits. The fingerprint is not this crate.

## Host

`R1csProofLigerito` is the type the generic host calls version 2
(`verify_ligerito`). The ticket circuit that registers under one footer is
`ligerito-tree`: one shape, public `F128` wires, version-3
`R1csProofCircuitMerged`. A statement-dependent matrix cannot be that
registration.

## Measured

Apple M1 Pro, rustc 1.97.1, 2026-12-07T06:25:40Z. `just circuits-bench ligerito-bitz`.
Three samples. `circuits/docs/bench/ligerito-bitz.json` is the source.

| | `ligerito-bitz` | `ligerito-tree` depth 10 | `baseline-halo2` |
|---|---:|---:|---:|
| Proves | 256 pinned nullifier bits | the BLAKE3 relation | the production consume |
| Setup | 0.119 ms | 2050 ms (942.951 ms cached build) | 466 ms |
| Prove | 21.685 ms | 18.56 ms | 250 ms |
| Prove, one thread | 29.25 ms | 50.52 ms | 727 ms |
| Verify | 2.364 ms | 6.29 ms | 4.04 ms |
| Proof | 342377 bytes | 116547 bytes | 4192 bytes |
| Peak RSS | 27.6 MiB | 712 MiB | 71 MiB |

An honest proof verifies. A flipped root fails. A flipped nullifier bit fails.
The proof is about three times the `ligerito-tree` proof and does not prove
membership. The `m = 22` floor is why.
