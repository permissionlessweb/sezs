//! Offline-first SQLite store (WAL mode):
//! - UNIQUE(event_id, nullifier_hex) prevents local double-admit when completely offline.
//! - Ed25519 signed event snapshots atomically hydrate event metadata, Merkle roots, and usher roles.
//! - Idempotent store-and-forward sync queue buffers intents until uplink returns.

use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::path::Path;
use thiserror::Error;

pub const SNAPSHOT_DOMAIN: &str = "SEZS-SNAPSHOT-V1";

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("invalid nullifier hex (expected 64 hex chars / 32 bytes)")]
    InvalidNullifier,
    #[error("invalid merkle root hex (expected 64 hex chars / 32 bytes)")]
    InvalidMerkleRoot,
    #[error("invalid snapshot signature")]
    InvalidSnapshotSignature,
    #[error("ticket nullifier already admitted for event {event_id}")]
    DuplicateNullifier { event_id: String },
    #[error("unknown event {0}")]
    UnknownEvent(String),
    #[error("invalid role string: {0}")]
    InvalidRole(String),
}

/// Parse-don't-validate 32-byte ticket nullifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Nullifier([u8; 32]);

impl Nullifier {
    pub const fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    pub fn from_hex(s: &str) -> Result<Self, StoreError> {
        let raw = hex::decode(s.trim()).map_err(|_| StoreError::InvalidNullifier)?;
        let arr: [u8; 32] = raw.try_into().map_err(|_| StoreError::InvalidNullifier)?;
        Ok(Self(arr))
    }

    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    pub fn to_hex(&self) -> String {
        hex::encode(self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Guest,
    Usher,
    Admin,
}

impl Role {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Guest => "guest",
            Self::Usher => "usher",
            Self::Admin => "admin",
        }
    }

    pub fn parse(s: &str) -> Result<Self, StoreError> {
        match s {
            "guest" => Ok(Self::Guest),
            "usher" => Ok(Self::Usher),
            "admin" => Ok(Self::Admin),
            other => Err(StoreError::InvalidRole(other.to_string())),
        }
    }

    pub const fn can_admit_door(self) -> bool {
        matches!(self, Self::Usher | Self::Admin)
    }

    pub const fn is_admin(self) -> bool {
        matches!(self, Self::Admin)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoleAssignment {
    pub peer_id: String,
    pub role: Role,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedEventSnapshot {
    pub event_id: String,
    pub title: String,
    pub merkle_root_hex: String,
    pub roles: Vec<RoleAssignment>,
    pub updated_at_ms: u64,
    pub signature_hex: String,
}

impl SignedEventSnapshot {
    pub fn canonical_bytes(&self) -> Vec<u8> {
        let mut lines = vec![
            SNAPSHOT_DOMAIN.to_string(),
            format!("event:{}", self.event_id),
            format!("title:{}", self.title),
            format!("root:{}", self.merkle_root_hex),
            format!("updated:{}", self.updated_at_ms),
        ];
        let mut sorted_roles = self.roles.clone();
        sorted_roles.sort_by(|a, b| a.peer_id.cmp(&b.peer_id));
        for r in sorted_roles {
            lines.push(format!("role:{}:{}", r.peer_id, r.role.as_str()));
        }
        lines.join("\n").into_bytes()
    }

    pub fn sign(
        event_id: impl Into<String>,
        title: impl Into<String>,
        merkle_root_hex: impl Into<String>,
        roles: Vec<RoleAssignment>,
        updated_at_ms: u64,
        signing_key: &SigningKey,
    ) -> Self {
        let mut snap = Self {
            event_id: event_id.into(),
            title: title.into(),
            merkle_root_hex: merkle_root_hex.into(),
            roles,
            updated_at_ms,
            signature_hex: String::new(),
        };
        let sig = signing_key.sign(&snap.canonical_bytes());
        snap.signature_hex = hex::encode(sig.to_bytes());
        snap
    }

    pub fn verify(&self, coordinator_vk: &VerifyingKey) -> Result<(), StoreError> {
        let root_raw =
            hex::decode(&self.merkle_root_hex).map_err(|_| StoreError::InvalidMerkleRoot)?;
        if root_raw.len() != 32 {
            return Err(StoreError::InvalidMerkleRoot);
        }
        let sig_raw =
            hex::decode(&self.signature_hex).map_err(|_| StoreError::InvalidSnapshotSignature)?;
        let sig_arr: [u8; 64] = sig_raw
            .try_into()
            .map_err(|_| StoreError::InvalidSnapshotSignature)?;
        let sig = Signature::from_bytes(&sig_arr);
        coordinator_vk
            .verify(&self.canonical_bytes(), &sig)
            .map_err(|_| StoreError::InvalidSnapshotSignature)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventSummary {
    pub event_id: String,
    pub title: String,
    pub merkle_root_hex: String,
    pub admitted_count: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncStatus {
    Pending,
    Synced,
    Failed,
}

impl SyncStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Synced => "synced",
            Self::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncIntent {
    pub idempotency_key: String,
    pub kind: String,
    pub payload_json: String,
    pub attempts: u32,
    pub created_at_ms: u64,
}

pub struct OfflineStore {
    conn: Connection,
}

impl OfflineStore {
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        let conn = Connection::open(path)?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> Result<Self, StoreError> {
        let conn = Connection::open_in_memory()?;
        Self::init(conn)
    }

    fn init(conn: Connection) -> Result<Self, StoreError> {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA foreign_keys = ON;
             CREATE TABLE IF NOT EXISTS events (
                 event_id TEXT PRIMARY KEY,
                 title TEXT NOT NULL,
                 merkle_root_hex TEXT NOT NULL,
                 snapshot_sig_hex TEXT NOT NULL,
                 updated_at_ms INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS roles (
                 peer_id TEXT PRIMARY KEY,
                 role TEXT NOT NULL CHECK (role IN ('guest', 'usher', 'admin'))
             );
             CREATE TABLE IF NOT EXISTS nullifiers (
                 event_id TEXT NOT NULL,
                 nullifier_hex TEXT NOT NULL,
                 admitted_by TEXT NOT NULL,
                 admitted_at_ms INTEGER NOT NULL,
                 UNIQUE(event_id, nullifier_hex)
             );
             CREATE TABLE IF NOT EXISTS sync_queue (
                 idempotency_key TEXT PRIMARY KEY,
                 kind TEXT NOT NULL,
                 payload_json TEXT NOT NULL,
                 status TEXT NOT NULL CHECK (status IN ('pending', 'synced', 'failed')),
                 attempts INTEGER NOT NULL DEFAULT 0,
                 created_at_ms INTEGER NOT NULL,
                 synced_at_ms INTEGER
             );",
        )?;
        Ok(Self { conn })
    }

    /// Verify Ed25519 signature and atomically load event snapshot + usher/admin roles.
    pub fn load_signed_snapshot(
        &mut self,
        snap: &SignedEventSnapshot,
        coordinator_vk: &VerifyingKey,
    ) -> Result<(), StoreError> {
        snap.verify(coordinator_vk)?;
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO events (event_id, title, merkle_root_hex, snapshot_sig_hex, updated_at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(event_id) DO UPDATE SET
                 title = excluded.title,
                 merkle_root_hex = excluded.merkle_root_hex,
                 snapshot_sig_hex = excluded.snapshot_sig_hex,
                 updated_at_ms = excluded.updated_at_ms",
            params![
                snap.event_id,
                snap.title,
                snap.merkle_root_hex,
                snap.signature_hex,
                snap.updated_at_ms as i64
            ],
        )?;
        for assignment in &snap.roles {
            tx.execute(
                "INSERT INTO roles (peer_id, role) VALUES (?1, ?2)
                 ON CONFLICT(peer_id) DO UPDATE SET role = excluded.role",
                params![assignment.peer_id, assignment.role.as_str()],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn set_role(&self, peer_id: &str, role: Role) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT INTO roles (peer_id, role) VALUES (?1, ?2)
             ON CONFLICT(peer_id) DO UPDATE SET role = excluded.role",
            params![peer_id, role.as_str()],
        )?;
        Ok(())
    }

    pub fn role_of(&self, peer_id: &str) -> Result<Role, StoreError> {
        let found: Option<String> = self
            .conn
            .query_row(
                "SELECT role FROM roles WHERE peer_id = ?1",
                params![peer_id],
                |r| r.get(0),
            )
            .optional()?;
        match found {
            Some(s) => Role::parse(&s),
            None => Ok(Role::Guest),
        }
    }

    pub fn list_events(&self) -> Result<Vec<EventSummary>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT e.event_id, e.title, e.merkle_root_hex,
                    (SELECT COUNT(*) FROM nullifiers n WHERE n.event_id = e.event_id) AS admitted
             FROM events e ORDER BY e.event_id ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            let admitted: i64 = row.get(3)?;
            Ok(EventSummary {
                event_id: row.get(0)?,
                title: row.get(1)?,
                merkle_root_hex: row.get(2)?,
                admitted_count: u64::try_from(admitted).unwrap_or(0),
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// Atomically admit a ticket nullifier offline.
    /// Rejects duplicates via SQLite UNIQUE(event_id, nullifier_hex).
    pub fn admit_nullifier(
        &self,
        event_id: &str,
        nullifier: Nullifier,
        admitted_by: &str,
        now_ms: u64,
    ) -> Result<(), StoreError> {
        let exists: Option<String> = self
            .conn
            .query_row(
                "SELECT event_id FROM events WHERE event_id = ?1",
                params![event_id],
                |r| r.get(0),
            )
            .optional()?;
        if exists.is_none() {
            return Err(StoreError::UnknownEvent(event_id.to_string()));
        }

        let res = self.conn.execute(
            "INSERT INTO nullifiers (event_id, nullifier_hex, admitted_by, admitted_at_ms)
             VALUES (?1, ?2, ?3, ?4)",
            params![event_id, nullifier.to_hex(), admitted_by, now_ms as i64],
        );
        match res {
            Ok(_) => Ok(()),
            Err(rusqlite::Error::SqliteFailure(err, _))
                if err.code == rusqlite::ErrorCode::ConstraintViolation =>
            {
                Err(StoreError::DuplicateNullifier {
                    event_id: event_id.to_string(),
                })
            }
            Err(e) => Err(StoreError::Sqlite(e)),
        }
    }

    pub fn admitted_count(&self, event_id: &str) -> Result<u64, StoreError> {
        let count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM nullifiers WHERE event_id = ?1",
            params![event_id],
            |r| r.get(0),
        )?;
        Ok(u64::try_from(count).unwrap_or(0))
    }

    /// Enqueue an idempotent offline intent (returns true if inserted, false if already queued).
    pub fn enqueue_intent(
        &self,
        idempotency_key: &str,
        kind: &str,
        payload_json: &str,
        now_ms: u64,
    ) -> Result<bool, StoreError> {
        let changed = self.conn.execute(
            "INSERT OR IGNORE INTO sync_queue (idempotency_key, kind, payload_json, status, attempts, created_at_ms)
             VALUES (?1, ?2, ?3, 'pending', 0, ?4)",
            params![idempotency_key, kind, payload_json, now_ms as i64],
        )?;
        Ok(changed > 0)
    }

    pub fn pending_intents(&self, limit: usize) -> Result<Vec<SyncIntent>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT idempotency_key, kind, payload_json, attempts, created_at_ms
             FROM sync_queue WHERE status = 'pending'
             ORDER BY created_at_ms ASC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit as i64], |r| {
            let attempts: i64 = r.get(3)?;
            let created: i64 = r.get(4)?;
            Ok(SyncIntent {
                idempotency_key: r.get(0)?,
                kind: r.get(1)?,
                payload_json: r.get(2)?,
                attempts: u32::try_from(attempts).unwrap_or(0),
                created_at_ms: u64::try_from(created).unwrap_or(0),
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn mark_synced(&self, idempotency_key: &str, now_ms: u64) -> Result<(), StoreError> {
        self.conn.execute(
            "UPDATE sync_queue SET status = ?1, synced_at_ms = ?2, attempts = attempts + 1
             WHERE idempotency_key = ?3",
            params![SyncStatus::Synced.as_str(), now_ms as i64, idempotency_key],
        )?;
        Ok(())
    }

    pub fn mark_attempt_failed(&self, idempotency_key: &str) -> Result<(), StoreError> {
        self.conn.execute(
            "UPDATE sync_queue SET attempts = attempts + 1 WHERE idempotency_key = ?1",
            params![idempotency_key],
        )?;
        Ok(())
    }

    /// Replay all pending intents through a caller-supplied uplink sink.
    /// Returns (synced_count, failed_count).
    pub fn replay_pending<F>(&self, now_ms: u64, mut sink: F) -> Result<(usize, usize), StoreError>
    where
        F: FnMut(&SyncIntent) -> bool,
    {
        let pending = self.pending_intents(256)?;
        let mut synced = 0usize;
        let mut failed = 0usize;
        for intent in pending {
            if sink(&intent) {
                self.mark_synced(&intent.idempotency_key, now_ms)?;
                synced += 1;
            } else {
                self.mark_attempt_failed(&intent.idempotency_key)?;
                failed += 1;
            }
        }
        Ok((synced, failed))
    }
}
