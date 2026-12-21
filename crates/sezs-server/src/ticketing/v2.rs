//! Ticket v2 payment backend (splash ticket-v2.mjs). The backend never sees a ticket secret.

use super::referrals::{
    link_tag_from_memo, verify_redpallas_payload, ClaimError, DiversifierTag, FanOut,
    IngestOutcome, InvalidLinkReason, InvalidPaymentInput, LinkInput, LinkValidity, MintSpec,
    OwnershipProof, ReferralGateMode, ReferralLedger, RefundSchedule, ShieldedAddress,
    DEFAULT_LINK_TTL_MS, SHARE_AUTH_DOMAIN,
};
use super::leaves::{
    hex32, is_canonical_leaf, load_tree, merge_leaves, merge_payments, save_tree, Payment,
};
use super::payments::{zat_to_zec_str, Channel, PaymentPolicy};
use crate::secret_fields::refuse_secret_fields;
use rand::Rng;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

pub const SUITE: &str = "P128Pow5T3";
pub const TREE_DEPTH: u32 = 10;
pub const CAPACITY: usize = 1 << TREE_DEPTH;
pub const DEFAULT_EVENT: &str = "speakez-sessions";
pub const DEFAULT_SKU: &str = "ga";
/// Refund processing fee, basis points of the paid amount. The server computes
/// the split; a client-supplied amount is never trusted. 2000 bps = 20%, so a
/// guest receives 80% back.
pub const REFUND_FEE_BPS: i64 = 2000;
pub const LIST_CENTS: i64 = 4000;
pub const LAB_ZEC: &str = "uregtest1labonlydonotsendrealfunds00000000000000000000000000";
pub const LAB_UM: &str = "penumbratest1labonlydonotsendrealfunds00000000000000000000000000";

pub const V2_CORRELATOR_KEYS: &[&str] = &[
    "ticketPubkey",
    "ticket_pubkey",
    "ticketPublicKey",
    "pubkey",
    "nullifier",
    "n",
    "rk",
];

/// Split a paid amount into (refund_cents, fee_cents). Floor division keeps
/// the fee from exceeding its stated rate by a rounding cent.
pub fn refund_split(amount_cents: i64) -> (i64, i64) {
    RefundSchedule::VoluntaryBuyer80.split_i64(amount_cents)
}

/// Recompute the circuit commitment from a guest-supplied secret.
///
/// The commitment alone is public (it is on the guest list), so cancel/refund
/// must prove ownership: the holder sends the secret, and the server checks
/// Poseidon(secret, sku, event) equals the commitment it already has. This
/// uses the same `sezs-ticket-v2` encode helpers as the prover.
pub fn commitment_of(secret_hex: &str, sku: &str, event_id: &str) -> Option<String> {
    let raw = hex::decode(secret_hex.trim().trim_start_matches("0x")).ok()?;
    let bytes: [u8; 32] = raw.as_slice().try_into().ok()?;
    let secret = sezs_ticket_v2::secret_from_bytes(bytes);
    let sku_fp = sezs_ticket_v2::sku_fp(sku).ok()?;
    let event_fp = sezs_ticket_v2::event_id_fp(event_id).ok()?;
    let c = sezs_ticket_v2::commitment(secret, sku_fp, event_fp);
    Some(hex::encode(sezs_ticket_v2::fp_to_le(&c)))
}

pub fn price_cents(rail: &str) -> i64 {
    let bps = match rail {
        "zec" | "penumbra" => 5000,
        _ => 0,
    };
    LIST_CENTS - (LIST_CENTS * bps) / 10_000
}

fn sha256_hex(s: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(s.as_bytes());
    hex::encode(h.finalize())
}

fn memo_of(c: &str) -> String {
    format!("sezs1:{c}")
}

/// ZIP-321 request. The memo stays UTF-8 text (`sezs1:<commitment>`), as
/// the app's `buildZip321` writes it; `amount` is decimal ZEC when quoted.
fn zip321(address: &str, memo: &str, amount_zat: Option<u64>) -> String {
    match amount_zat {
        Some(z) => format!(
            "zcash:{address}?amount={}&memo={memo}&message=Speakez%20Sessions",
            zat_to_zec_str(z)
        ),
        None => format!("zcash:{address}?memo={memo}&message=Speakez%20Sessions"),
    }
}

fn default_channel() -> String {
    "online".into()
}

/// Circuit-identical guest-tree root: Poseidon P128Pow5T3, empty leaf = 0,
/// parent = Poseidon(left, right), depth 10. Delegates to `sezs-ticket-v2`
/// (same hash the Node wasm `treeRoot` uses). Leaves are 32-byte LE field
/// elements encoded as hex.
pub fn tree_root(leaves: &[String]) -> String {
    use sezs_ticket_v2::{fp_from_le, fp_to_le, tree::GuestTree};
    let mut fps = Vec::with_capacity(leaves.len());
    for raw in leaves {
        let Some(h) = super::leaves::hex32(raw) else {
            continue;
        };
        let Ok(bytes) = hex::decode(&h) else {
            continue;
        };
        let Ok(fp) = fp_from_le(&bytes) else {
            continue;
        };
        fps.push(fp);
    }
    let tree = GuestTree::from_leaves(fps).unwrap_or_else(|_| GuestTree::new());
    hex::encode(fp_to_le(&tree.root()))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Invoice {
    pub id: String,
    pub rail: String,
    pub sku: String,
    #[serde(rename = "eventId")]
    pub event_id: String,
    #[serde(rename = "amountCents")]
    pub amount_cents: i64,
    pub commitment: String,
    pub dest: String,
    pub memo: String,
    pub uri: Option<String>,
    pub status: String,
    #[serde(rename = "issuedAt")]
    pub issued_at: i64,
    #[serde(rename = "paidAt")]
    pub paid_at: Option<i64>,
    #[serde(default)]
    pub txid: Option<String>,
    #[serde(default, rename = "seenAt")]
    pub seen_at: Option<i64>,
    /// SHA-256 of the refund capability issued once at invoice creation. The
    /// token itself is returned to the buyer and never stored here.
    #[serde(default, rename = "refundTokenHash")]
    pub refund_token_hash: String,
    /// `online` (ZEC price) or `door` (door price).
    #[serde(default = "default_channel")]
    pub channel: String,
    /// Quoted ZEC amount in zatoshis (ZEC invoices).
    #[serde(default, rename = "amountZat")]
    pub amount_zat: Option<u64>,
    /// USD cents per ZEC used for the quote.
    #[serde(default, rename = "zecUsdCents")]
    pub zec_usd_cents: Option<i64>,
    #[serde(default, rename = "quoteExpiresAt")]
    pub quote_expires_at: Option<i64>,
    /// Total zatoshis the watcher has seen for this invoice.
    #[serde(default, rename = "receivedZat")]
    pub received_zat: u64,
    /// Optional 16-hex referral link tag bound at invoice creation.
    #[serde(default, rename = "linkTag", skip_serializing_if = "Option::is_none")]
    pub link_tag: Option<String>,
}

/// Explicit policy for `ingest_paid_leaf` when a watcher hit has no live invoice.
/// Fails closed (`RequireLiveInvoice`) by default everywhere.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum IngestPolicy {
    /// Fail closed: refuse any paid leaf without a matching live invoice.
    #[default]
    RequireLiveInvoice,
    /// Explicit lab/test override: allow rebuilding an orphan leaf.
    /// Always refused when `SEZS_ENV=production`.
    AllowOrphanForLabTest,
}

impl IngestPolicy {
    pub fn from_env() -> Self {
        let is_prod = std::env::var("SEZS_ENV")
            .ok()
            .is_some_and(|v| v.eq_ignore_ascii_case("production"));
        if is_prod {
            return Self::RequireLiveInvoice;
        }
        let allow = matches!(
            std::env::var("SEZS_ALLOW_ORPHAN_PAID_LEAF").ok().as_deref(),
            Some("1") | Some("true") | Some("yes")
        );
        if allow {
            Self::AllowOrphanForLabTest
        } else {
            Self::RequireLiveInvoice
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Envelope {
    #[serde(rename = "invoiceId")]
    pub invoice_id: String,
    pub ciphertext: String,
    #[serde(default, rename = "ephemeral_pubkey")]
    pub ephemeral_pubkey: String,
    #[serde(default, rename = "pq_epoch")]
    pub pq_epoch: i64,
    #[serde(default, rename = "pq_suite")]
    pub pq_suite: Option<String>,
    #[serde(default, rename = "postQuantum")]
    pub post_quantum: bool,
    pub origin: Option<String>,
    #[serde(rename = "storedAt")]
    pub stored_at: i64,
}

#[derive(Debug, Clone, Default)]
pub struct V2State {
    pub event_id: String,
    pub invoices: Vec<Invoice>,
    pub leaves: Vec<String>,
    pub envelopes: Vec<Envelope>,
    pub published: Vec<serde_json::Value>,
    pub payments: Vec<Payment>,
    pub root: String,
}

impl V2State {
    fn new(event_id: &str) -> Self {
        Self {
            event_id: event_id.to_string(),
            root: tree_root(&[]),
            ..Self::default()
        }
    }

    fn rebuild_root(&mut self) {
        self.root = tree_root(&self.leaves);
    }
}

pub struct TicketV2 {
    inner: Mutex<V2State>,
    referrals: Mutex<ReferralLedger>,
    session_root: Option<PathBuf>,
    policy: Arc<PaymentPolicy>,
    ingest_policy: IngestPolicy,
}

impl TicketV2 {
    /// Lab payment policy (ZEC + Penumbra, fixed $40/ZEC quote).
    pub fn new(event_id: &str, session_root: Option<PathBuf>) -> Self {
        Self::with_policy(event_id, session_root, Arc::new(PaymentPolicy::lab()))
    }

    pub fn with_policy(
        event_id: &str,
        session_root: Option<PathBuf>,
        policy: Arc<PaymentPolicy>,
    ) -> Self {
        let mut s = V2State::new(event_id);
        if let Some(root) = session_root.as_deref() {
            hydrate_into(&mut s, root);
        }
        let gate_mode = if std::env::var("SEZS_REQUIRE_REFERRAL_LINKS").ok().as_deref() == Some("1")
        {
            ReferralGateMode::Required
        } else {
            ReferralGateMode::WhenConfigured
        };
        Self {
            inner: Mutex::new(s),
            referrals: Mutex::new(ReferralLedger::new(gate_mode)),
            session_root,
            policy,
            ingest_policy: IngestPolicy::from_env(),
        }
    }

    pub fn with_ingest_policy(mut self, ingest_policy: IngestPolicy) -> Self {
        self.ingest_policy = ingest_policy;
        self
    }

    pub fn policy(&self) -> &PaymentPolicy {
        &self.policy
    }

    pub fn event_id(&self) -> String {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner).event_id.clone()
    }

    pub fn issue_invoice(&self, body: &serde_json::Value, now: i64) -> serde_json::Value {
        if let Some(refused) = refuse_secret_fields(body) {
            return refused;
        }
        let extra: Vec<&str> = V2_CORRELATOR_KEYS
            .iter()
            .copied()
            .filter(|k| {
                !body
                    .get(*k)
                    .map(|v| v.is_null() || v.as_str() == Some(""))
                    .unwrap_or(true)
            })
            .collect();
        if !extra.is_empty() {
            return serde_json::json!({"ok": false, "error": "v2_no_correlators", "fields": extra});
        }
        let mut g = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let rail = body.get("rail").and_then(|v| v.as_str()).unwrap_or("");
        if !self.policy.rail_enabled(rail) {
            return serde_json::json!({"ok": false, "error": "bad_rail"});
        }
        let Some(channel) = Channel::parse(body.get("channel").and_then(|v| v.as_str())) else {
            return serde_json::json!({"ok": false, "error": "bad_channel"});
        };
        let Some(c) = body
            .get("commitment")
            .and_then(|v| v.as_str())
            .and_then(hex32)
            .filter(|c| is_canonical_leaf(c))
        else {
            return serde_json::json!({"ok": false, "error": "bad_commitment"});
        };
        let event_id = body
            .get("eventId")
            .and_then(|v| v.as_str())
            .unwrap_or(&g.event_id)
            .to_string();
        if event_id != g.event_id {
            return serde_json::json!({"ok": false, "error": "wrong_event"});
        }
        if let Some(idx) = g
            .invoices
            .iter()
            .position(|i| i.commitment == c && i.status != "void")
        {
            // An expired ZEC quote with nothing received is re-quoted at
            // today's price; a partly paid invoice keeps its quote.
            if let Err(err_json) = self.maybe_requote_zec_invoice(&mut g, idx, now) {
                return err_json;
            }
            return serde_json::json!({"ok": true, "invoice": public_invoice(&g.invoices[idx]), "reused": true});
        }
        let (bound_tag, dest_override) = {
            let mut rl = self.referrals.lock().unwrap_or_else(|e| e.into_inner());
            let ttl = rl.pending_invoice_ttl_ms;
            expire_stale_pending_invoices(&mut g.invoices, now, ttl);
            let active_pending = g
                .invoices
                .iter()
                .filter(|i| i.status == "pending")
                .count();
            if active_pending >= rl.max_pending_invoices {
                return serde_json::json!({"ok": false, "error": "pending_invoice_cap_reached"});
            }
            let link_input = extract_link_input(body);
            let rate_bucket = link_input
                .link_tag
                .or(link_input.diversifier)
                .or_else(|| link_input.cert_fragment.map(|s| &s[..s.len().min(16)]))
                .unwrap_or("global");
            if !rl.check_invoice_rate(rate_bucket, now) {
                return serde_json::json!({"ok": false, "error": "rate_limited"});
            }
            match validate_gate_link(&mut rl, link_input, &event_id, now, true) {
                Ok(pair) => pair,
                Err(other) => {
                    return serde_json::json!({
                        "ok": false,
                        "error": validity_to_reason(&other).as_str(),
                    });
                }
            }
        };
        let dest = dest_override.unwrap_or_else(|| self.policy.dest_for(rail));
        if !self.policy.dest_ok(rail, &dest) {
            return serde_json::json!({"ok": false, "error": "bad_dest"});
        }
        let memo = match bound_tag.as_deref() {
            Some(tag) => format!("sezs1:{c};l:{tag}"),
            None => memo_of(&c),
        };
        let amount_cents = self.policy.pricing.cents_for(rail, channel);
        let quote = if rail == "zec" {
            match self.policy.oracle.quote_zat(amount_cents, now) {
                Some(q) => Some(q),
                None => return serde_json::json!({"ok": false, "error": "price_unavailable"}),
            }
        } else {
            None
        };
        let uri = if rail == "zec" {
            Some(zip321(&dest, &memo, quote.map(|q| q.0)))
        } else {
            None
        };
        let sku = body
            .get("sku")
            .and_then(|v| v.as_str())
            .unwrap_or(DEFAULT_SKU)
            .to_string();
        let mut rng = rand::thread_rng();
        let refund_token = hex::encode(rng.gen::<[u8; 32]>());
        let refund_token_hash = sha256_hex(&refund_token);
        let inv = Invoice {
            id: format!("inv2-{:x}-{:04x}", now, rng.gen::<u16>()),
            rail: rail.to_string(),
            sku,
            event_id,
            amount_cents,
            commitment: c,
            dest,
            memo,
            uri,
            status: "pending".into(),
            issued_at: now,
            paid_at: None,
            txid: None,
            seen_at: None,
            refund_token_hash,
            channel: channel.as_str().into(),
            amount_zat: quote.map(|q| q.0),
            zec_usd_cents: quote.map(|q| q.1),
            quote_expires_at: quote.map(|_| now + self.policy.pricing.quote_ttl_ms),
            received_zat: 0,
            link_tag: bound_tag,
        };
        g.invoices.push(inv.clone());
        // Persist at issue: a payment that lands after a restart must still
        // find its invoice (production never rebuilds one from a payment).
        persist(&g, self.session_root.as_deref());
        let mut public = public_invoice(&inv);
        // Capability is returned once, at creation. A reused invoice omits it;
        // the buyer already stored it with the ticket.
        public["refundToken"] = serde_json::json!(refund_token);
        serde_json::json!({"ok": true, "invoice": public})
    }

    pub fn mark_paid(
        &self,
        raw: &str,
        amount_cents: Option<i64>,
        now: i64,
        txid: Option<&str>,
        rail: Option<&str>,
        height: Option<i64>,
    ) -> serde_json::Value {
        let mut g = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(c) = hex32(raw).or_else(|| hex32(&raw.replace("sezs1:", ""))) else {
            return serde_json::json!({"ok": false, "error": "bad_commitment"});
        };
        let Some(idx) = g
            .invoices
            .iter()
            .position(|i| i.commitment == c && i.status != "void")
        else {
            return serde_json::json!({"ok": false, "error": "unknown_invoice"});
        };
        if g.invoices[idx].status == "paid" {
            if let Some(txid) = txid {
                g.invoices[idx].txid.get_or_insert_with(|| txid.to_string());
                let pay = Payment {
                    commitment: c,
                    txid: txid.to_string(),
                    rail: Some(rail.unwrap_or(&g.invoices[idx].rail).to_string()),
                    height,
                    amount_cents: Some(g.invoices[idx].amount_cents),
                    amount_zat: None,
                    at: g.invoices[idx].paid_at,
                };
                g.payments = merge_payments(&g.payments, &[pay]);
                persist(&g, self.session_root.as_deref());
            }
            return serde_json::json!({"ok": true, "invoice": public_invoice(&g.invoices[idx]), "already": true});
        }
        if let Some(amt) = amount_cents {
            if amt != g.invoices[idx].amount_cents {
                return serde_json::json!({"ok": false, "error": "amount_mismatch"});
            }
        }
        if g.leaves.len() >= CAPACITY {
            return serde_json::json!({"ok": false, "error": "tree_full"});
        }
        g.invoices[idx].status = "paid".into();
        g.invoices[idx].paid_at = Some(now);
        if let Some(txid) = txid {
            g.invoices[idx].txid = Some(txid.to_string());
        }
        if let Some(txid) = txid {
            let pay = Payment {
                commitment: c.clone(),
                txid: txid.to_string(),
                rail: Some(rail.unwrap_or(&g.invoices[idx].rail).to_string()),
                height,
                amount_cents: Some(g.invoices[idx].amount_cents),
                amount_zat: None,
                at: Some(now),
            };
            g.payments = merge_payments(&g.payments, &[pay]);
        }
        if !g.leaves.contains(&c) {
            g.leaves.push(c);
        }
        g.rebuild_root();
        persist(&g, self.session_root.as_deref());
        serde_json::json!({
            "ok": true,
            "invoice": public_invoice(&g.invoices[idx]),
            "root": g.root,
            "leafCount": g.leaves.len(),
        })
    }

    /// A ZEC payment found by the watcher's full-viewing-key scan: `amount_zat`
    /// from `txid` for the invoice of commitment `raw`. Payments add up; the
    /// invoice settles when the total reaches the quote less the underpay
    /// tolerance. Idempotent per txid. Never creates an invoice.
    pub fn record_zec_payment(
        &self,
        raw: &str,
        txid: &str,
        amount_zat: u64,
        height: Option<i64>,
        now: i64,
    ) -> serde_json::Value {
        self.record_zec_payment_with_link(raw, txid, amount_zat, height, LinkInput::default(), now)
    }

    fn maybe_requote_zec_invoice(&self, g: &mut V2State, idx: usize, now: i64) -> Result<(), serde_json::Value> {
        if !is_stale_zec_quote(&g.invoices[idx], now) {
            return Ok(());
        }
        let cents = g.invoices[idx].amount_cents;
        let Some((zat, rate)) = self.policy.oracle.quote_zat(cents, now) else {
            return Err(serde_json::json!({"ok": false, "error": "price_unavailable"}));
        };
        let ttl = self.policy.pricing.quote_ttl_ms;
        let e = &mut g.invoices[idx];
        e.amount_zat = Some(zat);
        e.zec_usd_cents = Some(rate);
        e.quote_expires_at = Some(now + ttl);
        e.uri = Some(zip321(&e.dest, &e.memo, Some(zat)));
        persist(g, self.session_root.as_deref());
        Ok(())
    }

    fn handle_invalid_zec_link(
        &self,
        g: &mut V2State,
        invoice_idx: Option<usize>,
        payment: (&str, &str, u64),
        other: &LinkValidity,
        now: i64,
    ) -> serde_json::Value {
        let (c, txid, amount_zat) = payment;
        let (reason, link_hash, parent_hash) = validity_to_invalid_meta(other);
        if let Some(idx) = invoice_idx {
            g.invoices[idx].status = "invalid_link_refund_eligible".into();
            persist(g, self.session_root.as_deref());
        }
        let mut rl = self.referrals.lock().unwrap_or_else(|e| e.into_inner());
        let outcome = rl.record_invalid_link_payment(InvalidPaymentInput {
            commitment: c,
            txid,
            amount_zat,
            reason,
            link_hash,
            parent_hash,
            now_ms: now,
        });
        ingest_outcome_json(&outcome)
    }

    pub fn record_zec_payment_with_link(
        &self,
        raw: &str,
        txid: &str,
        amount_zat: u64,
        height: Option<i64>,
        link_input: LinkInput<'_>,
        now: i64,
    ) -> serde_json::Value {
        let txid = txid.trim();
        if txid.is_empty() || txid.len() > 128 || !txid.chars().all(|c| c.is_ascii_hexdigit()) {
            return serde_json::json!({"ok": false, "error": "bad_txid"});
        }
        let mut g = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let memo_tag = link_tag_from_memo(raw).map(|t| t.to_hex());
        let raw_c = raw.split(';').next().unwrap_or(raw);
        let Some(c) = hex32(raw_c).or_else(|| hex32(&raw_c.replace("sezs1:", ""))) else {
            return serde_json::json!({"ok": false, "error": "bad_commitment"});
        };
        let invoice_idx = g
            .invoices
            .iter()
            .position(|i| i.commitment == c && i.status != "void");
        let invoice_link_tag = invoice_idx.and_then(|idx| g.invoices[idx].link_tag.clone());
        let effective_tag = link_input
            .link_tag
            .map(str::to_string)
            .or(memo_tag)
            .or(invoice_link_tag.clone());
        let effective_input = LinkInput {
            cert_fragment: link_input.cert_fragment,
            link_tag: effective_tag.as_deref(),
            diversifier: link_input.diversifier,
        };
        let gate_res = {
            let mut rl = self.referrals.lock().unwrap_or_else(|e| e.into_inner());
            validate_gate_hash(&mut rl, effective_input, &g.event_id, now, invoice_link_tag.is_none())
        };
        let admitted_link_hash = match gate_res {
            Ok(h) => h,
            Err(other) => {
                return self.handle_invalid_zec_link(&mut g, invoice_idx, (&c, txid, amount_zat), &other, now);
            }
        };
        let Some(idx) = invoice_idx else {
            return serde_json::json!({"ok": false, "error": "unknown_invoice"});
        };
        if g.invoices[idx].rail != "zec" {
            return serde_json::json!({"ok": false, "error": "wrong_rail"});
        }
        if g.payments.iter().any(|p| p.commitment == c && p.txid == txid) {
            return serde_json::json!({"ok": true, "already": true, "paid": false, "invoice": public_invoice(&g.invoices[idx])});
        }
        let pay = Payment {
            commitment: c.clone(),
            txid: txid.to_string(),
            rail: Some("zec".into()),
            height,
            amount_cents: None,
            amount_zat: Some(amount_zat),
            at: Some(now),
        };
        g.payments = merge_payments(&g.payments, &[pay]);
        g.invoices[idx].received_zat = g.invoices[idx].received_zat.saturating_add(amount_zat);
        if g.invoices[idx].txid.is_none() {
            g.invoices[idx].txid = Some(txid.to_string());
        }
        if g.invoices[idx].seen_at.is_none() {
            g.invoices[idx].seen_at = Some(now);
        }
        let received = g.invoices[idx].received_zat;
        if g.invoices[idx].status == "paid" {
            persist(&g, self.session_root.as_deref());
            return serde_json::json!({"ok": true, "already": true, "paid": false, "receivedZat": received, "invoice": public_invoice(&g.invoices[idx])});
        }
        let Some(quoted) = g.invoices[idx].amount_zat else {
            persist(&g, self.session_root.as_deref());
            return serde_json::json!({"ok": false, "error": "no_quote", "receivedZat": received});
        };
        if received < self.policy.pricing.min_accept_zat(quoted) {
            g.invoices[idx].status = "underpaid".into();
            persist(&g, self.session_root.as_deref());
            return serde_json::json!({
                "ok": true,
                "paid": false,
                "underpaid": true,
                "receivedZat": received,
                "amountZat": quoted,
                "invoice": public_invoice(&g.invoices[idx]),
            });
        }
        if g.leaves.len() >= CAPACITY && !g.leaves.contains(&c) {
            persist(&g, self.session_root.as_deref());
            return serde_json::json!({"ok": false, "error": "tree_full", "receivedZat": received});
        }
        g.invoices[idx].status = "paid".into();
        g.invoices[idx].paid_at = Some(now);
        if !g.leaves.contains(&c) {
            g.leaves.push(c);
        }
        g.rebuild_root();
        persist(&g, self.session_root.as_deref());
        if let Some(lh) = admitted_link_hash {
            self.referrals
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .record_admitted(lh);
        }
        serde_json::json!({
            "ok": true,
            "paid": true,
            "receivedZat": received,
            "amountZat": quoted,
            "invoice": public_invoice(&g.invoices[idx]),
            "root": g.root,
            "leafCount": g.leaves.len(),
        })
    }

    pub fn mark_seen(
        &self,
        raw: &str,
        txid: Option<&str>,
        rail: Option<&str>,
        now: i64,
    ) -> serde_json::Value {
        let mut g = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(c) = hex32(raw).or_else(|| hex32(&raw.replace("sezs1:", ""))) else {
            return serde_json::json!({"ok": false, "error": "bad_commitment"});
        };
        let Some(idx) = g
            .invoices
            .iter()
            .position(|i| i.commitment == c && i.status != "void")
        else {
            return serde_json::json!({"ok": false, "error": "unknown_invoice"});
        };
        if g.invoices[idx].status == "paid" {
            return serde_json::json!({"ok": true, "invoice": public_invoice(&g.invoices[idx]), "already": true, "paid": true});
        }
        if g.invoices[idx].seen_at.is_none() {
            g.invoices[idx].seen_at = Some(now);
        }
        if let Some(txid) = txid {
            if g.invoices[idx].txid.is_none() {
                g.invoices[idx].txid = Some(txid.to_string());
            }
        }
        if let Some(rail) = rail {
            if g.invoices[idx].rail.is_empty() {
                g.invoices[idx].rail = rail.to_string();
            }
        }
        persist(&g, self.session_root.as_deref());
        serde_json::json!({"ok": true, "invoice": public_invoice(&g.invoices[idx]), "paid": false, "phase": "Mempool"})
    }

    pub fn ingest_paid_leaf(&self, hit: &serde_json::Value, now: i64) -> serde_json::Value {
        let raw_c = hit.get("commitment").and_then(|v| v.as_str()).unwrap_or("");
        let memo_tag = link_tag_from_memo(raw_c).map(|t| t.to_hex());
        let c = raw_c.split(';').next().unwrap_or(raw_c);
        let amt = hit.get("amountCents").and_then(|v| v.as_i64());
        let txid = hit.get("txid").and_then(|v| v.as_str());
        let rail = hit.get("rail").and_then(|v| v.as_str());
        let height = hit.get("height").and_then(|v| v.as_i64());
        let hit_link = extract_link_input(hit);
        let invoice_tag = self
            .invoice_by_commitment(c)
            .and_then(|i| i.link_tag);
        let effective_tag = hit_link
            .link_tag
            .map(str::to_string)
            .or(memo_tag)
            .or(invoice_tag.clone());
        let effective_input = LinkInput {
            cert_fragment: hit_link.cert_fragment,
            link_tag: effective_tag.as_deref(),
            diversifier: hit_link.diversifier,
        };
        let gate_res = {
            let event_id = self.event_id();
            let mut rl = self.referrals.lock().unwrap_or_else(|e| e.into_inner());
            validate_gate_hash(&mut rl, effective_input, &event_id, now, invoice_tag.is_none())
        };
        let admitted_link_hash = match gate_res {
            Ok(h) => h,
            Err(other) => {
                let (reason, link_hash, parent_hash) = validity_to_invalid_meta(&other);
                let clean_c = c
                    .trim()
                    .to_ascii_lowercase()
                    .trim_start_matches("0x")
                    .trim_start_matches("sezs1:")
                    .to_string();
                let amount_zat = hit
                    .get("amountZat")
                    .and_then(|v| v.as_u64())
                    .unwrap_or_else(|| amt.unwrap_or(0).max(0) as u64);
                let mut rl = self.referrals.lock().unwrap_or_else(|e| e.into_inner());
                let outcome = rl.record_invalid_link_payment(InvalidPaymentInput {
                    commitment: &clean_c,
                    txid: txid.unwrap_or("lab-ingest"),
                    amount_zat,
                    reason,
                    link_hash,
                    parent_hash,
                    now_ms: now,
                });
                return ingest_outcome_json(&outcome);
            }
        };
        let marked = self.mark_paid(c, amt, now, txid, rail, height);
        if marked.get("ok").and_then(|v| v.as_bool()) == Some(true) {
            if let Some(lh) = admitted_link_hash {
                self.referrals
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .record_admitted(lh);
            }
            return marked;
        }
        // Fail closed on orphan paid leaves unless explicitly opted in for lab tests.
        match self.ingest_policy {
            IngestPolicy::RequireLiveInvoice => return marked,
            IngestPolicy::AllowOrphanForLabTest => {
                if std::env::var("SEZS_ENV")
                    .ok()
                    .is_some_and(|v| v.eq_ignore_ascii_case("production"))
                {
                    return marked;
                }
            }
        }
        let mut g = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let hex = c
            .trim()
            .to_ascii_lowercase()
            .trim_start_matches("0x")
            .trim_start_matches("sezs1:")
            .to_string();
        if hex32(&hex).is_none() || !is_canonical_leaf(&hex) {
            return serde_json::json!({"ok": false, "error": "bad_commitment"});
        }
        if g.leaves.len() >= CAPACITY && !g.leaves.contains(&hex) {
            return serde_json::json!({"ok": false, "error": "tree_full"});
        }
        if !g.leaves.contains(&hex) {
            g.leaves.push(hex.clone());
        }
        if let Some(txid) = txid {
            let pay = Payment {
                commitment: hex.clone(),
                txid: txid.to_string(),
                rail: rail.map(|s| s.to_string()),
                height,
                amount_cents: amt,
                amount_zat: None,
                at: Some(now),
            };
            g.payments = merge_payments(&g.payments, &[pay]);
        }
        if !g.invoices.iter().any(|i| i.commitment == hex) {
            let event_id = g.event_id.clone();
            g.invoices.push(Invoice {
                id: format!("rebuilt-{}", &hex[..12]),
                rail: rail.unwrap_or("unknown").to_string(),
                sku: "rebuilt".into(),
                event_id,
                amount_cents: amt.unwrap_or(0),
                commitment: hex.clone(),
                dest: hit
                    .get("dest")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                memo: memo_of(&hex),
                uri: None,
                status: "paid".into(),
                issued_at: now,
                paid_at: Some(now),
                txid: txid.map(|s| s.to_string()),
                seen_at: None,
                // Rebuilt from a watcher hit: no buyer capability exists, so
                // this invoice cannot authorize a refund. Safe default.
                refund_token_hash: String::new(),
                channel: default_channel(),
                amount_zat: None,
                zec_usd_cents: None,
                quote_expires_at: None,
                received_zat: 0,
                link_tag: None,
            });
        }
        g.rebuild_root();
        persist(&g, self.session_root.as_deref());
        serde_json::json!({"ok": true, "rebuilt": true, "root": g.root, "leafCount": g.leaves.len()})
    }

    pub fn leaves(&self) -> serde_json::Value {
        let g = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let last = g.published.last().cloned();
        serde_json::json!({
            "ok": true,
            "eventId": g.event_id,
            "suite": SUITE,
            "depth": TREE_DEPTH,
            "leafCount": g.leaves.len(),
            "leaves": g.leaves,
            "root": g.root,
            "published": last,
        })
    }

    pub fn put_envelope(&self, body: &serde_json::Value, now: i64) -> serde_json::Value {
        if let Some(refused) = refuse_secret_fields(body) {
            return refused;
        }
        if body.get("commitment").is_some_and(|v| !v.is_null()) {
            return serde_json::json!({"ok": false, "error": "v2_envelope_by_invoice_only"});
        }
        let mut g = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let id = body.get("invoiceId").and_then(|v| v.as_str()).unwrap_or("");
        if !g.invoices.iter().any(|i| i.id == id) {
            return serde_json::json!({"ok": false, "error": "unknown_invoice"});
        }
        let Some(ct) = body
            .get("ciphertext")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
        else {
            return serde_json::json!({"ok": false, "error": "bad_ciphertext"});
        };
        let ephemeral_pubkey = body
            .get("ephemeral_pubkey")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let post_quantum = body
            .get("postQuantum")
            .and_then(|v| v.as_bool())
            .unwrap_or(ephemeral_pubkey.is_empty());
        g.envelopes.push(Envelope {
            invoice_id: id.to_string(),
            ciphertext: ct.to_string(),
            ephemeral_pubkey,
            pq_epoch: body.get("pq_epoch").and_then(|v| v.as_i64()).unwrap_or(0),
            pq_suite: body
                .get("pq_suite")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string()),
            post_quantum,
            origin: body
                .get("origin")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string()),
            stored_at: now,
        });
        let count = g.envelopes.iter().filter(|e| e.invoice_id == id).count();
        serde_json::json!({"ok": true, "invoiceId": id, "count": count})
    }

    pub fn get_envelopes(&self, invoice_id: &str) -> serde_json::Value {
        let g = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        if hex32(invoice_id).is_some() {
            return serde_json::json!({"ok": false, "error": "v2_envelope_by_invoice_only"});
        }
        if !g.invoices.iter().any(|i| i.id == invoice_id) {
            return serde_json::json!({"ok": false, "error": "unknown_invoice"});
        }
        let envelopes: Vec<_> = g
            .envelopes
            .iter()
            .filter(|e| e.invoice_id == invoice_id)
            .cloned()
            .collect();
        serde_json::json!({"ok": true, "invoiceId": invoice_id, "envelopes": envelopes})
    }

    pub fn record_publish(&self, rec: serde_json::Value) {
        let mut g = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        g.published.push(rec);
        if g.published.len() > 200 {
            let n = g.published.len() - 200;
            g.published.drain(0..n);
        }
        persist(&g, self.session_root.as_deref());
    }

    pub fn snapshot_leaves(&self) -> Vec<String> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner).leaves.clone()
    }

    pub fn invoice_by_commitment(&self, c: &str) -> Option<Invoice> {
        let g = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let c = hex32(c)?;
        g.invoices
            .iter()
            .find(|i| i.commitment == c && i.status != "void")
            .cloned()
    }

    /// The buyer proves refund rights with the capability issued at purchase.
    /// The commitment alone is public, so it cannot authorize a refund.
    pub fn refund_token_ok(&self, commitment: &str, token: &str) -> bool {
        if token.trim().is_empty() {
            return false;
        }
        let g = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(c) = hex32(commitment) else {
            return false;
        };
        let Some(inv) = g
            .invoices
            .iter()
            .find(|i| i.commitment == c && i.status != "void")
        else {
            return false;
        };
        !inv.refund_token_hash.is_empty() && inv.refund_token_hash == sha256_hex(token.trim())
    }

    pub fn invoice_by_id(&self, id: &str) -> Option<Invoice> {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .invoices
            .iter()
            .find(|i| i.id == id)
            .cloned()
    }

    pub fn void_invoice(&self, id: &str) -> Option<Invoice> {
        let mut g = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let inv = g.invoices.iter_mut().find(|i| i.id == id)?;
        inv.status = "void".into();
        Some(inv.clone())
    }
    pub fn set_referral_gate_mode(&self, mode: ReferralGateMode) {
        self.referrals
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .set_gate_mode(mode);
    }

    pub fn configure_referral_limits(
        &self,
        max_pending: usize,
        pending_ttl_ms: i64,
        rate_window_ms: i64,
        rate_max: usize,
        scalper_threshold: u32,
    ) {
        let mut rl = self.referrals.lock().unwrap_or_else(|e| e.into_inner());
        rl.max_pending_invoices = max_pending;
        rl.pending_invoice_ttl_ms = pending_ttl_ms;
        rl.rate_window_ms = rate_window_ms;
        rl.rate_max_requests = rate_max;
        rl.scalper_burst_threshold = scalper_threshold;
    }

    /// Organizer mints a depth-0 RedPallas ambassador root checkout link.
    pub fn mint_ambassador_link(&self, body: &serde_json::Value, now: i64) -> serde_json::Value {
        let event_id = self.event_id();
        let fan_out_raw = body.get("fanOut").and_then(|v| v.as_u64()).unwrap_or(5);
        let Ok(fan_out) = u16::try_from(fan_out_raw).map_err(|_| ()).and_then(|n| FanOut::new(n).map_err(|_| ())) else {
            return serde_json::json!({"ok": false, "error": "invalid_fan_out"});
        };
        let max_uses = body
            .get("maxUses")
            .and_then(|v| v.as_u64())
            .and_then(|n| u16::try_from(n).ok())
            .unwrap_or(10);
        let ttl_ms = body
            .get("ttlMs")
            .and_then(|v| v.as_i64())
            .unwrap_or(DEFAULT_LINK_TTL_MS);
        let diversifier = match body.get("diversifier").and_then(|v| v.as_str()) {
            Some(raw) if !raw.trim().is_empty() => match DiversifierTag::parse_hex(raw) {
                Ok(d) => Some(d),
                Err(e) => return serde_json::json!({"ok": false, "error": e.as_str()}),
            },
            _ => None,
        };
        let dest_override = body
            .get("destOverride")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let base_url = body
            .get("baseUrl")
            .and_then(|v| v.as_str())
            .unwrap_or("https://sezs.local/checkout");
        let res = self
            .referrals
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .mint_ambassador_root(MintSpec {
                event_id: &event_id,
                fan_out,
                max_uses,
                ttl_ms,
                diversifier,
                dest_override,
                base_url,
                now_ms: now,
            });
        match res {
            Ok(minted) => serde_json::json!({"ok": true, "link": minted}),
            Err(e) => serde_json::json!({"ok": false, "error": e.as_str()}),
        }
    }

    /// Delegate a 1-hop child checkout link from a depth-0 ambassador root or purchaser share.
    pub fn delegate_child_link(&self, body: &serde_json::Value, now: i64) -> serde_json::Value {
        let event_id = self.event_id();
        let Some(parent_ref) = body
            .get("parent")
            .or_else(|| body.get("parentCert"))
            .or_else(|| body.get("parentHash"))
            .or_else(|| body.get("parentTag"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return serde_json::json!({"ok": false, "error": "missing_parent"});
        };
        let max_uses = body
            .get("maxUses")
            .and_then(|v| v.as_u64())
            .and_then(|n| u16::try_from(n).ok())
            .unwrap_or(1);
        let ttl_ms = body
            .get("ttlMs")
            .and_then(|v| v.as_i64())
            .unwrap_or(DEFAULT_LINK_TTL_MS);
        let diversifier = match body.get("diversifier").and_then(|v| v.as_str()) {
            Some(raw) if !raw.trim().is_empty() => match DiversifierTag::parse_hex(raw) {
                Ok(d) => Some(d),
                Err(e) => return serde_json::json!({"ok": false, "error": e.as_str()}),
            },
            _ => None,
        };
        let dest_override = body
            .get("destOverride")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let base_url = body
            .get("baseUrl")
            .and_then(|v| v.as_str())
            .unwrap_or("https://sezs.local/checkout");
        let Ok(fan_out) = FanOut::new(1) else {
            return serde_json::json!({"ok": false, "error": "invalid_fan_out"});
        };
        let res = self
            .referrals
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .mint_child(
                parent_ref,
                MintSpec {
                    event_id: &event_id,
                    fan_out,
                    max_uses,
                    ttl_ms,
                    diversifier,
                    dest_override,
                    base_url,
                    now_ms: now,
                },
            );
        match res {
            Ok(minted) => serde_json::json!({"ok": true, "link": minted}),
            Err(e) => serde_json::json!({"ok": false, "error": e.as_str()}),
        }
    }

    /// Paid ticket purchaser creates a shareable, privately linkable checkout link.
    pub fn create_purchaser_share_link(
        &self,
        body: &serde_json::Value,
        now: i64,
    ) -> serde_json::Value {
        let Some(c) = body
            .get("commitment")
            .and_then(|v| v.as_str())
            .and_then(hex32)
        else {
            return serde_json::json!({"ok": false, "error": "bad_commitment"});
        };
        let Some(inv) = self.invoice_by_commitment(&c) else {
            return serde_json::json!({"ok": false, "error": "unknown_invoice"});
        };
        if inv.status != "paid" {
            return serde_json::json!({"ok": false, "error": "not_paid"});
        }
        // Authorize via RefundToken or RedPallasAuth (never raw ticket preimage for live tickets).
        let authorized = if let Some(tok) = body.get("refundToken").and_then(|v| v.as_str()) {
            self.refund_token_ok(&c, tok)
        } else if let Some(proof_val) = body.get("proof") {
            match serde_json::from_value::<OwnershipProof>(proof_val.clone()) {
                Ok(OwnershipProof::RefundToken { token }) => self.refund_token_ok(&c, &token),
                Ok(OwnershipProof::RedPallasAuth { vk, sig }) => {
                    verify_redpallas_payload(SHARE_AUTH_DOMAIN, &c, &inv.event_id, &vk, &sig)
                }
                Ok(OwnershipProof::CommitmentPreimage { .. }) | Err(_) => false,
            }
        } else {
            false
        };
        if !authorized {
            return serde_json::json!({"ok": false, "error": "not_owner"});
        }
        let fan_out_raw = body.get("fanOut").and_then(|v| v.as_u64()).unwrap_or(3);
        let Ok(fan_out) = u16::try_from(fan_out_raw).map_err(|_| ()).and_then(|n| FanOut::new(n).map_err(|_| ())) else {
            return serde_json::json!({"ok": false, "error": "invalid_fan_out"});
        };
        let max_uses = body
            .get("maxUses")
            .and_then(|v| v.as_u64())
            .and_then(|n| u16::try_from(n).ok())
            .unwrap_or(3);
        let ttl_ms = body
            .get("ttlMs")
            .and_then(|v| v.as_i64())
            .unwrap_or(DEFAULT_LINK_TTL_MS);
        let diversifier = match body.get("diversifier").and_then(|v| v.as_str()) {
            Some(raw) if !raw.trim().is_empty() => match DiversifierTag::parse_hex(raw) {
                Ok(d) => Some(d),
                Err(e) => return serde_json::json!({"ok": false, "error": e.as_str()}),
            },
            _ => None,
        };
        let dest_override = body
            .get("destOverride")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let base_url = body
            .get("baseUrl")
            .and_then(|v| v.as_str())
            .unwrap_or("https://sezs.local/checkout");
        let res = self
            .referrals
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .mint_purchaser_share(
                &c,
                MintSpec {
                    event_id: &inv.event_id,
                    fan_out,
                    max_uses,
                    ttl_ms,
                    diversifier,
                    dest_override,
                    base_url,
                    now_ms: now,
                },
            );
        match res {
            Ok(minted) => serde_json::json!({"ok": true, "link": minted}),
            Err(e) => serde_json::json!({"ok": false, "error": e.as_str()}),
        }
    }

    /// Buyer claims 95% refund for an invalid/spoofed/exhausted link payment.
    pub fn claim_invalid_link_refund(
        &self,
        body: &serde_json::Value,
        now: i64,
    ) -> serde_json::Value {
        let Some(c) = body
            .get("commitment")
            .and_then(|v| v.as_str())
            .and_then(hex32)
        else {
            return serde_json::json!({"ok": false, "error": ClaimError::BadCommitment.as_str()});
        };
        let raw_addr = body
            .get("refundAddress")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let refund_addr = match ShieldedAddress::parse(raw_addr) {
            Ok(addr) => addr,
            Err(e) => return serde_json::json!({"ok": false, "error": e.as_str()}),
        };
        let proof = if let Some(p) = body.get("proof") {
            match serde_json::from_value::<OwnershipProof>(p.clone()) {
                Ok(parsed) => parsed,
                Err(_) => {
                    return serde_json::json!({
                        "ok": false,
                        "error": ClaimError::InvalidCommitmentProof.as_str()
                    });
                }
            }
        } else if let Some(tok) = body.get("refundToken").and_then(|v| v.as_str()) {
            OwnershipProof::RefundToken {
                token: tok.to_string(),
            }
        } else {
            return serde_json::json!({
                "ok": false,
                "error": ClaimError::InvalidCommitmentProof.as_str()
            });
        };
        let inv_hash = self
            .invoice_by_commitment(&c)
            .map(|i| i.refund_token_hash);
        let event_id = self.event_id();
        let res = self
            .referrals
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .claim_invalid_link_refund(
                &c,
                &proof,
                refund_addr,
                inv_hash.as_deref(),
                &event_id,
                now,
            );
        match res {
            Ok(claim) => serde_json::json!({
                "ok": true,
                "claim": claim,
                "feeBps": RefundSchedule::InvalidLinkSlashed95.fee_bps(),
            }),
            Err(e) => serde_json::json!({"ok": false, "error": e.as_str()}),
        }
    }

    /// Coordinator-gated link-level scalper telemetry (zero buyer PII).
    pub fn link_telemetry(&self) -> serde_json::Value {
        let items = self
            .referrals
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .telemetry_summary();
        let flagged = items.iter().filter(|t| t.flagged_scalper_enabler).count();
        serde_json::json!({
            "ok": true,
            "eventId": self.event_id(),
            "linkCount": items.len(),
            "flaggedCount": flagged,
            "links": items,
        })
    }
}

fn extract_link_input(body: &serde_json::Value) -> LinkInput<'_> {
    LinkInput {
        cert_fragment: body
            .get("link")
            .or_else(|| body.get("linkCert"))
            .and_then(|v| v.as_str()),
        link_tag: body.get("linkTag").and_then(|v| v.as_str()),
        diversifier: body.get("diversifier").and_then(|v| v.as_str()),
    }
}

fn apply_persisted_invoice(slot: &mut Invoice, inv: serde_json::Value) {
    if let Ok(parsed) = serde_json::from_value::<Invoice>(inv) {
        *slot = parsed;
    }
}

fn is_stale_zec_quote(e: &Invoice, now: i64) -> bool {
    e.rail == "zec"
        && e.status == "pending"
        && e.received_zat == 0
        && e.quote_expires_at.is_some_and(|t| t <= now)
}

fn expire_stale_pending_invoices(invoices: &mut [Invoice], now: i64, ttl: i64) {
    for inv in invoices {
        if inv.status == "pending"
            && inv.received_zat == 0
            && now.saturating_sub(inv.issued_at) >= ttl
        {
            inv.status = "expired".into();
        }
    }
}

fn validate_gate_link(
    rl: &mut ReferralLedger,
    input: LinkInput<'_>,
    event_id: &str,
    now: i64,
    consume: bool,
) -> Result<(Option<String>, Option<String>), LinkValidity> {
    if !rl.is_gate_active() && input.is_empty() {
        return Ok((None, None));
    }
    match rl.validate_link(input, event_id, now, consume) {
        LinkValidity::Valid {
            tag, dest_override, ..
        } => Ok((Some(tag.to_hex()), dest_override)),
        other @ (LinkValidity::Missing
        | LinkValidity::Malformed
        | LinkValidity::InvalidSignature
        | LinkValidity::Unknown
        | LinkValidity::Expired { .. }
        | LinkValidity::Exhausted { .. }
        | LinkValidity::Revoked { .. }) => Err(other),
    }
}

fn validate_gate_hash(
    rl: &mut ReferralLedger,
    input: LinkInput<'_>,
    event_id: &str,
    now: i64,
    consume: bool,
) -> Result<Option<crate::ticketing::referrals::LinkHash>, LinkValidity> {
    if !rl.is_gate_active() && input.is_empty() {
        return Ok(None);
    }
    match rl.validate_link(input, event_id, now, consume) {
        LinkValidity::Valid { link_hash, .. } => Ok(Some(link_hash)),
        other @ (LinkValidity::Missing
        | LinkValidity::Malformed
        | LinkValidity::InvalidSignature
        | LinkValidity::Unknown
        | LinkValidity::Expired { .. }
        | LinkValidity::Exhausted { .. }
        | LinkValidity::Revoked { .. }) => Err(other),
    }
}

fn validity_to_reason(v: &LinkValidity) -> InvalidLinkReason {
    match v {
        LinkValidity::Valid { .. } | LinkValidity::Missing => InvalidLinkReason::MissingLink,
        LinkValidity::Malformed => InvalidLinkReason::MalformedLink,
        LinkValidity::InvalidSignature => InvalidLinkReason::InvalidSignature,
        LinkValidity::Unknown => InvalidLinkReason::UnknownLink,
        LinkValidity::Expired { .. } => InvalidLinkReason::ExpiredLink,
        LinkValidity::Exhausted { .. } => InvalidLinkReason::ExhaustedLink,
        LinkValidity::Revoked { .. } => InvalidLinkReason::RevokedLink,
    }
}

fn validity_to_invalid_meta(
    v: &LinkValidity,
) -> (
    InvalidLinkReason,
    Option<super::referrals::LinkHash>,
    Option<super::referrals::LinkHash>,
) {
    match v {
        LinkValidity::Valid { .. } | LinkValidity::Missing => {
            (InvalidLinkReason::MissingLink, None, None)
        }
        LinkValidity::Malformed => (InvalidLinkReason::MalformedLink, None, None),
        LinkValidity::InvalidSignature => (InvalidLinkReason::InvalidSignature, None, None),
        LinkValidity::Unknown => (InvalidLinkReason::UnknownLink, None, None),
        LinkValidity::Expired {
            link_hash,
            parent_hash,
        } => (InvalidLinkReason::ExpiredLink, Some(*link_hash), *parent_hash),
        LinkValidity::Exhausted {
            link_hash,
            parent_hash,
        } => (
            InvalidLinkReason::ExhaustedLink,
            Some(*link_hash),
            *parent_hash,
        ),
        LinkValidity::Revoked {
            link_hash,
            parent_hash,
        } => (InvalidLinkReason::RevokedLink, Some(*link_hash), *parent_hash),
    }
}

fn ingest_outcome_json(outcome: &IngestOutcome) -> serde_json::Value {
    match outcome {
        IngestOutcome::Admitted {
            commitment,
            leaf_count,
            root,
        } => serde_json::json!({
            "ok": true,
            "paid": true,
            "admitted": true,
            "commitment": commitment,
            "leafCount": leaf_count,
            "root": root,
        }),
        IngestOutcome::AlreadyPaid { commitment } => serde_json::json!({
            "ok": true,
            "already": true,
            "paid": false,
            "commitment": commitment,
        }),
        IngestOutcome::Underpaid {
            commitment,
            received_zat,
            quoted_zat,
        } => serde_json::json!({
            "ok": true,
            "paid": false,
            "underpaid": true,
            "commitment": commitment,
            "receivedZat": received_zat,
            "amountZat": quoted_zat,
        }),
        IngestOutcome::InvalidLinkRefundEligible {
            commitment,
            reason,
            amount_zat,
            refund_zat,
            fee_zat,
            link_hash,
            parent_hash,
        } => serde_json::json!({
            "ok": true,
            "paid": false,
            "admitted": false,
            "invalidLinkRefundEligible": true,
            "commitment": commitment,
            "reason": reason.as_str(),
            "amountZat": amount_zat,
            "refundZat": refund_zat,
            "feeZat": fee_zat,
            "feeBps": RefundSchedule::InvalidLinkSlashed95.fee_bps(),
            "schedule": RefundSchedule::InvalidLinkSlashed95,
            "linkHash": link_hash,
            "parentHash": parent_hash,
        }),
        IngestOutcome::Rejected(err) => serde_json::json!({
            "ok": false,
            "error": format!("{err:?}").to_lowercase(),
        }),
    }
}


fn public_invoice(i: &Invoice) -> serde_json::Value {
    let phase = if i.status == "paid" {
        "Settled"
    } else if i.status == "underpaid" {
        "Underpaid"
    } else if i.seen_at.is_some() {
        "Mempool"
    } else {
        "waiting"
    };
    let mut out = serde_json::json!({
        "id": i.id,
        "rail": i.rail,
        "sku": i.sku,
        "eventId": i.event_id,
        "amountCents": i.amount_cents,
        "commitment": i.commitment,
        "dest": i.dest,
        "memo": i.memo,
        "uri": i.uri,
        "status": i.status,
        "paidAt": i.paid_at,
        "txid": i.txid,
        "phase": phase,
        "channel": i.channel,
        "amountZat": i.amount_zat,
        "receivedZat": i.received_zat,
        "zecUsdCents": i.zec_usd_cents,
        "quoteExpiresAt": i.quote_expires_at,
    });
    if let Some(ref tag) = i.link_tag {
        out["linkTag"] = serde_json::json!(tag);
    }
    out
}

fn hydrate_into(s: &mut V2State, root: &Path) {
    let disk = load_tree(Some(root));
    if let Some(event) = disk.event_id {
        if s.event_id.is_empty() {
            s.event_id = event;
        }
    }
    s.leaves = merge_leaves(&disk.leaves, &s.leaves);
    let mut by_c: HashMap<String, usize> = s
        .invoices
        .iter()
        .enumerate()
        .map(|(i, inv)| (inv.commitment.clone(), i))
        .collect();
    for inv in disk.invoices {
        let Some(c) = inv
            .get("commitment")
            .and_then(|v| v.as_str())
            .and_then(hex32)
        else {
            continue;
        };
        if let Some(&idx) = by_c.get(&c) {
            if inv.get("status").and_then(|v| v.as_str()) == Some("paid")
                && s.invoices[idx].status != "paid"
            {
                apply_persisted_invoice(&mut s.invoices[idx], inv);
            }
        } else if let Ok(parsed) = serde_json::from_value::<Invoice>(inv) {
            by_c.insert(c, s.invoices.len());
            s.invoices.push(parsed);
        }
    }
    if !disk.published.is_empty() && s.published.is_empty() {
        s.published = disk.published;
    }
    s.payments = merge_payments(&disk.payments, &s.payments);
    s.rebuild_root();
}

fn persist(s: &V2State, root: Option<&Path>) {
    let mut disk = load_tree(root);
    disk.event_id = Some(s.event_id.clone());
    disk.leaves = merge_leaves(&disk.leaves, &s.leaves);
    disk.payments = merge_payments(&disk.payments, &s.payments);
    disk.root = Some(s.root.clone());
    if !s.published.is_empty() {
        disk.published = s.published.clone();
    }
    // merge invoices by commitment
    let mut by_c = HashMap::new();
    for inv in disk.invoices.iter().cloned().chain(
        s.invoices
            .iter()
            .map(|i| serde_json::to_value(i).unwrap_or(serde_json::Value::Null)),
    ) {
        if let Some(c) = inv
            .get("commitment")
            .and_then(|v| v.as_str())
            .and_then(hex32)
        {
            by_c.insert(c, inv);
        }
    }
    disk.invoices = by_c.into_values().collect();
    let _ = save_tree(root, &disk);
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// A valid-looking Pallas leaf for tests that do not need a real circuit commitment.
pub fn test_commitment(seed: u8) -> String {
    let mut b = [0u8; 32];
    b[0] = seed;
    b[1] = 0x11;
    hex::encode(b)
}


#[cfg(test)]
mod refund_tests {
    use super::*;

    // Vector generated by apps/sezs/src/ticket/commitment.mjs:
    // secret = 32 bytes little-endian 1, sku ga, event speakez-sessions.
    const SECRET: &str = "0100000000000000000000000000000000000000000000000000000000000000";
    const COMMITMENT: &str = "912fa2e76e7b76fd58491f66e500d34a2fffc885512c3446c969e0c796d2451d";

    #[test]
    fn commitment_matches_the_browser_vector() {
        assert_eq!(
            commitment_of(SECRET, "ga", "speakez-sessions").as_deref(),
            Some(COMMITMENT)
        );
    }

    #[test]
    fn wrong_secret_does_not_match() {
        let other = "02".to_string() + &"00".repeat(31);
        assert_ne!(
            commitment_of(&other, "ga", "speakez-sessions").as_deref(),
            Some(COMMITMENT)
        );
    }

    #[test]
    fn refund_split_is_eighty_twenty_and_floors() {
        assert_eq!(refund_split(2000), (1600, 400));
        assert_eq!(refund_split(4000), (3200, 800));
        assert_eq!(refund_split(1), (1, 0));
        assert_eq!(refund_split(0), (0, 0));
    }
}
