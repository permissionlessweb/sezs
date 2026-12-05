# Track B: `circuits/ligerito-tree`: ticket consume over a BLAKE3 tree with Ligerito (Flock)

Status: **prototype, built, tested and benched** (SZ-25, toward SZ-06). Hash-only assumptions, no trusted setup,
plausibly post-quantum. Not audited.

Ushers carry the zigner fork and talk to the relay node over Bluetooth, behind modular transport traits. Context only: this
crate does not touch transport, zigner or zafu.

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
ck   = B3(secret ‖ nonce ‖ domain,  FLAG_CONSENT = 11)    public consent commitment
node = B3(left ‖ right,             FLAG_NODE = 4)        (left, right) = swap(bit_i, prev, sibling_i)
root = node after D levels                                public
```

`B3(m, f)` is one BLAKE3 compression of the 64-byte block `m` (IV as chaining value, counter 0, block_len 64, flags `f`), the same
domain-by-flags convention as the headstash claim. `secret` is 256 bits; `sku`, `event`, `nonce`, `domain` are 128-bit words
(domain-separated BLAKE3 of the string, truncated).

Public: `event, root, N, ck, domain, nonce`. Private: `secret, sku, path bits, siblings`.

Rows: `3 + D` BLAKE3 and `D` swap rows (13 + 10 at depth 10).

## 3. Privacy and soundness notes

- **The leaf index is private.** The swap reads a private bit word, so the circuit shape is identical for every leaf
  (test `shape_does_not_depend_on_index_or_secret`). The headstash claim wires the index into the shape and publishes it; that
  would break SEZS-0001's unlinkability, so we do not copy it.
- `sku` is private but bound inside `C`; a wrong `sku` cannot open the root (test `wrong_sku_cannot_open_the_root`).
- Flags double as domain separation. They reuse BLAKE3 flag bit values, so `B3` is a raw compression, **not** a standard
  `blake3::hash` of anything. A native verifier or root builder needs the compression function (Flock's `flock_hash`), not just a
  host `blake3` hash import. See open decision below: QMDB's level-keyed node hash would avoid that.
- Rotation (`sezs_rotate_v1`, design doc section 7.1) adds one row for `C_new = B3(s_new ‖ sku ‖ event, 1)` with the same `sku` wire,
  and the consent becomes the public input `H(domain ‖ N_old ‖ C_new)` (signature of knowledge). Not written yet.

## 4. Bench

`ligerito-tree-report` measures depths 10, 16 and 20 and writes `circuits/docs/bench/ligerito-tree.json`;
`just circuits-bench` includes it. Results are in `circuits/docs/bench-results.md`.

## 5. Stubbed or missing

| Item | State |
|---|---|
| RedPallas `rk` | **stubbed** by `ck` (no PQ signature yet; Bonsai vs one-time key is open) |
| Circuit build per proof | not cached: about 0.8 s per proof is rebuilding the shape. Caching it is easy and is the biggest prove-time win |
| On-chain verifier | **missing**: no CosmWasm verifier; Flock verify takes about 120-150 ms native, so gas is likely high. C3 suggests native verify plus a host BLAKE3 import |
| Proof size | about 112-124 KB vs 4.2 KB for Halo2 |
| Phone/wasm | not run |
| E2E scenario | not written |

## 6. Open decisions

1. Switch `FLAG_NODE` hashing to QMDB's level-keyed BLAKE3 (`keyed_hash`, flags 27; same cost, proved equal in
   `tests/qmdb_node_hash.rs`) so the tree can live in QMDB later.
2. Whether a 112-124 KB proof is acceptable on chain or only usher-verified.
