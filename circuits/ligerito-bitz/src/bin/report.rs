//! Writes circuits/docs/bench/ligerito-bitz.json.
//!
//! One sample in the child (peak RSS and the one-thread time). The parent
//! median is three proves. `m = 22` is the PCS floor, so this is heavier
//! than the hash-table union proof in ligerito-tree.

use sezs_circuit_ligerito_bitz::{prove, verify, M, NULLIFIER_BITS};
use sezs_circuits_bench_report::{child_done, child_phase, median_ms, ms, run_child, Report};
use std::time::Instant;

const SAMPLES: usize = 3;

fn main() {
    if let Some(phase) = child_phase() {
        let ticket = sezs_circuit_ligerito_bitz::fixture();
        let t = match phase.as_str() {
            "prove" => median_ms(1, || prove(&ticket)).0,
            other => panic!("unknown phase {other}"),
        };
        child_done(t);
        return;
    }

    let ticket = sezs_circuit_ligerito_bitz::fixture();
    let t = Instant::now();
    let _ = sezs_circuit_ligerito_bitz::r1cs(&ticket.statement);
    let _ = sezs_circuit_ligerito_bitz::pcs_params();
    let setup_ms = ms(t.elapsed());

    let (prove_ms, proof) = median_ms(SAMPLES, || prove(&ticket));
    let (verify_ms, ok) = median_ms(SAMPLES, || verify(&proof, &ticket.statement));
    ok.expect("honest proof verifies");

    let mut bad_root = ticket.statement.clone();
    bad_root.root[0] ^= 1;
    assert!(verify(&proof, &bad_root).is_err(), "flipped root must fail");
    let mut bad_null = ticket.statement.clone();
    bad_null.nullifier[0] ^= 1;
    assert!(
        verify(&proof, &bad_null).is_err(),
        "flipped nullifier bit must fail"
    );

    let rss = run_child("prove", &[]);
    let one = run_child("prove", &[("RAYON_NUM_THREADS", "1")]);

    let mut r = Report::new("ligerito-bitz", "prototype");
    r.system = format!(
        "Flock Ligerito @ {} (bit witness packed into F2^128, R1csProofLigerito)",
        &sezs_circuit_ligerito_bitz::FLOCK_REV[..12]
    );
    r.statement = format!(
        "{NULLIFIER_BITS} nullifier bits pinned in a C=I bit R1CS; a private 256-bit string is committed and not hashed; other ticket words are transcript-bound only"
    );
    r.hash = "none in the circuit. Fixture words are blake3 labels, not constrained".into();
    r.capacity =
        format!("packed witness 2^{M} bits (PCS floor), relation uses {NULLIFIER_BITS} bits");
    r.size = format!(
        "m={M}, k_log={}, one base matrix tiled 2^{} times",
        sezs_circuit_ligerito_bitz::K_LOG,
        M - sezs_circuit_ligerito_bitz::K_LOG
    );
    r.setup_ms = Some(setup_ms);
    r.prove_ms = Some(prove_ms);
    r.prove_1t_ms = one.map(|(_, t)| t);
    r.verify_ms = Some(verify_ms);
    r.proof_bytes = Some(proof.to_bytes().len());
    r.prove_peak_rss_mb = rss.map(|(m, _)| m);
    r.samples = SAMPLES;
    r.extra(
        "packed_f128",
        1usize << (M - sezs_circuit_ligerito_bitz::LOG_PACKING),
    );
    r.extra("constrained_nullifier_bits", NULLIFIER_BITS);
    r.notes.push("Native ring F2. Checking field F2^128 by inclusion (pack_witness, 128 bits per F128). This is not the Zinc/BitZ/Kishu fingerprint, which reduces integers modulo random primes.".into());
    r.notes.push("m=22 is the smallest embedded Fast config at Flock b684b12. The relation does not need 2^22 bits; the PCS floor does. The same base matrix is tiled across every block.".into());
    r.notes.push("verify_ligerito rejects a non-identity C. A set nullifier bit is the product of the constant-one column with itself; a clear bit is the zero product. The private string uses x*1=x. A variable AND cannot be pinned to a public bit under that restriction. This does not prove BLAKE3 membership.".into());
    r.notes.push("Event, domain, nonce, consent key, and root are absorbed into the Fiat-Shamir transcript. A flipped root fails. They are not rows of the R1CS. The matrices depend on the nullifier, so this is a different circuit per statement and not one footer registration.".into());
    r.notes.push("Proof type is R1csProofLigerito (host version 2). ligerito-tree's version-3 union proof is the one the generic host registers for the ticket relation.".into());
    r.notes.push("RAYON_NUM_THREADS=1 is the 1T sample. Flock uses rayon; the env var applies only if that pool reads it. Kishu's BLAKE3 figure (11344 digits, 86456 doodads) is the study's model, not a measurement of this crate.".into());
    r.write();
}
