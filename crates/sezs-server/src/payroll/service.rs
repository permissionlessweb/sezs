//! Coordinator-gated `/sezs/payroll/*` handlers.
use super::itl_frost::{self, FROST_N, FROST_T};
use super::store::{
    accept_signature, create_invite, execute_batch, list_public, load_payroll, mark_signing,
    propose_batch, register_with_key, save_payroll, set_amounts, PayrollState,
};
use crate::session::service::Authority;
use serde_json::{json, Value};
use sezs_frost_payroll::run_ceremony;
use std::path::PathBuf;
use std::sync::Mutex;

/// Dev overrides exist only in debug builds; release binaries cannot enable them.
const DEV_OVERRIDES_ALLOWED: bool = cfg!(debug_assertions);

pub struct HandlerOut {
    pub status: u16,
    pub body: Value,
    pub headers: Vec<(String, String)>,
}

fn out(status: u16, body: Value) -> HandlerOut {
    HandlerOut {
        status,
        body,
        headers: vec![],
    }
}

/// How coordinator-gated routes are authorized.
#[derive(Clone, Debug, Default)]
pub enum PayrollGate {
    /// Tests and the in-process desk when explicitly opened.
    Open,
    /// Require a live session whose server-derived role is admin or coordinator.
    #[default]
    Session,
}

pub struct PayrollServiceConfig {
    pub path: PathBuf,
    pub gate: PayrollGate,
    /// Dev only: treat any signed-in session as a coordinator. Ignored in
    /// release builds (see `PayrollService::new`).
    pub dev_coordinator: bool,
    pub share_local: String,
    pub share_public: String,
}

impl Default for PayrollServiceConfig {
    fn default() -> Self {
        Self {
            path: PathBuf::from("payroll.json"),
            gate: PayrollGate::Session,
            dev_coordinator: false,
            share_local: "http://127.0.0.1:3051".into(),
            share_public: "https://permissionless.money/sez".into(),
        }
    }
}

pub struct PayrollService {
    cfg: PayrollServiceConfig,
    state: Mutex<PayrollState>,
}

pub fn share_urls(local: &str, public: &str, key: &str) -> Value {
    let enc = urlencoding_loose(key);
    json!({
        "local": format!("{local}/register?c={enc}"),
        "public": format!("{public}/register?c={enc}"),
    })
}

fn urlencoding_loose(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

impl PayrollService {
    pub fn new(mut cfg: PayrollServiceConfig) -> Result<Self, String> {
        if cfg.dev_coordinator && !DEV_OVERRIDES_ALLOWED {
            eprintln!("sezs-server: payroll dev coordinator override ignored in a release build");
            cfg.dev_coordinator = false;
        }
        let state = load_payroll(&cfg.path)?;
        Ok(Self {
            cfg,
            state: Mutex::new(state),
        })
    }

    pub fn with_open_gate(path: PathBuf) -> Result<Self, String> {
        let mut cfg = PayrollServiceConfig::default();
        cfg.path = path;
        cfg.gate = PayrollGate::Open;
        Self::new(cfg)
    }

    fn persist(&self, state: &PayrollState) -> Result<(), String> {
        save_payroll(state, &self.cfg.path)
    }

    fn refusal_for(&self, role: Option<&str>) -> Option<Value> {
        match role {
            None => Some(json!({
                "error": "not_member",
                "message": "Sign in with a registered terp-bech32 (ADR-036) staff wallet first."
            })),
            Some("usher") => Some(json!({
                "error": "usher_forbidden",
                "message": "Ushers may only check in holders and use usher chat."
            })),
            Some(r) if matches!(r, "admin" | "coordinator" | "frost_admin") => None,
            Some(_) => Some(json!({
                "error": "not_coordinator",
                "message": "Only a registered event admin or coordinator may do this."
            })),
        }
    }

    /// Coordinator gate. Authority comes from the session service (cookie →
    /// live event-contract role); request headers are never consulted.
    fn require_coordinator(&self, auth: &Authority) -> Option<HandlerOut> {
        match self.cfg.gate {
            PayrollGate::Open => None,
            PayrollGate::Session => {
                let refused = match auth {
                    Authority::Anonymous => self.refusal_for(None),
                    Authority::RoleQueryFailed { .. } => {
                        return Some(out(503, json!({"ok": false, "error": "role_query_failed"})))
                    }
                    Authority::Member { role, .. } => {
                        if self.cfg.dev_coordinator {
                            None
                        } else {
                            self.refusal_for(Some(role.as_str()))
                        }
                    }
                };
                refused.map(|mut body| {
                    if let Some(obj) = body.as_object_mut() {
                        obj.insert("ok".into(), json!(false));
                    }
                    out(403, body)
                })
            }
        }
    }

    pub fn handle(&self, method: &str, path: &str, auth: &Authority, body: &Value) -> HandlerOut {
        let full = if path.starts_with("/sezs/") {
            path.to_string()
        } else {
            format!("/sezs{path}")
        };
        match (method, full.as_str()) {
            ("GET", "/sezs/payroll/state") => self.gated(auth, |state| list_public(state)),
            ("POST", "/sezs/payroll/invites") => self.gated(auth, |state| {
                let role = body.get("role").and_then(|v| v.as_str()).unwrap_or("");
                let label = body.get("label").and_then(|v| v.as_str()).unwrap_or("");
                let event_id = body.get("eventId").and_then(|v| v.as_str()).unwrap_or("");
                let r = create_invite(state, role, label, event_id);
                if r.get("ok") == Some(&Value::Bool(true)) {
                    if let Err(e) = self.persist(state) {
                        return json!({"ok": false, "error": e});
                    }
                    let key = r.get("key").and_then(|v| v.as_str()).unwrap_or("");
                    json!({
                        "ok": true,
                        "invite": r.get("invite"),
                        "share": share_urls(&self.cfg.share_local, &self.cfg.share_public, key),
                        "key": key,
                    })
                } else {
                    r
                }
            }),
            ("POST", "/sezs/payroll/register") => {
                let mut g = self.state.lock().unwrap_or_else(|e| e.into_inner());
                let r = register_with_key(&mut g, body);
                if r.get("ok") == Some(&Value::Bool(true)) {
                    if let Err(e) = self.persist(&g) {
                        return out(200, json!({"ok": false, "error": e}));
                    }
                }
                out(200, r)
            }
            ("POST", "/sezs/payroll/amounts") => self.gated(auth, |state| {
                let r = set_amounts(state, body);
                if r.get("ok") == Some(&Value::Bool(true)) {
                    if let Err(e) = self.persist(state) {
                        return json!({"ok": false, "error": e});
                    }
                    let mut pub_s = list_public(state);
                    if let Some(obj) = pub_s.as_object_mut() {
                        obj.insert("ok".into(), json!(true));
                    }
                    return pub_s;
                }
                r
            }),
            ("POST", "/sezs/payroll/batches") => self.gated(auth, |state| {
                let note = body.get("note").and_then(|v| v.as_str()).unwrap_or("");
                let r = propose_batch(state, note);
                if r.get("ok") == Some(&Value::Bool(true)) {
                    if let Err(e) = self.persist(state) {
                        return json!({"ok": false, "error": e});
                    }
                }
                r
            }),
            ("POST", "/sezs/payroll/batches/frost") => self.frost(auth, body),
            ("POST", "/sezs/payroll/batches/execute") => self.gated(auth, |state| {
                let batch_id = body.get("batchId").and_then(|v| v.as_str()).unwrap_or("");
                let payout = body.get("payout").cloned();
                let r = execute_batch(state, batch_id, payout);
                if r.get("ok") == Some(&Value::Bool(true)) {
                    if let Err(e) = self.persist(state) {
                        return json!({"ok": false, "error": e});
                    }
                }
                r
            }),
            _ => out(404, json!({"ok": false, "error": "not_found"})),
        }
    }

    fn gated(&self, auth: &Authority, f: impl FnOnce(&mut PayrollState) -> Value) -> HandlerOut {
        if let Some(denied) = self.require_coordinator(auth) {
            return denied;
        }
        let mut g = self.state.lock().unwrap_or_else(|e| e.into_inner());
        out(200, f(&mut g))
    }

    fn frost(&self, auth: &Authority, body: &Value) -> HandlerOut {
        if let Some(denied) = self.require_coordinator(auth) {
            return denied;
        }
        let batch_id = body.get("batchId").and_then(|v| v.as_str()).unwrap_or("");
        let mut g = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let digest = match g.batches.iter().find(|x| x.id == batch_id) {
            Some(b) => b.digest.clone(),
            None => return out(200, json!({"ok": false, "error": "unknown_batch"})),
        };
        let marked = mark_signing(&mut g, batch_id, None);
        if marked.get("ok") != Some(&Value::Bool(true)) {
            return out(200, marked);
        }
        if let Err(e) = self.persist(&g) {
            return out(200, json!({"ok": false, "error": e}));
        }
        drop(g);
        // In-process ceremony (no second frost-inbox bind, no child process).
        let result = match run_ceremony(&digest, FROST_T, FROST_N) {
            Ok(v) => v,
            Err(e) => return out(200, json!({"ok": false, "error": e})),
        };
        let session_id = result
            .get("sessionId")
            .and_then(|v| v.as_str())
            .unwrap_or("local");
        let signature = result.get("signature").cloned().unwrap_or(Value::Null);
        let vk = result.get("verifyingKey").cloned().unwrap_or(Value::Null);
        let vk_hex = result
            .get("verifying_key_hex")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        // Unify with hash-market roster/memo policy (itl_frost prefixes).
        let commit = itl_frost::roster_commit(0, FROST_T, FROST_N, &vk_hex, &[]);
        let memo = itl_frost::spend_memo_roster(&commit);
        let mut g = self.state.lock().unwrap_or_else(|e| e.into_inner());
        mark_signing(&mut g, batch_id, Some(session_id));
        let acc = accept_signature(&mut g, batch_id, &signature.to_string(), &vk.to_string());
        if acc.get("ok") != Some(&Value::Bool(true)) {
            return out(200, acc);
        }
        if let Err(e) = self.persist(&g) {
            return out(200, json!({"ok": false, "error": e}));
        }
        out(
            200,
            json!({
                "ok": true,
                "batch": acc.get("batch"),
                "sessionId": session_id,
                "via": "in-process",
                "rosterCommit": commit,
                "spendMemo": memo,
            }),
        )
    }
}

#[cfg(test)]
mod authority_tests {
    use super::*;

    fn member(role: &str) -> Authority {
        Authority::Member {
            role: role.into(),
            subject: "terp1example".into(),
            kind: "terp-bech32".into(),
            source: "event_roles".into(),
            live: true,
        }
    }

    fn svc(dev_coordinator: bool) -> (tempfile::TempDir, PayrollService) {
        let dir = tempfile::TempDir::new().unwrap();
        let svc = PayrollService::new(PayrollServiceConfig {
            path: dir.path().join("payroll.json"),
            dev_coordinator,
            ..PayrollServiceConfig::default()
        })
        .unwrap();
        (dir, svc)
    }

    fn state(svc: &PayrollService, auth: &Authority) -> (u16, Value) {
        let r = svc.handle("GET", "/sezs/payroll/state", auth, &json!({}));
        (r.status, r.body)
    }

    #[test]
    fn session_gate_maps_server_authority_to_node_refusals() {
        let (_d, s) = svc(false);
        assert_eq!(state(&s, &Authority::Anonymous).1["error"], "not_member");
        assert_eq!(state(&s, &member("guest")).1["error"], "not_coordinator");
        assert_eq!(state(&s, &member("usher")).1["error"], "usher_forbidden");
        let failed = Authority::RoleQueryFailed {
            subject: "terp1example".into(),
            kind: "terp-bech32".into(),
        };
        assert_eq!(
            state(&s, &failed),
            (503, json!({"ok": false, "error": "role_query_failed"}))
        );
        for role in ["coordinator", "admin", "frost_admin"] {
            assert_eq!(state(&s, &member(role)).0, 200, "{role}");
        }
    }

    #[test]
    fn dev_override_never_admits_without_a_session() {
        let (_d, s) = svc(true);
        assert_eq!(state(&s, &Authority::Anonymous).0, 403);
        let failed = Authority::RoleQueryFailed {
            subject: "terp1example".into(),
            kind: "terp-bech32".into(),
        };
        assert_eq!(state(&s, &failed).0, 503);
    }

    #[cfg(debug_assertions)]
    #[test]
    fn dev_override_promotes_a_signed_in_guest_in_debug_builds_only() {
        let (_d, s) = svc(true);
        assert!(s.cfg.dev_coordinator);
        assert_eq!(state(&s, &member("guest")).0, 200);
    }

    #[cfg(not(debug_assertions))]
    #[test]
    fn dev_override_is_dropped_in_release_builds() {
        let (_d, s) = svc(true);
        assert!(!s.cfg.dev_coordinator);
        assert_eq!(state(&s, &member("guest")).1["error"], "not_coordinator");
    }
}
