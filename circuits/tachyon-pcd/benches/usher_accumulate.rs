//! Criterion: guest seed, usher accept + merge, compress and compressed verify.
use criterion::{criterion_group, criterion_main, Criterion};
use sezs_circuit_tachyon_pcd::{app, fixture::*};

fn bench(c: &mut Criterion) {
    let app = app().unwrap();
    let list = GuestList::new(2, 35);
    let g = seed(&app, list.witness(0)).unwrap();
    let b0 = accept(&app, g.clone()).unwrap();
    let b1 = accept(&app, seed(&app, list.witness(1)).unwrap()).unwrap();
    let e1 = seal(&app, genesis(&app, list.event).unwrap(), merge(&app, b0.clone(), b1.clone()).unwrap()).unwrap();
    let comp = app.compress(&e1, &mut rand::rng()).unwrap();
    let mut grp = c.benchmark_group("tachyon-pcd");
    grp.sample_size(10);
    grp.bench_function("guest_seed", |b| b.iter(|| seed(&app, list.witness(0)).unwrap()));
    grp.bench_function("usher_accept", |b| b.iter(|| accept(&app, g.clone()).unwrap()));
    grp.bench_function("usher_merge", |b| b.iter(|| merge(&app, b0.clone(), b1.clone()).unwrap()));
    grp.bench_function("compress_epoch", |b| b.iter(|| app.compress(&e1, &mut rand::rng()).unwrap()));
    grp.bench_function("verify_compressed", |b| b.iter(|| app.verify_compressed(&comp).unwrap()));
    grp.finish();
}

criterion_group!(benches, bench);
criterion_main!(benches);
