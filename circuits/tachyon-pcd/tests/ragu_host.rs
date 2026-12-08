//! A real compressed guest and a real compressed epoch, checked by the Ragu host.
//! The host does not decompress. A flipped proof and a mismatched header tag fail.
#![cfg(feature = "cosmwasm-crypto")]

use cosmwasm_crypto::{encode_ragu_envelope, ragu_verify, RAGU_TAG_EPOCH, RAGU_TAG_GUEST};
use sezs_circuit_tachyon_pcd::app;
use sezs_circuit_tachyon_pcd::fixture::{accept, genesis, seal, seed, GuestList};

fn rejected(envelope: &[u8]) {
    match ragu_verify(envelope) {
        Ok(true) => panic!("a bad envelope verified"),
        Ok(false) | Err(_) => {}
    }
}

#[test]
fn host_verifies_compressed_guest_and_epoch() {
    let list = GuestList::new(1, 0);
    let app = app().expect("ticket application");
    let mut rng = rand::rng();

    let guest = seed(&app, list.witness(0)).expect("guest seed");
    let compressed = app.compress(&guest, &mut rng).expect("compress guest");
    let proof = compressed.proof().to_bytes().expect("guest bytes");
    let envelope = encode_ragu_envelope(RAGU_TAG_GUEST, &proof, compressed.data());
    assert_eq!(ragu_verify(&envelope).expect("guest verify"), true);

    let mut flipped = envelope.clone();
    let mid = flipped.len() / 2;
    flipped[mid] ^= 1;
    rejected(&flipped);

    let wrong_tag = encode_ragu_envelope(RAGU_TAG_EPOCH, &proof, compressed.data());
    rejected(&wrong_tag);

    let batch = accept(&app, guest).expect("accept");
    let opened = genesis(&app, list.event).expect("genesis");
    let epoch = seal(&app, opened, batch).expect("seal");
    let compressed_epoch = app.compress(&epoch, &mut rng).expect("compress epoch");
    let proof = compressed_epoch.proof().to_bytes().expect("epoch bytes");
    let envelope = encode_ragu_envelope(RAGU_TAG_EPOCH, &proof, compressed_epoch.data());
    assert_eq!(ragu_verify(&envelope).expect("epoch verify"), true);

    let mut flipped = envelope.clone();
    flipped[20] ^= 1;
    rejected(&flipped);
}
