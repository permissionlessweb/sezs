# Track A: `circuits/tachyon-pcd`: usher-side PCD accumulation with Ragu

Status: **prototype, built and tested** (SZ-24). Not for production: Ragu itself says it "is under heavy development and has
not undergone auditing. Do not use in production." (tachyon-zcash/ragu README @ `7d0ede82`).

## Decisions (Austin, 2026-12-05)

- Guest consent is a pure Bonsai signature (`valargroup/bonsai` @ `995e708`, crate `zpq-sha2-160`), regular key mode, stateless. The message and the event key live in `circuits/consent-bonsai`. Print designates one event key for the run. The spend secret is not a seed for that key. This circuit binds the 40-byte public key. It does not verify the 7,812-byte signature. `usher_accepts` accepts `ck` only for the event key it was given. `sezs-bonsai-cosmwasm` owns `bonsai_verify(message, signature, public_key)`, and the contract must require the key stored at print. Usher Bonsai signatures stay out of this circuit. The persistent counter in QUESTIONS A8 is for ushers; guest consent keeps no counter. The ~2^21 regular-mode budget is the event's budget.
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

`pk_lo` and `pk_hi` are the two 20-byte halves of the event Bonsai public key, each padded to 32 bytes and read as a field element. Domain stays a witness. The host recomputes `ck` from the contract domain, the public nullifier, and the event key designated at print, then calls `bonsai_verify` on `b"sezs-guest-consent-v1\0" || pk || nullifier || event || domain || root`. One regular key for the print run, if the host passes that key. The circuit does not derive a key from the spend secret, and it does not recompute the hypertree root. `usher_accepts` fails when `ck` does not open the key argument it was given. It does not look up a key stored at print.

## 5. Soundness: what is in the circuit and what is not

- **In circuit:** membership, nullifier derivation, consent commitment, event/root equality across merges, count arithmetic,
  the anchor chain.
- **Client side (published data + native check, `src/verifier.rs::check_epoch`):** the epoch publishes the nullifier list and the
  merge-tree shape. The verifier recomputes `acc` from them (ordered hash tree, `FuseTree`), checks `count`, rejects duplicates,
  already-spent nullifiers, unknown roots and a wrong anchor. The proof binds the accumulator; the published list must hash to it.
- **Ragu does not check satisfiability while fusing.** Release test `invalid_guest_is_caught_client_side_and_cannot_be_merged` passed in 6.55 s on 2026-12-08. `merge` and `seal` both returned a PCD over an unsatisfiable child. `compress` or `verify_compressed` then rejected that PCD, for the batch and for the sealed epoch. `accumulate_guests` returns `Err` on the first failed `usher_accepts` or `verify_compressed` and does not fuse the rest.
- The accumulator is an **ordered** hash tree, not a multiset commitment. Tachyon's tachygram is a polynomial multiset; that is
  stubbed (see 7). Ordered is fine as long as the shape is published.

## 6. Bench

`cargo run --release -p sezs-circuit-tachyon-pcd --bin tachyon-pcd-report` (8 guests, depth 10) writes
`circuits/docs/bench/tachyon-pcd.json`; `just circuits-bench` includes it. Numbers are in `circuits/docs/bench-results.md`.

Measured 2026-12-05, from `circuits/docs/bench/tachyon-pcd.json` (M1 Pro, 10 threads). An earlier draft of this table (435 ms, 417/418/438 ms, 349 ms, 69 ms) does not match that file.

| Step | Time |
|---|---|
| GuestSeed (`prove_ms`; one thread `prove_1t_ms`) | 2219.875 ms (3616.43 ms one thread) |
| Accept / Merge / Seal fuse | 643.563 / 534.8 / 733.393 ms |
| Compress epoch | 715.287 ms |
| verify_compressed (the json `verify_ms`) | 96.241 ms |
| Compressed epoch proof | 6208 bytes |
| **Uncompressed seed PCD** | **34081184 bytes** |

**Transport.** Ragu fuses uncompressed PCDs, and a guest seed is about 34 MB uncompressed. Austin closed the decompress path:
this crate does not implement `Application::decompress`. The event runtime, which still holds the uncompressed PCD it just
proved, calls `verify_compressed` and fuses only when that check passes. A remote usher that holds only the compressed proof
cannot fuse, and this crate does not add that hop. Compressed epoch proofs measured 6,208 bytes. The compressed seed size was
not measured separately.

**2026-12-08.** A Ragu host is on image `terp-core:v6.5.0-pqhosts.1-arm64`. One measured tag-1 `ragu_verify` and one measured tag-2 `ragu_verify` were each 890456 SDK gas. One measured Halo2 `ConsumeTicket` was 320796. The ratio 890456/320796 is about 2.78 for those two calls. Guest count was not swept, and the metered call does not run `check_epoch` over a growing nullifier list. Flow and the bad-ticket premise are in `circuits/docs/ragu-bad-ticket.md`.

## 7. Stubbed or missing (marked in code)

| Item | State |
|---|---|
| Guest consent | **bound**: `ck` commits the Bonsai public key (see Decisions). The signature is verified by the host, which is the sezs-bonsai-cosmwasm instance. Native verify is in the e2e driver. |
| On-chain Ragu verifier | **measured 2026-12-07** on `terp-core:v6.5.0-pqhosts.1-arm64`: tag 1 and tag 2 each 890456 SDK gas, envelope 6346, proof 6208. The "missing" line was true before that image. |
| Multiset (tachygram) accumulator | **stubbed** by the ordered tree |
| `Application::decompress` | **not built**, by Austin's decision (see Decisions and section 6) |
| BLAKE3 guest tree | separate crate `circuits/tachyon-pcd-blake3`, benched beside this one |
| Epoch placement | event runtime first; edge and fractal aggregation designed, not built |
| Rotation step (`sezs_rotate_v1` relation) | not written |
| Depths 16 and 20 | the proof stays depth 10 (production). Native Poseidon trees at 2^16 and 2^20 are a bench extra, not a wider circuit |
| Phone/wasm timings | not run for this crate. Node wasm of `sezs_consume_v2` is in `circuits/docs/ragu-bad-ticket.md`. That run is not a Ragu proof and not a phone |
| E2E scenario (`SEZS_E2E_CIRCUIT=1`) | driver proves a 3-guest epoch; on-chain tag 1 and tag 2 each verified at 890456 SDK gas (env `20261207113341-4548cc`) |
