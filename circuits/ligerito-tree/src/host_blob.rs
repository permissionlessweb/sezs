//! Bytes the pq-hosts image verifies: a Flock footer blob, a version-3 proof,
//! and raw F128 public words. Same layout as `tests/host_v3.rs`.

use flock_core::circuit::{Cell, Circuit};
use flock_core::pcs::ligerito::LigeritoProfile;
use flock_core::pcs::PcsParams;
use flock_core::r1cs::WitnessLayout;
use flock_core::union::UnionInstance;
use flock_core::zerocheck::K_SKIP;
use zk_cosmwasm::curves::{flock_circuit_blob, FlockVerifyingKey};
use zk_cosmwasm_hosts::flock::{encode_pcs_params, encode_registered, CircuitWiring, RegisteredCircuit, TableMeta};

use crate::{Built, TicketProof, DOMAIN_SEP};

#[derive(serde::Serialize)]
struct CircuitBody {
    commitment: flock_core::pcs::Commitment,
    proof: flock_core::proof::R1csProofCircuitMerged,
}

/// What `MsgStoreFullCircuit` and `proof_instance_verify` consume.
pub struct OnChainTicket {
    /// `encode_pcs_params` output. Stored as the param file.
    pub params: Vec<u8>,
    /// Circuit bytes, registry digest, and footer. Stored as the vk body.
    pub vk_body: Vec<u8>,
    /// `FLCK` header plus the bincode commitment and proof. Not `TicketProof::to_bytes`.
    pub proof: Vec<u8>,
    /// Public F128 words, 16 bytes each, little-endian lo then hi.
    pub instances: Vec<u8>,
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

fn registered(circuit: &Circuit, registry: &flock_core::schedule::Registry, counts: &[usize]) -> Result<RegisteredCircuit, String> {
    let wires = cells_of(circuit);
    let rebuilt = Circuit::new_with_fixed_public(
        registry,
        counts.to_vec(),
        vec![None; circuit.num_public()],
        wires.clone(),
    )
    .map_err(|e| format!("ticket wiring: {e:?}"))?;
    if rebuilt.digest() != circuit.digest() {
        return Err("footer wiring does not rebuild the prover circuit".into());
    }
    let mut tables = Vec::with_capacity(registry.types().len());
    for ty in registry.types() {
        if ty.k_log < K_SKIP {
            return Err(format!("k_log {} is below k_skip", ty.k_log));
        }
        tables.push(TableMeta {
            k_skip: K_SKIP,
            layout: WitnessLayout::BatchMajor,
        });
    }
    Ok(RegisteredCircuit {
        tables,
        domain: DOMAIN_SEP.to_vec(),
        wiring: Some(CircuitWiring {
            counts: counts.to_vec(),
            fixed_public: vec![None; circuit.num_public()],
            wires,
        }),
        registry: registry.clone(),
    })
}

fn proof_bytes(ticket: &TicketProof) -> Result<Vec<u8>, String> {
    let body = bincode::serialize(&CircuitBody {
        commitment: ticket.commitment.clone(),
        proof: ticket.proof.clone(),
    })
    .map_err(|e| format!("proof body: {e}"))?;
    let mut out = vec![0u8; 8 + body.len()];
    out[0..4].copy_from_slice(b"FLCK");
    out[4] = 3;
    out[5] = 7;
    out[6] = 3;
    out[8..].copy_from_slice(&body);
    Ok(out)
}

fn instance_bytes(ticket: &TicketProof) -> Vec<u8> {
    let mut out = Vec::with_capacity(ticket.public.len() * 16);
    for word in &ticket.public {
        out.extend_from_slice(&word.lo.to_le_bytes());
        out.extend_from_slice(&word.hi.to_le_bytes());
    }
    out
}

/// `shape` is the verifier shape. Its digest must be the prover circuit's digest.
pub fn on_chain_ticket(shape: &Built, ticket: &TicketProof) -> Result<OnChainTicket, String> {
    let circuit = &shape.circuit.shape.circuit;
    let registry = &shape.circuit.shape.registry;
    let counts = &shape.circuit.shape.counts;
    let registered = registered(circuit, registry, counts)?;
    let union = UnionInstance::new(registry, counts.clone());
    let pcs = PcsParams {
        m: union.dense_m(),
        log_inv_rate: 1,
        log_batch_size: 6,
        profile: LigeritoProfile::Fast,
        num_lanes: union.commit_lanes(6),
        merkle_hash: Default::default(),
    };
    let params = encode_pcs_params(&pcs).map_err(|e| format!("pcs params: {e}"))?;
    let cs = encode_registered(&registered).map_err(|e| format!("registered circuit: {e}"))?;
    let digest = registered.registry.digest();
    let blob = flock_circuit_blob(0, 1, &params, &cs, Some(digest));
    let vk = FlockVerifyingKey::try_from_bytes(&blob).map_err(|e| format!("flock vk: {e}"))?;
    if vk.param_bytes.len() != params.len() {
        return Err("footer param length does not match the pcs bytes".into());
    }
    Ok(OnChainTicket {
        params: vk.param_bytes,
        vk_body: blob[params.len()..].to_vec(),
        proof: proof_bytes(ticket)?,
        instances: instance_bytes(ticket),
    })
}
