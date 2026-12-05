//! Baseline report: setup, prove, verify, proof size, circuit shape and
//! prove-only peak RSS of the production circuit. Writes
//! circuits/docs/bench/baseline-halo2.json.

use sezs_circuit_baseline_halo2::{circuit, shape, Fixture};
use sezs_circuits_bench_report::{child_done, child_phase, median_ms, ms, run_child, Report};
use std::time::Instant;

const SAMPLES: usize = 10;

fn main() {
    if let Some(phase) = child_phase() {
        let fix = Fixture::new(37, 23);
        circuit::keys::get();
        let (t, _) = match phase.as_str() {
            "prove" => median_ms(3, || fix.prove()),
            other => panic!("unknown phase {other}"),
        };
        child_done(t);
        return;
    }

    let fix = Fixture::new(37, 23);
    let t = Instant::now();
    circuit::keys::get();
    let setup_ms = ms(t.elapsed());

    let (prove_ms, proven) = median_ms(SAMPLES, || fix.prove());
    let (verify_ms, ok) = median_ms(SAMPLES, || fix.verify(&proven));
    ok.expect("honest baseline proof verifies");
    let mut bad = proven.bundle.clone();
    bad.nullifier[0] ^= 1;
    assert!(
        circuit::bundle::verify(&bad, fix.event_id, fix.domain).is_err(),
        "flipped nullifier must fail"
    );

    let s = shape(&fix);
    let rss = run_child("prove", &[]);
    let one_thread = run_child("prove", &[("RAYON_NUM_THREADS", "1")]);

    let mut r = Report::new("baseline-halo2", "baseline");
    r.system =
        "Halo2 IPA, Pasta (zakura-halo2-proofs 5.0.0-rc.3 @ permissionlessweb/common 5df5158)"
            .into();
    r.statement = "membership + nullifier + RedPallas rk (sezs_consume_v2)".into();
    r.hash = "Poseidon P128Pow5T3 (Orchard), arity 2 tree, empty leaf 0".into();
    r.capacity = format!("depth {} ({} leaves)", s.depth, 1usize << s.depth);
    r.size = format!(
        "k={} ({} rows, {} used), {} advice / {} fixed cols, deg {}",
        s.k,
        1u32 << s.k,
        s.used_rows.map(|x| x.to_string()).unwrap_or("?".into()),
        s.advice_columns,
        s.fixed_columns,
        s.degree
    );
    r.setup_ms = Some(setup_ms);
    r.prove_ms = Some(prove_ms);
    r.prove_1t_ms = one_thread.map(|(_, t)| t);
    r.verify_ms = Some(verify_ms);
    r.proof_bytes = Some(proven.bundle.proof.len());
    r.prove_peak_rss_mb = rss.map(|(m, _)| m);
    r.samples = SAMPLES;
    r.extra("bundle_bytes", proven.bundle.to_bytes().len());
    r.extra("instance_columns", s.instance_columns);
    r.extra("selectors", s.selectors);
    r.extra("blinding_factors", s.blinding_factors);
    r.extra("min_k_mockprover", s.min_k);
    r.extra("public_inputs", circuit::NUM_PUBLIC);
    r.notes.push("Native release build with the `multicore` feature (rayon). Browser/wasm proving is single-threaded; see circuits/sezs-ticket-v2/wasm for that bench.".into());
    r.notes.push("Prove peak RSS is a child process that runs keygen then three proofs; it includes params + proving key.".into());
    r.notes.push("Verify is native `verify_proof` (SingleVerifier, Blake2b transcript), the same call the zk-wasmvm host makes.".into());
    r.extra("native_tree_2_16_ms", native_tree_ms(1 << 16));
    r.extra("native_tree_2_20_ms", native_tree_ms(1 << 20));
    r.notes.push("native_tree_2_16_ms and native_tree_2_20_ms are full Poseidon trees (p2 parent, power-of-two leaves). The proof circuit stays at production depth 10; sezs-ticket-v2 is not widened.".into());
    r.write();
}

fn native_tree_ms(leaves: usize) -> f64 {
    use ff::Field;
    use pasta_curves::pallas;
    let t = std::time::Instant::now();
    let mut level: Vec<pallas::Base> = (0..leaves)
        .map(|i| pallas::Base::from(i as u64) + pallas::Base::ONE)
        .collect();
    while level.len() > 1 {
        let mut next = Vec::with_capacity(level.len() / 2);
        let mut i = 0;
        while i < level.len() {
            let right = if i + 1 < level.len() {
                level[i + 1]
            } else {
                pallas::Base::ZERO
            };
            next.push(sezs_ticket_v2::p2(level[i], right));
            i += 2;
        }
        level = next;
    }
    ms(t.elapsed())
}
