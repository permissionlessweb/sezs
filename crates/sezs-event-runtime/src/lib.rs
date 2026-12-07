//! Event runtime skeleton (SZ-22).
//!
//! The process has its own ed25519 node id and a loopback HTTP socket
//! for the native app. It frames an usher check-in the way zigner
//! `verify` does and records that chain submission is blocked. It does
//! not speak Bluetooth, does not call `zpq_verify`, and does not run
//! the FROST payout runtime.

pub mod frame;
pub mod http;
pub mod identity;

pub use frame::{
    accept_checkin, canonical_checkin, frame_context, CHECKIN_CONTEXT, PUBLIC_KEY_LEN,
    SIGNATURE_LEN,
};
pub use http::{spawn_runtime, RuntimeConfig, SpawnedRuntime, INTERACTION};
pub use identity::NodeIdentity;
