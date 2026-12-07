//! Cryptographic accept of a depth-10 ticket proof on the generic Ligerito host.
//!
//! The footer is the circuit the prover built. Public words travel in
//! `instances`. The proof body is version 3. `on_chain_ticket` is the encoder
//! the e2e driver submits.

use sezs_circuit_ligerito_tree::{on_chain_ticket, prove, verifier_shape, Fixture};
use zk_cosmwasm::curves::FlockVerifyingKey;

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

    let submitted = on_chain_ticket(&shape, &ticket).expect("on-chain bytes");
    eprintln!(
        "on-chain bytes params={} vk_body={} proof={} instances={} ticket={}",
        submitted.params.len(),
        submitted.vk_body.len(),
        submitted.proof.len(),
        submitted.instances.len(),
        ticket.to_bytes().len()
    );
    let mut blob = submitted.params.clone();
    blob.extend_from_slice(&submitted.vk_body);
    let vk = FlockVerifyingKey::try_from_bytes(&blob).expect("vk");

    zk_cosmwasm_hosts::flock::host_verify(&submitted.proof, &submitted.instances, Some(&vk))
        .expect("honest depth-10 ticket");

    let mut bad_public = submitted.instances.clone();
    bad_public[0] ^= 1;
    let rejected =
        zk_cosmwasm_hosts::flock::host_verify(&submitted.proof, &bad_public, Some(&vk));
    assert!(rejected.is_err(), "a flipped public word must fail");

    let mut bad_proof = submitted.proof.clone();
    let at = bad_proof.len() / 2;
    bad_proof[at] ^= 1;
    let rejected =
        zk_cosmwasm_hosts::flock::host_verify(&bad_proof, &submitted.instances, Some(&vk));
    assert!(rejected.is_err(), "a flipped proof byte must fail");
}
