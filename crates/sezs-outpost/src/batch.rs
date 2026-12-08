//! Batched ticket scans from an usher phone to the ticketing desk.
//!
//! The radio stays [`crate::transport::Transport`]. This module starts
//! after a transfer has been reassembled. GATT does not parse these bytes.
//!
//! Variant `Proof` is the wallet scan: `statement || event_pk || proof`,
//! signed under `sezs-ticket-scan-v1`. The proof length is the depth-10
//! Ligerito figure in `circuits/docs/bench/ligerito-tree.json`.
//! Variant `Secret` carries the 32-byte spend secret for the backend
//! prover. It is signed under a different context. Nothing here signs
//! with that secret, and nothing here derives a consent key from it.
//!
//! `seq` is a resume cursor. The wallet `scan_message` does not cover it.
//! `zpq_verify` is not linked. The production check refuses inclusion.
//! A scan with a good shape stays in the relay log so a restarted backend
//! can be offered the same bytes.
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

/// Wallet context. `zigner` `bonsai_pq::SCAN_CONTEXT`.
pub const SCAN_CONTEXT: &[u8] = b"sezs-ticket-scan-v1";
/// Secret-bearing scans. Distinct from [`SCAN_CONTEXT`] and from check-in.
pub const SECRET_SCAN_CONTEXT: &[u8] = b"sezs-ticket-secret-scan-v1";

pub const STATEMENT_LEN: usize = 144;
pub const EVENT_PK_LEN: usize = 40;
/// `circuits/docs/bench/ligerito-tree.json` `proof_bytes`, depth 10.
pub const PROOF_LEN: usize = 116_547;
pub const USHER_PK_LEN: usize = 40;
pub const USHER_SIG_LEN: usize = 7_812;
pub const SPEND_SECRET_LEN: usize = 32;
pub const SKU_LEN: usize = 16;

const MAX_SCANS: usize = 16;
const MAX_PIECES: usize = 8;
const TAG_PROOF: u8 = 1;
const TAG_SECRET: u8 = 2;

/// One encoded secret batch: count u32 + tag + seq + body 92 + usher pk + sig.
pub const SECRET_BATCH_LEN: usize = 7_953;
/// One encoded proof batch. The record without the count is 124588 bytes.
pub const PROOF_BATCH_LEN: usize = 124_592;
/// Sixteen proof records plus the count. A piece above this is refused.
pub const MAX_BATCH_LEN: usize = 4 + 16 * (PROOF_BATCH_LEN - 4);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScanBody {
    Proof {
        statement: [u8; STATEMENT_LEN],
        proof: Vec<u8>,
    },
    Secret {
        spend_secret: [u8; SPEND_SECRET_LEN],
        sku: [u8; SKU_LEN],
        index: u32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scan {
    pub seq: u32,
    pub event_pk: [u8; EVENT_PK_LEN],
    pub body: ScanBody,
    pub usher_pk: [u8; USHER_PK_LEN],
    pub usher_sig: [u8; USHER_SIG_LEN],
}

impl Scan {
    fn context(&self) -> &'static [u8] {
        match self.body {
            ScanBody::Proof { .. } => SCAN_CONTEXT,
            ScanBody::Secret { .. } => SECRET_SCAN_CONTEXT,
        }
    }

    /// Bytes the checker would frame. `seq` is not included.
    pub fn signed_body(&self) -> Vec<u8> {
        match &self.body {
            ScanBody::Proof { statement, proof } => {
                let mut out = Vec::with_capacity(STATEMENT_LEN + EVENT_PK_LEN + proof.len());
                out.extend_from_slice(statement);
                out.extend_from_slice(&self.event_pk);
                out.extend_from_slice(proof);
                out
            }
            ScanBody::Secret {
                spend_secret,
                sku,
                index,
            } => {
                let mut out = Vec::with_capacity(SPEND_SECRET_LEN + SKU_LEN + 4 + EVENT_PK_LEN);
                out.extend_from_slice(spend_secret);
                out.extend_from_slice(sku);
                out.extend_from_slice(&index.to_le_bytes());
                out.extend_from_slice(&self.event_pk);
                out
            }
        }
    }

    pub fn framed(&self) -> Vec<u8> {
        let context = self.context();
        let message = self.signed_body();
        let mut out = Vec::with_capacity(1 + context.len() + message.len());
        out.push(context.len() as u8);
        out.extend_from_slice(context);
        out.extend_from_slice(&message);
        out
    }
}

pub fn encode_batch(scans: &[Scan]) -> Option<Vec<u8>> {
    if scans.is_empty() || scans.len() > MAX_SCANS {
        return None;
    }
    let mut out = Vec::new();
    out.extend_from_slice(&(scans.len() as u32).to_le_bytes());
    for scan in scans {
        encode_scan(scan, &mut out)?;
    }
    Some(out)
}

fn encode_scan(scan: &Scan, out: &mut Vec<u8>) -> Option<()> {
    let tag = match scan.body {
        ScanBody::Proof { .. } => TAG_PROOF,
        ScanBody::Secret { .. } => TAG_SECRET,
    };
    if let ScanBody::Proof { ref proof, .. } = scan.body {
        if proof.len() != PROOF_LEN {
            return None;
        }
    }
    out.push(tag);
    out.extend_from_slice(&scan.seq.to_le_bytes());
    out.extend_from_slice(&scan.signed_body());
    out.extend_from_slice(&scan.usher_pk);
    out.extend_from_slice(&scan.usher_sig);
    Some(())
}

pub fn decode_batch(bytes: &[u8]) -> Option<Vec<Scan>> {
    let mut r = Rd::new(bytes);
    let n = r.u32()? as usize;
    if n == 0 || n > MAX_SCANS {
        return None;
    }
    let mut scans = Vec::with_capacity(n);
    for _ in 0..n {
        scans.push(decode_scan(&mut r)?);
    }
    if !r.done() {
        return None;
    }
    Some(scans)
}

fn decode_scan(r: &mut Rd<'_>) -> Option<Scan> {
    let tag = r.u8()?;
    let seq = r.u32()?;
    let (body, event_pk) = match tag {
        TAG_PROOF => {
            let statement = r.arr()?;
            let event_pk = r.arr()?;
            let proof = r.take(PROOF_LEN)?.to_vec();
            (ScanBody::Proof { statement, proof }, event_pk)
        }
        TAG_SECRET => {
            let spend_secret = r.arr()?;
            let sku = r.arr()?;
            let index = r.u32()?;
            let event_pk = r.arr()?;
            (
                ScanBody::Secret {
                    spend_secret,
                    sku,
                    index,
                },
                event_pk,
            )
        }
        _ => return None,
    };
    Some(Scan {
        seq,
        event_pk,
        body,
        usher_pk: r.arr()?,
        usher_sig: r.arr()?,
    })
}

/// One engine transfer. `total` pieces with the same `batch_id` become one batch.
pub fn encode_piece(batch_id: u32, index: u16, total: u16, data: &[u8]) -> Option<Vec<u8>> {
    if total == 0 || total as usize > MAX_PIECES || index >= total {
        return None;
    }
    let mut out = Vec::with_capacity(8 + data.len());
    out.extend_from_slice(&batch_id.to_le_bytes());
    out.extend_from_slice(&index.to_le_bytes());
    out.extend_from_slice(&total.to_le_bytes());
    out.extend_from_slice(data);
    Some(out)
}

struct Rd<'a> {
    buf: &'a [u8],
    i: usize,
}

impl<'a> Rd<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, i: 0 }
    }
    fn done(&self) -> bool {
        self.i == self.buf.len()
    }
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.i.checked_add(n)?;
        if end > self.buf.len() {
            return None;
        }
        let s = &self.buf[self.i..end];
        self.i = end;
        Some(s)
    }
    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|s| s[0])
    }
    fn u16(&mut self) -> Option<u16> {
        let s = self.take(2)?;
        Some(u16::from_le_bytes([s[0], s[1]]))
    }
    fn u32(&mut self) -> Option<u32> {
        let s = self.take(4)?;
        Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }
    fn arr<const N: usize>(&mut self) -> Option<[u8; N]> {
        let s = self.take(N)?;
        let mut a = [0u8; N];
        a.copy_from_slice(s);
        Some(a)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Admit {
    /// In the relay log. The pool did not take it.
    Held { seq: u32 },
    /// The check returned true and the pool inserted this scan in that step.
    Included { seq: u32 },
    Duplicate,
    WrongEvent,
    /// `u32::MAX` cannot be acked off the replay cursor.
    BadSeq,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fail {
    Piece,
    PieceTotal,
    PieceMismatch,
    Batch,
    /// Eight incomplete batches are already waiting.
    PartialFull,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ingress {
    /// A piece arrived and the batch is not complete.
    Pending,
    Failed(Fail),
    Scans(Vec<Admit>),
}

/// Production check. `zpq_verify` is not in this crate.
pub fn signature_unlinked(_: &Scan) -> bool {
    false
}

#[derive(Clone, Copy)]
enum Check {
    Unlinked,
    #[cfg(test)]
    Always,
    #[cfg(test)]
    SeqIsOne,
}

fn accepts(check: Check, scan: &Scan) -> bool {
    // No signer exists for a secret scan. A true proof check must not include one.
    if matches!(scan.body, ScanBody::Secret { .. }) {
        return false;
    }
    match check {
        Check::Unlinked => signature_unlinked(scan),
        #[cfg(test)]
        Check::Always => true,
        #[cfg(test)]
        Check::SeqIsOne => scan.seq == 1,
    }
}

struct Partial {
    total: u16,
    parts: BTreeMap<u16, Vec<u8>>,
}

/// Relay log plus the backend pool. The log outlives [`Desk::restart_lost_pool`].
pub struct Desk {
    event: [u8; EVENT_PK_LEN],
    check: Check,
    /// Framed-body hash to the scan we would send again.
    log: BTreeMap<[u8; 32], Scan>,
    pool: BTreeSet<[u8; 32]>,
    /// Next seq the backend has kept for that usher. Missing means 0.
    ack: BTreeMap<[u8; USHER_PK_LEN], u32>,
    partial: BTreeMap<u32, Partial>,
}

impl Desk {
    pub fn open(event: [u8; EVENT_PK_LEN]) -> Self {
        Self::with_check(event, Check::Unlinked)
    }

    fn with_check(event: [u8; EVENT_PK_LEN], check: Check) -> Self {
        Self {
            event,
            check,
            log: BTreeMap::new(),
            pool: BTreeSet::new(),
            ack: BTreeMap::new(),
            partial: BTreeMap::new(),
        }
    }

    pub fn pool_len(&self) -> usize {
        self.pool.len()
    }

    pub fn log_len(&self) -> usize {
        self.log.len()
    }

    /// Backend lost its pool. The relay log stays.
    pub fn restart_lost_pool(&mut self) {
        self.pool.clear();
        self.ack.clear();
    }

    pub fn ack(&mut self, usher: &[u8; USHER_PK_LEN], next_seq: u32) {
        self.ack.insert(*usher, next_seq);
    }

    /// Scans still on this relay, usher key then seq.
    pub fn replay(&self) -> Vec<Scan> {
        let mut rows: Vec<Scan> = self
            .log
            .values()
            .filter(|scan| scan.seq >= self.ack.get(&scan.usher_pk).copied().unwrap_or(0))
            .cloned()
            .collect();
        rows.sort_by(|a, b| a.usher_pk.cmp(&b.usher_pk).then(a.seq.cmp(&b.seq)));
        rows
    }

    /// Offer logged scans to the pool again. A true answer inserts in this call.
    pub fn resume(&mut self) -> Vec<Admit> {
        let scans = self.replay();
        scans.into_iter().map(|scan| self.admit(scan)).collect()
    }

    pub fn push_transfer(&mut self, bytes: &[u8]) -> Ingress {
        let Some((id, index, total, data)) = split_piece(bytes) else {
            return Ingress::Failed(Fail::Piece);
        };
        if let Some(slot) = self.partial.get(&id) {
            if slot.total != total {
                return Ingress::Failed(Fail::PieceTotal);
            }
        } else if self.partial.len() >= MAX_PIECES {
            return Ingress::Failed(Fail::PartialFull);
        }
        let slot = self.partial.entry(id).or_insert_with(|| Partial {
            total,
            parts: BTreeMap::new(),
        });
        if let Some(prev) = slot.parts.get(&index) {
            if prev.as_slice() != data {
                return Ingress::Failed(Fail::PieceMismatch);
            }
        } else {
            slot.parts.insert(index, data.to_vec());
        }
        if (slot.parts.len() as u16) != total {
            return Ingress::Pending;
        }
        let mut batch = Vec::new();
        for i in 0..total {
            let Some(part) = slot.parts.get(&i) else {
                return Ingress::Failed(Fail::Piece);
            };
            if batch.len().saturating_add(part.len()) > MAX_BATCH_LEN {
                self.partial.remove(&id);
                return Ingress::Failed(Fail::Piece);
            }
            batch.extend_from_slice(part);
        }
        self.partial.remove(&id);
        self.push_batch(&batch)
    }

    pub fn push_batch(&mut self, bytes: &[u8]) -> Ingress {
        let Some(scans) = decode_batch(bytes) else {
            return Ingress::Failed(Fail::Batch);
        };
        Ingress::Scans(scans.into_iter().map(|scan| self.admit(scan)).collect())
    }

    fn admit(&mut self, scan: Scan) -> Admit {
        if scan.seq == u32::MAX {
            return Admit::BadSeq;
        }
        if scan.event_pk != self.event {
            return Admit::WrongEvent;
        }
        let id = sha256(&scan.framed());
        // The pool key is the framed body. A held copy must not occupy it.
        if self.pool.contains(&id) {
            return Admit::Duplicate;
        }
        let seq = scan.seq;
        if accepts(self.check, &scan) {
            self.log.insert(id, scan);
            self.pool.insert(id);
            return Admit::Included { seq };
        }
        let same_sig = self.log.get(&id).is_some_and(|prev| {
            prev.usher_pk == scan.usher_pk && prev.usher_sig == scan.usher_sig
        });
        if self.log.contains_key(&id) {
            if same_sig {
                return Admit::Duplicate;
            }
            // A later signature of a held body replaces the row. Still not in the pool.
            self.log.insert(id, scan);
            return Admit::Held { seq };
        }
        self.log.insert(id, scan);
        Admit::Held { seq }
    }
}

/// Bytes in, admits out. The radio trait does not implement this.
pub trait ScanIngress: Send {
    fn push_transfer(&mut self, bytes: &[u8]) -> Ingress;
    fn restart_lost_pool(&mut self);
    fn resume(&mut self) -> Vec<Admit>;
}

impl ScanIngress for Desk {
    fn push_transfer(&mut self, bytes: &[u8]) -> Ingress {
        Desk::push_transfer(self, bytes)
    }
    fn restart_lost_pool(&mut self) {
        Desk::restart_lost_pool(self);
    }
    fn resume(&mut self) -> Vec<Admit> {
        Desk::resume(self)
    }
}

fn split_piece(bytes: &[u8]) -> Option<(u32, u16, u16, &[u8])> {
    let mut r = Rd::new(bytes);
    let id = r.u32()?;
    let index = r.u16()?;
    let total = r.u16()?;
    if total == 0 || total as usize > MAX_PIECES || index >= total {
        return None;
    }
    let data = r.take(r.buf.len() - r.i)?;
    if data.len() > MAX_BATCH_LEN {
        return None;
    }
    Some((id, index, total, data))
}

fn sha256(bytes: &[u8]) -> [u8; 32] {
    let dig = Sha256::digest(bytes);
    let mut out = [0u8; 32];
    out.copy_from_slice(&dig);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event() -> [u8; EVENT_PK_LEN] {
        [0x33; EVENT_PK_LEN]
    }

    fn proof_scan(seq: u32, usher: u8, marker: u8) -> Scan {
        let mut proof = vec![0u8; PROOF_LEN];
        proof[0] = marker;
        Scan {
            seq,
            event_pk: event(),
            body: ScanBody::Proof {
                statement: [marker; STATEMENT_LEN],
                proof,
            },
            usher_pk: [usher; USHER_PK_LEN],
            usher_sig: [0x5a; USHER_SIG_LEN],
        }
    }

    fn secret_scan(seq: u32, usher: u8, index: u32) -> Scan {
        Scan {
            seq,
            event_pk: event(),
            body: ScanBody::Secret {
                spend_secret: [0x11; SPEND_SECRET_LEN],
                sku: [0x22; SKU_LEN],
                index,
            },
            usher_pk: [usher; USHER_PK_LEN],
            usher_sig: [0x5a; USHER_SIG_LEN],
        }
    }

    #[test]
    fn secret_round_trip_and_context_is_not_the_proof_context() {
        let scan = secret_scan(7, 0x44, 9);
        let batch = encode_batch(&[scan.clone()]).unwrap();
        assert_eq!(batch.len(), SECRET_BATCH_LEN);
        let back = decode_batch(&batch).unwrap();
        assert_eq!(back, vec![scan.clone()]);
        let framed = scan.framed();
        assert_eq!(framed[0] as usize, SECRET_SCAN_CONTEXT.len());
        assert_eq!(
            &framed[1..1 + SECRET_SCAN_CONTEXT.len()],
            SECRET_SCAN_CONTEXT
        );
        assert_ne!(scan.context(), SCAN_CONTEXT);
        let ScanBody::Secret { spend_secret, .. } = scan.body else {
            panic!("secret");
        };
        assert_ne!(spend_secret, [0x44; SPEND_SECRET_LEN]);
    }

    #[test]
    fn proof_length_is_the_depth10_figure() {
        let mut proof = vec![0u8; PROOF_LEN];
        proof[0] = 1;
        proof[PROOF_LEN - 1] = 2;
        let scan = Scan {
            seq: 1,
            event_pk: event(),
            body: ScanBody::Proof {
                statement: [0x10; STATEMENT_LEN],
                proof,
            },
            usher_pk: [0x44; USHER_PK_LEN],
            usher_sig: [0x5a; USHER_SIG_LEN],
        };
        assert_eq!(
            scan.signed_body().len(),
            STATEMENT_LEN + EVENT_PK_LEN + PROOF_LEN
        );
        let batch = encode_batch(&[scan.clone()]).unwrap();
        assert_eq!(batch.len(), PROOF_BATCH_LEN);
        assert_eq!(decode_batch(&batch).unwrap(), vec![scan]);
        let short = Scan {
            seq: 1,
            event_pk: event(),
            body: ScanBody::Proof {
                statement: [0x10; STATEMENT_LEN],
                proof: vec![0; PROOF_LEN - 1],
            },
            usher_pk: [0x44; USHER_PK_LEN],
            usher_sig: [0x5a; USHER_SIG_LEN],
        };
        assert!(encode_batch(&[short]).is_none());
    }

    #[test]
    fn unlinked_checker_holds_the_scan_and_a_restart_replays_it() {
        let mut desk = Desk::open(event());
        let batch = encode_batch(&[
            secret_scan(0, 0x44, 1),
            secret_scan(1, 0x44, 2),
            secret_scan(0, 0x55, 3),
        ])
        .unwrap();
        let piece = encode_piece(1, 0, 1, &batch).unwrap();
        assert_eq!(
            desk.push_transfer(&piece),
            Ingress::Scans(vec![
                Admit::Held { seq: 0 },
                Admit::Held { seq: 1 },
                Admit::Held { seq: 0 },
            ])
        );
        assert_eq!(desk.pool_len(), 0);
        assert_eq!(
            desk.push_transfer(&piece),
            Ingress::Scans(vec![Admit::Duplicate, Admit::Duplicate, Admit::Duplicate])
        );
        desk.ack(&[0x44; USHER_PK_LEN], 1);
        let replay = desk.replay();
        assert_eq!(replay.len(), 2);
        assert_eq!(replay[0].usher_pk, [0x44; USHER_PK_LEN]);
        assert_eq!(replay[0].seq, 1);
        assert_eq!(replay[1].usher_pk, [0x55; USHER_PK_LEN]);
        assert_eq!(replay[1].seq, 0);
        desk.restart_lost_pool();
        assert_eq!(desk.pool_len(), 0);
        assert_eq!(desk.log_len(), 3);
        assert_eq!(desk.replay().len(), 3);
        assert_eq!(
            desk.resume(),
            vec![Admit::Duplicate, Admit::Duplicate, Admit::Duplicate]
        );
        assert_eq!(desk.pool_len(), 0);
    }

    #[test]
    fn a_true_checker_inserts_in_the_same_step_and_a_restart_drops_the_pool() {
        let mut desk = Desk::with_check(event(), Check::Always);
        let batch = encode_batch(&[proof_scan(0, 0x44, 4)]).unwrap();
        assert_eq!(
            desk.push_batch(&batch),
            Ingress::Scans(vec![Admit::Included { seq: 0 }])
        );
        assert_eq!(desk.pool_len(), 1);
        desk.restart_lost_pool();
        assert_eq!(desk.pool_len(), 0);
        assert_eq!(desk.replay()[0].seq, 0);
        assert_eq!(desk.resume(), vec![Admit::Included { seq: 0 }]);
        assert_eq!(desk.pool_len(), 1);
    }

    #[test]
    fn wrong_event_is_not_logged() {
        let mut desk = Desk::open([0x01; EVENT_PK_LEN]);
        let batch = encode_batch(&[secret_scan(0, 0x44, 5)]).unwrap();
        assert_eq!(
            desk.push_batch(&batch),
            Ingress::Scans(vec![Admit::WrongEvent])
        );
        assert_eq!(desk.log_len(), 0);
    }

    #[test]
    fn two_pieces_wait_until_both_arrive() {
        let batch = encode_batch(&[secret_scan(3, 0x44, 6)]).unwrap();
        let mid = batch.len() / 2;
        let p0 = encode_piece(9, 0, 2, &batch[..mid]).unwrap();
        let p1 = encode_piece(9, 1, 2, &batch[mid..]).unwrap();
        let mut desk = Desk::open(event());
        assert_eq!(desk.push_transfer(&p1), Ingress::Pending);
        assert_eq!(
            desk.push_transfer(&p0),
            Ingress::Scans(vec![Admit::Held { seq: 3 }])
        );
    }

    #[test]
    fn a_held_body_can_still_be_included_by_a_later_check() {
        let mut desk = Desk::with_check(event(), Check::SeqIsOne);
        let first = encode_batch(&[proof_scan(0, 0x44, 8)]).unwrap();
        let mut later = proof_scan(1, 0x55, 8);
        later.usher_sig = [0x6b; USHER_SIG_LEN];
        let second = encode_batch(&[later]).unwrap();
        assert_eq!(
            desk.push_batch(&first),
            Ingress::Scans(vec![Admit::Held { seq: 0 }])
        );
        assert_eq!(desk.pool_len(), 0);
        assert_eq!(
            desk.push_batch(&second),
            Ingress::Scans(vec![Admit::Included { seq: 1 }])
        );
        assert_eq!(desk.pool_len(), 1);
        assert_eq!(desk.log_len(), 1);
        assert_eq!(desk.replay()[0].seq, 1);
        assert_eq!(desk.replay()[0].usher_pk, [0x55; USHER_PK_LEN]);
    }

    #[test]
    fn partial_ids_stop_at_eight() {
        let mut desk = Desk::open(event());
        let batch = encode_batch(&[secret_scan(1, 0x44, 1)]).unwrap();
        let mid = batch.len() / 2;
        for id in 0..8 {
            let piece = encode_piece(id, 0, 2, &batch[..mid]).unwrap();
            assert_eq!(desk.push_transfer(&piece), Ingress::Pending);
        }
        let extra = encode_piece(8, 0, 2, &batch[..mid]).unwrap();
        assert_eq!(
            desk.push_transfer(&extra),
            Ingress::Failed(Fail::PartialFull)
        );
    }

    #[test]
    fn max_seq_is_not_logged() {
        let mut desk = Desk::open(event());
        let batch = encode_batch(&[secret_scan(u32::MAX, 0x44, 1)]).unwrap();
        assert_eq!(desk.push_batch(&batch), Ingress::Scans(vec![Admit::BadSeq]));
        assert_eq!(desk.log_len(), 0);
        assert_eq!(desk.pool_len(), 0);
    }

    #[test]
    fn a_different_signature_replaces_a_held_row() {
        let mut desk = Desk::open(event());
        let first = encode_batch(&[secret_scan(2, 0x44, 8)]).unwrap();
        assert_eq!(
            desk.push_batch(&first),
            Ingress::Scans(vec![Admit::Held { seq: 2 }])
        );
        let mut later = secret_scan(2, 0x44, 8);
        later.usher_sig = [0x6b; USHER_SIG_LEN];
        let second = encode_batch(&[later]).unwrap();
        assert_eq!(
            desk.push_batch(&second),
            Ingress::Scans(vec![Admit::Held { seq: 2 }])
        );
        assert_eq!(desk.pool_len(), 0);
        assert_eq!(desk.log_len(), 1);
        assert_eq!(desk.replay()[0].usher_sig, [0x6b; USHER_SIG_LEN]);
        assert_eq!(
            desk.push_batch(&second),
            Ingress::Scans(vec![Admit::Duplicate])
        );
    }

    #[test]
    fn a_secret_scan_stays_out_of_the_pool_even_if_the_proof_check_is_true() {
        let mut desk = Desk::with_check(event(), Check::Always);
        let batch = encode_batch(&[secret_scan(0, 0x44, 4)]).unwrap();
        assert_eq!(
            desk.push_batch(&batch),
            Ingress::Scans(vec![Admit::Held { seq: 0 }])
        );
        assert_eq!(desk.pool_len(), 0);
    }

    #[test]
    fn a_piece_larger_than_sixteen_proofs_is_refused() {
        let mut desk = Desk::open(event());
        let data = vec![0u8; MAX_BATCH_LEN + 1];
        let piece = encode_piece(1, 0, 1, &data).unwrap();
        assert_eq!(desk.push_transfer(&piece), Ingress::Failed(Fail::Piece));
    }
}
