//! rotkonetworks/ligerito report. Writes circuits/docs/bench/ligerito-rotko.json.
//!
//! Headline numbers are the depth-10 ticket opening (`hardcoded_config_12`).
//! A separate `2^20` commitment with no claims is recorded under `extra`.
//! That is the upstream bench shape, not a ticket proof.

use sezs_circuit_ligerito_rotko::{
    prove, prove_raw_20, verify, verify_raw_20, TicketProof, REV, TICKET_LOG,
};
use sezs_circuits_bench_report::{child_done, child_phase, median_ms, ms, run_child, Report};
use std::time::Instant;

const SAMPLES: usize = 5;

fn main() {
    if let Some(phase) = child_phase() {
        let t = match phase.as_str() {
            "prove" => {
                let ticket = sezs_circuit_ligerito_rotko::fixture();
                median_ms(3, || prove(&ticket)).0
            }
            "prove20" => median_ms(1, prove_raw_20).0,
            other => panic!("unknown phase {other}"),
        };
        child_done(t);
        return;
    }

    let t = Instant::now();
    let _ = sezs_circuit_ligerito_rotko::ticket_prover_config();
    let setup_ms = ms(t.elapsed());

    let ticket = sezs_circuit_ligerito_rotko::fixture();
    let (prove_ms, proof) = median_ms(SAMPLES, || prove(&ticket));
    let (verify_ms, ok) = median_ms(SAMPLES, || verify(&proof, &ticket.statement));
    ok.expect("honest opening verifies");
    let mut bad = ticket.statement.clone();
    bad.root[0] ^= 1;
    assert!(verify(&proof, &bad).is_err(), "flipped root word must fail");

    let t = Instant::now();
    let raw = prove_raw_20();
    let raw_prove_ms = ms(t.elapsed());
    let t = Instant::now();
    assert!(verify_raw_20(&raw), "raw 2^20 commitment must verify");
    let raw_verify_ms = ms(t.elapsed());

    let rss = run_child("prove", &[]);
    let one = run_child("prove", &[("RAYON_NUM_THREADS", "1")]);
    let rss20 = run_child("prove20", &[]);

    let bytes = proof.to_bytes().len();
    let mut r = Report::new("ligerito-rotko", "prototype");
    r.system = format!(
        "rotkonetworks/ligerito @ {} (GF(2^32) coefficients, GF(2^128) sumcheck, BLAKE3 transcript)",
        &REV[..12]
    );
    r.statement = "PCS opening of the public ticket words only; the BLAKE3 membership relation is not constrained".into();
    r.hash = "native BLAKE3 compression, QMDB flags 27 for nodes; the proof does not check these hashes".into();
    r.capacity = format!("depth 10 statement packed into a 2^{TICKET_LOG} coefficient polynomial");
    r.size = format!(
        "config 12, {} public words, {} eval rounds, 148 queries",
        sezs_circuit_ligerito_rotko::PUBLIC_WORDS,
        proof.proof.eval_rounds.len()
    );
    r.setup_ms = Some(setup_ms);
    r.prove_ms = Some(prove_ms);
    r.prove_1t_ms = one.map(|(_, t)| t);
    r.verify_ms = Some(verify_ms);
    r.proof_bytes = Some(bytes);
    r.prove_peak_rss_mb = rss.map(|(m, _)| m);
    r.samples = SAMPLES;
    r.extra("structured_proof_bytes", proof.structured_bytes());
    r.extra("public_statement_bytes", sezs_circuit_ligerito_rotko::PUBLIC_WORDS * 4);
    r.extra("raw20_prove_ms", raw_prove_ms);
    r.extra("raw20_verify_ms", raw_verify_ms);
    r.extra("raw20_proof_bytes", {
        let wrapped = TicketProof { proof: raw };
        wrapped.to_bytes().len()
    });
    r.extra("raw20_prove_peak_rss_mb", rss20.map(|(m, _)| m).unwrap_or(0.0));
    r.notes.push("Pinned checkout: ~/abstract/_agent-tmp/circuits-refs/ligerito detached at 88edd7bb95267aaf149d74493e6f0bb921e71313. Not a fork.".into());
    r.notes.push("Headline prove/verify/size is hardcoded_config_12 (2^12). raw20_* is one 2^20 commitment with no evaluation claims, the shape upstream benches. It is not a ticket proof.".into());
    r.notes.push("The verifier supplies the 36 public words. A flipped root word fails. Nothing in the proof checks that those words are the BLAKE3 image of the private coefficients.".into());
    r.notes.push("Flock Ligerito @ b684b12 (ligerito-tree, and the BitZ F2^128 plan) is a different proof: R1CS over GF(2) with an F2^128 PCS. This crate does not produce R1csProofCircuitMerged and does not fit the footer host.".into());
    r.notes.push("RAYON_NUM_THREADS=1 is the 1T sample. The library builds its own rayon pool; the env var applies only if that pool reads it.".into());
    r.notes.push("hardware-accel is off. rustc 1.97.1 rejects #[inline(always)] on #[target_feature] in ligerito-binary-fields neon.rs at this pin, so these times are the portable field backend, not NEON.".into());
    r.write();
}
