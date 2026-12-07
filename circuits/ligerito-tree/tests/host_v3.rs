//! Cryptographic accept of a depth-10 ticket proof on the generic Ligerito host.
//!
//! The footer is the circuit the prover built: registry, gate counts, canonical
//! wiring, `k_skip = 6`, batch-major layout, and the ticket Fiat-Shamir domain.
//! Public words travel in `instances`. The proof body is version 3.

use flock_core::circuit::{Cell, Circuit};
use flock_core::pcs::ligerito::LigeritoProfile;
use flock_core::pcs::PcsParams;
use flock_core::r1cs::WitnessLayout;
use flock_core::union::UnionInstance;
use flock_core::zerocheck::K_SKIP;
use sezs_circuit_ligerito_tree::{prove, verifier_shape, Fixture, TicketProof};
use zk_cosmwasm::curves::{flock_circuit_blob, FlockVerifyingKey};
use zk_cosmwasm_hosts::flock::{
    encode_pcs_params, encode_registered, CircuitWiring, RegisteredCircuit, TableMeta,
};

const DOMAIN: &[u8] = b"sezs-ticket-ligerito-v0";

#[derive(serde::Serialize)]
struct CircuitBody {
    commitment: flock_core::pcs::Commitment,
    proof: flock_core::proof::R1csProofCircuitMerged,
}

fn cells_of(circuit: &Circuit) -> Vec<Vec<Cell>> {
    let nu = circuit.cells().nu();
    let row = (1usize << nu) - 1;
    circuit
        .wires()
        .iter()
        .map(|class| {
            class
                .iter()
                .map(|&idx| Cell::new(idx >> nu, idx & row))
                .collect()
        })
        .collect()
}

fn registered(
    circuit: &Circuit,
    registry: &flock_core::schedule::Registry,
    counts: &[usize],
) -> RegisteredCircuit {
    let wires = cells_of(circuit);
    let rebuilt = Circuit::new_with_fixed_public(
        registry,
        counts.to_vec(),
        vec![None; circuit.num_public()],
        wires.clone(),
    )
    .expect("ticket wiring");
    assert_eq!(
        rebuilt.digest(),
        circuit.digest(),
        "footer wiring must rebuild the prover circuit"
    );
    RegisteredCircuit {
        tables: registry
            .types()
            .iter()
            .map(|ty| {
                assert!(ty.k_log >= K_SKIP, "k_log {} is below k_skip", ty.k_log);
                TableMeta {
                    k_skip: K_SKIP,
                    layout: WitnessLayout::BatchMajor,
                }
            })
            .collect(),
        domain: DOMAIN.to_vec(),
        wiring: Some(CircuitWiring {
            counts: counts.to_vec(),
            fixed_public: vec![None; circuit.num_public()],
            wires,
        }),
        registry: registry.clone(),
    }
}

fn pcs_params(union: &UnionInstance) -> PcsParams {
    PcsParams {
        m: union.dense_m(),
        log_inv_rate: 1,
        log_batch_size: 6,
        profile: LigeritoProfile::Fast,
        num_lanes: union.commit_lanes(6),
        merkle_hash: Default::default(),
    }
}

fn proof_bytes(ticket: &TicketProof) -> Vec<u8> {
    let body = bincode::serialize(&CircuitBody {
        commitment: ticket.commitment.clone(),
        proof: ticket.proof.clone(),
    })
    .expect("proof body");
    let mut out = vec![0u8; 8 + body.len()];
    out[0..4].copy_from_slice(b"FLCK");
    out[4] = 3;
    out[5] = 7;
    out[6] = 3;
    out[8..].copy_from_slice(&body);
    out
}

fn instance_bytes(ticket: &TicketProof) -> Vec<u8> {
    let mut out = Vec::with_capacity(ticket.public.len() * 16);
    for word in &ticket.public {
        out.extend_from_slice(&word.lo.to_le_bytes());
        out.extend_from_slice(&word.hi.to_le_bytes());
    }
    out
}

fn vk_for(circuit: &RegisteredCircuit, pcs: &PcsParams) -> FlockVerifyingKey {
    let params = encode_pcs_params(pcs).expect("pcs");
    let cs = encode_registered(circuit).expect("cs");
    let digest = circuit.registry.digest();
    let blob = flock_circuit_blob(0, 1, &params, &cs, Some(digest));
    FlockVerifyingKey::try_from_bytes(&blob).expect("vk")
}

#[test]
fn depth10_ticket_verifies_on_the_generic_host() {
    let fixture = Fixture::<10>::new(32, 17);
    let built = fixture.build();
    let ticket = prove(&built);
    let shape = verifier_shape::<10>();
    assert_eq!(
        shape.circuit.shape.circuit.digest(),
        built.circuit.shape.circuit.digest()
    );

    let circuit = &shape.circuit.shape.circuit;
    let registered = registered(
        circuit,
        &shape.circuit.shape.registry,
        &shape.circuit.shape.counts,
    );
    let union = UnionInstance::new(
        &shape.circuit.shape.registry,
        shape.circuit.shape.counts.clone(),
    );
    let pcs = pcs_params(&union);
    let vk = vk_for(&registered, &pcs);
    let proof = proof_bytes(&ticket);
    let instances = instance_bytes(&ticket);

    zk_cosmwasm_hosts::flock::host_verify(&proof, &instances, Some(&vk))
        .expect("honest depth-10 ticket");

    let mut bad_public = instances.clone();
    bad_public[0] ^= 1;
    let rejected = zk_cosmwasm_hosts::flock::host_verify(&proof, &bad_public, Some(&vk));
    assert!(rejected.is_err(), "a flipped public word must fail");

    let mut bad_proof = proof.clone();
    let at = bad_proof.len() / 2;
    bad_proof[at] ^= 1;
    let rejected = zk_cosmwasm_hosts::flock::host_verify(&bad_proof, &instances, Some(&vk));
    assert!(rejected.is_err(), "a flipped proof byte must fail");
}
