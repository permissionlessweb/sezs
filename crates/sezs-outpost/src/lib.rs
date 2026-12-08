//! Bluetooth outpost (sezs-0020 messages, sezs-0021 HTTP).
//!
//! Loopback HTTP. The radio is a GATT central behind `Transport`
//! (`--features gatt`, btleplug). `InMemoryTestTransport` is for unit
//! tests. A missing adapter stays `radio_blocked` and does not invent
//! devices. Replaces `apps/sezs/dev/ble-helper`.

pub mod batch;
pub mod gatt;
#[cfg(feature = "gatt")]
pub mod gatt_session;
pub mod http;
pub mod messages;
pub mod store;
pub mod transport;
pub mod verify;

pub use gatt::{probe_adapters, GattCentral, TICKET_CHARACTERISTIC_UUID, ZCINTI_SERVICE_UUID};
pub use http::{spawn_outpost_http, OutpostConfig, SpawnedOutpost};
pub use messages::{
    decode_consume_device, decode_frame, decode_grant, decode_usher_reg, encode_consume_device,
    encode_frame, encode_grant, encode_usher_reg, event_tag_hex, is_terp_addr, verify_frame_sig,
    CAP_SCAN_TICKET, CONSUME_DEVICE_DOMAIN, FRAME_DOMAIN, GRANT_DOMAIN, USHER_REG_DOMAIN,
};
pub use store::GrantStore;
pub use batch::{
    Admit, Desk, Fail, Ingress, Scan, ScanBody, ScanIngress, PROOF_BATCH_LEN, PROOF_LEN,
    SCAN_CONTEXT, SECRET_BATCH_LEN,
};
pub use transport::{DoorTransport, InMemoryTestTransport, PublicDevice, Transport};
pub use verify::{verify_device_chain, BleError, OpenRoles, RoleChecks};
