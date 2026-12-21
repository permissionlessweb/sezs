//! RedPallas one-hop referral certificates, anti-DDoS checkout gating,
//! 95% invalid-link refunds, and privacy-preserving scalper-enabler telemetry.
//!
//! Cryptographic boundary:
//! - Uses the exact Zcash Orchard RedPallas `SpendAuth` primitive (`zakura-reddsa` +
//!   `zakura-pasta-curves`) already compiled in `sezs-ticket-v2`.
//! - Every minted certificate rerandomizes the issuer's `SigningKey<SpendAuth>`
//!   with a fresh Pallas scalar (`rsk = ask.randomize(&alpha)`, `rk = ak.randomize(&alpha)`),
//!   so outside observers cannot link certificates from the same issuer.
//! - 1-layer-only recursion: `DelegationDepth::{Root, OneHop}` and `LinkOrigin`
//!   store ONLY the direct `parent_hash: LinkHash`, never a multi-hop chain.
//! - Invalid/spoofed/exhausted link payments are never admitted to the guest list;
//!   they enter `IngestOutcome::InvalidLinkRefundEligible` (95% refund / 5% slash)
//!   and increment link-keyed telemetry with zero buyer PII.

use base64::Engine;
use ff::Field;
use pasta_curves::pallas;
use reddsa::{orchard::SpendAuth, Signature, SigningKey, VerificationKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use subtle::ConstantTimeEq;

const CERT_DOMAIN: &[u8] = b"sezs-referral-cert-v1\0";
const HASH_DOMAIN: &[u8] = b"sezs-referral-hash-v1\0";
pub const REFUND_CLAIM_DOMAIN: &[u8] = b"sezs-invalid-link-refund-v1\0";
pub const SHARE_AUTH_DOMAIN: &[u8] = b"sezs-purchaser-share-v1\0";
const PURCHASER_PARENT_DOMAIN: &[u8] = b"sezs-purchaser-parent-v1\0";

pub const CERT_VERSION: u8 = 1;
pub const MAX_FANOUT: u16 = 64;
pub const MAX_USES: u16 = 1024;
pub const DEFAULT_LINK_TTL_MS: i64 = 7 * 24 * 60 * 60 * 1000;
pub const DEFAULT_PENDING_INVOICE_TTL_MS: i64 = 30 * 60 * 1000;
pub const DEFAULT_MAX_PENDING_INVOICES: usize = 256;
pub const DEFAULT_RATE_WINDOW_MS: i64 = 60_000;
pub const DEFAULT_RATE_MAX_REQUESTS: usize = 20;
pub const DEFAULT_SCALPER_BURST_THRESHOLD: u32 = 3;

/// 32-byte SHA-256 hash of a signed `CheckoutLink`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LinkHash([u8; 32]);

impl LinkHash {
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    pub fn parse_hex(raw: &str) -> Result<Self, LinkError> {
        let s = raw.trim().trim_start_matches("0x");
        if s.len() != 64 {
            return Err(LinkError::MalformedLink);
        }
        let decoded = hex::decode(s).map_err(|_| LinkError::MalformedLink)?;
        let arr: [u8; 32] = decoded
            .as_slice()
            .try_into()
            .map_err(|_| LinkError::MalformedLink)?;
        Ok(Self(arr))
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    pub fn to_hex(self) -> String {
        hex::encode(self.0)
    }

    /// 64-bit collision-resistant tag embedded in Zcash 512-byte memos
    /// as `sezs1:<64-hex-C>;l:<16-hex-tag>`.
    pub fn tag(self) -> LinkTag {
        let mut out = [0u8; 8];
        out.copy_from_slice(&self.0[..8]);
        LinkTag(out)
    }
}

impl Serialize for LinkHash {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_hex())
    }
}

impl<'de> Deserialize<'de> for LinkHash {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(d)?;
        Self::parse_hex(&raw).map_err(serde::de::Error::custom)
    }
}

/// 8-byte (16-hex) memo tag derived from the first 8 bytes of `LinkHash`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LinkTag([u8; 8]);

impl LinkTag {
    pub fn parse_hex(raw: &str) -> Result<Self, LinkError> {
        let s = raw.trim();
        if s.len() != 16 {
            return Err(LinkError::MalformedLink);
        }
        let decoded = hex::decode(s).map_err(|_| LinkError::MalformedLink)?;
        let arr: [u8; 8] = decoded
            .as_slice()
            .try_into()
            .map_err(|_| LinkError::MalformedLink)?;
        Ok(Self(arr))
    }

    pub fn to_hex(self) -> String {
        hex::encode(self.0)
    }
}

impl Serialize for LinkTag {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_hex())
    }
}

impl<'de> Deserialize<'de> for LinkTag {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(d)?;
        Self::parse_hex(&raw).map_err(serde::de::Error::custom)
    }
}

/// Optional 11-byte (22-hex) Orchard diversifier for per-link diversified addresses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DiversifierTag([u8; 11]);

impl DiversifierTag {
    pub fn parse_hex(raw: &str) -> Result<Self, LinkError> {
        let s = raw.trim().trim_start_matches("0x");
        if s.len() != 22 {
            return Err(LinkError::MalformedDiversifier);
        }
        let decoded = hex::decode(s).map_err(|_| LinkError::MalformedDiversifier)?;
        let arr: [u8; 11] = decoded
            .as_slice()
            .try_into()
            .map_err(|_| LinkError::MalformedDiversifier)?;
        Ok(Self(arr))
    }

    pub fn to_hex(self) -> String {
        hex::encode(self.0)
    }
}

impl Serialize for DiversifierTag {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_hex())
    }
}

impl<'de> Deserialize<'de> for DiversifierTag {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(d)?;
        Self::parse_hex(&raw).map_err(serde::de::Error::custom)
    }
}

/// Bounded fan-out `n` (1..=MAX_FANOUT) enforced at parse time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FanOut(u16);

impl FanOut {
    pub fn new(n: u16) -> Result<Self, LinkError> {
        if (1..=MAX_FANOUT).contains(&n) {
            Ok(Self(n))
        } else {
            Err(LinkError::InvalidFanOut)
        }
    }

    pub fn get(self) -> u16 {
        self.0
    }
}

/// Validated Zcash shielded/unified refund address (parse-don't-validate).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShieldedAddress(String);

impl ShieldedAddress {
    pub fn parse(raw: &str) -> Result<Self, ClaimError> {
        let s = raw.trim();
        let valid_prefix = s.starts_with("u1")
            || s.starts_with("utest1")
            || s.starts_with("uregtest1")
            || s.starts_with("zs1")
            || s.starts_with("ztestsapling1")
            || s.starts_with("zregtestsapling1");
        let valid_chars = s.is_ascii() && !s.chars().any(char::is_whitespace);
        if valid_prefix && valid_chars && (40..=512).contains(&s.len()) {
            Ok(Self(s.to_string()))
        } else {
            Err(ClaimError::InvalidRefundAddress)
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Strict 1-layer delegation depth: `Root` can mint up to `n` `OneHop` children;
/// `OneHop` cannot delegate further.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DelegationDepth {
    Root,
    OneHop,
}

/// Direct-issuer-only link origin. Never stores multi-hop ancestor chains.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LinkOrigin {
    AmbassadorRoot,
    DelegatedChild { parent_hash: LinkHash },
    PurchaserShare { parent_hash: LinkHash },
}

impl LinkOrigin {
    pub fn parent_hash(self) -> Option<LinkHash> {
        match self {
            Self::AmbassadorRoot => None,
            Self::DelegatedChild { parent_hash } | Self::PurchaserShare { parent_hash } => {
                Some(parent_hash)
            }
        }
    }
}

/// RedPallas-signed one-hop checkout link certificate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckoutLink {
    pub version: u8,
    pub event_id: String,
    pub origin: LinkOrigin,
    pub depth: DelegationDepth,
    pub subject_vk: String,
    pub issuer_rk: String,
    pub max_children: u16,
    pub max_uses: u16,
    pub expires_at_ms: i64,
    pub nonce: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diversifier: Option<DiversifierTag>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dest_override: Option<String>,
    pub signature: String,
}

impl CheckoutLink {
    pub fn signing_bytes(&self) -> Vec<u8> {
        let mut buf = Vec::with_capacity(256);
        buf.extend_from_slice(CERT_DOMAIN);
        buf.push(self.version);
        buf.extend_from_slice(&(self.event_id.len() as u32).to_le_bytes());
        buf.extend_from_slice(self.event_id.as_bytes());
        match self.origin {
            LinkOrigin::AmbassadorRoot => buf.push(0),
            LinkOrigin::DelegatedChild { parent_hash } => {
                buf.push(1);
                buf.extend_from_slice(parent_hash.as_bytes());
            }
            LinkOrigin::PurchaserShare { parent_hash } => {
                buf.push(2);
                buf.extend_from_slice(parent_hash.as_bytes());
            }
        }
        match self.depth {
            DelegationDepth::Root => buf.push(0),
            DelegationDepth::OneHop => buf.push(1),
        }
        buf.extend_from_slice(self.subject_vk.as_bytes());
        buf.extend_from_slice(self.issuer_rk.as_bytes());
        buf.extend_from_slice(&self.max_children.to_le_bytes());
        buf.extend_from_slice(&self.max_uses.to_le_bytes());
        buf.extend_from_slice(&self.expires_at_ms.to_le_bytes());
        buf.extend_from_slice(self.nonce.as_bytes());
        if let Some(d) = self.diversifier {
            buf.push(1);
            buf.extend_from_slice(d.to_hex().as_bytes());
        } else {
            buf.push(0);
        }
        if let Some(ref dest) = self.dest_override {
            buf.push(1);
            buf.extend_from_slice(&(dest.len() as u32).to_le_bytes());
            buf.extend_from_slice(dest.as_bytes());
        } else {
            buf.push(0);
        }
        buf
    }

    pub fn link_hash(&self) -> LinkHash {
        let mut h = Sha256::new();
        h.update(HASH_DOMAIN);
        h.update(self.signing_bytes());
        h.update(self.signature.as_bytes());
        LinkHash::from_bytes(h.finalize().into())
    }

    pub fn link_tag(&self) -> LinkTag {
        self.link_hash().tag()
    }

    /// Offline RedPallas SpendAuth verification — requires zero server state.
    pub fn verify_offline(&self, now_ms: i64) -> Result<(), LinkError> {
        if self.version != CERT_VERSION {
            return Err(LinkError::MalformedLink);
        }
        match (self.origin, self.depth) {
            (LinkOrigin::AmbassadorRoot, DelegationDepth::Root)
            | (LinkOrigin::PurchaserShare { .. }, DelegationDepth::Root) => {
                if self.max_children > MAX_FANOUT {
                    return Err(LinkError::InvalidFanOut);
                }
            }
            (LinkOrigin::DelegatedChild { .. }, DelegationDepth::OneHop) => {
                if self.max_children != 0 {
                    return Err(LinkError::MaxDepthExceeded);
                }
            }
            _ => return Err(LinkError::MaxDepthExceeded),
        }
        if self.max_uses == 0 || self.max_uses > MAX_USES {
            return Err(LinkError::MalformedLink);
        }
        if now_ms >= self.expires_at_ms {
            return Err(LinkError::Expired);
        }
        let rk_bytes = decode_hex_32(&self.issuer_rk).ok_or(LinkError::InvalidSignature)?;
        let sig_bytes = decode_hex_64(&self.signature).ok_or(LinkError::InvalidSignature)?;
        let vk = VerificationKey::<SpendAuth>::try_from(rk_bytes)
            .map_err(|_| LinkError::InvalidSignature)?;
        let sig = Signature::<SpendAuth>::from(sig_bytes);
        vk.verify(&self.signing_bytes(), &sig)
            .map_err(|_| LinkError::InvalidSignature)
    }

    pub fn encode_fragment(&self) -> Result<String, LinkError> {
        let bytes = serde_json::to_vec(self).map_err(|_| LinkError::MalformedLink)?;
        Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes))
    }

    pub fn decode_fragment(raw: &str) -> Result<Self, LinkError> {
        let trimmed = raw
            .trim()
            .trim_start_matches('#')
            .trim_start_matches("l=");
        let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(trimmed)
            .map_err(|_| LinkError::MalformedLink)?;
        serde_json::from_slice(&bytes).map_err(|_| LinkError::MalformedLink)
    }

    pub fn checkout_url(&self, base_url: &str) -> Result<String, LinkError> {
        let frag = self.encode_fragment()?;
        Ok(format!("{}#l={frag}", base_url.trim_end_matches('#')))
    }
}

/// Refund fee schedules as a strict discriminated union.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RefundSchedule {
    /// Voluntary buyer refund: 80% returned, 20% fee (2000 bps).
    VoluntaryBuyer80,
    /// Invalid/spoofed/exhausted link anti-DoS slash: 95% returned, 5% fee (500 bps).
    InvalidLinkSlashed95,
}

impl RefundSchedule {
    pub fn fee_bps(self) -> u64 {
        match self {
            Self::VoluntaryBuyer80 => 2000,
            Self::InvalidLinkSlashed95 => 500,
        }
    }

    pub fn split_u64(self, amount: u64) -> (u64, u64) {
        let fee = ((u128::from(amount) * u128::from(self.fee_bps())) / 10_000) as u64;
        (amount.saturating_sub(fee), fee)
    }

    pub fn split_i64(self, amount: i64) -> (i64, i64) {
        let positive = amount.max(0) as u64;
        let (refund, fee) = self.split_u64(positive);
        (refund as i64, fee as i64)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkValidity {
    Valid {
        link_hash: LinkHash,
        parent_hash: Option<LinkHash>,
        tag: LinkTag,
        dest_override: Option<String>,
    },
    Missing,
    Malformed,
    InvalidSignature,
    Unknown,
    Expired {
        link_hash: LinkHash,
        parent_hash: Option<LinkHash>,
    },
    Exhausted {
        link_hash: LinkHash,
        parent_hash: Option<LinkHash>,
    },
    Revoked {
        link_hash: LinkHash,
        parent_hash: Option<LinkHash>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InvalidLinkReason {
    MissingLink,
    MalformedLink,
    InvalidSignature,
    UnknownLink,
    ExpiredLink,
    ExhaustedLink,
    RevokedLink,
}

impl InvalidLinkReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::MissingLink => "missing_link",
            Self::MalformedLink => "malformed_link",
            Self::InvalidSignature => "invalid_signature",
            Self::UnknownLink => "unknown_link",
            Self::ExpiredLink => "expired_link",
            Self::ExhaustedLink => "exhausted_link",
            Self::RevokedLink => "revoked_link",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IngestOutcome {
    Admitted {
        commitment: String,
        leaf_count: usize,
        root: String,
    },
    AlreadyPaid {
        commitment: String,
    },
    Underpaid {
        commitment: String,
        received_zat: u64,
        quoted_zat: u64,
    },
    InvalidLinkRefundEligible {
        commitment: String,
        reason: InvalidLinkReason,
        amount_zat: u64,
        refund_zat: u64,
        fee_zat: u64,
        link_hash: Option<LinkHash>,
        parent_hash: Option<LinkHash>,
    },
    Rejected(IngestError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IngestError {
    BadTxid,
    BadCommitment,
    UnknownInvoice,
    WrongRail,
    NoQuote,
    TreeFull,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkError {
    MalformedLink,
    MalformedDiversifier,
    InvalidFanOut,
    InvalidTtl,
    InvalidSignature,
    UnknownParent,
    MaxDepthExceeded,
    FanOutExhausted,
    Expired,
    Revoked,
    WrongEvent,
    RateLimited,
    PendingCapReached,
    Unauthorized,
}

impl LinkError {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::MalformedLink => "malformed_link",
            Self::MalformedDiversifier => "malformed_diversifier",
            Self::InvalidFanOut => "invalid_fan_out",
            Self::InvalidTtl => "invalid_ttl",
            Self::InvalidSignature => "invalid_signature",
            Self::UnknownParent => "unknown_parent",
            Self::MaxDepthExceeded => "max_depth_exceeded",
            Self::FanOutExhausted => "fan_out_exhausted",
            Self::Expired => "link_expired",
            Self::Revoked => "link_revoked",
            Self::WrongEvent => "wrong_event",
            Self::RateLimited => "rate_limited",
            Self::PendingCapReached => "pending_invoice_cap_reached",
            Self::Unauthorized => "unauthorized",
        }
    }
}

impl std::fmt::Display for LinkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OwnershipProof {
    RefundToken { token: String },
    RedPallasAuth { vk: String, sig: String },
    CommitmentPreimage {
        preimage: String,
        sku: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClaimError {
    NotEligible,
    AlreadyClaimed,
    InvalidCommitmentProof,
    InvalidRefundAddress,
    BadCommitment,
}

impl ClaimError {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotEligible => "not_eligible",
            Self::AlreadyClaimed => "already_claimed",
            Self::InvalidCommitmentProof => "invalid_commitment_proof",
            Self::InvalidRefundAddress => "invalid_refund_address",
            Self::BadCommitment => "bad_commitment",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PayoutQueueStatus {
    QueuedForFrost,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RefundPayoutClaim {
    pub commitment: String,
    pub refund_address: ShieldedAddress,
    pub refund_zat: u64,
    pub fee_zat: u64,
    pub schedule: RefundSchedule,
    pub claimed_at_ms: i64,
    pub status: PayoutQueueStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InvalidLinkRefundRecord {
    pub commitment: String,
    pub txid: String,
    pub amount_zat: u64,
    pub refund_zat: u64,
    pub fee_zat: u64,
    pub reason: InvalidLinkReason,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link_hash: Option<LinkHash>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_hash: Option<LinkHash>,
    pub recorded_at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim: Option<RefundPayoutClaim>,
}

/// Link-level scalper-enabler telemetry keyed ONLY by `LinkHash` and direct `parent_hash`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkTelemetry {
    pub link_hash: LinkHash,
    pub link_tag: LinkTag,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_hash: Option<LinkHash>,
    pub depth: DelegationDepth,
    pub children_minted: u16,
    pub max_children: u16,
    pub uses: u16,
    pub max_uses: u16,
    pub paid_admitted: u32,
    pub invalid_attempts: u32,
    pub exhausted_attempts: u32,
    pub expired_attempts: u32,
    pub slashed_refunds_count: u32,
    pub slashed_fee_zat_total: u64,
    pub flagged_scalper_enabler: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReferralGateMode {
    Required,
    WhenConfigured,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MintedLink {
    pub link_hash: LinkHash,
    pub link_tag: LinkTag,
    pub cert: CheckoutLink,
    pub fragment: String,
    pub checkout_url: String,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct LinkInput<'a> {
    pub cert_fragment: Option<&'a str>,
    pub link_tag: Option<&'a str>,
    pub diversifier: Option<&'a str>,
}

impl<'a> LinkInput<'a> {
    pub fn is_empty(self) -> bool {
        self.cert_fragment
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .is_none()
            && self
                .link_tag
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .is_none()
            && self
                .diversifier
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .is_none()
    }
}

#[derive(Debug, Clone)]
pub struct MintSpec<'a> {
    pub event_id: &'a str,
    pub fan_out: FanOut,
    pub max_uses: u16,
    pub ttl_ms: i64,
    pub diversifier: Option<DiversifierTag>,
    pub dest_override: Option<String>,
    pub base_url: &'a str,
    pub now_ms: i64,
}

#[derive(Debug, Clone)]
pub struct InvalidPaymentInput<'a> {
    pub commitment: &'a str,
    pub txid: &'a str,
    pub amount_zat: u64,
    pub reason: InvalidLinkReason,
    pub link_hash: Option<LinkHash>,
    pub parent_hash: Option<LinkHash>,
    pub now_ms: i64,
}

struct CertFields<'a> {
    event_id: &'a str,
    origin: LinkOrigin,
    depth: DelegationDepth,
    max_children: u16,
    max_uses: u16,
    expires_at_ms: i64,
    diversifier: Option<DiversifierTag>,
    dest_override: Option<String>,
}

struct StoredLink {
    cert: CheckoutLink,
    subject_sk: SigningKey<SpendAuth>,
    children_minted: u16,
    uses: u16,
    revoked: bool,
}

pub struct ReferralLedger {
    organizer_sk: SigningKey<SpendAuth>,
    gate_mode: ReferralGateMode,
    links: HashMap<LinkHash, StoredLink>,
    by_tag: HashMap<LinkTag, LinkHash>,
    by_diversifier: HashMap<DiversifierTag, LinkHash>,
    telemetry: HashMap<LinkHash, LinkTelemetry>,
    invalid_refunds: HashMap<String, InvalidLinkRefundRecord>,
    invoice_rate: HashMap<String, Vec<i64>>,
    pub max_pending_invoices: usize,
    pub pending_invoice_ttl_ms: i64,
    pub rate_window_ms: i64,
    pub rate_max_requests: usize,
    pub scalper_burst_threshold: u32,
}

impl ReferralLedger {
    pub fn new(gate_mode: ReferralGateMode) -> Self {
        let mut rng = sezs_ticket_v2::os_rng();
        let organizer_sk = SigningKey::<SpendAuth>::new(&mut rng);
        Self {
            organizer_sk,
            gate_mode,
            links: HashMap::new(),
            by_tag: HashMap::new(),
            by_diversifier: HashMap::new(),
            telemetry: HashMap::new(),
            invalid_refunds: HashMap::new(),
            invoice_rate: HashMap::new(),
            max_pending_invoices: DEFAULT_MAX_PENDING_INVOICES,
            pending_invoice_ttl_ms: DEFAULT_PENDING_INVOICE_TTL_MS,
            rate_window_ms: DEFAULT_RATE_WINDOW_MS,
            rate_max_requests: DEFAULT_RATE_MAX_REQUESTS,
            scalper_burst_threshold: DEFAULT_SCALPER_BURST_THRESHOLD,
        }
    }

    pub fn set_gate_mode(&mut self, mode: ReferralGateMode) {
        self.gate_mode = mode;
    }

    pub fn is_gate_active(&self) -> bool {
        match self.gate_mode {
            ReferralGateMode::Required => true,
            ReferralGateMode::WhenConfigured => !self.links.is_empty(),
        }
    }

    pub fn mint_ambassador_root(&mut self, spec: MintSpec<'_>) -> Result<MintedLink, LinkError> {
        if spec.ttl_ms <= 0 || spec.max_uses == 0 || spec.max_uses > MAX_USES {
            return Err(LinkError::InvalidTtl);
        }
        let mut rng = sezs_ticket_v2::os_rng();
        let subject_sk = SigningKey::<SpendAuth>::new(&mut rng);
        let cert = sign_cert(
            &self.organizer_sk,
            &subject_sk,
            CertFields {
                event_id: spec.event_id,
                origin: LinkOrigin::AmbassadorRoot,
                depth: DelegationDepth::Root,
                max_children: spec.fan_out.get(),
                max_uses: spec.max_uses,
                expires_at_ms: spec.now_ms.saturating_add(spec.ttl_ms),
                diversifier: spec.diversifier,
                dest_override: spec.dest_override,
            },
        );
        self.register_link(cert, subject_sk, spec.base_url)
    }

    pub fn mint_child(
        &mut self,
        parent_ref: &str,
        spec: MintSpec<'_>,
    ) -> Result<MintedLink, LinkError> {
        if spec.ttl_ms <= 0 || spec.max_uses == 0 || spec.max_uses > MAX_USES {
            return Err(LinkError::InvalidTtl);
        }
        let parent_hash = self.resolve_parent_hash(parent_ref)?;
        let (parent_sk_bytes, parent_expires_at, parent_event_id) = {
            let parent = self
                .links
                .get_mut(&parent_hash)
                .ok_or(LinkError::UnknownParent)?;
            if parent.cert.event_id != spec.event_id {
                return Err(LinkError::WrongEvent);
            }
            if parent.revoked {
                return Err(LinkError::Revoked);
            }
            if spec.now_ms >= parent.cert.expires_at_ms {
                self.bump_expired(parent_hash);
                return Err(LinkError::Expired);
            }
            match parent.cert.depth {
                DelegationDepth::Root => {}
                DelegationDepth::OneHop => return Err(LinkError::MaxDepthExceeded),
            }
            if parent.children_minted >= parent.cert.max_children {
                self.bump_exhausted(parent_hash);
                return Err(LinkError::FanOutExhausted);
            }
            parent.children_minted = parent.children_minted.saturating_add(1);
            let sk_bytes: [u8; 32] = parent.subject_sk.into();
            (sk_bytes, parent.cert.expires_at_ms, parent.cert.event_id.clone())
        };
        if let Some(t) = self.telemetry.get_mut(&parent_hash) {
            t.children_minted = t.children_minted.saturating_add(1);
        }
        let parent_sk = SigningKey::<SpendAuth>::try_from(parent_sk_bytes)
            .map_err(|_| LinkError::InvalidSignature)?;
        let mut rng = sezs_ticket_v2::os_rng();
        let child_sk = SigningKey::<SpendAuth>::new(&mut rng);
        let child_expiry = spec.now_ms.saturating_add(spec.ttl_ms).min(parent_expires_at);
        let cert = sign_cert(
            &parent_sk,
            &child_sk,
            CertFields {
                event_id: &parent_event_id,
                origin: LinkOrigin::DelegatedChild { parent_hash },
                depth: DelegationDepth::OneHop,
                max_children: 0,
                max_uses: spec.max_uses,
                expires_at_ms: child_expiry,
                diversifier: spec.diversifier,
                dest_override: spec.dest_override,
            },
        );
        self.register_link(cert, child_sk, spec.base_url)
    }

    pub fn mint_purchaser_share(
        &mut self,
        commitment_hex: &str,
        spec: MintSpec<'_>,
    ) -> Result<MintedLink, LinkError> {
        if spec.ttl_ms <= 0 || spec.max_uses == 0 || spec.max_uses > MAX_USES {
            return Err(LinkError::InvalidTtl);
        }
        let mut h = Sha256::new();
        h.update(PURCHASER_PARENT_DOMAIN);
        h.update(spec.event_id.as_bytes());
        h.update(b":");
        h.update(commitment_hex.as_bytes());
        let parent_hash = LinkHash::from_bytes(h.finalize().into());

        let mut rng = sezs_ticket_v2::os_rng();
        let share_sk = SigningKey::<SpendAuth>::new(&mut rng);
        let cert = sign_cert(
            &self.organizer_sk,
            &share_sk,
            CertFields {
                event_id: spec.event_id,
                origin: LinkOrigin::PurchaserShare { parent_hash },
                depth: DelegationDepth::Root,
                max_children: spec.fan_out.get(),
                max_uses: spec.max_uses,
                expires_at_ms: spec.now_ms.saturating_add(spec.ttl_ms),
                diversifier: spec.diversifier,
                dest_override: spec.dest_override,
            },
        );
        self.register_link(cert, share_sk, spec.base_url)
    }

    fn classify_cert_error(
        &mut self,
        err: LinkError,
        link_hash: LinkHash,
        parent_hash: Option<LinkHash>,
    ) -> LinkValidity {
        match err {
            LinkError::Expired => {
                self.bump_expired(link_hash);
                LinkValidity::Expired {
                    link_hash,
                    parent_hash,
                }
            }
            LinkError::InvalidSignature => {
                self.bump_invalid(link_hash);
                LinkValidity::InvalidSignature
            }
            LinkError::MalformedLink
            | LinkError::MalformedDiversifier
            | LinkError::InvalidFanOut
            | LinkError::InvalidTtl
            | LinkError::UnknownParent
            | LinkError::MaxDepthExceeded
            | LinkError::FanOutExhausted
            | LinkError::Revoked
            | LinkError::WrongEvent
            | LinkError::RateLimited
            | LinkError::PendingCapReached
            | LinkError::Unauthorized => LinkValidity::Malformed,
        }
    }

    pub fn validate_link(
        &mut self,
        input: LinkInput<'_>,
        event_id: &str,
        now_ms: i64,
        consume_use: bool,
    ) -> LinkValidity {
        if input.is_empty() {
            return LinkValidity::Missing;
        }
        if let Some(div_raw) = input.diversifier.map(str::trim).filter(|s| !s.is_empty()) {
            let Ok(div) = DiversifierTag::parse_hex(div_raw) else {
                return LinkValidity::Malformed;
            };
            let Some(&hash) = self.by_diversifier.get(&div) else {
                return LinkValidity::Unknown;
            };
            return self.check_stored_link(hash, event_id, now_ms, consume_use);
        }
        if let Some(frag) = input.cert_fragment.map(str::trim).filter(|s| !s.is_empty()) {
            let Ok(cert) = CheckoutLink::decode_fragment(frag) else {
                return LinkValidity::Malformed;
            };
            let hash = cert.link_hash();
            if let Err(err) = cert.verify_offline(now_ms) {
                return self.classify_cert_error(err, hash, cert.origin.parent_hash());
            }
            return self.check_stored_link(hash, event_id, now_ms, consume_use);
        }
        if let Some(tag_raw) = input.link_tag.map(str::trim).filter(|s| !s.is_empty()) {
            let Ok(tag) = LinkTag::parse_hex(tag_raw) else {
                return LinkValidity::Malformed;
            };
            let Some(&hash) = self.by_tag.get(&tag) else {
                return LinkValidity::Unknown;
            };
            return self.check_stored_link(hash, event_id, now_ms, consume_use);
        }
        LinkValidity::Missing
    }

    pub fn check_invoice_rate(&mut self, bucket: &str, now_ms: i64) -> bool {
        let cutoff = now_ms.saturating_sub(self.rate_window_ms);
        let entries = self.invoice_rate.entry(bucket.to_string()).or_default();
        entries.retain(|&ts| ts > cutoff);
        if entries.len() >= self.rate_max_requests {
            return false;
        }
        entries.push(now_ms);
        true
    }

    pub fn record_admitted(&mut self, link_hash: LinkHash) {
        if let Some(t) = self.telemetry.get_mut(&link_hash) {
            t.paid_admitted = t.paid_admitted.saturating_add(1);
        }
    }

    pub fn record_invalid_link_payment(&mut self, input: InvalidPaymentInput<'_>) -> IngestOutcome {
        let (refund_zat, fee_zat) = RefundSchedule::InvalidLinkSlashed95.split_u64(input.amount_zat);
        if let Some(lh) = input.link_hash {
            self.bump_slashed(lh, fee_zat);
        }
        if let Some(ph) = input.parent_hash {
            self.bump_slashed(ph, fee_zat);
        }
        self.invalid_refunds
            .entry(input.commitment.to_string())
            .or_insert_with(|| InvalidLinkRefundRecord {
                commitment: input.commitment.to_string(),
                txid: input.txid.to_string(),
                amount_zat: input.amount_zat,
                refund_zat,
                fee_zat,
                reason: input.reason,
                link_hash: input.link_hash,
                parent_hash: input.parent_hash,
                recorded_at_ms: input.now_ms,
                claim: None,
            });
        IngestOutcome::InvalidLinkRefundEligible {
            commitment: input.commitment.to_string(),
            reason: input.reason,
            amount_zat: input.amount_zat,
            refund_zat,
            fee_zat,
            link_hash: input.link_hash,
            parent_hash: input.parent_hash,
        }
    }

    pub fn claim_invalid_link_refund(
        &mut self,
        commitment: &str,
        proof: &OwnershipProof,
        refund_address: ShieldedAddress,
        invoice_refund_hash: Option<&str>,
        event_id: &str,
        now_ms: i64,
    ) -> Result<RefundPayoutClaim, ClaimError> {
        let Some(rec) = self.invalid_refunds.get_mut(commitment) else {
            return Err(ClaimError::NotEligible);
        };
        if rec.claim.is_some() {
            return Err(ClaimError::AlreadyClaimed);
        }
        let proof_ok = match proof {
            OwnershipProof::RefundToken { token } => invoice_refund_hash
                .map(|expected| constant_time_sha256_eq(token, expected))
                .unwrap_or(false),
            OwnershipProof::RedPallasAuth { vk, sig } => verify_redpallas_payload(
                REFUND_CLAIM_DOMAIN,
                commitment,
                refund_address.as_str(),
                vk,
                sig,
            ),
            OwnershipProof::CommitmentPreimage { preimage, sku } => {
                let sku_val = sku.as_deref().unwrap_or(super::v2::DEFAULT_SKU);
                super::v2::commitment_of(preimage, sku_val, event_id)
                    .map(|computed| computed == commitment)
                    .unwrap_or(false)
            }
        };
        if !proof_ok {
            return Err(ClaimError::InvalidCommitmentProof);
        }
        let claim = RefundPayoutClaim {
            commitment: commitment.to_string(),
            refund_address,
            refund_zat: rec.refund_zat,
            fee_zat: rec.fee_zat,
            schedule: RefundSchedule::InvalidLinkSlashed95,
            claimed_at_ms: now_ms,
            status: PayoutQueueStatus::QueuedForFrost,
        };
        rec.claim = Some(claim.clone());
        Ok(claim)
    }

    pub fn invalid_refund_record(&self, commitment: &str) -> Option<&InvalidLinkRefundRecord> {
        self.invalid_refunds.get(commitment)
    }

    pub fn telemetry_summary(&self) -> Vec<LinkTelemetry> {
        let mut items: Vec<LinkTelemetry> = self.telemetry.values().cloned().collect();
        items.sort_by_key(|t| t.link_hash.to_hex());
        items
    }

    fn register_link(
        &mut self,
        cert: CheckoutLink,
        subject_sk: SigningKey<SpendAuth>,
        base_url: &str,
    ) -> Result<MintedLink, LinkError> {
        let link_hash = cert.link_hash();
        let link_tag = cert.link_tag();
        let fragment = cert.encode_fragment()?;
        let checkout_url = cert.checkout_url(base_url)?;
        if let Some(div) = cert.diversifier {
            self.by_diversifier.insert(div, link_hash);
        }
        self.by_tag.insert(link_tag, link_hash);
        self.telemetry.insert(
            link_hash,
            LinkTelemetry {
                link_hash,
                link_tag,
                parent_hash: cert.origin.parent_hash(),
                depth: cert.depth,
                children_minted: 0,
                max_children: cert.max_children,
                uses: 0,
                max_uses: cert.max_uses,
                paid_admitted: 0,
                invalid_attempts: 0,
                exhausted_attempts: 0,
                expired_attempts: 0,
                slashed_refunds_count: 0,
                slashed_fee_zat_total: 0,
                flagged_scalper_enabler: false,
            },
        );
        self.links.insert(
            link_hash,
            StoredLink {
                cert: cert.clone(),
                subject_sk,
                children_minted: 0,
                uses: 0,
                revoked: false,
            },
        );
        Ok(MintedLink {
            link_hash,
            link_tag,
            cert,
            fragment,
            checkout_url,
        })
    }

    fn resolve_parent_hash(&self, parent_ref: &str) -> Result<LinkHash, LinkError> {
        if let Ok(h) = LinkHash::parse_hex(parent_ref) {
            return Ok(h);
        }
        if let Ok(tag) = LinkTag::parse_hex(parent_ref) {
            return self
                .by_tag
                .get(&tag)
                .copied()
                .ok_or(LinkError::UnknownParent);
        }
        let cert = CheckoutLink::decode_fragment(parent_ref)?;
        Ok(cert.link_hash())
    }

    fn check_stored_link(
        &mut self,
        hash: LinkHash,
        event_id: &str,
        now_ms: i64,
        consume_use: bool,
    ) -> LinkValidity {
        let Some(stored) = self.links.get_mut(&hash) else {
            return LinkValidity::Unknown;
        };
        let parent_hash = stored.cert.origin.parent_hash();
        let tag = stored.cert.link_tag();
        if stored.cert.event_id != event_id {
            self.bump_invalid(hash);
            return LinkValidity::Unknown;
        }
        if stored.revoked {
            self.bump_invalid(hash);
            return LinkValidity::Revoked {
                link_hash: hash,
                parent_hash,
            };
        }
        if now_ms >= stored.cert.expires_at_ms {
            self.bump_expired(hash);
            return LinkValidity::Expired {
                link_hash: hash,
                parent_hash,
            };
        }
        if consume_use && stored.uses >= stored.cert.max_uses {
            self.bump_exhausted(hash);
            return LinkValidity::Exhausted {
                link_hash: hash,
                parent_hash,
            };
        }
        let dest_override = stored.cert.dest_override.clone();
        if consume_use {
            stored.uses = stored.uses.saturating_add(1);
            if let Some(t) = self.telemetry.get_mut(&hash) {
                t.uses = stored.uses;
            }
        }
        LinkValidity::Valid {
            link_hash: hash,
            parent_hash,
            tag,
            dest_override,
        }
    }

    fn bump_invalid(&mut self, hash: LinkHash) {
        let threshold = self.scalper_burst_threshold;
        if let Some(t) = self.telemetry.get_mut(&hash) {
            t.invalid_attempts = t.invalid_attempts.saturating_add(1);
            update_scalper_flag(t, threshold);
        }
    }

    fn bump_exhausted(&mut self, hash: LinkHash) {
        let threshold = self.scalper_burst_threshold;
        if let Some(t) = self.telemetry.get_mut(&hash) {
            t.exhausted_attempts = t.exhausted_attempts.saturating_add(1);
            update_scalper_flag(t, threshold);
        }
    }

    fn bump_expired(&mut self, hash: LinkHash) {
        let threshold = self.scalper_burst_threshold;
        if let Some(t) = self.telemetry.get_mut(&hash) {
            t.expired_attempts = t.expired_attempts.saturating_add(1);
            update_scalper_flag(t, threshold);
        }
    }

    fn bump_slashed(&mut self, hash: LinkHash, fee_zat: u64) {
        let threshold = self.scalper_burst_threshold;
        if let Some(t) = self.telemetry.get_mut(&hash) {
            t.slashed_refunds_count = t.slashed_refunds_count.saturating_add(1);
            t.slashed_fee_zat_total = t.slashed_fee_zat_total.saturating_add(fee_zat);
            update_scalper_flag(t, threshold);
        }
    }
}

fn update_scalper_flag(t: &mut LinkTelemetry, threshold: u32) {
    let abuse_signals = t
        .invalid_attempts
        .saturating_add(t.exhausted_attempts)
        .saturating_add(t.slashed_refunds_count);
    if abuse_signals >= threshold {
        t.flagged_scalper_enabler = true;
    }
}

fn sign_cert(
    issuer_sk: &SigningKey<SpendAuth>,
    subject_sk: &SigningKey<SpendAuth>,
    fields: CertFields<'_>,
) -> CheckoutLink {
    let mut rng = sezs_ticket_v2::os_rng();
    // Rerandomize issuer SpendAuth key with a fresh Pallas scalar for blinding.
    let alpha = pallas::Scalar::random(&mut rng);
    let rsk = issuer_sk.randomize(&alpha);
    let rk_bytes: [u8; 32] = VerificationKey::<SpendAuth>::from(&rsk).into();
    let subject_vk_bytes: [u8; 32] = VerificationKey::<SpendAuth>::from(subject_sk).into();
    let mut nonce = [0u8; 16];
    rand_core::Rng::fill_bytes(&mut rng, &mut nonce);

    let mut cert = CheckoutLink {
        version: CERT_VERSION,
        event_id: fields.event_id.to_string(),
        origin: fields.origin,
        depth: fields.depth,
        subject_vk: hex::encode(subject_vk_bytes),
        issuer_rk: hex::encode(rk_bytes),
        max_children: fields.max_children,
        max_uses: fields.max_uses,
        expires_at_ms: fields.expires_at_ms,
        nonce: hex::encode(nonce),
        diversifier: fields.diversifier,
        dest_override: fields.dest_override,
        signature: String::new(),
    };
    let sig: [u8; 64] = rsk.sign(&mut rng, &cert.signing_bytes()).into();
    cert.signature = hex::encode(sig);
    cert
}

/// Extract a `LinkTag` from a Zcash memo `sezs1:<64-hex>;l:<16-hex>`.
pub fn link_tag_from_memo(memo: &str) -> Option<LinkTag> {
    let idx = memo.find(";l:")?;
    let candidate: String = memo[idx + 3..].chars().take(16).collect();
    LinkTag::parse_hex(&candidate).ok()
}

/// Verify a RedPallas SpendAuth signature over `domain || commitment || context`.
pub fn verify_redpallas_payload(
    domain: &[u8],
    commitment: &str,
    context: &str,
    vk_hex: &str,
    sig_hex: &str,
) -> bool {
    let Some(vk_bytes) = decode_hex_32(vk_hex) else {
        return false;
    };
    let Some(sig_bytes) = decode_hex_64(sig_hex) else {
        return false;
    };
    let Ok(vk) = VerificationKey::<SpendAuth>::try_from(vk_bytes) else {
        return false;
    };
    let sig = Signature::<SpendAuth>::from(sig_bytes);
    let msg = payload_bytes(domain, commitment, context);
    vk.verify(&msg, &sig).is_ok()
}

pub fn payload_bytes(domain: &[u8], commitment: &str, context: &str) -> Vec<u8> {
    let mut msg = Vec::with_capacity(domain.len() + commitment.len() + context.len() + 2);
    msg.extend_from_slice(domain);
    msg.extend_from_slice(commitment.as_bytes());
    msg.push(0);
    msg.extend_from_slice(context.as_bytes());
    msg
}

fn constant_time_sha256_eq(token: &str, expected_hex: &str) -> bool {
    if token.is_empty() || expected_hex.is_empty() {
        return false;
    }
    let mut h = Sha256::new();
    h.update(token.as_bytes());
    let computed = hex::encode(h.finalize());
    computed.as_bytes().ct_eq(expected_hex.as_bytes()).into()
}

fn decode_hex_32(raw: &str) -> Option<[u8; 32]> {
    let s = raw.trim().trim_start_matches("0x");
    if s.len() != 64 {
        return None;
    }
    hex::decode(s).ok()?.as_slice().try_into().ok()
}

fn decode_hex_64(raw: &str) -> Option<[u8; 64]> {
    let s = raw.trim().trim_start_matches("0x");
    if s.len() != 128 {
        return None;
    }
    hex::decode(s).ok()?.as_slice().try_into().ok()
}
