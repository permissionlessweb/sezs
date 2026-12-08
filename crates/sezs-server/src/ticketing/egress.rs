//! Ticketing-service egress for one event.
//!
//! A scan is admitted only after its usher signature verifies over the
//! ticket, this event, and the scan body, and the ticket is inserted into
//! the durable pool. The chain nullifiers, the chain mempool, and that pool
//! are checked in one transaction. `Admitted` is returned after commit.
//! A refused scan does not roll back a scan already committed in this call.
//!
//! The chain sets are the slices the caller passes into that transaction.
//! This lock does not cover the chain process. The pool file does survive
//! a new `Ledger` on the same path.

use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use sezs_circuit_consent_bonsai::{usher_scan_framed, verify, PK_BYTES};
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Mutex;

const SCHEMA: &str = "
PRAGMA journal_mode = WAL;
PRAGMA synchronous = FULL;
CREATE TABLE IF NOT EXISTS pending (
  event BLOB NOT NULL,
  ticket BLOB NOT NULL,
  usher BLOB NOT NULL,
  PRIMARY KEY (event, ticket)
);
";

#[derive(Clone, Copy)]
pub struct Scan<'a> {
    pub ticket: &'a [u8; 32],
    pub body: &'a [u8],
    pub usher: &'a [u8; PK_BYTES],
    pub signature: &'a [u8],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    Signature,
    NotAnUsher,
    Seen,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row {
    Admitted,
    Refused(Reason),
}

pub struct Ledger {
    db: Mutex<Connection>,
    event: [u8; 32],
    ushers: BTreeSet<[u8; PK_BYTES]>,
}

impl Ledger {
    pub fn open(
        path: &Path,
        event: [u8; 32],
        ushers: BTreeSet<[u8; PK_BYTES]>,
    ) -> rusqlite::Result<Self> {
        let db = Connection::open(path)?;
        db.execute_batch(SCHEMA)?;
        Ok(Self {
            db: Mutex::new(db),
            event,
            ushers,
        })
    }

    pub fn admit(
        &self,
        chain: &BTreeSet<[u8; 32]>,
        mempool: &BTreeSet<[u8; 32]>,
        scans: &[Scan<'_>],
    ) -> rusqlite::Result<Vec<Row>> {
        let mut out = Vec::with_capacity(scans.len());
        for scan in scans {
            out.push(self.one(chain, mempool, scan)?);
        }
        Ok(out)
    }

    /// The usher key stored with this ticket, if the pool has the row.
    pub fn recorded_usher(&self, ticket: &[u8; 32]) -> rusqlite::Result<Option<[u8; PK_BYTES]>> {
        let db = self.lock();
        let hit: Option<Vec<u8>> = db
            .query_row(
                "SELECT usher FROM pending WHERE event = ?1 AND ticket = ?2",
                params![self.event.as_slice(), ticket.as_slice()],
                |row| row.get(0),
            )
            .optional()?;
        let Some(bytes) = hit else {
            return Ok(None);
        };
        bytes.try_into().map(Some).map_err(|bytes: Vec<u8>| {
            rusqlite::Error::FromSqlConversionFailure(
                0,
                rusqlite::types::Type::Blob,
                format!("usher is {} bytes", bytes.len()).into(),
            )
        })
    }

    fn one(
        &self,
        chain: &BTreeSet<[u8; 32]>,
        mempool: &BTreeSet<[u8; 32]>,
        scan: &Scan<'_>,
    ) -> rusqlite::Result<Row> {
        if !self.ushers.contains(scan.usher) {
            return Ok(Row::Refused(Reason::NotAnUsher));
        }
        let Some(framed) = usher_scan_framed(scan.ticket, &self.event, scan.body) else {
            return Ok(Row::Refused(Reason::Signature));
        };
        if !verify(scan.usher, &framed, scan.signature) {
            return Ok(Row::Refused(Reason::Signature));
        }
        let mut db = self.lock();
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let hit: Option<i64> = tx
            .query_row(
                "SELECT 1 FROM pending WHERE event = ?1 AND ticket = ?2",
                params![self.event.as_slice(), scan.ticket.as_slice()],
                |row| row.get(0),
            )
            .optional()?;
        if hit.is_some() || chain.contains(scan.ticket) || mempool.contains(scan.ticket) {
            return Ok(Row::Refused(Reason::Seen));
        }
        tx.execute(
            "INSERT INTO pending (event, ticket, usher) VALUES (?1, ?2, ?3)",
            params![self.event.as_slice(), scan.ticket.as_slice(), scan.usher.as_slice()],
        )?;
        tx.commit()?;
        Ok(Row::Admitted)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.db.lock().unwrap_or_else(|poison| poison.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sezs_circuit_consent_bonsai::EventKey;

    fn usher(seeds: [u8; 20]) -> EventKey {
        EventKey::from_seeds(seeds, [seeds[0].wrapping_add(1); 20], [seeds[0].wrapping_add(2); 20])
    }

    #[test]
    fn a_bad_signature_does_not_block_and_a_restart_keeps_the_ticket() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let event = [9u8; 32];
        let device = usher([4u8; 20]);
        let pk = device.public_key();
        let mut ushers = BTreeSet::new();
        ushers.insert(pk);
        let ticket = [1u8; 32];
        let other = [3u8; 32];
        let body = b"scan-body";
        let framed = usher_scan_framed(&ticket, &event, body).unwrap();
        let sig = device.sign(&framed);
        let good = Scan {
            ticket: &ticket,
            body,
            usher: &pk,
            signature: &sig,
        };
        let bad = Scan {
            ticket: &other,
            body,
            usher: &pk,
            signature: &[0],
        };
        let ledger = Ledger::open(file.path(), event, ushers.clone()).unwrap();
        let rows = ledger
            .admit(&BTreeSet::new(), &BTreeSet::new(), &[bad, good, good])
            .unwrap();
        assert_eq!(
            rows,
            vec![
                Row::Refused(Reason::Signature),
                Row::Admitted,
                Row::Refused(Reason::Seen),
            ]
        );
        assert!(ledger.recorded_usher(&other).unwrap().is_none());
        assert_eq!(ledger.recorded_usher(&ticket).unwrap(), Some(pk));
        drop(ledger);

        let ledger = Ledger::open(file.path(), event, ushers).unwrap();
        assert_eq!(ledger.recorded_usher(&ticket).unwrap(), Some(pk));
        let again = ledger
            .admit(&BTreeSet::new(), &BTreeSet::new(), &[good, bad])
            .unwrap();
        assert_eq!(
            again,
            vec![Row::Refused(Reason::Seen), Row::Refused(Reason::Signature)]
        );
    }

    #[test]
    fn chain_mempool_and_a_foreign_key_are_refused() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let event = [9u8; 32];
        let device = usher([4u8; 20]);
        let stranger = usher([7u8; 20]);
        let pk = device.public_key();
        let other_pk = stranger.public_key();
        let mut ushers = BTreeSet::new();
        ushers.insert(pk);
        let on_chain = [2u8; 32];
        let in_pool = [5u8; 32];
        let fresh = [6u8; 32];
        let body = b"scan-body";
        let sign = |ticket: &[u8; 32], key: &EventKey| key.sign(&usher_scan_framed(ticket, &event, body).unwrap());
        let chain_sig = sign(&on_chain, &device);
        let pool_sig = sign(&in_pool, &device);
        let fresh_sig = sign(&fresh, &device);
        let foreign_sig = sign(&fresh, &stranger);
        let wrong_event = device.sign(&usher_scan_framed(&fresh, &[4u8; 32], body).unwrap());
        let ledger = Ledger::open(file.path(), event, ushers).unwrap();
        let mut chain = BTreeSet::new();
        chain.insert(on_chain);
        let mut mempool = BTreeSet::new();
        mempool.insert(in_pool);
        let rows = ledger
            .admit(
                &chain,
                &mempool,
                &[
                    Scan { ticket: &on_chain, body, usher: &pk, signature: &chain_sig },
                    Scan { ticket: &in_pool, body, usher: &pk, signature: &pool_sig },
                    Scan { ticket: &fresh, body, usher: &other_pk, signature: &foreign_sig },
                    Scan { ticket: &fresh, body, usher: &pk, signature: &wrong_event },
                    Scan { ticket: &fresh, body, usher: &pk, signature: &fresh_sig },
                ],
            )
            .unwrap();
        assert_eq!(
            rows,
            vec![
                Row::Refused(Reason::Seen),
                Row::Refused(Reason::Seen),
                Row::Refused(Reason::NotAnUsher),
                Row::Refused(Reason::Signature),
                Row::Admitted,
            ]
        );
        assert!(ledger.recorded_usher(&on_chain).unwrap().is_none());
        assert!(ledger.recorded_usher(&in_pool).unwrap().is_none());
        assert_eq!(ledger.recorded_usher(&fresh).unwrap(), Some(pk));
    }
}
