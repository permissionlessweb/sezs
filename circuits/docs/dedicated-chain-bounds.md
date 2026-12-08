# Dedicated-chain bounds (2026-12-08)

Numbers below are measured. A cell that was not measured says so. Ligerito verify gas is not in this file.

Sources: `circuits/docs/bench/{baseline-halo2,ligerito-tree,tachyon-pcd}.json` (Apple M1 Pro, 2026-12-05), and the real e2e on image `terp-core:v6.5.0-pqhosts.1-arm64` (`sha256:6019a1664fba0ad751eef38d2f3c8904c2c955043c8d731e93e1bfb2796efa61`), env `20261207113341-4548cc`.

## State growth

The meter contract writes no contract state. `execute` checks the host and returns attributes. The one chain write a Ligerito registration does make is the wasm keeper's copy of the verifying key.

| What lands in state | Bytes | How often |
|---|---:|---|
| Ligerito verifying-key body | 178082816 | once per registered circuit |
| PCS params stored beside it | 24 | once |
| Meter `execute` | 0 | per verify |

The keeper uncompresses a gzip body and stores the expanded bytes, limited by the same `MaxCircuitSize`. Gzip does not shrink the state. IAVL node overhead on that value was not measured, so 178082816 is the value size, not the on-disk size.

Production tickets do not store the proof. Nullifiers stay in the contract map (Austin, 2026-12-07). One admitted guest adds one nullifier. Poseidon and BLAKE3 both produce 32 bytes. The map entry's store overhead was not measured. The proof bytes below are transaction bytes.

Off chain, on the machine that fuses, one uncompressed Ragu seed is 34081184 bytes (`seed_uncompressed_proof_bytes`). That copy is not chain state.

## Proving times

Native release benches. The chain does not prove.

| Proof | Setup ms | Prove ms | Prove, 1 thread ms | Native verify ms | Bytes |
|---|---:|---:|---:|---:|---:|
| Halo2 consume (`baseline-halo2`) | 466.186 | 250.257 | 726.527 | 4.041 | 4192 |
| Ligerito tree, depth 10 | 2049.958 | 18.564 | 50.521 | 6.287 | 116547 |
| Ragu guest seed (`tachyon-pcd` `prove_ms`) | 2531.451 | 2219.875 | 3616.43 | | |
| Ragu compressed epoch (`verify_ms`, `proof_bytes`) | | | | 96.241 | 6208 |

Ligerito depth 10 also records `depth10_circuit_build_ms` 942.951 and `depth10_proof_only_bytes` 111802. Depth 16 proof 120643 bytes, prove 11.104 ms, verify 5.951 ms. Depth 20 proof 124675 bytes, prove 12.992 ms, verify 7.773 ms. Peak RSS for the depth-10 prover is 711.5 MiB.

Eight Ragu guests, same json: guest seeds 9342.927 ms total, usher accept/merge/seal 10489.183 ms total. Dividing those totals by 8 is 1167.866 ms and 1311.148 ms. The single-guest `prove_ms` is 2219.875. Both figures are in the file. Fuse steps in the same file: accept 643.563 ms, merge 534.8 ms, seal 733.393 ms, compress epoch 715.287 ms, genesis seed 550.536 ms, header check 0.388 ms.

`circuits/tachyon-pcd/SPEC.md` section 6 quotes an earlier writeup (guest 435 ms, fuse 417/418/438 ms, compress 349 ms, verify 69 ms). Where that prose and the json disagree, the json is the bench file.

On this image, the host's native `verify_compressed` was 89.424 ms for the guest envelope and 74.784 ms for the epoch envelope. Both chain transactions used 890456 SDK gas, envelope 6346 bytes, compressed proof 6208 bytes. Halo2 `ConsumeTicket` was 320796 SDK gas (proof 4192 bytes) against the historical 320806. 890456/320796 is about 2.78 for those two `ragu_verify` calls. Guest count was not swept. The bench file says the compressed epoch proof is 6208 bytes independent of guest count. The old "~35 guests" break-even used 69 ms against 1.96 ms and is not the gas result.

Ligerito on this image: host accepted the proof natively in 39.452 ms (an earlier run, 29.426 ms). The bench's 6.287 ms is the flock verifier without that host wrapper. On-chain body was 115955 bytes, instances 592, ticket bincode 116547. SDK gas was not measured. `terpd` returned `vk_body cannot be longer than 33554432 bytes`.

## Saturated blocks

`x/wasm/keeper/testdata/genesis.json` sets `consensus_params.block.max_bytes` to `"22020096"` and `max_gas` to `"-1"`. The e2e run did not save its genesis, so this is the fixture, which is also the CometBFT default, not a dump of env `20261207113341`. With `max_gas = -1` the block is byte-capped. `terp_chain_config` additionally caps mempool `max_tx_bytes`, rpc `max_body_bytes`, and grpc recv/send at 67108864.

CometBFT v0.40.0 `types.MaxBlockSizeBytes` is 104857600. `ConsensusParams.ValidateBasic` rejects `block.MaxBytes` above that (`types/params.go`). A dedicated chain cannot set the block to 256MiB. The maximum legal block is 100MB, and the verifying-key body is already larger, so the upper bound on that store transaction stays 0 after the wasm limit is raised.

Verify transactions are byte-small next to a 22020096-byte block. These counts treat the proof or envelope as the whole transaction, so they are upper bounds. Real transactions are larger. The overhead was not measured.

| Body | Bytes | Upper bound in a 22020096-byte block |
|---|---:|---:|
| Halo2 proof | 4192 | 5252 |
| Ragu envelope | 6346 | 3469 |
| Ligerito proof body | 115955 | 189 |
| Ligerito verifying key | 178082816 | 0 |

At the largest block CometBFT v0.40 will accept, 104857600 bytes, the same proof-body upper bounds are 25013 Halo2 proofs, 16523 Ragu envelopes, and 904 Ligerito proofs. The verifying-key store is still 0. Gas does not cap that block while `max_gas` stays `-1`. If an operator later sets a gas cap, the measured per-transaction costs are 320796 (Halo2) and 890456 (Ragu), each from one transaction. Ligerito verify gas is still unknown.
