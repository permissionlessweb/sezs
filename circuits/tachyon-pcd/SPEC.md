# Track A: `circuits/tachyon-pcd`: usher-side PCD accumulation with Ragu

Status: **prototype, built and tested** (SZ-24). Not for production: Ragu itself says it "is under heavy development and has
not undergone auditing. Do not use in production." (tachyon-zcash/ragu README @ `7d0ede82`).

## 1. Idea

Tachyon-style proof-carrying data (PCD). Each guest proves membership once (a *seed*). Ushers fold accepted guests into a
*batch*, batches are merged pairwise, and each epoch is *sealed* into a chain of epoch headers. Only one compressed proof per
epoch (C4: 10-minute epochs plus a final aggregate at door close) would need checking on chain, not one Halo2 proof per guest.

Ushers carry the zigner fork and talk to the relay node over Bluetooth, behind modular transport traits. That is context only:
this crate does not touch transport, zigner or zafu.

## 2. Ragu API used (verified against source, ragu @ `7d0ede82c54c0c0eec30a3c6408d187b0adbaa3c`, 2026-12-02)

- `ApplicationBuilder::register(step)...finalize(params)` builds the app. We use `ragu::pcd::pasta::baked()` params.
- `Step` has `INDEX`, `Witness`, `Aux`, `Left`, `Right`, `Output` and `witness()`. `Header` has `SUFFIX`, `Data`, `Output = Kind![Fp; n]`.
- `seed`, `fuse`, `compress`, `verify_compressed`. (`verify_uncompressed` exists only behind test utilities.)
- `HEADER_SIZE` must leave one slot for the suffix: our 4-element headers need `HEADER_SIZE = 5`.
- Tachyon (tachyon-zcash/tachyon) pins an older Ragu (`a116e8a1`). We pin main, so API drift is a real risk.

## 3. Hash compatibility with production

Ragu's generic Poseidon permutation, given the Orchard `P128Pow5T3` constants (from zakura `halo2_poseidon`) and the halo2
`ConstantLength<L>` capacity tag (`Sponge::resume([0, 0, L << 64])`), reproduces the production hashes bit for bit:
`C = P(secret, sku, event)`, `N = P(secret, event)` and the depth-10 GuestTree root. Test `seed_header_opens_the_production_root_with_orchard_poseidon`
checks the in-circuit root against `sezs_ticket_v2`'s GuestTree. **Existing roots and leaves need no migration.**

## 4. Steps and headers

Headers (`src/steps.rs`), each `Kind![Fp; 4]`:

| Header | Suffix | Data |
|---|---|---|
| `GuestTicket` | 0 | event, root, N, ck |
| `Batch` | 1 | event, root, acc, count |
| `Epoch` | 2 | event, anchor, acc, count |

| Step | Index | In | Out | Enforces in circuit |
|---|---|---|---|---|
| `GuestSeed` | 0 | () , () | GuestTicket | `C = P(s, sku, ev)` in `root` with **private** path bits; `N = P(s, ev)`; `ck = P(CONSENT, s, domain)` |
| `Accept` | 1 | GuestTicket, () | Batch | `acc = P(LEAF, N)`, count 1, carries event and root |
| `Merge` | 2 | Batch, Batch | Batch | equal event and root; `acc = P(MERGE, a, b)`; counts add |
| `Genesis` | 3 | () , () | Epoch | `(ev, P(GENESIS, ev), 0, 0)` |
| `Seal` | 4 | Epoch, Batch | Epoch | equal event; `anchor' = P(ANCHOR, anchor, root)`; `acc' = P(EPOCH_ACC, acc, batch_acc)`; counts add |

Domain tags are `0x53455a534143000N` ("SEZSAC" plus N), so no two step hashes share an input layout.

## 5. Soundness: what is in the circuit and what is not

- **In circuit:** membership, nullifier derivation, consent commitment, event/root equality across merges, count arithmetic,
  the anchor chain.
- **Client side (published data + native check, `src/verifier.rs::check_epoch`):** the epoch publishes the nullifier list and the
  merge-tree shape. The verifier recomputes `acc` from them (ordered hash tree, `FuseTree`), checks `count`, rejects duplicates,
  already-spent nullifiers, unknown roots and a wrong anchor. The proof binds the accumulator; the published list must hash to it.
- **Ragu does not check satisfiability while fusing.** A `fuse` over two batches with different roots returns `Ok` with a
  "poisoned" PCD. Only `compress`/`verify` catch it. Test `invalid_guest_is_caught_client_side_and_cannot_be_merged` asserts the poisoned batch and any epoch
  sealed on it fail to verify. So ushers and relays must `verify` before they accept a peer's PCD, or garbage costs a full
  epoch.
- The accumulator is an **ordered** hash tree, not a multiset commitment. Tachyon's tachygram is a polynomial multiset; that is
  stubbed (see 7). Ordered is fine as long as the shape is published.

## 6. Bench

`cargo run --release -p sezs-circuit-tachyon-pcd --bin tachyon-pcd-report` (8 guests, depth 10) writes
`circuits/docs/bench/tachyon-pcd.json`; `just circuits-bench` includes it. Numbers are in `circuits/docs/bench-results.md`.

Measured 2026-12-05 (M1 Pro, 10 threads, load about 5; see bench-results.md):

| Step | Time |
|---|---|
| GuestSeed (per guest, on the guest's device) | 435 ms (1,777 ms single thread) vs 197 ms for the Halo2 baseline |
| Accept / Merge / Seal fuse (usher) | 417 / 418 / 438 ms each |
| Compress epoch | 349 ms |
| verify_compressed (whole epoch, any guest count) | 69 ms vs 1.96 ms per guest for Halo2 |
| Compressed epoch proof | 6,208 bytes |
| **Uncompressed seed PCD (what the usher needs to fuse)** | **34,081,184 bytes** |

**Transport finding.** Ragu fuses uncompressed PCDs, and a guest's seed is about 34 MB uncompressed: far too big for the
Bluetooth hop to the usher. Ragu has the fix upstream: `Application::decompress` (ragu `crates/ragu_pcd/src/decompress/prover.rs:499`,
module doc in `decompress/mod.rs`) verifies a *compressed* wallet proof inside a fresh accumulator proof that a later `fuse` can take
as a child. So the intended flow is: the guest compresses its seed (compressed proofs are about 6 KB; the epoch proof measured
6,208 bytes, the compressed seed was not measured separately), sends that over Bluetooth, and the usher decompresses then fuses.
That needs an app built with Ragu's `Aggregator` profile, which upstream marks unaudited. **Not implemented here**: this crate
fuses the uncompressed seed directly. It is the first job for a Ragu specialist.

Break-even on chain: one epoch verify (69 ms) is cheaper than per-guest Halo2 verifies (1.96 ms each) once an epoch holds more than
about 35 guests, if a Ragu verifier existed on chain.

## 7. Stubbed or missing (marked in code)

| Item | State |
|---|---|
| RedPallas `rk` consent | **stubbed**: replaced by `ck = P(CONSENT, s, domain)`. Matches the design doc's "signature of knowledge" direction (section 7.1) but is not reviewed. Decision: Bonsai PQ signature vs one-time key. |
| On-chain verifier | **missing**: no CosmWasm host function verifies Ragu proofs. Gas unknown. |
| Multiset (tachygram) accumulator | **stubbed** by the ordered tree |
| Guest-side compress + usher `decompress` (Aggregator profile) | **not implemented**; needed for the Bluetooth hop (see 6) |
| Rotation step (`sezs_rotate_v1` relation) | not written; one more Poseidon plus `sku` equality in `GuestSeed` |
| Depths 16 and 20 | not run; the tree is fixed at depth 10 to match production |
| Phone/wasm timings | not run |
| E2E scenario (`SEZS_E2E_CIRCUIT=1`) | not written |
