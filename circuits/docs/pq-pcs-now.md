# Three hash-based PCS crates we can compile now (2026-12-08)

Ranked by a published crate with a prover and a verifier, and a documented hiding path where the ticket index is private. Paper estimates are not a rank. No security level was measured here. Circle STARKs, WHIR, FRI, and STIR are conjectured post-quantum. None of these sentences is a reduction to a hash. The pqzcash study ([Commitment Schemes for Ragu](https://zcash.github.io/pqzcash/proof-systems/ragu-commitments.html), read 2026-12-08) has not selected a scheme. Pasta-native is that study's requirement for the Ironwood recovery circuit. It does not reorder this list.

"Additional" means besides Halo2, Ragu's Pedersen IPA, and the Flock Ligerito host we already ship. Nothing here was proved as a sezs ticket in this session.

A first draft ranked Stwo, then `p3-whir`, then `p3-binary-pcs`. That draft treated the image log line `stwo: Dummy DSTW rejected` as evidence of a real verifier. A verifier that rejects every input produces the same line, and no ticket AIR was written, so Stwo is not ranked. `p3-binary-pcs` 0.8.0 documents a composition that reveals query symbols and the final codeword. A private ticket index cannot use it. It is not ranked.

## 1. Plonky3 WHIR, `p3-whir` 0.8.0

Published on crates.io on 2026-09-23. It implements `p3_commit::MultilinearPcs` and documents a hiding variant: masked sumcheck, HVZK code-switching, masked base case ([crates.io/p3-whir](https://crates.io/crates/p3-whir)). That is the study's WHIR option as a crate. `cargo add p3-whir` is the integration step. A ticket AIR is unwritten. We have no proof size of our own.

The public compare `z0r0z/Ziren` branch `zk-recursion` was fetched on 2026-12-08. Tip `60d069416bf6bef7c64eb25644b386622e8e19a8`, committed 2026-12-08T01:40:49Z, parent `e8f7f173`, +28935/−37. It adds `crates/pcs/src/zk_p2.rs`, a Poseidon2-KoalaBear ring so a recursion program can verify a hiding-WHIR proof on a machine that has `poseidon2_wide` and no Keccak chip. The same commit arms a thread-local `ZK_WHIR_CAPTURE`, writes stage JSON when `ZK_STAGES` is set, and logs the transcript when `ZK_TLOG` is set. `GKR_GRINDING_BITS` is fixed at 22 outside tests. That fork is not a pin and it is not this rank.

## 2. Plonky3 FRI, `p3-fri` 0.8.0 `HidingFriPcs`

Published the same day. `TwoAdicFriPcs` is the non-hiding PCS. `HidingFriPcs` is the zero-knowledge variant that pads traces with caller-supplied randomness ([crates.io/p3-fri](https://crates.io/crates/p3-fri)). This is the study's Plonky3-style FRI as a crate with a named hiding type. A ticket AIR is unwritten. Parameter choice (blowup, queries, grinding) is the crate's problem to set, and we have not set it.

## 3. Plonky3 STIR, `p3-stir` 0.8.0

Published the same day. The crate summary is "An implementation of the STIR polynomial commitment scheme" ([crates.io/p3-stir](https://crates.io/crates/p3-stir)). It is a third PCS in the same 0.8.0 release, so it compiles as a dependency in the same way as the two above. The summary I read does not document a hiding prover. A private ticket index is not claimed for it. If a hiding composition is absent when someone opens the crate, this rank drops and the slot stays empty rather than going to the non-ZK binary PCS.

## Looked at and not ranked

| Candidate | Why it is not in the three |
|---|---|
| Stwo | No ticket AIR. The image log `stwo: Dummy DSTW rejected` is not a successful verify. A Circle STARK break need not be a hash break. |
| `p3-binary-pcs` 0.8.0 | The published example composition is non-ZK. |
| Akita, ePrint 2026/1983 | No crate we compile. |
| Kishu | The study calls it a draft. |
| Pedersen IPA | What Ragu runs today. Pre-quantum. |
| Flock Ligerito | Already the ticket PCS. |
| `ligerito-bitz` | Local bench, 342377 bytes, `C = I`. Not the study's BitZ, and not the ticket proof. |
| `binius` 0.1.1 | A namespace reservation, not an implementation. |
| z0r0z `zk-recursion` @ `60d06941` | Research fork with test capture hooks. Not a release. |

No new crate was started.
