//! GATT central for the usher phone's existing zcinti service.
//!
//! UUIDs are the ones in zigner `docs/sezs-usher-ble-camera.md`:
//! service `e7c8a1b0-4f3e-4c2a-9b6d-6b6d73000001`, TICKET characteristic
//! `…000008`. Notifications on that characteristic are Noise-sealed
//! ticket frames. This module does not decrypt them and does not treat
//! ciphertext as a `SEZS-TICKET-FRAME-V1` text.
//!
//! A scan or a connection runs only when the operator sets
//! `SEZS_OUTPOST_SCAN=1` and, for a connection, `SEZS_OUTPOST_CONNECT`.
//! An automated run leaves both unset. A missing adapter is
//! `radio_blocked`, not an in-memory device.
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use crate::transport::{PublicDevice, Transport};

/// zcinti GATT service. `KmsGattServer.kt`.
pub const ZCINTI_SERVICE_UUID: &str = "e7c8a1b0-4f3e-4c2a-9b6d-6b6d73000001";
/// TICKET characteristic. Notify is phone to desk. Write is desk to phone.
pub const TICKET_CHARACTERISTIC_UUID: &str = "e7c8a1b0-4f3e-4c2a-9b6d-6b6d73000008";

pub enum TicketNotify {
    /// UTF-8 text that already starts with the clear ticket frame.
    /// Live phone notifications are sealed, so this branch is for a
    /// peripheral that sent the canonical text.
    ClearFrame { text: String },
    /// Not a clear frame. The bytes stay off the desk JSON.
    Sealed { len: usize },
}

pub fn classify_ticket_notify(bytes: &[u8]) -> TicketNotify {
    if let Ok(text) = std::str::from_utf8(bytes) {
        if text.starts_with("SEZS-TICKET-FRAME-V1\n")
            && !text.contains('\r')
            && !text.ends_with('\n')
        {
            return TicketNotify::ClearFrame {
                text: text.to_string(),
            };
        }
    }
    TicketNotify::Sealed { len: bytes.len() }
}

pub fn ticket_frame_json(bytes: &[u8]) -> Value {
    match classify_ticket_notify(bytes) {
        TicketNotify::ClearFrame { text } => json!({
            "kind": "ticket-frame",
            "characteristic": TICKET_CHARACTERISTIC_UUID,
            "text": text,
        }),
        TicketNotify::Sealed { len } => json!({
            "kind": "sealed",
            "characteristic": TICKET_CHARACTERISTIC_UUID,
            "bytes": len,
        }),
    }
}

struct GattInner {
    probe_error: Option<String>,
    scan_armed: bool,
    /// Peripheral id the operator named in `SEZS_OUTPOST_CONNECT`.
    /// Discovery does not connect to any other id.
    connect_allow: Option<String>,
    adapters: Vec<String>,
    connect_id: Option<String>,
    devices: HashMap<String, PublicDevice>,
    queues: HashMap<String, VecDeque<Value>>,
}

/// Handle shared by the HTTP desk and, when a scan is armed, the
/// btleplug session task.
#[derive(Clone)]
pub struct GattCentral {
    inner: Arc<Mutex<GattInner>>,
}

impl GattCentral {
    pub fn blocked(reason: impl Into<String>) -> Self {
        Self {
            inner: Arc::new(Mutex::new(GattInner {
                probe_error: Some(reason.into()),
                scan_armed: false,
                connect_allow: None,
                adapters: Vec::new(),
                connect_id: None,
                devices: HashMap::new(),
                queues: HashMap::new(),
            })),
        }
    }

    /// Adapters answered the probe. `scan_armed` is true only when the
    /// operator set `SEZS_OUTPOST_SCAN=1`. `connect_allow` is
    /// `SEZS_OUTPOST_CONNECT`. The session connects to that id only.
    pub fn ready(adapters: Vec<String>, scan_armed: bool, connect_allow: Option<String>) -> Self {
        Self {
            inner: Arc::new(Mutex::new(GattInner {
                probe_error: None,
                scan_armed,
                connect_allow,
                adapters,
                connect_id: None,
                devices: HashMap::new(),
                queues: HashMap::new(),
            })),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, GattInner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn adapters(&self) -> Vec<String> {
        self.lock().adapters.clone()
    }

    pub fn scan_armed(&self) -> bool {
        let g = self.lock();
        g.probe_error.is_none() && g.scan_armed
    }

    /// Peripheral id the session should connect. Empty when the desk
    /// has not asked, or when the operator did not set a connect id.
    pub fn connect_request(&self) -> Option<String> {
        self.lock().connect_id.clone()
    }

    pub fn note_discovered(&self, id: &str, label: &str) {
        let mut g = self.lock();
        g.devices
            .entry(id.to_string())
            .or_insert_with(|| PublicDevice {
                id: id.to_string(),
                label: label.to_string(),
                public_hex: None,
                noise_hex: None,
                status: "discovered".into(),
                last_seen: now(),
            });
    }

    pub fn note_connected(&self, id: &str) {
        if let Some(d) = self.lock().devices.get_mut(id) {
            d.status = "connected".into();
            d.last_seen = now();
        }
    }

    pub fn push_notify(&self, id: &str, bytes: &[u8]) {
        let frame = ticket_frame_json(bytes);
        let mut g = self.lock();
        g.queues.entry(id.to_string()).or_default().push_back(frame);
    }
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

impl Transport for GattCentral {
    fn kind(&self) -> &'static str {
        "gatt"
    }

    fn blocked_reason(&self) -> Option<String> {
        let g = self.lock();
        if let Some(err) = &g.probe_error {
            return Some(err.clone());
        }
        if !g.scan_armed {
            return Some(
                "bluetooth adapter probe succeeded; scan is off. Set SEZS_OUTPOST_SCAN=1 to discover the zcinti service. Automated runs do not set it, and this process does not connect to a Zigner on its own.".into(),
            );
        }
        if g.connect_allow.is_none() {
            return Some(
                "scan is armed and SEZS_OUTPOST_CONNECT is unset, so this process can discover the zcinti service and does not connect.".into(),
            );
        }
        None
    }

    fn devices(&self) -> Vec<PublicDevice> {
        let mut v: Vec<_> = self.lock().devices.values().cloned().collect();
        v.sort_by(|a, b| a.id.cmp(&b.id));
        v
    }

    fn connect(&mut self, id: &str) -> Result<PublicDevice, &'static str> {
        let mut g = self.lock();
        if g.probe_error.is_some() || !g.scan_armed || g.connect_allow.as_deref() != Some(id) {
            return Err("radio_blocked");
        }
        let cloned = {
            let d = g.devices.get_mut(id).ok_or("unknown_device")?;
            d.status = "connecting".into();
            d.last_seen = now();
            d.clone()
        };
        g.connect_id = Some(id.to_string());
        Ok(cloned)
    }

    fn disconnect(&mut self, id: &str) -> Result<(), &'static str> {
        let mut g = self.lock();
        if g.probe_error.is_some() {
            return Err("radio_blocked");
        }
        if let Some(d) = g.devices.get_mut(id) {
            d.status = "disconnected".into();
        }
        if g.connect_id.as_deref() == Some(id) {
            g.connect_id = None;
        }
        Ok(())
    }

    fn next(&mut self, id: &str) -> Option<Value> {
        self.lock().queues.get_mut(id).and_then(|q| q.pop_front())
    }
}

/// List adapter names. Does not scan and does not connect.
pub async fn probe_adapters() -> Result<Vec<String>, String> {
    #[cfg(feature = "gatt")]
    {
        crate::gatt_session::probe_adapters().await
    }
    #[cfg(not(feature = "gatt"))]
    {
        let _ = ();
        Err("btleplug gatt feature is not compiled".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uuids_are_the_documented_zcinti_ticket_pair() {
        assert_eq!(ZCINTI_SERVICE_UUID, "e7c8a1b0-4f3e-4c2a-9b6d-6b6d73000001");
        assert_eq!(
            TICKET_CHARACTERISTIC_UUID,
            "e7c8a1b0-4f3e-4c2a-9b6d-6b6d73000008"
        );
        assert!(TICKET_CHARACTERISTIC_UUID.starts_with("e7c8a1b0-4f3e-4c2a-9b6d-6b6d73"));
    }

    #[test]
    fn sealed_bytes_are_not_a_clear_ticket_frame() {
        let sealed = [0u8, 1, 2, 3, 255];
        match classify_ticket_notify(&sealed) {
            TicketNotify::Sealed { len } => assert_eq!(len, 5),
            TicketNotify::ClearFrame { .. } => panic!("ciphertext classified as a frame"),
        }
        let text = b"SEZS-TICKET-FRAME-V1\nevent: e2e-night\npayload: sezs3qq";
        match classify_ticket_notify(text) {
            TicketNotify::ClearFrame { text } => {
                assert!(text.starts_with("SEZS-TICKET-FRAME-V1\n"));
            }
            TicketNotify::Sealed { .. } => panic!("canonical text was treated as sealed"),
        }
        let body = ticket_frame_json(&sealed);
        assert_eq!(body["kind"], "sealed");
        assert!(body.get("text").is_none());
    }

    #[test]
    fn scan_off_refuses_connect_even_when_an_adapter_name_is_known() {
        let mut g = GattCentral::ready(vec!["BCM_4387".into()], false, None);
        assert_eq!(g.connect("phone").unwrap_err(), "radio_blocked");
        let reason = g.blocked_reason().unwrap();
        assert!(reason.contains("scan is off"));
        assert!(g.devices().is_empty());
    }

    #[test]
    fn a_discovered_peripheral_can_be_selected_only_after_scan_is_armed() {
        let mut g = GattCentral::ready(vec!["BCM_4387".into()], true, Some("aa:bb".into()));
        assert!(g.blocked_reason().is_none());
        g.note_discovered("aa:bb", "usher");
        g.note_discovered("cc:dd", "other");
        assert_eq!(g.connect("cc:dd").unwrap_err(), "radio_blocked");
        let d = g.connect("aa:bb").unwrap();
        assert_eq!(d.status, "connecting");
        assert_eq!(g.connect_request().as_deref(), Some("aa:bb"));
        g.push_notify("aa:bb", b"not a frame");
        let frame = g.next("aa:bb").unwrap();
        assert_eq!(frame["kind"], "sealed");
        assert_eq!(frame["bytes"], 11);
    }
}
