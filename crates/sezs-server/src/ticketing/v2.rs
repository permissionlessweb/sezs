//! Ticket v2 payment backend (splash ticket-v2.mjs). The backend never sees a ticket secret.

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
    let amount = amount_cents.max(0);
    let fee = (amount * REFUND_FEE_BPS) / 10_000;
    (amount - fee, fee)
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
        Self {
            inner: Mutex::new(s),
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
            let stale = {
                let e = &g.invoices[idx];
                e.rail == "zec"
                    && e.status == "pending"
                    && e.received_zat == 0
                    && e.quote_expires_at.map(|t| t <= now).unwrap_or(false)
            };
            if stale {
                let cents = g.invoices[idx].amount_cents;
                let Some((zat, rate)) = self.policy.oracle.quote_zat(cents, now) else {
                    return serde_json::json!({"ok": false, "error": "price_unavailable"});
                };
                let ttl = self.policy.pricing.quote_ttl_ms;
                let e = &mut g.invoices[idx];
                e.amount_zat = Some(zat);
                e.zec_usd_cents = Some(rate);
                e.quote_expires_at = Some(now + ttl);
                e.uri = Some(zip321(&e.dest, &e.memo, Some(zat)));
                persist(&g, self.session_root.as_deref());
            }
            return serde_json::json!({"ok": true, "invoice": public_invoice(&g.invoices[idx]), "reused": true});
        }
        let dest = self.policy.dest_for(rail);
        if !self.policy.dest_ok(rail, &dest) {
            return serde_json::json!({"ok": false, "error": "bad_dest"});
        }
        let memo = memo_of(&c);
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
                if g.invoices[idx].txid.is_none() {
                    g.invoices[idx].txid = Some(txid.to_string());
                }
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
        let txid = txid.trim();
        if txid.is_empty() || txid.len() > 128 || !txid.chars().all(|c| c.is_ascii_hexdigit()) {
            return serde_json::json!({"ok": false, "error": "bad_txid"});
        }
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
        let c = hit.get("commitment").and_then(|v| v.as_str()).unwrap_or("");
        let amt = hit.get("amountCents").and_then(|v| v.as_i64());
        let txid = hit.get("txid").and_then(|v| v.as_str());
        let rail = hit.get("rail").and_then(|v| v.as_str());
        let height = hit.get("height").and_then(|v| v.as_i64());
        let marked = self.mark_paid(c, amt, now, txid, rail, height);
        if marked.get("ok").and_then(|v| v.as_bool()) == Some(true) {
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
            .unwrap_or_else(|| ephemeral_pubkey.is_empty());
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
    serde_json::json!({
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
    })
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
                if let Ok(parsed) = serde_json::from_value::<Invoice>(inv) {
                    s.invoices[idx] = parsed;
                }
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
