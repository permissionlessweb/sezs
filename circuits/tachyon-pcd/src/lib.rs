//! Track A: Tachyon-style proof-carrying data for door admission.
//!
//! See `SPEC.md`. In short: each admitted guest is a Ragu PCD seed proving
//! a valid ticket against the production guest root; the usher fuses
//! admissions into one batch PCD whose header commits to every nullifier;
//! epochs seal batches into an anchor chain. A fuse cannot be proved over an
//! invalid child, so an usher that checks each child before fusing (client
//! side) always holds a valid accumulator.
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
