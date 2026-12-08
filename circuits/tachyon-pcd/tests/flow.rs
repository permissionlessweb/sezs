//! End-to-end: real Ragu proofs over the production guest tree.

use pasta_curves::pallas::Base;
use sezs_circuit_tachyon_pcd::{
    app,
    fixture::*,
    hash::fp_from_pallas,
    verifier::{check_epoch, FuseTree, HeaderError, PublishedBatch},
};

#[test]
fn seed_header_opens_the_production_root_with_orchard_poseidon() {
    let app = app().unwrap();
    let list = GuestList::new(2, 9);
    let g = seed(&app, list.witness(1)).unwrap();
    let (event, root, nf, ck) = *g.data();
    assert_eq!(event, fp_from_pallas(&list.event));
    assert_eq!(
        root,
        fp_from_pallas(&list.tree.root()),
        "in-circuit Orchard Poseidon = sezs-0001 GuestTree root"
    );
    assert_eq!(
        nf,
        fp_from_pallas(&list.nullifier(1)),
        "in-circuit nullifier = sezs-0001 N"
    );
    let expect = sezs_circuit_tachyon_pcd::hash::native::consent(
        list.nullifier(1),
        list.domain,
        &[0x42; 40],
    );
    assert_eq!(
        ck,
        fp_from_pallas(&expect),
        "consent binding commits the Bonsai public key"
    );
}

#[test]
fn usher_epoch_accumulates_verifies_and_checks_against_published_lists() {
    let app = app().unwrap();
    let list = GuestList::new(4, 7);
    let mut batches = Vec::new();
    let mut seen = Vec::new();
    for i in 0..4 {
        let g = seed(&app, list.witness(i)).unwrap();
        assert!(usher_accepts(
            g.data(),
            list.event,
            list.tree.root(),
            &seen,
            list.domain,
            &[0x42; 40],
        ));
        seen.push(list.nullifier(i));
        batches.push(accept(&app, g).unwrap());
    }
    let batch = merge_balanced(&app, batches).unwrap();
    assert_eq!(batch.data().3, ragu::pasta::Fp::from(4u64));
    let e0 = genesis(&app, list.event).unwrap();
    let e1 = seal(&app, e0, batch).unwrap();
    let compressed = app.compress(&e1, &mut rand::rng()).unwrap();
    assert!(
        app.verify_compressed(&compressed).unwrap(),
        "compressed epoch PCD verifies"
    );

    let pubd = vec![published(&list, 4)];
    let roots = [list.tree.root()];
    let nfs = check_epoch(compressed.data(), list.event, &pubd, &roots, |_| false)
        .expect("header matches published batches");
    assert_eq!(nfs.len(), 4);

    // Header checks reject a dropped nullifier, a wrong shape, a spent
    // nullifier, a duplicate, and a root the chain never anchored.
    let short = PublishedBatch {
        root: list.tree.root(),
        nullifiers: (0..3).map(|i| list.nullifier(i)).collect(),
        shape: FuseTree::balanced(3),
    };
    assert_eq!(
        check_epoch(compressed.data(), list.event, &[short], &roots, |_| false),
        Err(HeaderError::Acc)
    );
    let reshaped = PublishedBatch {
        root: list.tree.root(),
        nullifiers: (0..4).map(|i| list.nullifier(i)).collect(),
        shape: FuseTree::Merge(Box::new(FuseTree::Leaf), Box::new(FuseTree::balanced(3))),
    };
    assert_eq!(
        check_epoch(compressed.data(), list.event, &[reshaped], &roots, |_| {
            false
        }),
        Err(HeaderError::Acc)
    );
    let spent = list.nullifier(2);
    assert_eq!(
        check_epoch(compressed.data(), list.event, &pubd, &roots, |n| *n
            == spent),
        Err(HeaderError::AlreadySpent)
    );
    let dup = PublishedBatch {
        root: list.tree.root(),
        nullifiers: vec![list.nullifier(0); 4],
        shape: FuseTree::balanced(4),
    };
    assert_eq!(
        check_epoch(compressed.data(), list.event, &[dup], &roots, |_| false),
        Err(HeaderError::DuplicateNullifier)
    );
    assert_eq!(
        check_epoch(
            compressed.data(),
            list.event,
            &pubd,
            &[Base::zero()],
            |_| false
        ),
        Err(HeaderError::UnknownRoot)
    );
}

#[test]
fn invalid_guest_is_caught_client_side_and_cannot_be_merged() {
    let app = app().unwrap();
    let list = GuestList::new(2, 5);
    let good = accept(&app, seed(&app, list.witness(0)).unwrap()).unwrap();
    // Wrong sku: the seed still proves (it proves *its own* root), but that
    // root is not the anchored one, so the usher's check refuses it ...
    let mut w = list.witness(1);
    w.sku += ragu::pasta::Fp::from(1u64);
    let bad = seed(&app, w).unwrap();
    assert!(!usher_accepts(
        bad.data(),
        list.event,
        list.tree.root(),
        &[],
        list.domain,
        &[0x42; 40],
    ));
    // Merge's root equality has no satisfying witness. This test used to
    // return on Err, which does not show that fuse yields a PCD. Ragu's
    // specified behavior is that fuse returns Ok and compress / verify fail.
    let bad = accept(&app, bad).unwrap();
    let poisoned = merge(&app, good, bad).expect("fuse returns a PCD");
    let fails = |r: Result<bool, _>| !matches!(r, Ok(true));
    let c = app.compress(&poisoned, &mut rand::rng());
    assert!(
        c.is_err() || fails(app.verify_compressed(&c.unwrap())),
        "poisoned batch must not verify"
    );
    let sealed = seal(&app, genesis(&app, list.event).unwrap(), poisoned)
        .expect("seal returns a PCD over the poisoned batch");
    let c = app.compress(&sealed, &mut rand::rng());
    assert!(
        c.is_err() || fails(app.verify_compressed(&c.unwrap())),
        "poison propagates into the epoch"
    );
}
