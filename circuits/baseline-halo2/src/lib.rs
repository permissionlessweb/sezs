//! Baseline variant: `sezs_consume_v2`, the production Halo2 ticket circuit.
//!
//! This crate does not copy or modify the circuit. It depends on
//! `circuits/sezs-ticket-v2/circuit` by path and only adds a fixture and the
//! measurement helpers every other variant is compared against.
//!
//! Statement (see docs/specs/sezs-0001-ticketing-circuit.md): membership of
//! `C = Poseidon(secret, sku, event_id)` in a depth-10 Poseidon tree, the door
//! nullifier `N = Poseidon(secret, event_id)`, and a re-randomised RedPallas
//! consent key `rk`. Halo2 IPA over Pasta, k = 11, P128Pow5T3.

pub use sezs_ticket_v2 as circuit;

use ff::Field;
use pasta_curves::pallas;
use sezs_ticket_v2::{
    bundle::{self, ProveInput, Proven},
    commitment,
    encode::{domain_fp, event_id_fp, sku_fp},
    os_rng, GuestTree, DEPTH, K,
};

/// A guest tree with one holder ticket at `index` and random other leaves.
pub struct Fixture {
    pub tree: GuestTree,
    pub secret: pallas::Base,
    pub sku: pallas::Base,
    pub event_id: pallas::Base,
    pub domain: pallas::Base,
    pub index: usize,
}

impl Fixture {
    /// `leaves` paid tickets; the holder's is at `index`. Leaf count does not
    /// change the circuit (depth is fixed at [`DEPTH`]).
    pub fn new(leaves: usize, index: usize) -> Self {
        let mut rng = os_rng();
        let event_id = event_id_fp("speakez-sessions").unwrap();
        let domain = domain_fp("http://127.0.0.1:3051");
        let sku = sku_fp("ga").unwrap();
        let secret = pallas::Base::random(&mut rng);
        let mut tree = GuestTree::new();
        for i in 0..leaves {
            let leaf = if i == index { commitment(secret, sku, event_id) } else { pallas::Base::random(&mut rng) };
            tree.append(leaf).unwrap();
        }
        Self { tree, secret, sku, event_id, domain, index }
    }

    pub fn input(&self, nonce: [u8; 16]) -> ProveInput {
        ProveInput {
            secret: self.secret,
            sku: self.sku,
            event_id: self.event_id,
            domain: self.domain,
            path: self.tree.path(self.index).unwrap(),
            alpha_nonce: nonce,
        }
    }

    pub fn prove(&self) -> Proven {
        let mut rng = os_rng();
        let mut nonce = [0u8; 16];
        rand_core::Rng::fill_bytes(&mut rng, &mut nonce);
        bundle::prove(&self.input(nonce), &mut rng).expect("baseline prove")
    }

    pub fn verify(&self, p: &Proven) -> Result<(), String> {
        bundle::verify(&p.bundle, self.event_id, self.domain)
    }
}

/// Shape of the production circuit, read from its constraint system.
#[derive(Debug, Clone)]
pub struct Shape {
    pub k: u32,
    pub depth: usize,
    pub advice_columns: usize,
    pub fixed_columns: usize,
    pub instance_columns: usize,
    pub selectors: usize,
    pub degree: usize,
    pub blinding_factors: usize,
    /// `max_rows` from `halo2_proofs::dev::CircuitCost` (rows the layouter used).
    pub used_rows: Option<usize>,
    /// Smallest k at which MockProver accepts an honest witness.
    pub min_k: Option<u32>,
}

pub fn shape(fix: &Fixture) -> Shape {
    use halo2_proofs::{dev::{CircuitCost, MockProver}, plonk::Circuit as _};
    let keys = sezs_ticket_v2::keys::get();
    let cs = keys.vk().cs();
    let w = sezs_ticket_v2::Witness::<DEPTH> {
        secret: fix.secret,
        sku: fix.sku,
        event_id: fix.event_id,
        domain: fix.domain,
        siblings: fix.tree.path(fix.index).unwrap().siblings,
        bits: fix.tree.path(fix.index).unwrap().bits,
        alpha: pallas::Scalar::random(&mut os_rng()),
    };
    let circuit = w.circuit();
    let _ = circuit.without_witnesses();
    let cost = format!("{:?}", CircuitCost::<pasta_curves::vesta::Point, _>::measure(K, &circuit));
    let used_rows = cost
        .split("max_rows: ")
        .nth(1)
        .and_then(|s| s.split(|c: char| !c.is_ascii_digit()).next())
        .and_then(|s| s.parse().ok());
    let pi = w.public_inputs().to_vec();
    let min_k = (6..=K).find(|&k| {
        MockProver::run(k, &circuit, vec![pi.clone()]).map(|m| m.verify().is_ok()).unwrap_or(false)
    });
    Shape {
        k: K,
        depth: DEPTH,
        advice_columns: cs.num_advice_columns(),
        fixed_columns: cs.num_fixed_columns(),
        instance_columns: cs.num_instance_columns(),
        selectors: cs.num_selectors(),
        degree: cs.degree(),
        blinding_factors: cs.blinding_factors(),
        used_rows,
        min_k,
    }
}
