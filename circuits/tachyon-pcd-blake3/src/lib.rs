//! Track A with Poseidon replaced by BLAKE3.
//!
//! The Poseidon track (`tachyon-pcd`) is a Ragu PCD over the production
//! Orchard tree. This variant keeps the usher rule — accept a guest only
//! after its proof verifies, then fold — and changes the hash:
//!
//! * the guest proof is the Track B Ligerito statement (BLAKE3 commitment,
//!   nullifier, QMDB node hash, Bonsai consent binding);
//! * the epoch accumulator is a BLAKE3 hash of the accepted nullifiers.
//!
//! Ragu stays on the Poseidon track. Austin closed Ragu decompress, and a
//! BLAKE3 compression does not belong in a Pasta PCD when Flock already has
//! a tested BLAKE3 row. Aggregation runs in the event runtime. The same fold
//! can later move to an usher device; folding epoch roots across runtimes is
//! not built here.

use sezs_circuit_ligerito_tree::{
    digest_bytes, node, prove, verifier_shape, verify, word_bytes, Blake3Tree, Built, Digest,
    Fixture, TicketProof, VerifyError, Word, DEPTH,
};

const FOLD_TAG: &[u8] = b"sezs-epoch-blake3-v1\0";

#[derive(Clone, Debug)]
pub struct Accepted {
    pub nullifier: Digest,
    pub root: Digest,
}

/// Verify one guest proof. A failure is a refusal: the nullifier is not folded.
pub fn accept_guest<const D: usize>(
    shape: &Built,
    proof: &TicketProof,
    root: &Digest,
    event: &Word,
    domain: &Word,
    nonce: &Word,
) -> Result<Accepted, VerifyError> {
    let st = verify::<D>(shape, proof, root, event, domain, nonce)?;
    Ok(Accepted {
        nullifier: st.nullifier,
        root: st.root,
    })
}

/// Event-runtime epoch fold. Order is the order the runtime accepted guests.
pub fn fold_epoch(event: &Word, root: &Digest, nullifiers: &[Digest]) -> Digest {
    let mut h = blake3::Hasher::new();
    h.update(FOLD_TAG);
    h.update(&word_bytes(event));
    h.update(&digest_bytes(root));
    h.update(&(nullifiers.len() as u64).to_le_bytes());
    for n in nullifiers {
        h.update(&digest_bytes(n));
    }
    let out = h.finalize();
    core::array::from_fn(|i| {
        u32::from_le_bytes(out.as_bytes()[4 * i..4 * i + 4].try_into().unwrap())
    })
}

/// Root of a full power-of-two tree of `leaves` distinct leaves, using the
/// QMDB node hash. `leaves` must be 2^k with k <= 20.
pub fn full_tree_root(leaves: usize) -> Digest {
    assert!(leaves.is_power_of_two() && leaves <= (1 << 20));
    let depth = leaves.ilog2() as usize;
    let mut level: Vec<Digest> = (0..leaves)
        .map(|i| {
            let mut c = [1u32, 2, 3, 4, 5, 6, 7, 8];
            c[0] = i as u32;
            c
        })
        .collect();
    for h in 0..depth {
        level = level.chunks(2).map(|p| node(h, &p[0], &p[1])).collect();
    }
    level[0]
}

pub fn one_guest() -> Fixture<DEPTH> {
    Fixture::<DEPTH>::new(37, 23)
}

pub fn prove_guest(f: &Fixture<DEPTH>) -> TicketProof {
    prove(&f.build())
}

pub fn accept_fixture(f: &Fixture<DEPTH>, proof: &TicketProof) -> Result<Accepted, VerifyError> {
    let shape = verifier_shape::<DEPTH>();
    accept_guest::<DEPTH>(&shape, proof, &f.tree.root(), &f.event, &f.domain, &f.nonce)
}

/// A depth-10 tree, so a bench can time `Blake3Tree` the way the circuit uses it.
pub fn tree10(leaves: usize) -> Blake3Tree<10> {
    let mut t = Blake3Tree::<10>::new();
    for i in 0..leaves {
        let mut c = [9u32, 8, 7, 6, 5, 4, 3, 2];
        c[0] = i as u32;
        t.append(c);
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usher_accepts_a_real_proof_and_refuses_the_wrong_root() {
        let f = Fixture::<DEPTH>::new(8, 3);
        let proof = prove_guest(&f);
        let ok = accept_fixture(&f, &proof).expect("honest guest");
        assert_ne!(ok.nullifier, [0; 8]);
        let shape = verifier_shape::<DEPTH>();
        let wrong = [0u32; 8];
        assert!(
            accept_guest::<DEPTH>(&shape, &proof, &wrong, &f.event, &f.domain, &f.nonce).is_err()
        );
        let folded = fold_epoch(&f.event, &ok.root, &[ok.nullifier]);
        assert_ne!(folded, [0; 8]);
    }

    #[test]
    fn full_tree_changes_with_the_leaf_count() {
        assert_ne!(full_tree_root(4), full_tree_root(8));
    }
}
