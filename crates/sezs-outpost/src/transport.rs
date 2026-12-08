//! Door transport. The live radio is [`crate::gatt::GattCentral`].
//! [`InMemoryTestTransport`] injects devices for unit tests. The desk
//! binary does not fall back to it when the radio is unavailable.
use serde_json::Value;
use std::collections::{HashMap, VecDeque};

use crate::gatt::GattCentral;

#[derive(Debug, Clone)]
pub struct PublicDevice {
    pub id: String,
    pub label: String,
    pub public_hex: Option<String>,
    pub noise_hex: Option<String>,
    pub status: String,
    pub last_seen: i64,
}

impl PublicDevice {
    pub fn to_json(&self) -> Value {
        serde_json::json!({
            "id": self.id,
            "label": self.label,
            "publicHex": self.public_hex,
            "noiseHex": self.noise_hex,
            "status": self.status,
            "lastSeen": self.last_seen,
        })
    }
}

/// Radio operations the desk can call. Test injection is not part of this
/// trait. A GATT central and the in-memory test double both implement it.
/// Reassembled scan batches go to [`crate::batch::Desk`] via
/// [`crate::batch::ScanIngress`], not here.
pub trait Transport: Send {
    fn kind(&self) -> &'static str;
    fn blocked_reason(&self) -> Option<String>;
    fn devices(&self) -> Vec<PublicDevice>;
    fn connect(&mut self, id: &str) -> Result<PublicDevice, &'static str>;
    fn disconnect(&mut self, id: &str) -> Result<(), &'static str>;
    fn next(&mut self, id: &str) -> Option<Value>;
}

/// In-memory devices for unit tests. This is not a Bluetooth session.
#[derive(Default)]
pub struct InMemoryTestTransport {
    devices: HashMap<String, PublicDevice>,
    queues: HashMap<String, VecDeque<Value>>,
}

impl InMemoryTestTransport {
    pub fn new() -> Self {
        Self::default()
    }

    fn now() -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0)
    }

    pub fn simulate(
        &mut self,
        id: String,
        label: String,
        public_hex: Option<String>,
        noise_hex: Option<String>,
    ) -> PublicDevice {
        let d = PublicDevice {
            id: id.clone(),
            label,
            public_hex,
            noise_hex,
            status: "disconnected".into(),
            last_seen: 0,
        };
        self.devices.insert(id.clone(), d.clone());
        self.queues.entry(id).or_default();
        d
    }

    pub fn ingest(
        &mut self,
        id: Option<&str>,
        frame: Value,
        public_hex: Option<String>,
        noise_hex: Option<String>,
    ) -> Result<(), &'static str> {
        let qid = if let Some(id) = id {
            if !self.devices.contains_key(id) {
                self.devices.insert(
                    id.to_string(),
                    PublicDevice {
                        id: id.to_string(),
                        label: id.to_string(),
                        public_hex,
                        noise_hex,
                        status: "connected".into(),
                        last_seen: 0,
                    },
                );
                self.queues.entry(id.to_string()).or_default();
            }
            id.to_string()
        } else {
            self.devices.keys().next().cloned().ok_or("no_device")?
        };
        let d = self.devices.get_mut(&qid).ok_or("no_device")?;
        d.last_seen = Self::now();
        d.status = "connected".into();
        self.queues.entry(qid).or_default().push_back(frame);
        Ok(())
    }
}

impl Transport for InMemoryTestTransport {
    fn kind(&self) -> &'static str {
        "in-memory-test"
    }

    fn blocked_reason(&self) -> Option<String> {
        None
    }

    fn devices(&self) -> Vec<PublicDevice> {
        let mut v: Vec<_> = self.devices.values().cloned().collect();
        v.sort_by(|a, b| a.id.cmp(&b.id));
        v
    }

    fn connect(&mut self, id: &str) -> Result<PublicDevice, &'static str> {
        let d = self.devices.get_mut(id).ok_or("unknown_device")?;
        d.status = "connected".into();
        d.last_seen = Self::now();
        Ok(d.clone())
    }

    fn disconnect(&mut self, id: &str) -> Result<(), &'static str> {
        if let Some(d) = self.devices.get_mut(id) {
            d.status = "disconnected".into();
        }
        Ok(())
    }

    fn next(&mut self, id: &str) -> Option<Value> {
        self.queues.get_mut(id).and_then(|q| q.pop_front())
    }
}

/// Which transport the HTTP desk is holding.
pub enum DoorTransport {
    InMemoryTest(InMemoryTestTransport),
    Gatt(GattCentral),
}

impl DoorTransport {
    pub fn in_memory() -> Self {
        Self::InMemoryTest(InMemoryTestTransport::new())
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Self::InMemoryTest(t) => t.kind(),
            Self::Gatt(t) => t.kind(),
        }
    }

    pub fn blocked_reason(&self) -> Option<String> {
        match self {
            Self::InMemoryTest(t) => t.blocked_reason(),
            Self::Gatt(t) => t.blocked_reason(),
        }
    }

    pub fn adapters(&self) -> Vec<String> {
        match self {
            Self::InMemoryTest(_) => Vec::new(),
            Self::Gatt(t) => t.adapters(),
        }
    }

    pub fn devices(&self) -> Vec<PublicDevice> {
        match self {
            Self::InMemoryTest(t) => t.devices(),
            Self::Gatt(t) => t.devices(),
        }
    }

    pub fn connect(&mut self, id: &str) -> Result<PublicDevice, &'static str> {
        match self {
            Self::InMemoryTest(t) => t.connect(id),
            Self::Gatt(t) => t.connect(id),
        }
    }

    pub fn disconnect(&mut self, id: &str) -> Result<(), &'static str> {
        match self {
            Self::InMemoryTest(t) => t.disconnect(id),
            Self::Gatt(t) => t.disconnect(id),
        }
    }

    pub fn next(&mut self, id: &str) -> Option<Value> {
        match self {
            Self::InMemoryTest(t) => t.next(id),
            Self::Gatt(t) => t.next(id),
        }
    }

    /// Unit-test injection. The GATT central refuses this.
    pub fn simulate(
        &mut self,
        id: String,
        label: String,
        public_hex: Option<String>,
        noise_hex: Option<String>,
    ) -> Result<PublicDevice, &'static str> {
        match self {
            Self::InMemoryTest(t) => Ok(t.simulate(id, label, public_hex, noise_hex)),
            Self::Gatt(_) => Err("test_transport_only"),
        }
    }

    /// Unit-test injection. The GATT central refuses this.
    pub fn ingest(
        &mut self,
        id: Option<&str>,
        frame: Value,
        public_hex: Option<String>,
        noise_hex: Option<String>,
    ) -> Result<(), &'static str> {
        match self {
            Self::InMemoryTest(t) => t.ingest(id, frame, public_hex, noise_hex),
            Self::Gatt(_) => Err("test_transport_only"),
        }
    }
}
