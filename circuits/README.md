# circuits/

Ticket circuit variants, one crate each, compared against the production circuit (SZ-23).

| Crate | What | Status |
|---|---|---|
| `sezs-ticket-v2/` | production `sezs_consume_v2` (Halo2). Own workspace, excluded here; **do not modify** outside an approved card | production |
| `baseline-halo2/` | wraps `sezs-ticket-v2` unchanged for benches | baseline |
| `tachyon-pcd/` | Track A (SZ-24): Ragu PCD usher accumulation, same Poseidon tree as production. [SPEC](tachyon-pcd/SPEC.md) | prototype |
| `tachyon-pcd-blake3/` | Track A variant: BLAKE3 guest proofs and a BLAKE3 epoch fold, benched beside the Poseidon PCD. [SPEC](tachyon-pcd-blake3/SPEC.md) | prototype |
| `ligerito-tree/` | Track B (SZ-25): QMDB BLAKE3 node hash, proved with Ligerito (Flock), private index. [SPEC](ligerito-tree/SPEC.md) | prototype |
| `ligerito-rotko/` | Same public ticket words, opened by rotkonetworks/ligerito (PCS only, no R1CS). [SPEC](ligerito-rotko/SPEC.md) | prototype |
| `ligerito-bitz/` | Bit-decomposed nullifier binding, packed into F2^128 and proved with Flock Ligerito. [SPEC](ligerito-bitz/SPEC.md) | prototype |
| `consent-bonsai/` | Guest consent binding: pure Bonsai, regular key, stateless verify. Host function is another instance | tooling |
| `bench-report/` | shared report JSON + `bench-table` renderer | tooling |
| `e2e-driver/` | `circuit-e2e` for the spawned env (`SEZS_E2E_CIRCUIT=1`) | tooling |

- `just circuits-bench` runs every variant's report binary and writes [docs/bench-results.md](docs/bench-results.md)
  (`just circuits-bench ligerito-tree` for one; `CRITERION=1` also runs the criterion benches).
- Tree backend comparison and the QMDB/BLAKE3 verdict: [docs/tree-backends.md](docs/tree-backends.md) (SZ-27).
- Git patch tables in `Cargo.toml` are generated: `python3 tools/deps/dep.py switch patch-git --workspace circuits/Cargo.toml`.
- Release builds are heavy (tachyon-pcd about 6-9 min cold). Run one at a time on groot-wan.
