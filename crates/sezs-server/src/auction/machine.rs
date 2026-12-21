//! Auction book.
//!
//! The escrow policy for a future PCZT is 2-of-3. The bidder holds two shares
//! and alone meets the threshold, so the deposit is bidder-controlled. The
//! third share is one co-signer: a 2-of-2 of the auction runtime and the
//! artist. That co-signer cannot move funds alone. This process stores seat
//! ids and session ids. It does not store shares, key packages, or signatures.
//! `authorize` sets a book flag. It is not a signature.
//!
//! `nested_position_id` is a length-prefixed label for the co-signer role, not
//! a verifying key and not a curve point. `statement_id` is a length-prefixed
//! commitment to the book fields and the designated legs. It is not a ZIP-244
//! sighash, it binds no nullifier or recipient, and returning it does not
//! authorize a broadcast. This process does not check that the bidder holds
//! two shares or that the co-signer is only one. The seat names in a preview
//! are roles for that future PCZT.
//!
//! Settlement is the bidder authorizing, inside the window, the designated
//! artist leg and the engine-fee leg. If the winning balance is absent or the
//! window lapses, the book offers the next present bid. The artist cannot
//! force the payment.

use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

/// Assisted-refund withhold per counted bid transaction, in zatoshis.
/// The bidder who spends alone can ignore this quote. Withheld gas is not
/// added to the artist leg. Uncounted notes refund at full note value.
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
/// Two shares of one holder. The co-signer is not a required seat.
pub const SEATS: &[&str] = &["bidder", "bidder"];
pub const THRESHOLD: u8 = 2;
pub const BIDDER_SHARES: u8 = 2;
pub const COSIGNER_SHARES: u8 = 1;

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
    WindowClosed,
    BalanceAbsent,
    FeeExceedsBalance,
    BidderAuthorizes,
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
            AuctionError::WindowClosed => "window_closed",
            AuctionError::BalanceAbsent => "balance_absent",
            AuctionError::FeeExceedsBalance => "fee_exceeds_balance",
            AuctionError::BidderAuthorizes => "bidder_authorizes",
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

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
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
        #[serde(rename = "untilHeight")]
        until_height: u64,
        skipped: BTreeSet<String>,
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

/// The bidder's session id. The map key is the bidder tag. Shares are not stored.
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
    /// Operator window, in heights, opened when a bidder is offered.
    pub window_len: u64,
    /// Engine-fee leg in zatoshis. Zero means the rate is unset: one artist leg.
    pub engine_fee_zat: u64,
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
    /// Bidders whose counted balance is withdrawn or diverted. Not a reason.
    #[serde(default)]
    pub absent: BTreeSet<String>,
}

/// One designated output of a finalizing bundle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Leg {
    pub role: &'static str,
    pub amount_zat: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpendPreview {
    pub kind: SpendKind,
    pub amount_zat: u64,
    pub gas_zat: u64,
    pub legs: Vec<Leg>,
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
    let len = text.len() as u64;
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

/// Label for the co-signer role. Both inputs are length-prefixed. Not a curve point.
pub fn nested_position(artist_key_id: &str, runtime_seat: &str) -> String {
    let mut hasher = Sha256::new();
    absorb(&mut hasher, LABEL_DOMAIN);
    absorb(&mut hasher, artist_key_id);
    absorb(&mut hasher, runtime_seat);
    hex::encode(hasher.finalize())
}

/// Length-prefixed commitment to kind, auction, bidder, amount, gas, each
/// note txid, and each designated leg. Sorted txids. Leg order is kept.
/// Not a sighash.
pub fn statement_id(
    kind: &str,
    auction_id: &str,
    bidder: &str,
    amount_zat: u64,
    gas_zat: u64,
    txids: &[String],
    legs: &[(&str, u64)],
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
    let count = ids.len() as u64;
    hasher.update(count.to_be_bytes());
    for id in ids {
        absorb(&mut hasher, id);
    }
    let legs_n = legs.len() as u64;
    hasher.update(legs_n.to_be_bytes());
    for (role, amount) in legs {
        absorb(&mut hasher, role);
        hasher.update(amount.to_be_bytes());
    }
    hex::encode(hasher.finalize())
}

impl Auction {
    pub fn create(
        event_id: &str,
        artist_participant_id: &str,
        close_height: u64,
        window_len: u64,
        engine_fee_zat: u64,
    ) -> Result<Self, AuctionError> {
        let event_id = event_id.trim();
        let artist_participant_id = artist_participant_id.trim();
        if event_id.is_empty() || event_id.len() > 128 || artist_participant_id.is_empty() {
            return Err(AuctionError::BadArtistKey);
        }
        if close_height == 0 || window_len == 0 {
            return Err(AuctionError::BadHeight);
        }
        let mut id_bytes = [0u8; 16];
        rand::thread_rng().fill_bytes(&mut id_bytes);
        Ok(Self {
            id: hex::encode(id_bytes),
            event_id: event_id.to_string(),
            artist_participant_id: artist_participant_id.to_string(),
            close_height,
            window_len,
            engine_fee_zat,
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
            absent: BTreeSet::new(),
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

    /// Higher counted sum first. Equal sums break by bidder tag, ascending.
    /// That order is a book convention so the walk is a function.
    fn ranked(&self) -> Vec<String> {
        let mut ids: Vec<String> = self.bidders_with_bids().into_keys().collect();
        ids.sort_by(|a, b| self.sum(b).cmp(&self.sum(a)).then_with(|| a.cmp(b)));
        ids
    }

    fn offerable(&self, bidder: &str, skipped: &BTreeSet<String>) -> bool {
        !skipped.contains(bidder)
            && !self.absent.contains(bidder)
            && self.sum(bidder) > self.engine_fee_zat
    }

    fn candidate(&self, skipped: &BTreeSet<String>) -> Option<String> {
        self.ranked()
            .into_iter()
            .find(|b| self.offerable(b, skipped))
    }

    fn skipped_now(&self) -> BTreeSet<String> {
        match &self.phase {
            Phase::WinnerChosen { skipped, .. } => skipped.clone(),
            Phase::Creating
            | Phase::Open
            | Phase::Bidding
            | Phase::Closed
            | Phase::Settled { .. }
            | Phase::Failed => BTreeSet::new(),
        }
    }

    fn open_offer(&mut self, winner: String, skipped: BTreeSet<String>) {
        let pending = self
            .bidders_with_bids()
            .into_iter()
            .filter(|(b, s)| b != &winner && *s > 0 && !self.absent.contains(b))
            .map(|(b, _)| b)
            .collect();
        self.phase = Phase::WinnerChosen {
            winner,
            refunds: Refunds {
                pending,
                done: BTreeSet::new(),
            },
            payout: Payout::NotApproved,
            until_height: self.height.saturating_add(self.window_len),
            skipped,
        };
    }

    fn walk(&mut self, drop: &str) {
        let mut skipped = self.skipped_now();
        skipped.insert(drop.to_string());
        match self.candidate(&skipped) {
            Some(next) => self.open_offer(next, skipped),
            None => self.phase = Phase::Failed,
        }
    }

    fn locked(&self, bidder: &str) -> bool {
        match &self.phase {
            Phase::WinnerChosen { winner, payout, .. } => {
                winner == bidder && *payout == Payout::Paid
            }
            Phase::Settled { winner } => winner == bidder,
            Phase::Creating | Phase::Open | Phase::Bidding | Phase::Closed | Phase::Failed => false,
        }
    }

    pub fn choose(&mut self) -> Result<(), AuctionError> {
        if !matches!(self.phase, Phase::Closed) {
            return Err(AuctionError::BadPhase);
        }
        match self.candidate(&BTreeSet::new()) {
            Some(winner) => self.open_offer(winner, BTreeSet::new()),
            None => self.phase = Phase::Failed,
        }
        Ok(())
    }

    fn can_refund(&self, bidder: &str) -> Result<(), AuctionError> {
        if self.absent.contains(bidder) && self.sum(bidder) > 0 {
            return Err(AuctionError::BalanceAbsent);
        }
        if self.refund_paid.contains_key(bidder) {
            return Err(AuctionError::NotLoser);
        }
        let ok = match &self.phase {
            Phase::WinnerChosen {
                winner, refunds, ..
            } => bidder != winner && refunds.pending.contains(bidder),
            Phase::Failed => self.sum(bidder) > 0,
            Phase::Creating
            | Phase::Open
            | Phase::Bidding
            | Phase::Closed
            | Phase::Settled { .. } => false,
        };
        if ok {
            Ok(())
        } else {
            Err(AuctionError::NotLoser)
        }
    }

    fn preview_of(
        &self,
        kind: SpendKind,
        bidder: &str,
        amount_zat: u64,
        gas_zat: u64,
        txids: &[String],
        legs: Vec<Leg>,
    ) -> SpendPreview {
        let bound: Vec<(&str, u64)> = legs.iter().map(|leg| (leg.role, leg.amount_zat)).collect();
        SpendPreview {
            kind,
            amount_zat,
            gas_zat,
            statement_id: statement_id(
                kind.as_str(),
                &self.id,
                bidder,
                amount_zat,
                gas_zat,
                txids,
                &bound,
            ),
            legs,
            rail: "shielded",
        }
    }

    pub fn preview_refund(&self, bidder: &str) -> Result<SpendPreview, AuctionError> {
        self.can_refund(bidder)?;
        if !self.outers.contains_key(bidder) {
            return Err(AuctionError::NoBidderKey);
        }
        let txids = self.counted_txids(bidder);
        let gas = GAS_PER_BID_TX.saturating_mul(txids.len() as u64);
        let amount = refund_due(self.sum(bidder), txids.len() as u64);
        Ok(self.preview_of(
            SpendKind::CountedRefund,
            bidder,
            amount,
            gas,
            &txids,
            Vec::new(),
        ))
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
            Phase::Creating
            | Phase::Open
            | Phase::Bidding
            | Phase::Closed
            | Phase::Settled { .. } => return Err(AuctionError::NotLoser),
        }
        self.refund_paid
            .insert(bidder.to_string(), preview.amount_zat);
        Ok(preview.amount_zat)
    }

    /// The admin inbox is a different API. This route does not set the flag.
    pub fn approve(&self) -> Result<(), AuctionError> {
        Err(AuctionError::BidderAuthorizes)
    }

    /// Book flag that the offerer will spend the designated bundle. Not a signature.
    pub fn authorize(&mut self) -> Result<(), AuctionError> {
        let (winner, payout, until) = match &self.phase {
            Phase::WinnerChosen {
                winner,
                payout,
                until_height,
                ..
            } => (winner.clone(), *payout, *until_height),
            Phase::Creating
            | Phase::Open
            | Phase::Bidding
            | Phase::Closed
            | Phase::Settled { .. }
            | Phase::Failed => return Err(AuctionError::BadPhase),
        };
        if payout == Payout::TransferApproved {
            return Err(AuctionError::Already);
        }
        if payout != Payout::NotApproved {
            return Err(AuctionError::BadPhase);
        }
        if self.height > until {
            return Err(AuctionError::WindowClosed);
        }
        if self.absent.contains(&winner) {
            return Err(AuctionError::BalanceAbsent);
        }
        if self.sum(&winner) <= self.engine_fee_zat {
            return Err(AuctionError::FeeExceedsBalance);
        }
        if !self.outers.contains_key(&winner) {
            return Err(AuctionError::NoBidderKey);
        }
        let Phase::WinnerChosen { payout, .. } = &mut self.phase else {
            return Err(AuctionError::BadPhase);
        };
        *payout = Payout::TransferApproved;
        Ok(())
    }

    /// Mark the counted balance absent. The current offer walks to the next bidder.
    pub fn leave(&mut self, bidder: &str) -> Result<(), AuctionError> {
        let bidder = bidder.trim().to_ascii_lowercase();
        if self.sum(&bidder) == 0 {
            return Err(AuctionError::NotLoser);
        }
        if self.absent.contains(&bidder) {
            return Err(AuctionError::Already);
        }
        if self.locked(&bidder) {
            return Err(AuctionError::BadPhase);
        }
        let offered =
            matches!(&self.phase, Phase::WinnerChosen { winner, .. } if winner == &bidder);
        self.absent.insert(bidder.clone());
        if offered {
            self.walk(&bidder);
        }
        Ok(())
    }

    /// The window closed before a designated bundle. The deposit stays on the book.
    pub fn lapse(&mut self) -> Result<(), AuctionError> {
        let (winner, payout, until) = match &self.phase {
            Phase::WinnerChosen {
                winner,
                payout,
                until_height,
                ..
            } => (winner.clone(), *payout, *until_height),
            Phase::Creating
            | Phase::Open
            | Phase::Bidding
            | Phase::Closed
            | Phase::Settled { .. }
            | Phase::Failed => return Err(AuctionError::BadPhase),
        };
        if payout == Payout::Paid {
            return Err(AuctionError::BadPhase);
        }
        if self.height <= until {
            return Err(AuctionError::BadPhase);
        }
        self.walk(&winner);
        Ok(())
    }

    fn artist_legs(&self, sum: u64) -> Result<(u64, Vec<Leg>), AuctionError> {
        if sum <= self.engine_fee_zat {
            return Err(AuctionError::FeeExceedsBalance);
        }
        let artist = sum - self.engine_fee_zat;
        let legs = if self.engine_fee_zat == 0 {
            vec![Leg {
                role: "artist",
                amount_zat: artist,
            }]
        } else {
            vec![
                Leg {
                    role: "artist",
                    amount_zat: artist,
                },
                Leg {
                    role: "engine",
                    amount_zat: self.engine_fee_zat,
                },
            ]
        };
        Ok((artist, legs))
    }

    pub fn preview_pay(&self) -> Result<SpendPreview, AuctionError> {
        let Phase::WinnerChosen {
            winner,
            payout,
            until_height,
            ..
        } = &self.phase
        else {
            return Err(AuctionError::BadPhase);
        };
        if *payout != Payout::TransferApproved {
            return Err(AuctionError::BadPhase);
        }
        if self.height > *until_height {
            return Err(AuctionError::WindowClosed);
        }
        if self.absent.contains(winner) {
            return Err(AuctionError::BalanceAbsent);
        }
        if !self.outers.contains_key(winner) {
            return Err(AuctionError::NoBidderKey);
        }
        let (amount, legs) = self.artist_legs(self.sum(winner))?;
        let txids = self.counted_txids(winner);
        Ok(self.preview_of(SpendKind::ArtistPayment, winner, amount, 0, &txids, legs))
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
        if !matches!(
            note.class,
            NoteClass::Dust | NoteClass::BadMemo | NoteClass::Late
        ) {
            return Err(AuctionError::NotUncounted);
        }
        if note.bidder.is_empty() || !self.outers.contains_key(&note.bidder) {
            return Err(AuctionError::NoBidderKey);
        }
        let bidder = note.bidder.clone();
        let txids = vec![note.txid.clone()];
        let amount = note.zat;
        Ok(self.preview_of(
            SpendKind::UncountedRefund,
            &bidder,
            amount,
            0,
            &txids,
            Vec::new(),
        ))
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
        let Phase::WinnerChosen {
            winner,
            refunds,
            payout,
            ..
        } = &self.phase
        else {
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

    fn opened_with(window: u64, fee: u64) -> Auction {
        let mut a = Auction::create("event-1", "prt-1", 10, window, fee).unwrap();
        a.bind_registration().unwrap();
        a.generate_artist_key(&key(0x11)).unwrap();
        a.establish_inner().unwrap();
        a.open().unwrap();
        a
    }

    fn opened() -> Auction {
        opened_with(5, 0)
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
        let same = statement_id("countedRefund", &id, &id, 10, 1, &notes, &[]);
        assert_eq!(
            same,
            statement_id("countedRefund", &id, &id, 10, 1, &flipped, &[])
        );
        assert_ne!(
            same,
            statement_id("artistPayment", &id, &id, 10, 1, &notes, &[])
        );
        assert_ne!(
            same,
            statement_id("countedRefund", &id, &id, 10, 1, &one, &[])
        );
        assert_ne!(
            same,
            statement_id("countedRefund", &id, &id, 9, 1, &notes, &[])
        );
        assert_ne!(
            same,
            statement_id("countedRefund", &id, "other", 10, 1, &notes, &[])
        );
        let artist = statement_id("artistPayment", &id, &id, 9, 0, &notes, &[("artist", 9)]);
        let split = statement_id(
            "artistPayment",
            &id,
            &id,
            9,
            0,
            &notes,
            &[("artist", 8), ("engine", 1)],
        );
        assert_ne!(artist, split);
        assert_eq!(same.len(), 64);
    }

    #[test]
    fn artist_key_is_once_and_outers_share_the_label() {
        let mut a = Auction::create("event-1", "prt-1", 10, 5, 0).unwrap();
        a.generate_artist_key(&key(0x11)).unwrap();
        assert_eq!(
            a.generate_artist_key(&key(0x22)).unwrap_err(),
            AuctionError::ArtistKeyOnce
        );
        assert_eq!(
            a.open_outer(&key(0xaa)).unwrap_err(),
            AuctionError::OuterBeforeInner
        );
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
    fn losing_refund_withholds_gas_and_pays_the_artist_leg() {
        let mut a = opened_with(5, 1_000);
        let b1 = key(0xaa);
        let b2 = key(0xbb);
        a.apply_note(&tx(1), &memo(&a.id, &b1), 200_000, 1).unwrap();
        a.apply_note(&tx(2), &memo(&a.id, &b1), 150_000, 1).unwrap();
        a.apply_note(&tx(3), &memo(&a.id, &b2), 200_000, 1).unwrap();
        assert_eq!(
            a.apply_note(&tx(1), &memo(&a.id, &b1), 200_000, 1),
            Err(AuctionError::Replay)
        );
        assert_eq!(
            a.apply_note(&tx(4), &memo(&a.id, &b2), 10, 1).unwrap(),
            NoteClass::Dust
        );
        assert_eq!(a.sum(&b1), 350_000);
        assert_eq!(a.note_count(&b2), 1);
        a.tick(10).unwrap();
        a.close().unwrap();
        a.choose().unwrap();
        assert!(matches!(
            &a.phase,
            Phase::WinnerChosen { until_height: 15, winner, .. } if winner == &b1
        ));
        assert_eq!(a.refund(&b1).unwrap_err(), AuctionError::NotLoser);
        assert_eq!(a.approve(), Err(AuctionError::BidderAuthorizes));
        assert_eq!(a.preview_pay().unwrap_err(), AuctionError::BadPhase);
        a.authorize().unwrap();
        let pay = a.preview_pay().unwrap();
        let due = a.preview_refund(&b2).unwrap();
        assert_eq!(SEATS, ["bidder", "bidder"]);
        assert_eq!(THRESHOLD, 2);
        assert_eq!(BIDDER_SHARES, 2);
        assert_eq!(COSIGNER_SHARES, 1);
        assert_eq!(pay.amount_zat, 349_000);
        assert_eq!(pay.legs.len(), 2);
        assert_eq!(pay.legs[0].role, "artist");
        assert_eq!(pay.legs[0].amount_zat, 349_000);
        assert_eq!(pay.legs[1].role, "engine");
        assert_eq!(pay.legs[1].amount_zat, 1_000);
        assert!(due.legs.is_empty());
        assert_eq!(due.gas_zat, GAS_PER_BID_TX);
        assert_ne!(pay.statement_id, due.statement_id);
        assert_eq!(a.pay().unwrap(), 349_000);
        assert_eq!(a.paid_amount, 349_000);
        let refunded = a.refund(&b2).unwrap();
        assert_eq!(refunded, 200_000 - GAS_PER_BID_TX);
        assert!(refunded < a.sum(&b2));
        a.settle().unwrap();
        assert!(matches!(a.phase, Phase::Settled { .. }));
        assert_eq!(a.broadcast(), Err(AuctionError::ChainUnavailable));
    }

    #[test]
    fn tie_offers_the_lower_tag_and_refunds_only_the_other() {
        let mut a = opened();
        let b1 = key(0xaa);
        let b2 = key(0xbb);
        a.apply_note(&tx(1), &memo(&a.id, &b1), 200_000, 1).unwrap();
        a.apply_note(&tx(2), &memo(&a.id, &b2), 200_000, 1).unwrap();
        a.tick(10).unwrap();
        a.close().unwrap();
        a.choose().unwrap();
        assert!(matches!(&a.phase, Phase::WinnerChosen { winner, .. } if winner == &b1));
        assert_eq!(a.choose().unwrap_err(), AuctionError::BadPhase);
        assert_eq!(a.refund(&b1).unwrap_err(), AuctionError::NotLoser);
        assert_eq!(a.refund(&b2).unwrap(), 190_000);
        assert_eq!(a.paid_amount, 0);
    }

    #[test]
    fn leave_or_lapse_walks_then_bidders_run_out() {
        let mut a = opened_with(2, 0);
        let b1 = key(0xaa);
        let b2 = key(0xbb);
        a.apply_note(&tx(1), &memo(&a.id, &b1), 300_000, 1).unwrap();
        a.apply_note(&tx(2), &memo(&a.id, &b2), 200_000, 1).unwrap();
        a.tick(10).unwrap();
        a.close().unwrap();
        a.choose().unwrap();
        assert_eq!(a.lapse().unwrap_err(), AuctionError::BadPhase);
        a.leave(&b1).unwrap();
        assert!(a.absent.contains(&b1));
        assert!(
            matches!(&a.phase, Phase::WinnerChosen { winner, until_height: 12, .. } if winner == &b2)
        );
        assert_eq!(a.refund(&b1).unwrap_err(), AuctionError::BalanceAbsent);
        a.tick(12).unwrap();
        assert_eq!(a.lapse().unwrap_err(), AuctionError::BadPhase);
        a.tick(13).unwrap();
        a.lapse().unwrap();
        assert!(matches!(a.phase, Phase::Failed));
        assert!(!a.absent.contains(&b2));
        assert_eq!(a.paid_amount, 0);
        assert_eq!(a.authorize().unwrap_err(), AuctionError::BadPhase);
    }

    #[test]
    fn fee_above_the_only_bid_fails_the_book() {
        let mut a = opened_with(5, 250_000);
        let b1 = key(0xaa);
        a.apply_note(&tx(1), &memo(&a.id, &b1), 200_000, 1).unwrap();
        a.tick(10).unwrap();
        a.close().unwrap();
        a.choose().unwrap();
        assert!(matches!(a.phase, Phase::Failed));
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
        a.choose().unwrap();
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
        assert_eq!(
            a.preview_uncounted(&tx(1)).unwrap_err(),
            AuctionError::NoBidderKey
        );
        assert_eq!(a.sum(&b1), 0);
        assert!(matches!(a.phase, Phase::Open));

        assert_eq!(
            a.apply_note(&tx(2), &memo(&a.id, &b1), 50_000, 1).unwrap(),
            NoteClass::Dust
        );
        assert_eq!(a.sum(&b1), 0);
        assert!(a.outers.contains_key(&b1));
        assert_eq!(a.refund_uncounted(&tx(2)).unwrap(), 50_000);
        assert_eq!(a.sum(&b1), 0);
        assert!(matches!(a.phase, Phase::Open));
        assert_eq!(a.refund_paid.get(&b1), None);
        assert_eq!(
            a.refund_uncounted(&tx(2)).unwrap_err(),
            AuctionError::Already
        );

        assert_eq!(
            a.apply_note(&tx(3), &memo(&a.id, &b1), 200_000, 11)
                .unwrap(),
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
            a.apply_note(&tx(4), &memo(&other, &b1), 200_000, 11)
                .unwrap_err(),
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
