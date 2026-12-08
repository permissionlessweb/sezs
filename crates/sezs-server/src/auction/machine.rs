//! Auction book.
//!
//! Key 1 of each spend is a 2-of-2 between the auction runtime and the artist.
//! Key 2 is the bidder. Both are required to refund that bidder and to pay
//! the artist. This module stores seat ids and session ids. It does not store
//! shares, key packages, or signatures, and it does not record a boolean that
//! stands in for a signature.
//!
//! `nested_position_id` is a label for the key-1 role, not a verifying key and
//! not a curve point. `statement_id` is a length-prefixed commitment to the
//! book fields. It is not a ZIP-244 sighash, it binds no nullifier or
//! recipient, and returning it does not authorize a broadcast. This process
//! does not check key 2 and does not build key 1, so it does not stop the
//! runtime plus a bidder, or the runtime plus the artist, from spending.
//! Those collusion paths close only when a real nested spend exists. The
//! seat names in a preview are roles for that future PCZT.
//!
//! Liveness of that future spend, with no expiry and no single-party settle:
//! the artist and the runtime must both be online to produce key 1, so either
//! one offline freezes every refund and the payout that they have not signed.
//! The bidder must be online to produce key 2. A loser freezes only their own
//! notes. The winner can freeze the artist's payment forever by refusing.
//! That refusal does not let the winner take the funds. The freeze is the
//! cost of the 2-of-2.

use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

/// General gas withhold per counted bid transaction, in zatoshis.
/// The winner is paid the full counted sum. Withheld gas is not added to it.
/// Uncounted notes (dust, bad memo, late) are refunded at full note value.
pub const GAS_PER_BID_TX: u64 = 10_000;
/// Notes below this are consumed and not counted.
pub const DUST_ZAT: u64 = 100_000;

/// Entire SHA-256 input for the auction memo type tag.
pub const MEMO_DOMAIN: &str = "sezs.auction.memo.v2";
/// First 16 bytes of SHA-256(MEMO_DOMAIN), hex. 128 bits.
///
/// A short ASCII stem such as `sezsb1` shares `sezs` with the ticket memo
/// `sezs1:` and is found by a substring search. Parsers compare this literal.
/// The hash input is only the domain string, not the auction id or the bidder
/// tag, so the tag does not authenticate a memo. Truncation to 128 bits gives
/// a 2^64 birthday bound against another tag, which is enough to stop an
/// accidental clash and is not a secret. The tag contains neither `s` nor `z`,
/// and the bid parser accepts it only as a strict prefix.
pub const MEMO_TAG: &str = "64eca326e18e27e66a3fc8ed146d55c0";

const STATEMENT_DOMAIN: &str = "sezs.auction.statement.v1";
const LABEL_DOMAIN: &str = "sezs-nested-position-v1";
const SEATS: &[&str] = &["key1", "bidder"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuctionError {
    BadPhase,
    ArtistKeyOnce,
    BadArtistKey,
    InnerRequired,
    OuterBeforeInner,
    NotLoser,
    NotUncounted,
    NoBidderKey,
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
            AuctionError::NotUncounted => "not_uncounted",
            AuctionError::NoBidderKey => "no_bidder_key",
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpendKind {
    CountedRefund,
    UncountedRefund,
    ArtistPayment,
}

impl SpendKind {
    pub fn as_str(self) -> &'static str {
        match self {
            SpendKind::CountedRefund => "countedRefund",
            SpendKind::UncountedRefund => "uncountedRefund",
            SpendKind::ArtistPayment => "artistPayment",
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

/// Key 2's session. The map key is the bidder tag. Key 1 lives on `InnerSession`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OuterSession {
    pub bidder_seat: String,
    pub session_id: String,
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
    /// Uncounted notes whose full-value refund transition has run. The note
    /// still holds the zat. HTTP does not insert here.
    #[serde(default)]
    pub uncounted_done: BTreeSet<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpendPreview {
    pub kind: SpendKind,
    pub amount_zat: u64,
    pub gas_zat: u64,
    pub seats: &'static [&'static str],
    /// Hex SHA-256 of the length-prefixed statement. Not a sighash.
    pub statement_id: String,
    pub rail: &'static str,
}

pub fn refund_due(sum: u64, notes: u64) -> u64 {
    if notes == 0 {
        return 0;
    }
    let gas = GAS_PER_BID_TX.saturating_mul(notes);
    sum.saturating_sub(gas)
}

fn absorb(hasher: &mut Sha256, text: &str) {
    let len = u64::try_from(text.len()).expect("field fits u64");
    hasher.update(len.to_be_bytes());
    hasher.update(text.as_bytes());
}

/// `MEMO_TAG:<32 hex auction id>:<64 hex bidder tag>`, and nothing else.
pub fn parse_bid_memo(text: &str) -> Option<(String, String)> {
    let rest = text.trim().strip_prefix(MEMO_TAG)?;
    let rest = rest.strip_prefix(':')?;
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

/// Label for key 1. Both inputs are length-prefixed. This is not a curve point.
pub fn nested_position(artist_key_id: &str, runtime_seat: &str) -> String {
    let mut hasher = Sha256::new();
    absorb(&mut hasher, LABEL_DOMAIN);
    absorb(&mut hasher, artist_key_id);
    absorb(&mut hasher, runtime_seat);
    hex::encode(hasher.finalize())
}

/// Length-prefixed commitment to kind, auction, bidder, amount, gas, and each
/// note txid. Sorted txids, each absorbed with its own length. Not a sighash.
pub fn statement_id(
    kind: &str,
    auction_id: &str,
    bidder: &str,
    amount_zat: u64,
    gas_zat: u64,
    txids: &[String],
) -> String {
    let mut ids: Vec<&str> = txids.iter().map(String::as_str).collect();
    ids.sort_unstable();
    let mut hasher = Sha256::new();
    absorb(&mut hasher, STATEMENT_DOMAIN);
    absorb(&mut hasher, kind);
    absorb(&mut hasher, auction_id);
    absorb(&mut hasher, bidder);
    hasher.update(amount_zat.to_be_bytes());
    hasher.update(gas_zat.to_be_bytes());
    let count = u64::try_from(ids.len()).expect("note count fits");
    hasher.update(count.to_be_bytes());
    for id in ids {
        absorb(&mut hasher, id);
    }
    hex::encode(hasher.finalize())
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
            uncounted_done: BTreeSet::new(),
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
        let bidder_seat = fresh_id("seat-bidder");
        let session_id = fresh_id("sess-bidder");
        let blocked = [
            inner.artist_key_id.as_str(),
            inner.backend_inner_seat.as_str(),
            inner.nested_position_id.as_str(),
            inner.session_id.as_str(),
        ];
        if blocked.contains(&bidder_seat.as_str())
            || blocked.contains(&session_id.as_str())
            || session_id == inner.session_id
        {
            return Err(AuctionError::OuterBeforeInner);
        }
        if self
            .outers
            .values()
            .any(|other| other.bidder_seat == bidder_seat || other.session_id == session_id)
        {
            return Err(AuctionError::OuterBeforeInner);
        }
        self.outers.insert(
            tag,
            OuterSession {
                bidder_seat,
                session_id,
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
        let parsed = parse_bid_memo(memo);
        if let Some((auction_id, _)) = &parsed {
            if auction_id != &self.id {
                return Err(AuctionError::WrongAuction);
            }
        }
        let bidder = parsed.map(|(_, tag)| tag).unwrap_or_default();
        let class = if height > self.close_height {
            NoteClass::Late
        } else if bidder.is_empty() {
            NoteClass::BadMemo
        } else if zat < DUST_ZAT {
            NoteClass::Dust
        } else {
            NoteClass::Counted
        };
        if !bidder.is_empty() && !self.outers.contains_key(&bidder) {
            self.open_outer(&bidder)?;
        }
        if class == NoteClass::Counted && matches!(self.phase, Phase::Open) {
            self.phase = Phase::Bidding;
        }
        self.notes.push(Note {
            txid,
            bidder,
            zat,
            height,
            class,
        });
        Ok(class)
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

    fn counted_txids(&self, bidder: &str) -> Vec<String> {
        self.notes
            .iter()
            .filter(|n| n.class == NoteClass::Counted && n.bidder == bidder)
            .map(|n| n.txid.clone())
            .collect()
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

    fn preview_of(
        &self,
        kind: SpendKind,
        bidder: &str,
        amount_zat: u64,
        gas_zat: u64,
        txids: &[String],
    ) -> SpendPreview {
        SpendPreview {
            kind,
            amount_zat,
            gas_zat,
            seats: SEATS,
            statement_id: statement_id(kind.as_str(), &self.id, bidder, amount_zat, gas_zat, txids),
            rail: "shielded",
        }
    }

    pub fn preview_refund(&self, bidder: &str) -> Result<SpendPreview, AuctionError> {
        if !self.can_refund(bidder) {
            return Err(AuctionError::NotLoser);
        }
        if !self.outers.contains_key(bidder) {
            return Err(AuctionError::NoBidderKey);
        }
        let txids = self.counted_txids(bidder);
        let gas = GAS_PER_BID_TX.saturating_mul(txids.len() as u64);
        let amount = refund_due(self.sum(bidder), txids.len() as u64);
        Ok(self.preview_of(SpendKind::CountedRefund, bidder, amount, gas, &txids))
    }

    /// Unit-test transition for a counted loser. HTTP does not call this.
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

    pub fn preview_pay(&self) -> Result<SpendPreview, AuctionError> {
        let Phase::WinnerChosen { winner, payout, .. } = &self.phase else {
            return Err(AuctionError::BadPhase);
        };
        if *payout != Payout::TransferApproved {
            return Err(AuctionError::BadPhase);
        }
        if !self.outers.contains_key(winner) {
            return Err(AuctionError::NoBidderKey);
        }
        let txids = self.counted_txids(winner);
        let amount = self.sum(winner);
        Ok(self.preview_of(SpendKind::ArtistPayment, winner, amount, 0, &txids))
    }

    /// Unit-test transition for the artist payout. HTTP does not call this.
    pub fn pay(&mut self) -> Result<u64, AuctionError> {
        let preview = self.preview_pay()?;
        let Phase::WinnerChosen { payout, .. } = &mut self.phase else {
            return Err(AuctionError::BadPhase);
        };
        *payout = Payout::Paid;
        self.paid_amount = preview.amount_zat;
        Ok(preview.amount_zat)
    }

    pub fn preview_uncounted(&self, txid: &str) -> Result<SpendPreview, AuctionError> {
        let txid = txid.trim().to_ascii_lowercase();
        if txid.len() != 64 || !is_hex(&txid) {
            return Err(AuctionError::BadTxid);
        }
        if self.uncounted_done.contains(&txid) {
            return Err(AuctionError::Already);
        }
        let Some(note) = self.notes.iter().find(|n| n.txid == txid) else {
            return Err(AuctionError::NotUncounted);
        };
        if !matches!(note.class, NoteClass::Dust | NoteClass::BadMemo | NoteClass::Late) {
            return Err(AuctionError::NotUncounted);
        }
        if note.bidder.is_empty() || !self.outers.contains_key(&note.bidder) {
            return Err(AuctionError::NoBidderKey);
        }
        let bidder = note.bidder.clone();
        let txids = vec![note.txid.clone()];
        let amount = note.zat;
        Ok(self.preview_of(SpendKind::UncountedRefund, &bidder, amount, 0, &txids))
    }

    /// Unit-test transition. Pays the note zat and does not touch the fold.
    /// HTTP does not call this.
    pub fn refund_uncounted(&mut self, txid: &str) -> Result<u64, AuctionError> {
        let preview = self.preview_uncounted(txid)?;
        let txid = txid.trim().to_ascii_lowercase();
        self.uncounted_done.insert(txid);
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
        format!("{MEMO_TAG}:{id}:{tag}")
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
    fn memo_tag_is_the_sha256_prefix() {
        let dig = Sha256::digest(MEMO_DOMAIN.as_bytes());
        assert_eq!(MEMO_TAG, hex::encode(&dig[..16]));
        assert_eq!(MEMO_TAG.len(), 32);
        assert!(MEMO_TAG.chars().all(|c| c.is_ascii_hexdigit()));
        assert!(!MEMO_TAG.contains('s') && !MEMO_TAG.contains('z'));
    }

    #[test]
    fn statement_binds_kind_and_note_ids() {
        let id = "ab".repeat(16);
        let notes = [String::from("aa"), String::from("bb")];
        let flipped = [String::from("bb"), String::from("aa")];
        let one = [String::from("aa")];
        let same = statement_id("countedRefund", &id, &id, 10, 1, &notes);
        assert_eq!(same, statement_id("countedRefund", &id, &id, 10, 1, &flipped));
        assert_ne!(same, statement_id("artistPayment", &id, &id, 10, 1, &notes));
        assert_ne!(same, statement_id("countedRefund", &id, &id, 10, 1, &one));
        assert_ne!(same, statement_id("countedRefund", &id, &id, 9, 1, &notes));
        assert_ne!(same, statement_id("countedRefund", &id, "other", 10, 1, &notes));
        assert_eq!(same.len(), 64);
    }

    #[test]
    fn artist_key_is_once_and_outers_share_the_label() {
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
        assert_ne!(o1.session_id, inner.session_id);
        assert_ne!(o2.session_id, inner.session_id);
        assert_ne!(o1.session_id, o2.session_id);
        assert_ne!(o1.bidder_seat, o2.bidder_seat);
        assert_ne!(o1.bidder_seat, inner.backend_inner_seat);
        assert_eq!(a.artist_key_id.as_deref(), Some(key(0x11).as_str()));
        let again = nested_position(&inner.artist_key_id, &inner.backend_inner_seat);
        assert_eq!(again, inner.nested_position_id);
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
        a.approve().unwrap();
        let pay = a.preview_pay().unwrap();
        let due = a.preview_refund(&b2).unwrap();
        assert_eq!(pay.seats, SEATS);
        assert_eq!(due.seats, SEATS);
        assert_eq!(due.gas_zat, GAS_PER_BID_TX);
        assert_ne!(pay.statement_id, due.statement_id);
        assert_eq!(a.pay().unwrap(), 350_000);
        assert_eq!(a.paid_amount, 350_000);
        let refunded = a.refund(&b2).unwrap();
        assert_eq!(refunded, 200_000 - GAS_PER_BID_TX);
        assert!(refunded < a.sum(&b2));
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
    fn uncounted_refunds_full_value_and_leaves_the_fold() {
        let mut a = opened();
        let b1 = key(0xaa);
        assert_eq!(
            a.apply_note(&tx(1), "not-a-memo", 200_000, 1).unwrap(),
            NoteClass::BadMemo
        );
        assert_eq!(a.preview_uncounted(&tx(1)).unwrap_err(), AuctionError::NoBidderKey);
        assert_eq!(a.sum(&b1), 0);
        assert!(matches!(a.phase, Phase::Open));

        assert_eq!(a.apply_note(&tx(2), &memo(&a.id, &b1), 50_000, 1).unwrap(), NoteClass::Dust);
        assert_eq!(a.sum(&b1), 0);
        assert!(a.outers.contains_key(&b1));
        assert_eq!(a.refund_uncounted(&tx(2)).unwrap(), 50_000);
        assert_eq!(a.sum(&b1), 0);
        assert!(matches!(a.phase, Phase::Open));
        assert_eq!(a.refund_paid.get(&b1), None);
        assert_eq!(a.refund_uncounted(&tx(2)).unwrap_err(), AuctionError::Already);

        assert_eq!(
            a.apply_note(&tx(3), &memo(&a.id, &b1), 200_000, 11).unwrap(),
            NoteClass::Late
        );
        assert_eq!(a.notes.iter().find(|n| n.txid == tx(3)).unwrap().bidder, b1);
        assert_eq!(a.sum(&b1), 0);
        assert!(matches!(a.phase, Phase::Open));
        assert_eq!(a.refund_uncounted(&tx(3)).unwrap(), 200_000);
        assert_eq!(a.sum(&b1), 0);
        assert!(a.refund_paid.is_empty());
        assert_eq!(a.paid_amount, 0);

        let other = "ff".repeat(16);
        assert_eq!(
            a.apply_note(&tx(4), &memo(&other, &b1), 200_000, 11).unwrap_err(),
            AuctionError::WrongAuction
        );
        assert_eq!(a.notes.len(), 3);
    }

    #[test]
    fn bid_memo_is_not_a_ticket_memo() {
        let id = "ab".repeat(16);
        let tag = "cd".repeat(32);
        let text = memo(&id, &tag);
        assert_eq!(parse_bid_memo(&text), Some((id.clone(), tag.clone())));
        assert!(parse_bid_memo("sezs1:").is_none());
        assert!(parse_bid_memo(&format!("sezsb1:{id}:{tag}")).is_none());
        assert!(parse_bid_memo(&format!("{text}:more")).is_none());
        assert!(parse_bid_memo(&format!("prefix {text}")).is_none());
        assert!(text.find("sezs1:").is_none());
    }
}
