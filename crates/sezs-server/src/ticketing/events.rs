//! Several events on one sezs-server (B5).
//!
//! `SEZS_EVENT_IDS=sezs-chicago,sezs-baltimore` runs one guest tree per event,
//! each with its own state directory `<SEZS_STATE_DIR>/events/<id>/`, behind
//! the one API and one payment watcher. A commitment binds its event id, so
//! a payment report finds its event by commitment. Unset, the server runs one
//! event (`SEZS_EVENT_ID`, default `speakez-sessions`) in `SEZS_STATE_DIR`
//! exactly as before.

use super::payments::PaymentPolicy;
use super::v2::{TicketV2, DEFAULT_EVENT};
use std::path::Path;
use std::sync::Arc;

pub struct TicketSet {
    events: Vec<Arc<TicketV2>>,
}

fn valid_event_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

impl TicketSet {
    pub fn single(t: TicketV2) -> Self {
        Self {
            events: vec![Arc::new(t)],
        }
    }

    pub fn new(events: Vec<TicketV2>) -> anyhow::Result<Self> {
        anyhow::ensure!(!events.is_empty(), "no events");
        let mut seen = std::collections::HashSet::new();
        for t in &events {
            let id = t.event_id();
            anyhow::ensure!(valid_event_id(&id), "bad event id {id:?}");
            anyhow::ensure!(seen.insert(id.clone()), "duplicate event id {id}");
        }
        Ok(Self {
            events: events.into_iter().map(Arc::new).collect(),
        })
    }

    pub fn from_env(state_dir: &Path, policy: Arc<PaymentPolicy>) -> anyhow::Result<Self> {
        let ids: Vec<String> = std::env::var("SEZS_EVENT_IDS")
            .unwrap_or_default()
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        if ids.is_empty() {
            let id = std::env::var("SEZS_EVENT_ID").unwrap_or_else(|_| DEFAULT_EVENT.into());
            return Ok(Self::single(TicketV2::with_policy(
                &id,
                Some(state_dir.to_path_buf()),
                policy,
            )));
        }
        let mut events = Vec::new();
        for id in &ids {
            anyhow::ensure!(valid_event_id(id), "bad event id {id:?} in SEZS_EVENT_IDS");
            let dir = state_dir.join("events").join(id);
            std::fs::create_dir_all(&dir)?;
            events.push(TicketV2::with_policy(id, Some(dir), policy.clone()));
        }
        Self::new(events)
    }

    pub fn is_multi(&self) -> bool {
        self.events.len() > 1
    }

    pub fn default_event(&self) -> Arc<TicketV2> {
        self.events[0].clone()
    }

    pub fn ids(&self) -> Vec<String> {
        self.events.iter().map(|t| t.event_id()).collect()
    }

    pub fn by_event(&self, id: &str) -> Option<Arc<TicketV2>> {
        self.events.iter().find(|t| t.event_id() == id).cloned()
    }

    pub fn by_commitment(&self, c: &str) -> Option<Arc<TicketV2>> {
        self.events
            .iter()
            .find(|t| t.invoice_by_commitment(c).is_some())
            .cloned()
    }

    pub fn by_invoice(&self, id: &str) -> Option<Arc<TicketV2>> {
        self.events.iter().find(|t| t.invoice_by_id(id).is_some()).cloned()
    }
}
