//! Auction book and the two FROST authorization sessions.
//!
//! The artist generates one public key id per auction. With the backend's
//! inner seat that is a static 2-of-2. That 2-of-2's position id is one key
//! of each bid's outer 2-of-3. The other two outer seats (bidder, backend
//! outer) are fresh per bid. This module stores seat ids and session ids.
//! It does not store shares, key packages, or signatures. Spending on chain
//! is not performed here: the HTTP layer returns `chain_unavailable` until a
//! zafu frostd session produces a PCZT signature.

use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

/// General gas withhold per counted bid transaction, in zatoshis.
/// The winner is paid the full counted sum. Withheld gas is not added to it.
pub const GAS_PER_BID_TX: u64 = 10_000;
/// Notes below this are consumed and not counted.
pub const DUST_ZAT: u64 = 100_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuctionError {
    BadPhase,
    ArtistKeyOnce,
    BadArtistKey,
    InnerRequired,
    OuterBeforeInner,
    NotLoser,
    NotWinner,
    Replay,
    WrongAuction,
    HeightRewind,
    BadTxid,
    BadHeight,
    Already,
    ChainUnavailable,
}

impl AuctionError {
    pub fn code(&self) -> &'static str {
        match self {
            AuctionError::BadPhase => "bad_phase",
            AuctionError::ArtistKeyOnce => "artist_key_once",
            AuctionError::BadArtistKey => "bad_artist_key",
            AuctionError::InnerRequired => "inner_required",
            AuctionError::OuterBeforeInner => "outer_before_inner",
            AuctionError::NotLoser => "not_loser",
            AuctionError::NotWinner => "not_winner",
            AuctionError::Replay => "replay",
            AuctionError::WrongAuction => "wrong_auction",
            AuctionError::HeightRewind => "height_rewind",
            AuctionError::BadTxid => "bad_txid",
            AuctionError::BadHeight => "bad_height",
            AuctionError::Already => "already",
            AuctionError::ChainUnavailable => "chain_unavailable",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Payout {
    NotApproved,
    TransferApproved,
    Paid,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Refunds {
    pub pending: BTreeSet<String>,
    pub done: BTreeSet<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Phase {
    Creating,
    Open,
    Bidding,
    Closed,
    WinnerChosen {
        winner: String,
        refunds: Refunds,
        payout: Payout,
    },
    Settled {
        winner: String,
    },
    Failed,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum NoteClass {
    Counted,
    Dust,
    BadMemo,
    Late,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Note {
    pub txid: String,
    pub bidder: String,
    pub zat: u64,
    pub height: u64,
    pub class: NoteClass,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct InnerSession {
    pub artist_key_id: String,
    pub backend_inner_seat: String,
    pub nested_position_id: String,
    pub session_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OuterSession {
    pub bidder_tag: String,
    pub bidder_seat: String,
    pub backend_outer_seat: String,
    pub nested_position_id: String,
    pub session_id: String,
    /// Armed means the static 2-of-2 must sign this bid's nested position.
    /// It is not a signature.
    pub inner_authorization: InnerAuth,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum InnerAuth {
    Idle,
    Armed,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Auction {
    pub id: String,
    pub event_id: String,
    pub artist_participant_id: String,
    pub close_height: u64,
    pub height: u64,
    pub phase: Phase,
    pub registered: bool,
    pub artist_key_id: Option<String>,
    pub notes: Vec<Note>,
    pub inner: Option<InnerSession>,
    pub outers: BTreeMap<String, OuterSession>,
    pub paid_amount: u64,
    pub refund_paid: BTreeMap<String, u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpendPreview {
    pub kind: &'static str,
    pub amount_zat: u64,
    pub gas_zat: u64,
    pub note_count: u64,
    pub counted_sum: u64,
    pub seats: &'static [&'static str],
    pub artist_inner: &'static str,
    pub rail: &'static str,
}

pub fn refund_due(sum: u64, notes: u64) -> u64 {
    if notes == 0 {
        return 0;
    }
    let gas = GAS_PER_BID_TX.saturating_mul(notes);
    sum.saturating_sub(gas)
}

/// `sezsb1:<32 hex auction id>:<64 hex bidder tag>`.
pub fn parse_bid_memo(text: &str) -> Option<(String, String)> {
    let rest = text.trim().strip_prefix("sezsb1:")?;
    let (auction, tag) = rest.split_once(':')?;
    if auction.len() != 32 || !is_hex(auction) || tag.len() != 64 || !is_hex(tag) {
        return None;
    }
    Some((auction.to_ascii_lowercase(), tag.to_ascii_lowercase()))
}

fn is_hex(s: &str) -> bool {
    s.chars().all(|c| c.is_ascii_hexdigit())
}

fn fresh_id(prefix: &str) -> String {
    let mut b = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut b);
    format!("{prefix}-{}", hex::encode(b))
}

fn nested_position(artist_key_id: &str, backend_inner_seat: &str) -> String {
    let mut h = Sha256::new();
    h.update(b"sezs-nested-position-v1");
    h.update(artist_key_id.as_bytes());
    h.update([0]);
    h.update(backend_inner_seat.as_bytes());
    hex::encode(h.finalize())
}

impl Auction {
    pub fn create(event_id: &str, artist_participant_id: &str, close_height: u64) -> Result<Self, AuctionError> {
        let event_id = event_id.trim();
        let artist_participant_id = artist_participant_id.trim();
        if event_id.is_empty() || event_id.len() > 128 || artist_participant_id.is_empty() {
            return Err(AuctionError::BadArtistKey);
        }
        if close_height == 0 {
            return Err(AuctionError::BadHeight);
        }
        let mut id_bytes = [0u8; 16];
        rand::thread_rng().fill_bytes(&mut id_bytes);
        Ok(Self {
            id: hex::encode(id_bytes),
            event_id: event_id.to_string(),
            artist_participant_id: artist_participant_id.to_string(),
            close_height,
            height: 0,
            phase: Phase::Creating,
            registered: false,
            artist_key_id: None,
            notes: Vec::new(),
            inner: None,
            outers: BTreeMap::new(),
            paid_amount: 0,
            refund_paid: BTreeMap::new(),
        })
    }

    pub fn bind_registration(&mut self) -> Result<(), AuctionError> {
        if self.registered {
            return Err(AuctionError::Already);
        }
        if !matches!(self.phase, Phase::Creating) {
            return Err(AuctionError::BadPhase);
        }
        self.registered = true;
        Ok(())
    }

    pub fn generate_artist_key(&mut self, artist_key_id: &str) -> Result<(), AuctionError> {
        if self.artist_key_id.is_some() || self.inner.is_some() {
            return Err(AuctionError::ArtistKeyOnce);
        }
        let id = artist_key_id.trim();
        if id.len() != 64 || !is_hex(id) {
            return Err(AuctionError::BadArtistKey);
        }
        self.artist_key_id = Some(id.to_ascii_lowercase());
        Ok(())
    }

    pub fn establish_inner(&mut self) -> Result<(), AuctionError> {
        if self.inner.is_some() {
            return Err(AuctionError::ArtistKeyOnce);
        }
        let Some(artist) = self.artist_key_id.clone() else {
            return Err(AuctionError::InnerRequired);
        };
        let backend_inner_seat = fresh_id("seat-inner");
        let session_id = fresh_id("sess-inner");
        if backend_inner_seat == artist || session_id == artist {
            return Err(AuctionError::OuterBeforeInner);
        }
        let nested_position_id = nested_position(&artist, &backend_inner_seat);
        self.inner = Some(InnerSession {
            artist_key_id: artist,
            backend_inner_seat,
            nested_position_id,
            session_id,
        });
        Ok(())
    }

    pub fn open(&mut self) -> Result<(), AuctionError> {
        if !matches!(self.phase, Phase::Creating) {
            return Err(AuctionError::BadPhase);
        }
        if !self.registered {
            return Err(AuctionError::BadPhase);
        }
        if self.inner.is_none() {
            return Err(AuctionError::InnerRequired);
        }
        self.phase = Phase::Open;
        Ok(())
    }

    pub fn open_outer(&mut self, bidder_tag: &str) -> Result<(), AuctionError> {
        let tag = bidder_tag.trim().to_ascii_lowercase();
        if tag.len() != 64 || !is_hex(&tag) {
            return Err(AuctionError::BadArtistKey);
        }
        if self.outers.contains_key(&tag) {
            return Err(AuctionError::Already);
        }
        let Some(inner) = &self.inner else {
            return Err(AuctionError::OuterBeforeInner);
        };
        let nested = inner.nested_position_id.clone();
        let inner_seat = inner.backend_inner_seat.clone();
        let inner_session = inner.session_id.clone();
        let artist = inner.artist_key_id.clone();
        let bidder_seat = fresh_id("seat-bidder");
        let backend_outer_seat = fresh_id("seat-outer");
        let session_id = fresh_id("sess-outer");
        let taken = [
            artist.as_str(),
            inner_seat.as_str(),
            inner_session.as_str(),
            nested.as_str(),
        ];
        if taken.contains(&bidder_seat.as_str())
            || taken.contains(&backend_outer_seat.as_str())
            || taken.contains(&session_id.as_str())
            || bidder_seat == backend_outer_seat
            || session_id == inner_session
        {
            return Err(AuctionError::OuterBeforeInner);
        }
        for other in self.outers.values() {
            if other.bidder_seat == bidder_seat
                || other.backend_outer_seat == backend_outer_seat
                || other.session_id == session_id
                || other.bidder_seat == backend_outer_seat
                || other.backend_outer_seat == bidder_seat
            {
                return Err(AuctionError::OuterBeforeInner);
            }
        }
        self.outers.insert(
            tag.clone(),
            OuterSession {
                bidder_tag: tag,
                bidder_seat,
                backend_outer_seat,
                nested_position_id: nested,
                session_id,
                inner_authorization: InnerAuth::Idle,
            },
        );
        Ok(())
    }

    pub fn tick(&mut self, height: u64) -> Result<(), AuctionError> {
        if height < self.height {
            return Err(AuctionError::HeightRewind);
        }
        self.height = height;
        Ok(())
    }

    pub fn apply_note(
        &mut self,
        txid: &str,
        memo: &str,
        zat: u64,
        height: u64,
    ) -> Result<NoteClass, AuctionError> {
        if !matches!(self.phase, Phase::Open | Phase::Bidding) {
            return Err(AuctionError::BadPhase);
        }
        let txid = txid.trim().to_ascii_lowercase();
        if txid.len() != 64 || !is_hex(&txid) {
            return Err(AuctionError::BadTxid);
        }
        if self.notes.iter().any(|n| n.txid == txid) {
            return Err(AuctionError::Replay);
        }
        if height > self.close_height {
            self.notes.push(Note {
                txid,
                bidder: String::new(),
                zat,
                height,
                class: NoteClass::Late,
            });
            return Ok(NoteClass::Late);
        }
        let Some((auction_id, bidder)) = parse_bid_memo(memo) else {
            self.notes.push(Note {
                txid,
                bidder: String::new(),
                zat,
                height,
                class: NoteClass::BadMemo,
            });
            return Ok(NoteClass::BadMemo);
        };
        if auction_id != self.id {
            return Err(AuctionError::WrongAuction);
        }
        if zat < DUST_ZAT {
            self.notes.push(Note {
                txid,
                bidder,
                zat,
                height,
                class: NoteClass::Dust,
            });
            return Ok(NoteClass::Dust);
        }
        if !self.outers.contains_key(&bidder) {
            self.open_outer(&bidder)?;
        }
        self.notes.push(Note {
            txid,
            bidder,
            zat,
            height,
            class: NoteClass::Counted,
        });
        if matches!(self.phase, Phase::Open) {
            self.phase = Phase::Bidding;
        }
        Ok(NoteClass::Counted)
    }

    pub fn close(&mut self) -> Result<(), AuctionError> {
        if !matches!(self.phase, Phase::Open | Phase::Bidding) {
            return Err(AuctionError::BadPhase);
        }
        if self.height < self.close_height {
            return Err(AuctionError::BadPhase);
        }
        self.phase = Phase::Closed;
        Ok(())
    }

    pub fn sum(&self, bidder: &str) -> u64 {
        self.notes
            .iter()
            .filter(|n| n.class == NoteClass::Counted && n.bidder == bidder)
            .fold(0u64, |s, n| s.saturating_add(n.zat))
    }

    pub fn note_count(&self, bidder: &str) -> u64 {
        self.notes
            .iter()
            .filter(|n| n.class == NoteClass::Counted && n.bidder == bidder)
            .count() as u64
    }

    pub fn refund_due_of(&self, bidder: &str) -> u64 {
        refund_due(self.sum(bidder), self.note_count(bidder))
    }

    fn bidders_with_bids(&self) -> BTreeMap<String, u64> {
        let mut sums = BTreeMap::new();
        for n in &self.notes {
            if n.class == NoteClass::Counted {
                let entry = sums.entry(n.bidder.clone()).or_insert(0u64);
                *entry = entry.saturating_add(n.zat);
            }
        }
        sums
    }

    /// Unique strict maximum, if there is one.
    pub fn leader(&self) -> Option<String> {
        let sums = self.bidders_with_bids();
        let mut best: Option<(&str, u64)> = None;
        let mut tied = false;
        for (b, s) in &sums {
            if *s == 0 {
                continue;
            }
            match best {
                None => best = Some((b.as_str(), *s)),
                Some((_, top)) if *s > top => {
                    best = Some((b.as_str(), *s));
                    tied = false;
                }
                Some((_, top)) if *s == top => tied = true,
                _ => {}
            }
        }
        if tied {
            return None;
        }
        best.map(|(b, _)| b.to_string())
    }

    pub fn choose_winner(&mut self) -> Result<(), AuctionError> {
        if !matches!(self.phase, Phase::Closed) {
            return Err(AuctionError::BadPhase);
        }
        let Some(winner) = self.leader() else {
            return Err(AuctionError::BadPhase);
        };
        let sums = self.bidders_with_bids();
        let pending = sums
            .into_iter()
            .filter(|(b, s)| b != &winner && *s > 0)
            .map(|(b, _)| b)
            .collect();
        self.phase = Phase::WinnerChosen {
            winner,
            refunds: Refunds {
                pending,
                done: BTreeSet::new(),
            },
            payout: Payout::NotApproved,
        };
        Ok(())
    }

    pub fn choose_fail(&mut self) -> Result<(), AuctionError> {
        if !matches!(self.phase, Phase::Closed) {
            return Err(AuctionError::BadPhase);
        }
        if self.leader().is_some() {
            return Err(AuctionError::BadPhase);
        }
        self.phase = Phase::Failed;
        Ok(())
    }

    pub fn choose(&mut self) -> Result<(), AuctionError> {
        if self.leader().is_some() {
            self.choose_winner()
        } else {
            self.choose_fail()
        }
    }

    fn can_refund(&self, bidder: &str) -> bool {
        if self.refund_paid.contains_key(bidder) {
            return false;
        }
        match &self.phase {
            Phase::WinnerChosen { winner, refunds, .. } => {
                bidder != winner && refunds.pending.contains(bidder)
            }
            Phase::Failed => self.sum(bidder) > 0,
            _ => false,
        }
    }

    pub fn preview_refund(&self, bidder: &str) -> Result<SpendPreview, AuctionError> {
        if !self.can_refund(bidder) {
            return Err(AuctionError::NotLoser);
        }
        let note_count = self.note_count(bidder);
        let counted_sum = self.sum(bidder);
        Ok(SpendPreview {
            kind: "refund",
            amount_zat: refund_due(counted_sum, note_count),
            gas_zat: GAS_PER_BID_TX.saturating_mul(note_count),
            note_count,
            counted_sum,
            seats: &["bidder", "backendOuter"],
            artist_inner: "idle",
            rail: "shielded",
        })
    }

    pub fn refund(&mut self, bidder: &str) -> Result<u64, AuctionError> {
        let preview = self.preview_refund(bidder)?;
        match &mut self.phase {
            Phase::WinnerChosen { refunds, .. } => {
                refunds.pending.remove(bidder);
                refunds.done.insert(bidder.to_string());
            }
            Phase::Failed => {}
            _ => return Err(AuctionError::NotLoser),
        }
        self.refund_paid.insert(bidder.to_string(), preview.amount_zat);
        Ok(preview.amount_zat)
    }

    pub fn approve(&mut self) -> Result<(), AuctionError> {
        match &mut self.phase {
            Phase::WinnerChosen { payout, .. } if *payout == Payout::NotApproved => {
                *payout = Payout::TransferApproved;
                Ok(())
            }
            _ => Err(AuctionError::BadPhase),
        }
    }

    pub fn arm_inner(&mut self, bidder: &str) -> Result<(), AuctionError> {
        let winner = match &self.phase {
            Phase::WinnerChosen { winner, payout, .. } if *payout != Payout::Paid => winner.clone(),
            _ => return Err(AuctionError::BadPhase),
        };
        if bidder != winner {
            return Err(AuctionError::NotWinner);
        }
        let outer = self.outers.get_mut(bidder).ok_or(AuctionError::InnerRequired)?;
        outer.inner_authorization = InnerAuth::Armed;
        Ok(())
    }

    pub fn preview_pay(&self) -> Result<SpendPreview, AuctionError> {
        let Phase::WinnerChosen { winner, payout, .. } = &self.phase else {
            return Err(AuctionError::BadPhase);
        };
        if *payout != Payout::TransferApproved {
            return Err(AuctionError::BadPhase);
        }
        let outer = self.outers.get(winner).ok_or(AuctionError::InnerRequired)?;
        if outer.inner_authorization != InnerAuth::Armed {
            return Err(AuctionError::InnerRequired);
        }
        let counted_sum = self.sum(winner);
        Ok(SpendPreview {
            kind: "artistPayment",
            amount_zat: counted_sum,
            gas_zat: 0,
            note_count: self.note_count(winner),
            counted_sum,
            seats: &["nested", "backendOuter"],
            artist_inner: "armed",
            rail: "shielded",
        })
    }

    pub fn pay(&mut self) -> Result<u64, AuctionError> {
        let preview = self.preview_pay()?;
        let Phase::WinnerChosen { payout, .. } = &mut self.phase else {
            return Err(AuctionError::BadPhase);
        };
        *payout = Payout::Paid;
        self.paid_amount = preview.amount_zat;
        Ok(preview.amount_zat)
    }

    pub fn settle(&mut self) -> Result<(), AuctionError> {
        let Phase::WinnerChosen { winner, refunds, payout } = &self.phase else {
            return Err(AuctionError::BadPhase);
        };
        if *payout != Payout::Paid || !refunds.pending.is_empty() {
            return Err(AuctionError::BadPhase);
        }
        let winner = winner.clone();
        self.phase = Phase::Settled { winner };
        Ok(())
    }

    /// Chain broadcast is refused. No PCZT is built here.
    pub fn broadcast(&self) -> Result<(), AuctionError> {
        Err(AuctionError::ChainUnavailable)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(byte: u8) -> String {
        hex::encode([byte; 32])
    }

    fn tx(byte: u8) -> String {
        hex::encode([byte; 32])
    }

    fn memo(id: &str, tag: &str) -> String {
        format!("sezsb1:{id}:{tag}")
    }

    fn opened() -> Auction {
        let mut a = Auction::create("event-1", "prt-1", 10).unwrap();
        a.bind_registration().unwrap();
        a.generate_artist_key(&key(0x11)).unwrap();
        a.establish_inner().unwrap();
        a.open().unwrap();
        a
    }

    #[test]
    fn artist_key_is_once_and_outers_share_it() {
        let mut a = Auction::create("event-1", "prt-1", 10).unwrap();
        a.generate_artist_key(&key(0x11)).unwrap();
        assert_eq!(
            a.generate_artist_key(&key(0x22)).unwrap_err(),
            AuctionError::ArtistKeyOnce
        );
        assert_eq!(a.open_outer(&key(0xaa)).unwrap_err(), AuctionError::OuterBeforeInner);
        a.establish_inner().unwrap();
        a.open_outer(&key(0xaa)).unwrap();
        a.open_outer(&key(0xbb)).unwrap();
        let inner = a.inner.clone().unwrap();
        let o1 = a.outers.get(&key(0xaa)).unwrap();
        let o2 = a.outers.get(&key(0xbb)).unwrap();
        assert_eq!(o1.nested_position_id, inner.nested_position_id);
        assert_eq!(o2.nested_position_id, inner.nested_position_id);
        assert_ne!(o1.session_id, inner.session_id);
        assert_ne!(o2.session_id, inner.session_id);
        assert_ne!(o1.backend_outer_seat, inner.backend_inner_seat);
        assert_ne!(o1.bidder_seat, o1.backend_outer_seat);
        assert_ne!(o1.bidder_seat, o2.bidder_seat);
        assert_eq!(o1.inner_authorization, InnerAuth::Idle);
        assert_eq!(a.artist_key_id.as_deref(), Some(key(0x11).as_str()));
    }

    #[test]
    fn losing_refund_withholds_gas_and_pays_the_winner_in_full() {
        let mut a = opened();
        let b1 = key(0xaa);
        let b2 = key(0xbb);
        a.apply_note(&tx(1), &memo(&a.id, &b1), 200_000, 1).unwrap();
        a.apply_note(&tx(2), &memo(&a.id, &b1), 150_000, 1).unwrap();
        a.apply_note(&tx(3), &memo(&a.id, &b2), 200_000, 1).unwrap();
        assert_eq!(a.apply_note(&tx(1), &memo(&a.id, &b1), 200_000, 1), Err(AuctionError::Replay));
        assert_eq!(a.apply_note(&tx(4), &memo(&a.id, &b2), 10, 1).unwrap(), NoteClass::Dust);
        assert_eq!(a.sum(&b1), 350_000);
        assert_eq!(a.note_count(&b2), 1);
        a.tick(10).unwrap();
        a.close().unwrap();
        a.choose_winner().unwrap();
        assert_eq!(a.refund(&b1).unwrap_err(), AuctionError::NotLoser);
        a.arm_inner(&b1).unwrap();
        assert_eq!(a.outers.get(&b2).unwrap().inner_authorization, InnerAuth::Idle);
        a.approve().unwrap();
        let paid = a.pay().unwrap();
        assert_eq!(paid, 350_000);
        assert_eq!(a.paid_amount, 350_000);
        let due = a.refund(&b2).unwrap();
        assert_eq!(due, 200_000 - GAS_PER_BID_TX);
        assert!(due < a.sum(&b2));
        a.settle().unwrap();
        assert!(matches!(a.phase, Phase::Settled { .. }));
        assert_eq!(a.broadcast(), Err(AuctionError::ChainUnavailable));
    }

    #[test]
    fn tie_refunds_both_minus_gas_and_pays_nobody() {
        let mut a = opened();
        let b1 = key(0xaa);
        let b2 = key(0xbb);
        a.apply_note(&tx(1), &memo(&a.id, &b1), 200_000, 1).unwrap();
        a.apply_note(&tx(2), &memo(&a.id, &b2), 200_000, 1).unwrap();
        a.tick(10).unwrap();
        a.close().unwrap();
        assert_eq!(a.choose_winner().unwrap_err(), AuctionError::BadPhase);
        a.choose_fail().unwrap();
        assert_eq!(a.approve().unwrap_err(), AuctionError::BadPhase);
        assert_eq!(a.refund(&b1).unwrap(), 190_000);
        assert_eq!(a.refund(&b2).unwrap(), 190_000);
        assert_eq!(a.paid_amount, 0);
        assert_eq!(a.refund(&b1).unwrap_err(), AuctionError::NotLoser);
    }

    #[test]
    fn two_notes_withhold_gas_twice() {
        let mut a = opened();
        let b1 = key(0xaa);
        let b2 = key(0xbb);
        a.apply_note(&tx(1), &memo(&a.id, &b1), 200_000, 1).unwrap();
        a.apply_note(&tx(2), &memo(&a.id, &b1), 150_000, 2).unwrap();
        a.apply_note(&tx(3), &memo(&a.id, &b2), 500_000, 2).unwrap();
        a.tick(10).unwrap();
        a.close().unwrap();
        a.choose_winner().unwrap();
        assert_eq!(a.refund_due_of(&b1), 350_000 - 2 * GAS_PER_BID_TX);
    }

    #[test]
    fn late_and_bad_memo_do_not_count() {
        let mut a = opened();
        let b1 = key(0xaa);
        assert_eq!(
            a.apply_note(&tx(1), "not-a-memo", 200_000, 1).unwrap(),
            NoteClass::BadMemo
        );
        assert_eq!(a.sum(&b1), 0);
        assert_eq!(
            a.apply_note(&tx(2), &memo(&a.id, &b1), 200_000, 11).unwrap(),
            NoteClass::Late
        );
        assert_eq!(a.sum(&b1), 0);
        assert!(matches!(a.phase, Phase::Open));
    }

    #[test]
    fn bid_memo_is_not_a_ticket_memo() {
        let id = "ab".repeat(16);
        let tag = "cd".repeat(32);
        let text = memo(&id, &tag);
        assert!(parse_bid_memo(&text).is_some());
        assert!(parse_bid_memo("sezs1:").is_none());
        assert!(text.find("sezs1:").is_none());
    }
}
