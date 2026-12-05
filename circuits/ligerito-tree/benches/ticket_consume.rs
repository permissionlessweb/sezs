//! Criterion: prove and verify one ligerito-tree consume proof at the
//! baseline depth (10) and at depth 20 (1M tickets).
use criterion::{criterion_group, criterion_main, Criterion};
use sezs_circuit_ligerito_tree::{prove, verifier_shape, verify, Fixture};

fn at<const D: usize>(c: &mut Criterion) {
    flock_prover::init_perf_thread_pool();
    let f = Fixture::<D>::new(37, 23);
    let built = f.build();
    let shape = verifier_shape::<D>();
    let p = prove(&built);
    let root = f.tree.root();
    let mut g = c.benchmark_group(format!("ligerito-tree/depth{D}"));
    g.sample_size(10);
    g.bench_function("prove", |b| b.iter(|| prove(&built)));
    g.bench_function("verify", |b| b.iter(|| verify::<D>(&shape, &p, &root, &f.event, &f.domain, &f.nonce).unwrap()));
    g.finish();
}

fn bench(c: &mut Criterion) {
    at::<10>(c);
    at::<20>(c);
}

criterion_group!(benches, bench);
criterion_main!(benches);
