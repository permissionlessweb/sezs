//! Offline-first SEZs event runtime:
//! - Bitchat v2.0 packet codec, fragmentation, and Noise_XX_25519_ChaChaPoly_SHA256 DMs (`bitchat`)
//! - Modular MeshCore LoRa companion codec & framing (`meshcore`)
//! - Single lean Transport trait + BLE, MeshCore, and deterministic simulator (`transport`)
//! - Strictly typed Command router with exhaustive PrivacyClass enforcement (`router`)
//! - Offline-first SQLite WAL store with UNIQUE nullifiers & signed snapshots (`store`)
//! - Local-first advisory LLM routing sidecar with secret redaction & fail-closed fallback (`sidecar`)

#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::todo,
        clippy::unimplemented
    )
)]

pub mod bitchat;
pub mod frame;
pub mod http;
pub mod identity;
pub mod meshcore;
pub mod router;
pub mod sidecar;
pub mod store;
pub mod transport;

pub use frame::{
    accept_checkin, canonical_checkin, frame_context, CHECKIN_CONTEXT, PUBLIC_KEY_LEN,
    SIGNATURE_LEN,
};
pub use http::{spawn_runtime, RuntimeConfig, SpawnedRuntime, INTERACTION};
pub use identity::NodeIdentity;
