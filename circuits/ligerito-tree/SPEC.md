# Track B: `circuits/ligerito-tree`: ticket consume over a BLAKE3 tree with Ligerito (Flock)

Status: **prototype, built, tested and benched** (SZ-25, toward SZ-06). Hash-only assumptions, no trusted setup,
plausibly post-quantum. Not audited.

Ushers carry the zigner fork and talk to the relay node over Bluetooth, behind modular transport traits. Context only: this
crate does not touch transport, zigner or zafu.

## Decisions (Austin, 2026-12-05)

- Guest consent is the same pure Bonsai signature as Track A (`valargroup/bonsai` @ `995e708`, regular key mode, stateless). This circuit does not verify the signature. It publishes `ck = B3(N ‖ B3(pk), FLAG_CONSENT)` so the host recomputes the binding from the public nullifier and the 40-byte key. `sezs-bonsai-cosmwasm` owns `bonsai_verify`. The message bytes are `circuits/consent-bonsai`.
- The node hash is QMDB's keyed BLAKE3: `blake3::keyed_hash` of `left ‖ right`, key = IV with the child level xored into byte 0, flags 27. One compression per level. Equality with the QMDB function is `tests/qmdb_node_hash.rs`. Leaves stay our own `C`. There is no QMDB fork.
- Nullifiers stay in the contract map.
- A 116–124 KB proof is acceptable on chain, so verifier gas is in the work. Parameters are compile-time footer constants from the cw-orch `circuit_interface` trait (`circuits/docs/ligerito-verifier-params.md`). The generalized host is `terp-core` branch `feat/ligerito-host-generic`: it verifies the registered footer circuit (proof version 3, `R1csProofCircuitMerged`) and keeps no process-global parameter cache. `terp-core:local-arm64` does not contain that host, so gas on that image is `blocked` and is not invented.
- Epoch aggregation for the BLAKE3 Track A variant (`circuits/tachyon-pcd-blake3`) runs in the event runtime first. This consume circuit is one guest proof, not the epoch fold.

## 1. Proof system

Succinct's Flock @ `b684b1258e4b1f202bec24afd660ace851b09e5e` (the rev headstash pins): R1CS over GF(2), Ligerito multilinear
PCS over F2^128. We use two shipped tables: the BLAKE3 compression table and `merkle_glue::SwapTable`.

Note: `CircuitBuilder` at this rev has no `public_len`. Headstash relies on an uncommitted local patch in
`terp-core/crates/flock`. We do not; a small wrapper (`Pb`) counts public words, and the verifier rebuilds the one shape and
checks every constant public word itself.

## 2. Statement

```text
C    = B3(secret ‖ sku ‖ event,     FLAG_COMMIT = 1)      leaf (private)
N    = B3(secret ‖ event ‖ 0,       FLAG_NULLIFIER = 2)   public
pkd  = B3(bonsai_pk ‖ 0,            FLAG_PK = 12)         40-byte key, rest of the block zero
ck   = B3(N ‖ pkd,                  FLAG_CONSENT = 11)    public consent binding
node = QMDB keyed BLAKE3(left ‖ right) at the child level flags 27
root = node after D levels                                public
```

`B3(m, f)` is one BLAKE3 compression of the 64-byte block `m` (IV as chaining value, counter 0, block_len 64, flags `f`).
A node is the same compression with `cv` equal to the IV and `cv[0]` xored by the child level, and with flags
`CHUNK_START|CHUNK_END|ROOT|KEYED_HASH = 27`. `secret` is 256 bits; `sku`, `event`, `nonce`, `domain` are 128-bit words
(domain-separated BLAKE3 of the string, truncated). The Bonsai public key is 40 bytes, packed as ten little-endian `u32`s.

Public: `event, root, N, ck, domain, nonce`. Private: `secret, sku, path bits, siblings, bonsai_pk`. `bonsai_pk` is the event key designated at print, not a key derived from `secret`. Domain and nonce stay
public inputs. They are not mixed into `ck`; the signature message carries the domain. The circuit binds the witness key. The contract must require the key stored at print.

Rows: `4 + D` BLAKE3 and `D` swap rows (14 + 10 at depth 10). The BLAKE3 and swap block R1CS are built once per process
(`OnceLock`) and reused by prove and verify.

## 3. Privacy and soundness notes

- **The leaf index is not a public input.** The swap reads a private bit word, so the circuit shape is identical for every leaf
  (test `shape_does_not_depend_on_index_or_secret`). That test is not a simulator. The headstash claim wires the index into the shape and publishes it; that
  would break SEZS-0001's unlinkability, so we do not copy it.
- `sku` is private but bound inside `C`; a wrong `sku` cannot open the root (test `wrong_sku_cannot_open_the_root`).
- Flags double as domain separation for the leaf, the nullifier, the key binding, and consent. They reuse BLAKE3 flag bit
  values, so those rows are a raw compression, **not** a standard `blake3::hash`. Nodes are `blake3::keyed_hash` (flags 27),
  which is one compression and matches QMDB. A native verifier needs Flock's `flock_hash` (or `blake3::keyed_hash` for nodes),
  not a generic host hash of the concatenation.
- Rotation (`sezs_rotate_v1`, design doc section 7.1) adds one row for `C_new = B3(s_new ‖ sku ‖ event, 1)` with the same `sku` wire,
  and the consent becomes the public input `H(domain ‖ N_old ‖ C_new)` (signature of knowledge). Not written yet.

## 4. Bench

`ligerito-tree-report` measures depths 10, 16 and 20 and writes `circuits/docs/bench/ligerito-tree.json`;
`just circuits-bench` includes it. Results are in `circuits/docs/bench-results.md`.

## 5. Stubbed or missing

| Item | State |
|---|---|
| Guest consent | **bound**: `ck` commits the Bonsai public key (see Decisions). Signature verification is the host function owned by sezs-bonsai-cosmwasm. Native verify is in the e2e driver. |
| Circuit build per proof | BLAKE3 and swap `BlockR1cs` are cached in a `OnceLock` for the process. The bench still rebuilds the witness circuit once per run. |
| On-chain verifier | **blocked on `terp-core:local-arm64`**. Austin accepted 116–124 KB, so gas stays in scope. The image still links the identity-only `host_verify`. The replacement is local branch `feat/ligerito-host-generic`: a registered footer circuit, proof version 3, no process parameter cache (`circuits/docs/ligerito-verifier-params.md`). That branch is not in the image, so this ticket proof has no host call there and no gas number is invented. Native verify stays required. |
| Proof size | about 116–124 KB, accepted on chain |
| Nullifiers | contract map. No QMDB fork. |
| Phone/wasm | not run |
| E2E scenario | driver proves one real paid ticket and verifies natively; on-chain Ligerito verify is `blocked` on `terp-core:local-arm64` (the generalized host is not in that image) |

## 6. Closed decisions

1. Node hash is QMDB's level-keyed BLAKE3 (flags 27). Leaves stay our `C`. No QMDB fork.
2. 116–124 KB proofs are acceptable on chain, and verifier gas is part of the work.

## 7. Session chain (2026-12-08 13:49)

This crate is the ticket relation for the session-chain demo. Ragu and Halo2 stay in the repo and are not this path. The design is `circuits/docs/ligerito-only.md`. The VM is not changed in this commit.

Veil (`rotkonetworks/ligerito`, `ligerito-veil`) signs a 256-bit prefix. The upstream file claims `real_view` equals `sim_view` for two secrets. That test was not run here. It is not a simulator for this Flock witness. Veil does not check `C`, `N`, `ck`, or the path. A veil signature on the public words is not a membership proof. `Udr128`, `FastUdr128`, and `Slim128` are one signature. That signature is not the membership show. A second opening of the same secret is what a failed door still needs. `Multi4Udr128` stops at four because `4 * 123 = 492` stays within `k = 510`.

The host that would replace the 178082816-byte upload is specified and not built: capability `ligerito_ticket`, no key argument. It does not call `bonsai_verify` and it does not see the 40-byte event key. The contract still has to require the key stored at print. Chain gas is unmeasured. Laptop numbers stay in `circuits/docs/bench-results.md`. No phone was run.
