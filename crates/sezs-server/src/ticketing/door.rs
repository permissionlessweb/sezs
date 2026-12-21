//! Door consume, cancel, and refund. Ushers admit; they cannot issue or forge.
//!
//! Backed by SQLite (`rusqlite`) with `UNIQUE` constraints on admitted
//! commitments and nullifiers so P1 (admit at most once) survives process
//! restarts. Production defaults to `DoorAdmissionMode::VerifiedProofAndConsent`
//! and fails closed when proof or consent is missing.

use super::leaves::hex32;
use super::v2::TicketV2;
use crate::session::roles::SessionRole;
use rusqlite::{params, Connection, OptionalExtension};
use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

/// Admission verification mode for `POST /sezs/v2/door/consume`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DoorAdmissionMode {
    /// Production default: requires a non-empty proof and guest consent
    /// alongside the usher session and valid commitment.
    VerifiedProofAndConsent,
    /// Explicit lab/test override: allows commitment-only usher admission.
    /// Refused when `SEZS_ENV=production`.
    LabUnsignedOverride,
}

impl DoorAdmissionMode {
    /// Derive the mode from environment variables, failing closed in production.
    pub fn from_env() -> Self {
        let is_prod = std::env::var("SEZS_ENV")
            .ok()
            .is_some_and(|v| v.eq_ignore_ascii_case("production"));
        if is_prod {
            return Self::VerifiedProofAndConsent;
        }
        let allow_unsigned = matches!(
            std::env::var("SEZS_DOOR_ALLOW_UNSIGNED").ok().as_deref(),
            Some("1") | Some("true") | Some("yes")
        );
        if allow_unsigned {
            Self::LabUnsignedOverride
        } else {
            Self::VerifiedProofAndConsent
        }
    }
}

/// Strictly-typed door consume request.
#[derive(Debug, Clone, Copy)]
pub struct DoorConsumeRequest<'a> {
    pub commitment: &'a str,
    pub role: SessionRole,
    pub proof: Option<&'a str>,
    pub consent: Option<&'a str>,
    pub nullifier: Option<&'a str>,
}

/// Typed door errors mapped exhaustively to stable wire error codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DoorError {
    NotUsher,
    InvalidCommitment,
    ProofRequired,
    ConsentRequired,
    AlreadyAdmitted,
    CannotAdmit,
    UnknownTicket,
    CannotCancel,
    CannotRefund,
    UsherCannotForge,
    UsherCannotIssue,
    StorageError,
}

impl DoorError {
    pub fn code(self) -> &'static str {
        match self {
            Self::NotUsher => "not_usher",
            Self::InvalidCommitment => "bad_commitment",
            Self::ProofRequired => "proof_required",
            Self::ConsentRequired => "consent_required",
            Self::AlreadyAdmitted => "cannot_admit",
            Self::CannotAdmit => "cannot_admit",
            Self::UnknownTicket => "unknown",
            Self::CannotCancel => "cannot_cancel",
            Self::CannotRefund => "cannot_refund",
            Self::UsherCannotForge => "usher_cannot_forge",
            Self::UsherCannotIssue => "usher_cannot_issue",
            Self::StorageError => "door_storage_error",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TicketRow {
    reserved: bool,
    paid: bool,
    issued: bool,
    admitted: bool,
    cancelled: bool,
    refunded: bool,
}

impl TicketRow {
    fn valid(self) -> bool {
        self.paid && (self.issued || self.admitted) && !self.cancelled && !self.refunded
    }
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS door_tickets (
    commitment TEXT PRIMARY KEY,
    reserved   INTEGER NOT NULL DEFAULT 1,
    paid       INTEGER NOT NULL DEFAULT 0,
    issued     INTEGER NOT NULL DEFAULT 0,
    admitted   INTEGER NOT NULL DEFAULT 0,
    cancelled  INTEGER NOT NULL DEFAULT 0,
    refunded   INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS door_admissions (
    commitment  TEXT PRIMARY KEY,
    nullifier   TEXT UNIQUE,
    admitted_at INTEGER NOT NULL
);
";

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn non_empty(s: Option<&str>) -> Option<&str> {
    s.map(str::trim).filter(|v| !v.is_empty())
}

pub struct Door {
    conn: Mutex<Connection>,
    mode: DoorAdmissionMode,
}

impl Door {
    /// Open a persistent SQLite door admission book at `path`.
    pub fn open(path: &Path, mode: DoorAdmissionMode) -> Result<Self, DoorError> {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let conn = Connection::open(path).map_err(|_| DoorError::StorageError)?;
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;")
            .map_err(|_| DoorError::StorageError)?;
        conn.execute_batch(SCHEMA)
            .map_err(|_| DoorError::StorageError)?;
        Ok(Self {
            conn: Mutex::new(conn),
            mode,
        })
    }

    /// In-memory SQLite door book with an explicit admission mode.
    pub fn in_memory(mode: DoorAdmissionMode) -> Result<Self, DoorError> {
        let conn = Connection::open_in_memory().map_err(|_| DoorError::StorageError)?;
        conn.execute_batch(SCHEMA)
            .map_err(|_| DoorError::StorageError)?;
        Ok(Self {
            conn: Mutex::new(conn),
            mode,
        })
    }

    /// Convenience constructor for unit tests (in-memory, unsigned override).
    pub fn new() -> Self {
        match Self::in_memory(DoorAdmissionMode::LabUnsignedOverride) {
            Ok(d) => d,
            Err(_) => unreachable_in_memory(),
        }
    }

    pub fn mode(&self) -> DoorAdmissionMode {
        self.mode
    }

    fn lock(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn get_row(conn: &Connection, commitment: &str) -> Option<TicketRow> {
        conn.query_row(
            "SELECT reserved, paid, issued, admitted, cancelled, refunded
             FROM door_tickets WHERE commitment = ?1",
            params![commitment],
            |r| {
                Ok(TicketRow {
                    reserved: r.get::<_, i64>(0)? != 0,
                    paid: r.get::<_, i64>(1)? != 0,
                    issued: r.get::<_, i64>(2)? != 0,
                    admitted: r.get::<_, i64>(3)? != 0,
                    cancelled: r.get::<_, i64>(4)? != 0,
                    refunded: r.get::<_, i64>(5)? != 0,
                })
            },
        )
        .optional()
        .ok()
        .flatten()
    }

    pub fn on_invoice_issued(&self, commitment: &str) {
        let conn = self.lock();
        let _ = conn.execute(
            "INSERT OR IGNORE INTO door_tickets (commitment, reserved) VALUES (?1, 1)",
            params![commitment],
        );
    }

    pub fn on_paid(&self, commitment: &str) {
        let conn = self.lock();
        let _ = conn.execute(
            "INSERT OR IGNORE INTO door_tickets (commitment, reserved) VALUES (?1, 1)",
            params![commitment],
        );
        if let Some(row) = Self::get_row(&conn, commitment) {
            if !row.cancelled && !row.refunded {
                let _ = conn.execute(
                    "UPDATE door_tickets SET paid = 1, issued = CASE WHEN admitted = 0 THEN 1 ELSE issued END WHERE commitment = ?1",
                    params![commitment],
                );
            }
        }
    }

    /// P2: only the coordinator/ticketing process may insert a paid leaf.
    /// An usher calling this must not succeed.
    pub fn usher_forge_leaf(&self, _usher: &str, _commitment: &str) -> Result<(), &'static str> {
        Err(DoorError::UsherCannotForge.code())
    }

    pub fn usher_issue_invoice(&self, _usher: &str) -> Result<(), &'static str> {
        Err(DoorError::UsherCannotIssue.code())
    }

    /// Typed admission check honoring `self.mode` and persisting atomically to SQLite.
    pub fn consume_with(&self, req: DoorConsumeRequest<'_>) -> Result<(), DoorError> {
        if !req.role.is_usher() {
            return Err(DoorError::NotUsher);
        }
        match self.mode {
            DoorAdmissionMode::VerifiedProofAndConsent => {
                if hex32(req.commitment).is_none() {
                    return Err(DoorError::InvalidCommitment);
                }
                if non_empty(req.proof).is_none() {
                    return Err(DoorError::ProofRequired);
                }
                if non_empty(req.consent).is_none() {
                    return Err(DoorError::ConsentRequired);
                }
            }
            DoorAdmissionMode::LabUnsignedOverride => {}
        }

        let mut conn = self.lock();
        let tx = conn.transaction().map_err(|_| DoorError::StorageError)?;
        let Some(row) = Self::get_row(&tx, req.commitment) else {
            return Err(DoorError::UnknownTicket);
        };
        if !row.issued || row.admitted || row.cancelled || row.refunded {
            return Err(DoorError::CannotAdmit);
        }
        let nullifier = non_empty(req.nullifier);
        let inserted = tx.execute(
            "INSERT INTO door_admissions (commitment, nullifier, admitted_at) VALUES (?1, ?2, ?3)",
            params![req.commitment, nullifier, now_ms()],
        );
        if inserted.is_err() {
            return Err(DoorError::AlreadyAdmitted);
        }
        tx.execute(
            "UPDATE door_tickets SET admitted = 1 WHERE commitment = ?1",
            params![req.commitment],
        )
        .map_err(|_| DoorError::StorageError)?;
        tx.commit().map_err(|_| DoorError::StorageError)?;
        Ok(())
    }

    /// Legacy commitment-only consume signature for existing unit tests.
    pub fn consume(&self, commitment: &str, role: &str) -> Result<(), &'static str> {
        self.consume_with(DoorConsumeRequest {
            commitment,
            role: SessionRole::parse(role),
            proof: None,
            consent: None,
            nullifier: None,
        })
        .map_err(DoorError::code)
    }

    pub fn cancel(&self, commitment: &str) -> Result<(), &'static str> {
        let conn = self.lock();
        let Some(row) = Self::get_row(&conn, commitment) else {
            return Err(DoorError::UnknownTicket.code());
        };
        if row.admitted || row.cancelled || row.refunded {
            return Err(DoorError::CannotCancel.code());
        }
        conn.execute(
            "UPDATE door_tickets SET issued = 0, cancelled = 1 WHERE commitment = ?1",
            params![commitment],
        )
        .map_err(|_| DoorError::StorageError.code())?;
        Ok(())
    }

    pub fn refund(&self, commitment: &str) -> Result<(), &'static str> {
        let conn = self.lock();
        let Some(row) = Self::get_row(&conn, commitment) else {
            return Err(DoorError::UnknownTicket.code());
        };
        if !row.paid || row.admitted || row.refunded {
            return Err(DoorError::CannotRefund.code());
        }
        conn.execute(
            "UPDATE door_tickets SET issued = 0, cancelled = 1, refunded = 1 WHERE commitment = ?1",
            params![commitment],
        )
        .map_err(|_| DoorError::StorageError.code())?;
        Ok(())
    }

    pub fn p1(&self) -> bool {
        let conn = self.lock();
        conn.query_row(
            "SELECT COUNT(*) FROM (
                SELECT commitment, COUNT(*) AS c FROM door_admissions GROUP BY commitment HAVING c > 1
             )",
            [],
            |r| r.get::<_, i64>(0),
        )
        .map(|n| n == 0)
        .unwrap_or(false)
    }

    pub fn p1_count_agrees(&self) -> bool {
        let conn = self.lock();
        conn.query_row(
            "SELECT COUNT(*) FROM door_tickets t
             LEFT JOIN door_admissions a ON a.commitment = t.commitment
             WHERE (t.admitted = 1 AND a.commitment IS NULL)
                OR (t.admitted = 0 AND a.commitment IS NOT NULL)",
            [],
            |r| r.get::<_, i64>(0),
        )
        .map(|n| n == 0)
        .unwrap_or(false)
    }

    pub fn p3(&self) -> bool {
        let conn = self.lock();
        conn.query_row(
            "SELECT COUNT(*) FROM door_tickets
             WHERE paid = 1 AND (issued = 1 OR admitted = 1)
               AND (cancelled = 1 OR refunded = 1)",
            [],
            |r| r.get::<_, i64>(0),
        )
        .map(|n| n == 0)
        .unwrap_or(false)
    }

    pub fn refunded(&self, commitment: &str) -> bool {
        Self::get_row(&self.lock(), commitment).is_some_and(|r| r.refunded)
    }

    pub fn cancelled(&self, commitment: &str) -> bool {
        Self::get_row(&self.lock(), commitment).is_some_and(|r| r.cancelled)
    }

    pub fn admitted(&self, commitment: &str) -> bool {
        Self::get_row(&self.lock(), commitment).is_some_and(|r| r.admitted)
    }

    pub fn ticket_valid(&self, commitment: &str) -> bool {
        Self::get_row(&self.lock(), commitment).is_some_and(TicketRow::valid)
    }
}

impl Default for Door {
    fn default() -> Self {
        Self::new()
    }
}

fn unreachable_in_memory() -> ! {
    // SQLite :memory: cannot fail unless OOM; abort without panic macro.
    std::process::abort()
}

/// Apply a paid invoice to the door book and the v2 tree together.
pub fn record_payment(
    v2: &TicketV2,
    door: &Door,
    commitment: &str,
    amount_cents: Option<i64>,
    now: i64,
) -> serde_json::Value {
    let out = v2.mark_paid(commitment, amount_cents, now, None, None, None);
    if out.get("ok").and_then(|v| v.as_bool()) == Some(true) {
        door.on_paid(commitment);
    }
    out
}
