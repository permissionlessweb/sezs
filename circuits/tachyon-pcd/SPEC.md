# Track A: `circuits/tachyon-pcd`: usher-side PCD accumulation with Ragu

Status: **prototype, built and tested** (SZ-24). Not for production: Ragu itself says it "is under heavy development and has
not undergone auditing. Do not use in production." (tachyon-zcash/ragu README @ `7d0ede82`).

## Decisions (Austin, 2026-12-05)

- Guest consent is a pure Bonsai signature (`valargroup/bonsai` @ `995e708`, crate `zpq-sha2-160`), regular key mode, stateless. The message and the ticket-scoped key live in `circuits/consent-bonsai`. This circuit binds the 40-byte public key. It does not verify the 7,812-byte signature. `sezs-bonsai-cosmwasm` owns `bonsai_verify(message, signature, public_key)`. Usher Bonsai signatures stay out of this circuit. The persistent counter in QUESTIONS A8 is for ushers; guest consent keeps no counter.
- Do not build `Application::decompress`. An usher verifies each compressed guest proof and accepts the guest only when that check passes. The poisoned-merge rule still applies. The event runtime holds the uncompressed PCD it just built, so it can fuse after `verify_compressed`. A hop that has only the compressed proof cannot fuse, and this crate does not implement that hop.
- Epoch aggregation (`accumulate_guests`, `check_epoch`) runs in the event runtime. The same fold can later move onto an usher device, and epoch headers can later be folded across event runtimes. That later hop is not built.
- The BLAKE3 comparison crate is `circuits/tachyon-pcd-blake3`. This Ragu app stays on Orchard Poseidon.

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
| `GuestSeed` | 0 | () , () | Opened | `C = P(s, sku, ev)` in `root` with **private** path bits; `N = P(s, ev)`; fourth field is the domain. Membership alone fills the 4096-gate wallet rank. |
| `BindConsent` | 5 | Opened, () | GuestTicket | `ck = P(CONSENT, P(domain, N), P(pk_lo, pk_hi))`. Same binding, a second step, because those three hashes do not fit beside the depth-10 walk. |
| `Accept` | 1 | GuestTicket, () | Batch | `acc = P(LEAF, N)`, count 1, carries event and root |
| `Merge` | 2 | Batch, Batch | Batch | equal event and root; `acc = P(MERGE, a, b)`; counts add |
| `Genesis` | 3 | () , () | Epoch | `(ev, P(GENESIS, ev), 0, 0)` |
| `Seal` | 4 | Epoch, Batch | Epoch | equal event; `anchor' = P(ANCHOR, anchor, root)`; `acc' = P(EPOCH_ACC, acc, batch_acc)`; counts add |

Domain tags are `0x53455a534143000N` ("SEZSAC" plus N), so no two step hashes share an input layout.

`pk_lo` and `pk_hi` are the two 20-byte halves of the guest's Bonsai public key, each padded to 32 bytes and read as a field element. Domain stays a witness. The host recomputes `ck` from the contract domain, the public nullifier, and the 40-byte key on the transaction, then calls `bonsai_verify` on `b"sezs-guest-consent-v1\0" || pk || nullifier || event || domain || root`. One regular key per ticket. The circuit does not recompute the hypertree root.

## 5. Soundness: what is in the circuit and what is not

- **In circuit:** membership, nullifier derivation, consent commitment, event/root equality across merges, count arithmetic,
  the anchor chain.
- **Client side (published data + native check, `src/verifier.rs::check_epoch`):** the epoch publishes the nullifier list and the
  merge-tree shape. The verifier recomputes `acc` from them (ordered hash tree, `FuseTree`), checks `count`, rejects duplicates,
  already-spent nullifiers, unknown roots and a wrong anchor. The proof binds the accumulator; the published list must hash to it.
- **Ragu does not check satisfiability while fusing.** A `fuse` over two batches with different roots returns `Ok` with a
  "poisoned" PCD. Only `compress`/`verify_compressed` catch it. Test `invalid_guest_is_caught_client_side_and_cannot_be_merged` asserts the poisoned batch and any epoch
  sealed on it fail to verify. `accumulate_guests` therefore compresses each guest, requires `verify_compressed`, and only then fuses the uncompressed PCD the runtime still holds.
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

**Transport.** Ragu fuses uncompressed PCDs, and a guest seed is about 34 MB uncompressed. Austin closed the decompress path:
this crate does not implement `Application::decompress`. The event runtime, which still holds the uncompressed PCD it just
proved, calls `verify_compressed` and fuses only when that check passes. A remote usher that holds only the compressed proof
cannot fuse, and this crate does not add that hop. Compressed epoch proofs measured 6,208 bytes. The compressed seed size was
not measured separately.

Break-even on chain: one epoch verify (69 ms) is cheaper than per-guest Halo2 verifies (1.96 ms each) once an epoch holds more than
about 35 guests, if a Ragu verifier existed on chain.

## 7. Stubbed or missing (marked in code)

| Item | State |
|---|---|
| Guest consent | **bound**: `ck` commits the Bonsai public key (see Decisions). The signature is verified by the host, which is the sezs-bonsai-cosmwasm instance. Native verify is in the e2e driver. |
| On-chain Ragu verifier | **missing**: no CosmWasm host function verifies Ragu proofs. Record `blocked`. Do not invent gas. |
| Multiset (tachygram) accumulator | **stubbed** by the ordered tree |
| `Application::decompress` | **not built**, by Austin's decision (see Decisions and section 6) |
| BLAKE3 guest tree | separate crate `circuits/tachyon-pcd-blake3`, benched beside this one |
| Epoch placement | event runtime first; edge and fractal aggregation designed, not built |
| Rotation step (`sezs_rotate_v1` relation) | not written |
| Depths 16 and 20 | the proof stays depth 10 (production). Native Poseidon trees at 2^16 and 2^20 are a bench extra, not a wider circuit |
| Phone/wasm timings | not run |
| E2E scenario (`SEZS_E2E_CIRCUIT=1`) | driver proves a 3-guest epoch and verifies it natively; on-chain Ragu verify stays `blocked` |
