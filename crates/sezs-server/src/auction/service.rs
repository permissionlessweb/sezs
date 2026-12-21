//! Coordinator-gated `/sezs/auctions/*` handlers.
//!
//! Choosing, authorizing, leaving, lapsing, and settling are book state.
//! `authorize` is a flag, not a signature. `refund` and `pay` return
//! `chain_unavailable` and do not mark the spend done. A zafu frostd PCZT
//! is what would move those transitions; this process does not sign.

use super::machine::{
    Auction, AuctionError, SpendPreview, BIDDER_SHARES, COSIGNER_SHARES, SEATS, THRESHOLD,
};
use crate::session::roles::SessionRole;
use crate::session::service::Authority;
use serde_json::{json, Value};
use std::fs;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

const DEV_OVERRIDES_ALLOWED: bool = cfg!(debug_assertions);

#[derive(Clone, Debug, Default)]
pub enum AuctionGate {
    Open,
    #[default]
    Session,
}

pub struct AuctionServiceConfig {
    pub path: PathBuf,
    pub gate: AuctionGate,
    pub dev_coordinator: bool,
}

impl Default for AuctionServiceConfig {
    fn default() -> Self {
        Self {
            path: PathBuf::from("auctions.json"),
            gate: AuctionGate::Session,
            dev_coordinator: false,
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize, Default)]
struct Book {
    auctions: Vec<Auction>,
}

pub struct AuctionService {
    cfg: AuctionServiceConfig,
    book: Mutex<Book>,
}

pub struct HandlerOut {
    pub status: u16,
    pub body: Value,
}

fn out(status: u16, body: Value) -> HandlerOut {
    HandlerOut { status, body }
}

fn err(e: &AuctionError) -> Value {
    json!({"ok": false, "error": e.code()})
}

fn preview_json(p: &SpendPreview) -> Value {
    let legs: Vec<Value> = p
        .legs
        .iter()
        .map(|leg| json!({"role": leg.role, "amountZat": leg.amount_zat}))
        .collect();
    json!({
        "kind": p.kind.as_str(),
        "amountZat": p.amount_zat,
        "gasZat": p.gas_zat,
        "seats": SEATS,
        "threshold": THRESHOLD,
        "bidderShares": BIDDER_SHARES,
        "cosignerShares": COSIGNER_SHARES,
        "legs": legs,
        "statementId": p.statement_id,
        "rail": p.rail,
    })
}

fn view(a: &Auction) -> Value {
    let mut bids = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for n in &a.notes {
        if n.class == super::machine::NoteClass::Counted && seen.insert(n.bidder.clone()) {
            bids.push(json!({
                "bidderTag": n.bidder,
                "countedZat": a.sum(&n.bidder),
                "notes": a.note_count(&n.bidder),
                "refundDueZat": a.refund_due_of(&n.bidder),
            }));
        }
    }
    json!({
        "id": a.id,
        "eventId": a.event_id,
        "artistParticipantId": a.artist_participant_id,
        "closeHeight": a.close_height,
        "windowLen": a.window_len,
        "engineFeeZat": a.engine_fee_zat,
        "height": a.height,
        "absent": a.absent,
        "phase": a.phase,
        "registered": a.registered,
        "paidAmount": a.paid_amount,
        "refundPaid": a.refund_paid,
        "bids": bids,
        "notes": a.notes,
        "inner": a.inner,
        "outers": a.outers,
        "uncountedDone": a.uncounted_done,
        "custody": {
            "shares": "not-stored",
            "signer": "zafu-frostd",
            "chain": "unavailable",
        },
    })
}

fn load(path: &Path) -> Result<Book, String> {
    if path.to_string_lossy().contains("..") {
        return Err("bad_store_path".into());
    }
    if !path.exists() {
        return Ok(Book::default());
    }
    let raw = fs::read_to_string(path).map_err(|e| e.to_string())?;
    serde_json::from_str(&raw).map_err(|e| e.to_string())
}

fn save(path: &Path, book: &Book) -> Result<(), String> {
    if path.to_string_lossy().contains("..") {
        return Err("bad_store_path".into());
    }
    if let Some(dir) = path.parent() {
        fs::DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(dir)
            .map_err(|e| e.to_string())?;
    }
    let tmp = PathBuf::from(format!("{}.{}.tmp", path.display(), std::process::id()));
    {
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)
            .map_err(|e| e.to_string())?;
        use std::io::Write;
        let body = serde_json::to_string_pretty(book).map_err(|e| e.to_string())?;
        f.write_all(body.as_bytes()).map_err(|e| e.to_string())?;
    }
    let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    fs::rename(&tmp, path).map_err(|e| e.to_string())?;
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    Ok(())
}

impl AuctionService {
    pub fn new(mut cfg: AuctionServiceConfig) -> Result<Self, String> {
        if cfg.dev_coordinator && !DEV_OVERRIDES_ALLOWED {
            cfg.dev_coordinator = false;
        }
        let book = load(&cfg.path)?;
        Ok(Self {
            cfg,
            book: Mutex::new(book),
        })
    }

    pub fn with_open_gate(path: PathBuf) -> Result<Self, String> {
        let mut cfg = AuctionServiceConfig::default();
        cfg.path = path;
        cfg.gate = AuctionGate::Open;
        Self::new(cfg)
    }

    fn require_coordinator(&self, auth: &Authority) -> Option<HandlerOut> {
        match self.cfg.gate {
            AuctionGate::Open => None,
            AuctionGate::Session => {
                let refused = match auth {
                    Authority::Anonymous => Some(json!({
                        "ok": false,
                        "error": "not_member",
                        "message": "Sign in with a registered terp-bech32 (ADR-036) staff wallet first."
                    })),
                    Authority::RoleQueryFailed { .. } => {
                        return Some(out(503, json!({"ok": false, "error": "role_query_failed"})))
                    }
                    Authority::Member { role, .. } => {
                        if self.cfg.dev_coordinator
                            || SessionRole::parse(role).is_coordinator()
                        {
                            None
                        } else {
                            Some(json!({
                                "ok": false,
                                "error": "not_coordinator",
                                "message": "Only a registered event admin or coordinator may do this."
                            }))
                        }
                    }
                };
                refused.map(|body| out(403, body))
            }
        }
    }

    pub fn handle(&self, method: &str, path: &str, auth: &Authority, body: &Value) -> HandlerOut {
        if let Some(denied) = self.require_coordinator(auth) {
            return denied;
        }
        let full = if path.starts_with("/sezs/") {
            path.to_string()
        } else {
            format!("/sezs{path}")
        };
        let rest = full.trim_start_matches("/sezs/auctions");
        let mut parts = rest.split('/').filter(|s| !s.is_empty());
        let id = parts.next().map(|s| s.to_string());
        let action = parts.next().map(|s| s.to_string());
        if parts.next().is_some() {
            return out(404, json!({"ok": false, "error": "not_found"}));
        }
        match (method, id, action.as_deref()) {
            ("GET", None, None) => {
                let book = self.book.lock().unwrap_or_else(PoisonError::into_inner);
                let list: Vec<_> = book.auctions.iter().map(view).collect();
                out(200, json!({"ok": true, "auctions": list}))
            }
            ("GET", Some(id), None) => {
                let book = self.book.lock().unwrap_or_else(PoisonError::into_inner);
                match book.auctions.iter().find(|a| a.id == id) {
                    Some(a) => out(200, json!({"ok": true, "auction": view(a)})),
                    None => out(404, json!({"ok": false, "error": "not_found"})),
                }
            }
            ("POST", None, None) => self.create(body),
            ("POST", Some(id), Some(action)) => self.act(&id, action, body),
            _ => out(404, json!({"ok": false, "error": "not_found"})),
        }
    }

    fn create(&self, body: &Value) -> HandlerOut {
        let event_id = body.get("eventId").and_then(|v| v.as_str()).unwrap_or("");
        let artist = body
            .get("artistParticipantId")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let close = body
            .get("closeHeight")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let window = body.get("windowLen").and_then(|v| v.as_u64()).unwrap_or(0);
        let fee = body
            .get("engineFeeZat")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        match Auction::create(event_id, artist, close, window, fee) {
            Ok(a) => {
                let mut book = self.book.lock().unwrap_or_else(PoisonError::into_inner);
                let view = view(&a);
                book.auctions.push(a);
                if let Err(e) = save(&self.cfg.path, &book) {
                    book.auctions.pop();
                    return out(500, json!({"ok": false, "error": "store_write_failed", "detail": e}));
                }
                out(200, json!({"ok": true, "auction": view}))
            }
            Err(e) => out(200, err(&e)),
        }
    }

    fn act(&self, id: &str, action: &str, body: &Value) -> HandlerOut {
        let mut book = self.book.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(idx) = book.auctions.iter().position(|a| a.id == id) else {
            return out(404, json!({"ok": false, "error": "not_found"}));
        };
        let prior = book.auctions[idx].clone();
        let a = &mut book.auctions[idx];
        let result = match action {
            "artist-key" => {
                let key = body
                    .get("artistKeyId")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                a.generate_artist_key(key)
                    .and_then(|()| a.establish_inner())
            }
            "open" => {
                if a.inner.is_none() {
                    Err(AuctionError::InnerRequired)
                } else if !a.registered {
                    match a.bind_registration() {
                        Ok(()) => a.open(),
                        Err(e) => Err(e),
                    }
                } else {
                    a.open()
                }
            }
            "note" => {
                let txid = body.get("txid").and_then(|v| v.as_str()).unwrap_or("");
                let memo = body.get("memo").and_then(|v| v.as_str()).unwrap_or("");
                let zat = body.get("zat").and_then(|v| v.as_u64()).unwrap_or(0);
                let height = body.get("height").and_then(|v| v.as_u64()).unwrap_or(0);
                a.apply_note(txid, memo, zat, height).map(|_| ())
            }
            "tick" => {
                let height = body.get("height").and_then(|v| v.as_u64()).unwrap_or(0);
                a.tick(height)
            }
            "close" => a.close(),
            "choose" => a.choose(),
            "approve" => a.approve(),
            "authorize" => a.authorize(),
            "leave" => {
                let tag = body.get("bidderTag").and_then(|v| v.as_str()).unwrap_or("");
                a.leave(tag)
            }
            "lapse" => a.lapse(),
            "refund" | "pay" | "refund-note" => {
                let tag = body.get("bidderTag").and_then(|v| v.as_str()).unwrap_or("");
                let txid = body.get("txid").and_then(|v| v.as_str()).unwrap_or("");
                // Preview once, then refuse the chain send. The book stays
                // pending until a real frostd PCZT confirms. Do not persist.
                let preview = match action {
                    "refund" => a.preview_refund(tag),
                    "pay" => a.preview_pay(),
                    _ => a.preview_uncounted(txid),
                };
                return match preview {
                    Ok(p) => {
                        let _ = a.broadcast();
                        out(
                            200,
                            json!({
                                "ok": false,
                                "error": "chain_unavailable",
                                "preview": preview_json(&p),
                                "auction": view(a),
                            }),
                        )
                    }
                    Err(e) => out(200, err(&e)),
                };
            }
            "settle" => a.settle(),
            _ => return out(404, json!({"ok": false, "error": "not_found"})),
        };
        match result {
            Ok(()) => {
                let snapshot = view(&book.auctions[idx]);
                if let Err(e) = save(&self.cfg.path, &book) {
                    book.auctions[idx] = prior;
                    return out(500, json!({"ok": false, "error": "store_write_failed", "detail": e}));
                }
                out(200, json!({"ok": true, "auction": snapshot}))
            }
            Err(e) => out(200, err(&e)),
        }
    }
}
