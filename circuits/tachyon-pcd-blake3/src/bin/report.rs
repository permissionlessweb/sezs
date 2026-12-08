//! Bench the BLAKE3 Track A variant against the same report schema.

use sezs_circuit_tachyon_pcd_blake3::{
    accept_fixture, fold_epoch, full_tree_root, one_guest, prove_guest,
};
use sezs_circuits_bench_report::{ms, Report};
use std::time::Instant;

fn tree_ms(leaves: usize) -> f64 {
    let t = Instant::now();
    let _ = full_tree_root(leaves);
    ms(t.elapsed())
}

fn main() {
    let f = one_guest();
    let t = Instant::now();
    let proof = prove_guest(&f);
    let prove_ms = ms(t.elapsed());
    let t = Instant::now();
    let accepted = accept_fixture(&f, &proof).expect("honest BLAKE3 guest verifies");
    let verify_ms = ms(t.elapsed());
    let _epoch = fold_epoch(&f.event, &accepted.root, &[accepted.nullifier]);
    let bytes = proof.to_bytes().len();

    let mut r = Report::new("tachyon-pcd-blake3", "prototype");
    r.system = "Ligerito guest proof (Flock @ b684b12) + native BLAKE3 epoch fold".into();
    r.statement = "BLAKE3 membership + nullifier + Bonsai consent binding; usher accepts only a verified guest; event runtime folds nullifiers".into();
    r.hash = "QMDB BLAKE3 keyed node hash (flags 27); epoch fold is BLAKE3".into();
    r.capacity = "guest proof depth 10; native trees also at 2^16 and 2^20".into();
    r.size = "one Ligerito guest proof; epoch fold is not a second proof".into();
    r.prove_ms = Some(prove_ms);
    r.verify_ms = Some(verify_ms);
    r.proof_bytes = Some(bytes);
    r.samples = 1;
    r.extra("native_tree_2_10_ms", tree_ms(1 << 10));
    r.extra("native_tree_2_16_ms", tree_ms(1 << 16));
    r.extra("native_tree_2_20_ms", tree_ms(1 << 20));
    r.notes.push("Poseidon is not used. The guest proof is circuits/ligerito-tree. The epoch accumulator is BLAKE3 in the event runtime, not a Ragu compress.".into());
    r.notes.push("Ragu decompress is not built (Austin). Ushers verify the guest proof and refuse it on failure; they do not fuse.".into());
    r.notes.push("2^16 and 2^20 are native QMDB-BLAKE3 tree roots, not a deeper proof. The guest circuit measured here is depth 10.".into());
    r.notes.push("On-chain Ligerito gas is not measured: the proof size is accepted, and this image has no Ligerito verifier.".into());
    r.write();
}
