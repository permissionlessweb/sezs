use ff::PrimeField;
use halo2_poseidon::{Spec, P128Pow5T3};
use pasta_curves::pallas;

fn h(x: &pallas::Base) -> String { hex::encode(x.to_repr()) }

fn main() {
    let (rc, mds, _) = <P128Pow5T3 as Spec<pallas::Base, 3, 2>>::constants();
    println!("ROUNDS {}", rc.len());
    for (i, row) in rc.iter().enumerate() {
        println!("RC {i} {} {} {}", h(&row[0]), h(&row[1]), h(&row[2]));
    }
    for i in 0..3 {
        println!("MDS {i} {} {} {}", h(&mds[i][0]), h(&mds[i][1]), h(&mds[i][2]));
    }
}
