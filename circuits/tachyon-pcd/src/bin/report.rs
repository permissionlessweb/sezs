//! tachyon-pcd report: per-step proving times, compression, compressed
//! verification and sizes for a real usher epoch. Writes
//! circuits/docs/bench/tachyon-pcd.json.

use sezs_circuit_tachyon_pcd::{app, fixture::*, verifier::check_epoch};
use sezs_circuits_bench_report::{child_done, child_phase, median_ms, ms, run_child, Report};
use std::time::Instant;

const SAMPLES: usize = 5;
const GUESTS: usize = 8;

fn main() {
    if let Some(phase) = child_phase() {
        let app = app().unwrap();
        let list = GuestList::new(1, 36);
        let (t, _) = match phase.as_str() {
            "prove" => median_ms(3, || seed(&app, list.witness(0)).unwrap()),
            other => panic!("unknown phase {other}"),
        };
        child_done(t);
        return;
    }

    let t = Instant::now();
    let app = app().unwrap();
    let setup_ms = ms(t.elapsed());
    let list = GuestList::new(GUESTS, 29);

    let (seed_ms, g) = median_ms(SAMPLES, || seed(&app, list.witness(0)).unwrap());
    let seed_bytes = g.proof().to_bytes().unwrap().len();
    let (accept_ms, b0) = median_ms(SAMPLES, || accept(&app, g.clone()).unwrap());
    let b1 = accept(&app, seed(&app, list.witness(1)).unwrap()).unwrap();
    let (merge_ms, _m) = median_ms(SAMPLES, || merge(&app, b0.clone(), b1.clone()).unwrap());
    let (genesis_ms, e0) = median_ms(SAMPLES, || genesis(&app, list.event).unwrap());

    // One full usher epoch over GUESTS admissions, timed end to end.
    let t = Instant::now();
    let seeds: Vec<_> = (0..GUESTS)
        .map(|i| seed(&app, list.witness(i)).unwrap())
        .collect();
    let guest_ms = ms(t.elapsed());
    let t = Instant::now();
    let batches: Vec<_> = seeds
        .into_iter()
        .map(|g| accept(&app, g).unwrap())
        .collect();
    let batch = merge_balanced(&app, batches).unwrap();
    let (seal_ms, e1) = median_ms(1, || seal(&app, e0.clone(), batch.clone()).unwrap());
    let usher_ms = ms(t.elapsed());
    let (compress_ms, c) = median_ms(3, || app.compress(&e1, &mut rand::rng()).unwrap());
    let (verify_ms, ok) = median_ms(SAMPLES, || app.verify_compressed(&c).unwrap());
    assert!(ok, "compressed epoch verifies");
    let roots = [list.tree.root()];
    let pubd = [published(&list, GUESTS)];
    let (header_ms, nfs) = median_ms(SAMPLES, || {
        check_epoch(c.data(), list.event, &pubd, &roots, |_| false).unwrap()
    });
    assert_eq!(nfs.len(), GUESTS);
    let compressed_bytes = c.proof().to_bytes().unwrap().len();

    let rss = run_child("prove", &[]);
    let one = run_child("prove", &[("RAYON_NUM_THREADS", "1")]);

    let mut r = Report::new("tachyon-pcd", "prototype");
    r.system = "Ragu PCD (Halo-style accumulation, Pasta) @ tachyon-zcash/ragu 7d0ede8".into();
    r.statement = "guest seed: membership + nullifier + consent-key commitment; usher fuses; compressed epoch verified".into();
    r.hash =
        "Poseidon P128Pow5T3 (Orchard constants in Ragu's generic permutation) = sezs-0001 tree"
            .into();
    r.capacity = format!(
        "depth {} ({} leaves), same roots as baseline",
        sezs_circuit_tachyon_pcd::DEPTH,
        1usize << sezs_circuit_tachyon_pcd::DEPTH
    );
    r.size = format!(
        "WalletRank (R = {}), header {} Fp",
        <ragu::WalletRank as ragu::Rank>::RANK,
        sezs_circuit_tachyon_pcd::HEADER_SIZE
    );
    r.setup_ms = Some(setup_ms);
    r.prove_ms = Some(seed_ms);
    r.prove_1t_ms = one.map(|(_, t)| t);
    r.verify_ms = Some(verify_ms);
    r.proof_bytes = Some(compressed_bytes);
    r.prove_peak_rss_mb = rss.map(|(m, _)| m);
    r.samples = SAMPLES;
    r.extra("seed_uncompressed_proof_bytes", seed_bytes);
    r.extra("accept_fuse_ms", accept_ms);
    r.extra("merge_fuse_ms", merge_ms);
    r.extra("genesis_seed_ms", genesis_ms);
    r.extra("seal_fuse_ms", seal_ms);
    r.extra("compress_epoch_ms", compress_ms);
    r.extra("header_check_ms", header_ms);
    r.extra(&format!("epoch_{GUESTS}_guests_guest_seeds_ms"), guest_ms);
    r.extra(
        &format!("epoch_{GUESTS}_guests_usher_accept_merge_seal_ms"),
        usher_ms,
    );
    r.notes.push("Prove = one guest GuestSeed (the per-ticket proof, like the baseline bundle). Verify = verify_compressed of the whole sealed epoch (all guests at once). Proof bytes = the compressed epoch proof, independent of guest count.".into());
    r.notes.push("Ragu upstream: 'under heavy development and has not undergone auditing. Do not use in production.' Pinned to main 7d0ede8 (2026-12-02).".into());
    r.notes.push("Guest consent is a Bonsai signature. The seed publishes ck = H(CONSENT, H(domain, N), H(pk_lo, pk_hi)). The host verifies the signature; this circuit does not.".into());
    r.notes.push("Ragu decompress is not built (Austin). Ushers verify each compressed guest proof before the event runtime fuses. Aggregation stays in the event runtime.".into());
    r.notes.push(
        "Not verifiable on chain today: no Ragu verifier host function in zk-cosmwasm.".into(),
    );
    r.extra("native_tree_2_16_ms", native_tree_ms(1 << 16));
    r.extra("native_tree_2_20_ms", native_tree_ms(1 << 20));
    r.notes.push("native_tree_2_16_ms and native_tree_2_20_ms are full Poseidon trees at those leaf counts. The Ragu seed stays at production depth 10.".into());
    r.write();
}

fn native_tree_ms(leaves: usize) -> f64 {
    use ff::Field;
    use pasta_curves::pallas::Base;
    let t = std::time::Instant::now();
    let mut level: Vec<Base> = (0..leaves)
        .map(|i| Base::from(i as u64) + Base::ONE)
        .collect();
    while level.len() > 1 {
        let mut next = Vec::with_capacity(level.len() / 2);
        let mut i = 0;
        while i < level.len() {
            let right = if i + 1 < level.len() {
                level[i + 1]
            } else {
                Base::ZERO
            };
            next.push(sezs_ticket_v2::p2(level[i], right));
            i += 2;
        }
        level = next;
    }
    ms(t.elapsed())
}
