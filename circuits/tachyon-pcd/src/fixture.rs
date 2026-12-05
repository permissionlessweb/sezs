//! Guest-tree fixture built with the production crate, and the reference
//! usher flow (seed → accept → merge → seal) used by tests and benches.

use crate::{
    hash::fp_from_pallas,
    steps::{Accept, App, Batch, Epoch, Genesis, GuestSeed, GuestTicket, Merge, QuadData, Seal, TicketWitness, DEPTH},
    verifier::{FuseTree, PublishedBatch},
};
use ff::Field;
use pasta_curves::pallas::Base;
use ragu::{pasta::Pasta, Pcd, Result, WalletRank};
use sezs_ticket_v2::{commitment, encode::{domain_fp, event_id_fp, sku_fp}, nullifier, os_rng, GuestTree};

pub type P<H> = Pcd<Pasta, WalletRank, H>;

/// A paid guest list with `holders` known secrets at the front.
pub struct GuestList {
    pub tree: GuestTree,
    pub secrets: Vec<Base>,
    pub sku: Base,
    pub event: Base,
    pub domain: Base,
}

impl GuestList {
    pub fn new(holders: usize, others: usize) -> Self {
        let mut rng = os_rng();
        let event = event_id_fp("speakez-sessions").unwrap();
        let domain = domain_fp("http://127.0.0.1:3051");
        let sku = sku_fp("ga").unwrap();
        let secrets: Vec<Base> = (0..holders).map(|_| Base::random(&mut rng)).collect();
        let mut tree = GuestTree::new();
        for s in &secrets {
            tree.append(commitment(*s, sku, event)).unwrap();
        }
        for _ in 0..others {
            tree.append(Base::random(&mut rng)).unwrap();
        }
        Self { tree, secrets, sku, event, domain }
    }

    pub fn witness(&self, i: usize) -> TicketWitness {
        let path = self.tree.path(i).unwrap();
        TicketWitness {
            secret: fp_from_pallas(&self.secrets[i]),
            sku: fp_from_pallas(&self.sku),
            event: fp_from_pallas(&self.event),
            domain: fp_from_pallas(&self.domain),
            siblings: core::array::from_fn(|l| fp_from_pallas(&path.siblings[l])),
            bits: path.bits,
        }
    }

    pub fn nullifier(&self, i: usize) -> Base {
        nullifier(self.secrets[i], self.event)
    }
}

pub fn unit(app: &App) -> P<()> {
    app.bootstrap_proof().clone().carry(())
}

pub fn seed(app: &App, w: TicketWitness) -> Result<P<GuestTicket>> {
    Ok(app.seed(&mut rand::rng(), GuestSeed, w)?.0)
}

/// The usher's client-side check before it fuses a guest PCD: the header
/// must open the anchored root for this event, and the nullifier must be
/// fresh. (Proof validity is the other half: see SPEC.md §Usher checks.)
pub fn usher_accepts(t: &QuadData, event: Base, root: Base, seen: &[Base]) -> bool {
    t.0 == fp_from_pallas(&event) && t.1 == fp_from_pallas(&root) && !seen.iter().any(|n| fp_from_pallas(n) == t.2)
}

pub fn accept(app: &App, g: P<GuestTicket>) -> Result<P<Batch>> {
    Ok(app.fuse(&mut rand::rng(), Accept, (), g, unit(app))?.0)
}

pub fn merge(app: &App, l: P<Batch>, r: P<Batch>) -> Result<P<Batch>> {
    Ok(app.fuse(&mut rand::rng(), Merge, (), l, r)?.0)
}

/// Merge along a balanced tree (the shape `FuseTree::balanced` publishes).
pub fn merge_balanced(app: &App, mut v: Vec<P<Batch>>) -> Result<P<Batch>> {
    assert!(!v.is_empty());
    if v.len() == 1 {
        return Ok(v.pop().unwrap());
    }
    let k = v.len().div_ceil(2);
    let r = v.split_off(k);
    let l = merge_balanced(app, v)?;
    let r = merge_balanced(app, r)?;
    merge(app, l, r)
}

pub fn genesis(app: &App, event: Base) -> Result<P<Epoch>> {
    Ok(app.seed(&mut rand::rng(), Genesis, fp_from_pallas(&event))?.0)
}

pub fn seal(app: &App, e: P<Epoch>, b: P<Batch>) -> Result<P<Epoch>> {
    Ok(app.fuse(&mut rand::rng(), Seal, (), e, b)?.0)
}

/// What the usher publishes for one batch of the first `n` holders.
pub fn published(list: &GuestList, n: usize) -> PublishedBatch {
    PublishedBatch { root: list.tree.root(), nullifiers: (0..n).map(|i| list.nullifier(i)).collect(), shape: FuseTree::balanced(n) }
}

pub const _DEPTH: usize = DEPTH;
