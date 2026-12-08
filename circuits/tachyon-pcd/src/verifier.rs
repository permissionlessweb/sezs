//! Native checks a verifier (chain or event runtime) runs on an epoch
//! header after `Application::verify_compressed` accepts its proof.

use crate::hash::{fp_from_pallas, native};
use pasta_curves::pallas::Base;
use ragu::pasta::Fp;

/// Shape of the usher's merge tree over admissions, published with the
/// nullifier list so the verifier can recompute `acc`. Leaves are in list
/// order.
#[derive(Clone, Debug)]
pub enum FuseTree {
    Leaf,
    Merge(Box<FuseTree>, Box<FuseTree>),
}

impl FuseTree {
    pub fn leaves(&self) -> usize {
        match self {
            FuseTree::Leaf => 1,
            FuseTree::Merge(l, r) => l.leaves() + r.leaves(),
        }
    }
    /// Balanced tree over `n` leaves (what the reference usher builds).
    pub fn balanced(n: usize) -> Self {
        assert!(n > 0);
        if n == 1 {
            return FuseTree::Leaf;
        }
        let l = n.div_ceil(2);
        FuseTree::Merge(Box::new(Self::balanced(l)), Box::new(Self::balanced(n - l)))
    }
    /// `acc` of a batch whose admissions carried `nullifiers` (in order).
    pub fn acc(&self, nullifiers: &[Base]) -> Base {
        assert_eq!(nullifiers.len(), self.leaves());
        match self {
            FuseTree::Leaf => native::leaf_acc(nullifiers[0]),
            FuseTree::Merge(l, r) => {
                let k = l.leaves();
                native::merge_acc(l.acc(&nullifiers[..k]), r.acc(&nullifiers[k..]))
            }
        }
    }
}

/// One sealed batch as published: its root, its nullifiers and merge shape.
pub struct PublishedBatch {
    pub root: Base,
    pub nullifiers: Vec<Base>,
    pub shape: FuseTree,
}

#[derive(Debug, PartialEq, Eq)]
pub enum HeaderError {
    Event,
    Anchor,
    Acc,
    Count,
    DuplicateNullifier,
    AlreadySpent,
    UnknownRoot,
}

/// Recompute the epoch header from the published batches and compare.
/// `anchored_roots` are the roots the chain accepted via `UpdateGuestRoot`;
/// `spent` answers whether a nullifier is already recorded.
pub fn check_epoch(
    header: &(Fp, Fp, Fp, Fp),
    event: Base,
    batches: &[PublishedBatch],
    anchored_roots: &[Base],
    spent: impl Fn(&Base) -> bool,
) -> Result<Vec<Base>, HeaderError> {
    let (h_event, h_anchor, h_acc, h_count) = header;
    if *h_event != fp_from_pallas(&event) {
        return Err(HeaderError::Event);
    }
    let mut anchor = native::genesis(event);
    let mut acc = Base::zero();
    let mut all = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for b in batches {
        if !anchored_roots.contains(&b.root) {
            return Err(HeaderError::UnknownRoot);
        }
        anchor = native::anchor(anchor, b.root);
        acc = native::epoch_acc(acc, b.shape.acc(&b.nullifiers));
        for n in &b.nullifiers {
            if !seen.insert(fp_from_pallas(n).to_bytes_le()) {
                return Err(HeaderError::DuplicateNullifier);
            }
            if spent(n) {
                return Err(HeaderError::AlreadySpent);
            }
            all.push(*n);
        }
    }
    if *h_anchor != fp_from_pallas(&anchor) {
        return Err(HeaderError::Anchor);
    }
    if *h_acc != fp_from_pallas(&acc) {
        return Err(HeaderError::Acc);
    }
    if *h_count != Fp::from(all.len() as u64) {
        return Err(HeaderError::Count);
    }
    Ok(all)
}

trait LeBytes {
    fn to_bytes_le(&self) -> [u8; 32];
}
impl LeBytes for Fp {
    fn to_bytes_le(&self) -> [u8; 32] {
        crate::hash::fp_to_le(self)
    }
}
