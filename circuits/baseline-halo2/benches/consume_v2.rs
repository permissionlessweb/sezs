//! Criterion: prove and verify one sezs_consume_v2 bundle.
use criterion::{criterion_group, criterion_main, Criterion};
use sezs_circuit_baseline_halo2::{circuit, Fixture};

fn bench(c: &mut Criterion) {
    let fix = Fixture::new(37, 23);
    circuit::keys::get();
    let proven = fix.prove();
    let mut g = c.benchmark_group("baseline-halo2");
    g.sample_size(10);
    g.bench_function("prove", |b| b.iter(|| fix.prove()));
    g.bench_function("verify", |b| b.iter(|| fix.verify(&proven).unwrap()));
    g.finish();
}

criterion_group!(benches, bench);
criterion_main!(benches);
