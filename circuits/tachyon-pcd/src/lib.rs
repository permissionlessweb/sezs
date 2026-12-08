//! Track A: Tachyon-style proof-carrying data for door admission.
//!
//! See `SPEC.md`. Each admitted guest is a Ragu PCD seed. The event runtime
//! fuses. `fuse` does not check satisfiability: `compress` / `verify_compressed`
//! are what reject an invalid child. `accumulate_guests` returns `Err` on the
//! first refusal and publishes no epoch. A compressed proof cannot be fused.
//!
//! The tree hash is the production one: Orchard `P128Pow5T3` Poseidon with
//! halo2's `ConstantLength<L>` sponge, run through Ragu's generic Poseidon
//! permutation with Orchard's constants. Ragu's own default instance is
//! t = 5, rate 4, which would NOT open sezs-0001 roots.

pub mod hash;
pub mod steps;
pub mod verifier;

pub use hash::{fp_from_pallas, orchard_params, OrchardPoseidon};
pub use steps::*;

pub mod fixture;
