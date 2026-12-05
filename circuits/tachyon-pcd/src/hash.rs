//! Orchard P128Pow5T3 over Ragu's Fp, and the ConstantLength sponge.

use ragu::{
    drivers::Driver,
    pasta::Fp,
    primitives::{
        poseidon::{Sponge, SpongeState},
        vec::FixedVec,
        Element,
    },
    PoseidonPermutation, Result,
};
use std::sync::OnceLock;

/// halo2's P128Pow5T3 constants (t = 3, rate 2, 8 full + 56 partial rounds,
/// alpha 5), converted from the zakura `halo2_poseidon` crate that
/// sezs-ticket-v2 builds with.
pub struct OrchardPoseidon {
    rc: Vec<[Fp; 3]>,
    mds: Vec<[Fp; 3]>,
}

impl PoseidonPermutation<Fp> for OrchardPoseidon {
    type Row = [Fp; 3];
    const T: usize = 3;
    const RATE: usize = 2;
    const FULL_ROUNDS: usize = 8;
    const PARTIAL_ROUNDS: usize = 56;
    const ALPHA: u32 = 5;

    fn round_constants(&self) -> &[Self::Row] {
        &self.rc
    }

    fn mds_matrix(&self) -> &[Self::Row] {
        &self.mds
    }
}

/// Convert a zakura `pallas::Base` into Ragu's `Fp` through the canonical
/// 32-byte little-endian encoding.
pub fn fp_from_pallas(x: &pasta_curves::pallas::Base) -> Fp {
    use ff::PrimeField;
    let repr = x.to_repr();
    fp_from_le(&repr)
}

pub fn fp_from_le(b: &[u8; 32]) -> Fp {
    use ragu::udon::field::Field as _;
    Option::<Fp>::from(Fp::from_bytes(*b)).expect("canonical field element")
}

pub fn fp_to_le(x: &Fp) -> [u8; 32] {
    use ragu::udon::field::Field as _;
    let r = x.to_bytes();
    let mut out = [0u8; 32];
    out.copy_from_slice(r.as_ref());
    out
}

pub fn orchard_params() -> &'static OrchardPoseidon {
    static P: OnceLock<OrchardPoseidon> = OnceLock::new();
    P.get_or_init(|| {
        use halo2_poseidon::{P128Pow5T3, Spec};
        let (rc, mds, _) = <P128Pow5T3 as Spec<pasta_curves::pallas::Base, 3, 2>>::constants();
        let row = |r: &[pasta_curves::pallas::Base; 3]| [fp_from_pallas(&r[0]), fp_from_pallas(&r[1]), fp_from_pallas(&r[2])];
        OrchardPoseidon { rc: rc.iter().map(row).collect(), mds: mds.iter().map(row).collect() }
    })
}

/// In-circuit `Poseidon<P128Pow5T3, ConstantLength<L>>` of `inputs`
/// (L = inputs.len()): capacity element `L << 64`, rate 2, zero padding,
/// output = state[0]. Bit-for-bit the hash sezs-0001 specifies.
pub fn hash<'dr, D: Driver<'dr, F = Fp>>(dr: &mut D, inputs: &[Element<'dr, D>]) -> Result<Element<'dr, D>> {
    let params = orchard_params();
    let cap = Element::constant(dr, Fp::from((inputs.len() as u64) << 32) * Fp::from(1u64 << 32));
    let state = SpongeState::from_elements(FixedVec::new(vec![Element::zero(dr), Element::zero(dr), cap])?);
    let mut s = Sponge::resume(state, params);
    for x in inputs {
        s.absorb(dr, x)?;
    }
    s.squeeze(dr)
}

/// Domain tags for the accumulator hashes (first absorbed element), so an
/// accumulator digest can never be read as a nullifier or a tree node.
pub mod tag {
    pub const LEAF: u64 = 0x5345_5a53_4143_0001; // "SEZSAC" 1
    pub const MERGE: u64 = 0x5345_5a53_4143_0002;
    pub const GENESIS: u64 = 0x5345_5a53_4143_0003;
    pub const ANCHOR: u64 = 0x5345_5a53_4143_0004;
    pub const EPOCH_ACC: u64 = 0x5345_5a53_4143_0005;
    pub const CONSENT: u64 = 0x5345_5a53_4143_0006;
}

/// Native counterparts, computed with the production halo2 Poseidon.
pub mod native {
    use pasta_curves::pallas::Base;
    pub use sezs_ticket_v2::{commitment, nullifier, p2, p3};

    pub fn t(x: u64) -> Base {
        Base::from(x)
    }
    pub fn leaf_acc(n: Base) -> Base {
        p2(t(super::tag::LEAF), n)
    }
    pub fn merge_acc(l: Base, r: Base) -> Base {
        p3(t(super::tag::MERGE), l, r)
    }
    pub fn genesis(event: Base) -> Base {
        p2(t(super::tag::GENESIS), event)
    }
    pub fn anchor(prev: Base, root: Base) -> Base {
        p3(t(super::tag::ANCHOR), prev, root)
    }
    pub fn epoch_acc(prev: Base, batch: Base) -> Base {
        p3(t(super::tag::EPOCH_ACC), prev, batch)
    }
    pub fn consent(secret: Base, domain: Base) -> Base {
        p3(t(super::tag::CONSENT), secret, domain)
    }
}
