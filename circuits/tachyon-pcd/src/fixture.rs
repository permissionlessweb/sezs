//! Guest-tree fixture built with the production crate, and the reference
//! usher flow (seed → accept → merge → seal) used by tests and benches.

use crate::{
    hash::fp_from_pallas,
    steps::{
        Accept, App, Batch, BindConsent, Epoch, Genesis, GuestSeed, GuestTicket, Merge, PkHalves,
        QuadData, Seal, TicketWitness, DEPTH,
    },
    verifier::{check_epoch, FuseTree, PublishedBatch},
};
use ff::Field;
use pasta_curves::pallas::Base;
use ragu::{pasta::Pasta, Pcd, Result, WalletRank};
use sezs_ticket_v2::{
    commitment,
    encode::{domain_fp, event_id_fp, sku_fp},
    nullifier, os_rng, GuestTree,
};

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
        Self {
            tree,
            secrets,
            sku,
            event,
            domain,
        }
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
            // Circuit tests bind this fixed key. A real ticket derives its own
            // regular Bonsai key in `sezs-circuit-consent-bonsai`.
            bonsai_pk: [0x42; 40],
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
    let (lo, hi) = crate::hash::native::pk_halves(&w.bonsai_pk);
    let opened = app.seed(&mut rand::rng(), GuestSeed, w)?.0;
    let pk = PkHalves {
        lo: fp_from_pallas(&lo),
        hi: fp_from_pallas(&hi),
    };
    Ok(app
        .fuse(&mut rand::rng(), BindConsent, pk, opened, unit(app))?
        .0)
}

/// The usher's client-side check before it fuses a guest PCD: the header
/// must open the anchored root for this event, and the nullifier must be
/// fresh. (Proof validity is the other half: see SPEC.md §Usher checks.)
pub fn usher_accepts(t: &QuadData, event: Base, root: Base, seen: &[Base]) -> bool {
    t.0 == fp_from_pallas(&event)
        && t.1 == fp_from_pallas(&root)
        && !seen.iter().any(|n| fp_from_pallas(n) == t.2)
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
    Ok(app
        .seed(&mut rand::rng(), Genesis, fp_from_pallas(&event))?
        .0)
}

pub fn seal(app: &App, e: P<Epoch>, b: P<Batch>) -> Result<P<Epoch>> {
    Ok(app.fuse(&mut rand::rng(), Seal, (), e, b)?.0)
}

/// What the usher publishes for one batch of the first `n` holders.
pub fn published(list: &GuestList, n: usize) -> PublishedBatch {
    PublishedBatch {
        root: list.tree.root(),
        nullifiers: (0..n).map(|i| list.nullifier(i)).collect(),
        shape: FuseTree::balanced(n),
    }
}

pub const _DEPTH: usize = DEPTH;

/// One sealed epoch over real guest witnesses. The usher refuses a guest whose
/// header does not open `root` before fusing. Verification is Ragu's compressed
/// verifier plus the native header check (`check_epoch`).
pub struct Accumulated {
    pub guests: usize,
    pub compressed_bytes: usize,
    pub verified: bool,
    pub header_ok: bool,
}

pub fn accumulate_guests(
    event: Base,
    root: Base,
    witnesses: Vec<TicketWitness>,
    nullifiers: Vec<Base>,
) -> std::result::Result<Accumulated, String> {
    if witnesses.is_empty() || witnesses.len() != nullifiers.len() {
        return Err("accumulate_guests needs one nullifier per witness".into());
    }
    let app = crate::app().map_err(|e| e.to_string())?;
    let mut batches = Vec::with_capacity(witnesses.len());
    let mut seen: Vec<Base> = Vec::new();
    for (w, n) in witnesses.into_iter().zip(nullifiers.iter().copied()) {
        let g = seed(&app, w).map_err(|e| e.to_string())?;
        if !usher_accepts(g.data(), event, root, &seen) {
            return Err(
                "usher refused a guest header (root, event, or duplicate nullifier)".into(),
            );
        }
        // Austin: do not build Ragu decompress. Ushers verify the compressed
        // guest proof and accept only when that check passes. The event
        // runtime, which still holds the uncompressed PCD it just built,
        // then fuses. A remote hop that only has the compressed proof cannot
        // fuse, and this function does not pretend it can.
        let compressed_guest = app
            .compress(&g, &mut rand::rng())
            .map_err(|e| e.to_string())?;
        let guest_ok = app
            .verify_compressed(&compressed_guest)
            .map_err(|e| e.to_string())?;
        if !guest_ok {
            return Err("usher refused a compressed guest proof that did not verify".into());
        }
        seen.push(n);
        batches.push(accept(&app, g).map_err(|e| e.to_string())?);
    }
    let batch = merge_balanced(&app, batches).map_err(|e| e.to_string())?;
    let genesis = genesis(&app, event).map_err(|e| e.to_string())?;
    let epoch = seal(&app, genesis, batch).map_err(|e| e.to_string())?;
    let compressed = app
        .compress(&epoch, &mut rand::rng())
        .map_err(|e| e.to_string())?;
    let verified = app
        .verify_compressed(&compressed)
        .map_err(|e| e.to_string())?;
    let published = PublishedBatch {
        root,
        nullifiers,
        shape: FuseTree::balanced(seen.len()),
    };
    let header_ok = check_epoch(compressed.data(), event, &[published], &[root], |_| false).is_ok();
    let compressed_bytes = compressed
        .proof()
        .to_bytes()
        .map_err(|e| e.to_string())?
        .len();
    Ok(Accumulated {
        guests: seen.len(),
        compressed_bytes,
        verified,
        header_ok,
    })
}
