# Ligerito verifier parameters

Austin, 2026-12-05. Ligerito circuit parameters are compile-time constants on the contract, produced by the cw-orch `circuit_interface` derive, and carried in the CosmWasm circuit footer. Embedding parameters in the proof, or registering them in a second contract map, is a fallback. This note records where those traits live, why the footer already holds the parameters, and the host that verifies a registered circuit.

The probe at `lockhouse/cosmwasm_ligerito-proofs-params.md` is context only. It is not a specification. Its layering matches the footer: reusable Reed-Solomon and Merkle parameters on one side, and a circuit-specific relation on the other. The footer already splits those into `param_bytes` (`PcsParams`, checksummed) and `cs_bytes` (the relation, checksummed). That is the split this design uses.

## Where the traits live

`ict-rs` does not define them. A search of `terp-core/crates/ict-rs` finds no `circuit_interface`. The only `upload_circuit` there is the chain harness in `examples/headstash_local_e2e.rs`. ict-rs-cw-orch is how an e2e test talks to a spawned chain. The footer traits live in cw-orch.

Pinned rev, from `crates/Cargo.toml`: `permissionlessweb/cw-orchestrator` @ `4d229628a8333b2d7011a0e670238d5e8494bff4`.

| Piece | Path |
|---|---|
| Derive `#[circuit_interface(...)]` | `packages/macros/cw-orch-circuit-derive/src/lib.rs` (`circuit_interface`, line 112) |
| Traits | `packages/cw-orch-core/src/circuits/circuit_interface_traits.rs` |
| SEZS Halo2 use | `crates/sezs-circuit-orch/src/interface.rs` and `src/lib.rs` |
| Path A Flock demo | `headstash-relay-bounds` `tests/suite/terp-orch/src/interfaces/circuits.rs` |

The derive accepts `id`, `vk_dir`, `artifacts_dir`, `summary_json`, and `has_lookups`. It generates a unit-struct wrapper, `CircuitUploadable` (paths `{id}_vk.bin` / `{id}_pk.bin` under `artifacts_dir`), `CircuitInstance` (zkid state), `CwOrchCircuitUpload::upload_circuit`, and an empty `CircuitPathValidator`. It emits `CircuitFooterSpec` only when **both** `summary_json` and `has_lookups` are set (`lib.rs` lines 138–152). That impl's only method is `summary_json_path() -> &'static str`.

`CircuitPathValidator::validate_circuit_path` (the trait default, line 171) checks that the vk blob exists, the 80-byte footer parses, and `file length = param_len + cs_len + vk_len + 80`. It does not compare prover, curve, `k`, or the checksums to compile-time constants.

`CircuitSummary` / `CircuitSummaryLoader` load a JSON summary and can rebuild a footer from it. SEZS does not use that path.

## How they are used today

`SezsConsumeV2Circuit` is:

```rust
#[cw_orch::circuit_interface(
    id = "sezs_consume_v2",
    artifacts_dir = "../../circuits/sezs-ticket-v2/artifacts"
)]
pub struct SezsConsumeV2Circuit;
```

No `summary_json`, so the derive emits no footer constants. The expected Halo2 footer fields are hand-written beside the derive in `crates/sezs-circuit-orch/src/lib.rs`: `FOOTER_LEN = 80`, `K = 11`, `NUM_PUBLIC = 6`, `PROVER_PLONKISH = 0`, `CURVE_PASTA = 0`. `validate_store_circuit_blob` checks those, the length, SHA-256 of the params, and SHA-256 of `cs || vk`.

Path A already has the same shape for Flock. `FlockLigeritoCircuit` is `#[circuit_interface(id = "flock_ligerito", artifacts_dir = "artifacts")]`, plus a manual `CircuitFooterSpec` whose `summary_json_path` points at `artifacts/flock_ligerito_summary.json`. The file's own comment: the macro's `summary_json` parse is unused, so the spec is implemented by hand. Prover id 3, curve id 7.

The ideal is for the derive to grow `prover_id`, `curve_id`, and the Ligerito geometry (`k_skip`, domain, layout) and emit them as constants. Until that macro change, the constants sit beside `#[circuit_interface]` the way the Halo2 consume circuit already does. That is still the footer approach: one blob, one checksum, one zkid. It is not a second parameter channel. This session does not fork cw-orch.

## What the footer already stores

`FlockVerifyingKey` (`packages/zk/src/curves/flock.rs`) is `[canonical PcsParams | registry bytes | optional Registry::digest | 80-byte footer]`.

- `param_bytes` are the six reusable `PcsParams` fields (`m`, `log_inv_rate`, `log_batch_size`, profile, lanes, Merkle hash), magic `PCSP`. `param_checksum` is their SHA-256.
- `cs_bytes` are the constraint system, magic `FLRG`. `vk_checksum` is SHA-256 of `cs || digest`.
- `vk_len` is 0 or 32. The 32 bytes are `Registry::digest`, the circuit id. They are not a Halo2 verifying key.

`commitment.params` on the proof must equal the stored `PcsParams`. The host already had that check. The relation does not need a second home.

Two gaps in codec version 1, both closed inside the same cs section (version 2), still under the footer checksum:

1. `k_skip` is not a `PcsParams` field and `Registry::digest` does not absorb it. The single-table verifier (`verify_ligerito`) reads it from the `BlockR1cs` the host builds. The union verifier inside flock hardcodes `zerocheck::K_SKIP` (6). Version 2 stores `k_skip` and the witness layout per table. A wired circuit must declare `k_skip = 6` and batch-major layout, because that is the union protocol. A value the verifier would ignore is rejected.
2. The ticket proof is `R1csProofCircuitMerged` (`circuits/ligerito-tree` `TicketProof`), verified by `verify_ligerito_union_circuit`. That entry needs the registry, the gate counts, the public words, and the wire classes. Version 1 stored only the registry. Version 2's circuit section stores counts, fixed public words, and wires `(slot, row)`. `Circuit::new` rebuilds the wiring. Public words come from the `instances` argument the contract already passes (16 bytes per `F128`, little-endian `lo` then `hi`), not from inside the proof. The Fiat-Shamir domain is the registered byte string. The ticket prover seeds `FsChallenger` with `b"sezs-ticket-ligerito-v0"`, so that string is the domain the footer carries for this circuit.

Proof version 2 remains one boolean table (`R1csProofLigerito`). Its domain is the registered prefix plus `blake3(instances)`, which binds the instance bytes for a proof that has no circuit-public check. Proof version 3 is the wired circuit. The ticket consume proof is version 3.

The identity circuit the old host hardcoded (`m = 22`, `k_log = 6`, `k_skip = 6`) cannot be registered. `Registry::new` requires `k_log >= 7`, and the registry codec enforces that. The host no longer falls back to that circuit.

`BlockR1cs::digest_cache` and `csc_cache`, and `Registry::digest_cache`, are per-object caches inside flock. The host constructs a fresh key from the bytes of the call. Flock's verifier thread pool is upstream. Neither is the process-global map this change removes (`CsCache` / `cached_pcs_params` / `cached_constraint_system` in `zk-hosts/src/flock.rs`).

## Options

**Footer plus compile-time constants (chosen).** The contract crate states the expected prover, curve, domain, `k_skip`, and checksums next to `#[circuit_interface]`. `MsgStoreCircuit` stores one blob keyed by zkid. The host receives that blob as `&FlockVerifyingKey` and verifies it. A swapped registry fails the digest check. A swapped `k_skip` or domain fails the footer checksum, because both live in `cs_bytes`.

**Parameters in the proof.** The commitment already carries `PcsParams`, and the host checks them against the stored params. Putting the relation in the proof as well would attach the BLAKE3 matrices to every spend. `flock-prover` `r1cs_hashes/blake3.rs` documents one shared matrix set of 44 million nonzeros (`shared_matrices`). At 4 bytes per column index that encoding is on the order of 10^8 bytes, beside a 116,211-byte depth-10 proof (`circuits/docs/bench-results.md`). The 44-million figure is the source comment, not a new measurement. The measured size of a registered relation is the prototype below. The proof stays the proof.

**A second contract registry.** `MsgStoreCircuit` already stores this blob. A map beside it would be a second copy of the same bytes, with a second checksum to keep in agreement.

**A process `LazyLock` of decoded params.** The previous host kept `OnceLock<Mutex<CsCache>>`, keyed by param checksum and registry digest. Two circuits that shared a checksum could collide, and a verify call depended on whatever had been loaded earlier in the process. The decoded circuit is now the `FlockVerifyingKey` argument. `FLOCK_HOST_VERIFY` remains the install hook (one function pointer). It does not hold parameters.

## Host interface

The VM already verifies more than one proof system: Halo2 through `proof_instance_verify`, Stwo through `zk-hosts` `stwo::host_verify`, Flock through `FLOCK_HOST_VERIFY`. This Ligerito work is the first time a stored key selects the relation.

`packages/zk-hosts/src/lib.rs` defines `RegisteredProofSystem` (`PROVER_ID`, `verify(proof, instances, stored_key)`) and `verify_registered(prover_id, ...)`. `FlockSystem` is the first impl (`PROVER_ID = 3`). Prover 0 returns the Halo2 entry. Prover 2 returns the Stwo entry. Stwo and Halo2 are unchanged.

Branch `feat/ligerito-host-generic` in a new worktree `terp-core-ligerito-host`, started at the current tip of `feat/bonsai-host-api` (parent `3269f484`, cosmwasm submodule `ce39e4932`). Local only. No tag.

Merge points. The bonsai commits touch `packages/std`, `packages/vm`, `packages/crypto`, and the bonsai contracts. They do not touch `zk-hosts`. This branch touches:

- `packages/zk-hosts/Cargo.toml` — crates.io Halo2 patch so a standalone `cargo test` uses `crates/zakura-common`. libwasmvm already patches the same crates when it is the cargo root, and a dependency `[patch]` is ignored in that build.
- `packages/zk-hosts/src/flock.rs` — `host_verify`, registry codec version 2, removal of `CsCache`
- `packages/zk-hosts/src/lib.rs` — `RegisteredProofSystem`, `verify_registered`
- `packages/zk/src/curves/flock.rs` — comments only. The hook type is still `fn(&[u8], &[u8], Option<&FlockVerifyingKey>) -> ZkResult<()>`. `None` is now an error (`flock: registered circuit required`). `verify_flock_proof` still calls with `None` and still fails, which is what its tests expect.

A later `feat/bonsai-host-api` merges cleanly unless that branch starts editing those three files.

`terp-core:local-arm64` is the image the e2e chain runs. It is not rebuilt here. It still has the identity-only host. Ticket-proof gas on that image stays `blocked`. No gas number is invented. The accepted 116–124 KB size is under the existing 2 MiB proof cap in `FlockVerifyingKey::verify`.

## Prototype

`packages/zk-hosts` tests, debug, `--offline`:

- `registered_v2_round_trips_and_is_smaller_than_a_ticket_proof` encodes a `k_log = 7` boolean registry as version 2, decodes it, checks the registry digest matches version 1 of the same tables (`k_skip` and the domain sit outside `Registry::digest` and inside the footer checksum), round-trips a wired circuit's `Circuit::digest`, and prints `MEASURE`.
- `host_verifies_the_registered_circuit_not_the_identity` requires a verifying key, rejects codec version 1, rejects a claimed digest of 32 zero bytes, and rejects a version-2 header on a wired registration. The failure text does not mention the identity circuit.
- `dispatch_selects_the_proof_system` checks prover ids 0, 2, and 9, and a truncated Flock key.

Measured sizes from that run (`cargo test --offline --lib`, debug, 9 passed): `MEASURE tiny_v2_cs_bytes=3166 tiny_v2_param_bytes=24 ticket_proof_bytes=116211`. The 3166 and 24 are the `k_log = 7` fixture and the canonical `PcsParams` encoding. They are not the ticket relation.

The depth-10 ticket proof in `circuits/docs/bench-results.md` is 116,211 bytes. A cryptographic prove of that ticket through the new host is not part of this prototype. It needs `flock-prover` as a dev-dependency and a store-circuit blob of the ticket wiring. The host path for it is proof version 3 plus the footer section above. Gas on `terp-core:local-arm64` is still unmeasured.
