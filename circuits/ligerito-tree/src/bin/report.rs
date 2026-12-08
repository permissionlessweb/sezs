//! ligerito-tree report: prove/verify/size at the baseline depth (10), plus
//! depth 16 and 20 to show how a BLAKE3 tree scales. Writes
//! circuits/docs/bench/ligerito-tree.json.

use sezs_circuit_ligerito_tree::{prove, rows, verifier_shape, verify, Fixture, DEPTH};
use sezs_circuits_bench_report::{child_done, child_phase, median_ms, ms, run_child, Report};
use std::time::Instant;

const SAMPLES: usize = 10;

struct M {
    build_ms: f64,
    prove_ms: f64,
    verify_ms: f64,
    bytes: usize,
    proof_only: usize,
    rows: (usize, usize),
}

fn measure<const D: usize>(samples: usize) -> M {
    let f = Fixture::<D>::new(37, 23);
    let (build_ms, built) = median_ms(samples, || f.build());
    let (prove_ms, p) = median_ms(samples, || prove(&built));
    let shape = verifier_shape::<D>();
    let root = f.tree.root();
    let (verify_ms, ok) = median_ms(samples, || {
        verify::<D>(&shape, &p, &root, &f.event, &f.domain, &f.nonce)
    });
    ok.expect("honest proof verifies");
    let mut bad = sezs_circuit_ligerito_tree::TicketProof {
        proof: p.proof.clone(),
        commitment: p.commitment.clone(),
        public: p.public.clone(),
    };
    let last = bad.public.len() - 1;
    bad.public[last] += flock_core::field::F128::ONE;
    assert!(
        verify::<D>(&shape, &bad, &root, &f.event, &f.domain, &f.nonce).is_err(),
        "flipped root word must fail"
    );
    M {
        build_ms,
        prove_ms,
        verify_ms,
        bytes: p.to_bytes().len(),
        proof_only: p.proof_only_bytes(),
        rows: rows(&built),
    }
}

fn main() {
    flock_prover::init_perf_thread_pool();
    if let Some(phase) = child_phase() {
        let f = Fixture::<DEPTH>::new(37, 23);
        let built = f.build();
        let (t, _) = match phase.as_str() {
            "prove" => median_ms(3, || prove(&built)),
            other => panic!("unknown phase {other}"),
        };
        child_done(t);
        return;
    }
    let t = Instant::now();
    let _ = verifier_shape::<DEPTH>();
    let setup_ms = ms(t.elapsed());
    let d10 = measure::<DEPTH>(SAMPLES);
    let d16 = measure::<16>(5);
    let d20 = measure::<20>(5);
    let rss = run_child("prove", &[]);
    let one = run_child("prove", &[("RAYON_NUM_THREADS", "1")]);

    let mut r = Report::new("ligerito-tree", "prototype");
    r.system = "Ligerito PCS + GF(2) R1CS (Succinct Flock @ b684b12)".into();
    r.statement = "membership (private index) + nullifier + consent-key commitment".into();
    r.hash = "QMDB BLAKE3 keyed node hash (flags 27, level in the IV); leaf and nullifier are flag-separated compressions".into();
    r.capacity = format!("depth {DEPTH} ({} leaves)", 1usize << DEPTH);
    r.size = format!(
        "{} BLAKE3 rows + {} swap rows (2^{} row slots)",
        d10.rows.0,
        d10.rows.1,
        sezs_circuit_ligerito_tree::NU
    );
    r.setup_ms = Some(setup_ms);
    r.prove_ms = Some(d10.prove_ms);
    r.prove_1t_ms = one.map(|(_, t)| t);
    r.verify_ms = Some(d10.verify_ms);
    r.proof_bytes = Some(d10.bytes);
    r.prove_peak_rss_mb = rss.map(|(m, _)| m);
    r.samples = SAMPLES;
    r.extra("depth10_circuit_build_ms", d10.build_ms);
    r.extra("depth10_proof_only_bytes", d10.proof_only);
    for (d, m) in [(16, &d16), (20, &d20)] {
        r.extra(&format!("depth{d}_prove_ms"), m.prove_ms);
        r.extra(&format!("depth{d}_verify_ms"), m.verify_ms);
        r.extra(&format!("depth{d}_proof_bytes"), m.bytes);
        r.extra(
            &format!("depth{d}_rows"),
            format!("{} BLAKE3 + {} swap", m.rows.0, m.rows.1),
        );
    }
    r.notes.push("Proof bytes = bincode(proof + PCS commitment + public words), what a verifier needs besides its own shape.".into());
    r.notes.push("Guest consent is a pure Bonsai signature (regular, stateless). The circuit publishes ck = B3(N ‖ B3(pk)), and the host verifies the signature. See SPEC.md.".into());
    r.notes.push("Tree nodes use the QMDB BLAKE3 keyed hash. Nullifiers stay in the contract map; there is no QMDB fork.".into());
    r.notes.push("Austin accepted a 116-124KB proof on chain. Gas is unmeasured until a Ligerito verifier exists in the chain image. The BLAKE3 and swap tables are cached for the process.".into());
    r.notes.push("Leaf index is private (Flock SwapTable), unlike the headstash claim which wires the index into the circuit shape.".into());
    r.notes.push("Flock uses rayon's global pool (init_perf_thread_pool); the 1T number is RAYON_NUM_THREADS=1 if the pool honours it.".into());
    r.notes.push("Not verifiable on chain today: there is no Ligerito verifier host function in zk-cosmwasm; verification is native (usher/sidecar).".into());
    r.write();
}
