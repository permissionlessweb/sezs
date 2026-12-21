//! SezsService implementation: session + ticketing on one router.

use crate::auction::{AuctionService, AuctionServiceConfig};
use crate::email::{create_email_provider_from_env, EmailAuth, EmailAuthConfig};
use crate::payroll::{PayrollService, PayrollServiceConfig};
use crate::secret_fields::refuse_secret_fields;
use crate::session::http::refuse_non_loopback;
use crate::session::roles::{parse_contracts, MainnetRoleReader, SessionRole};
use crate::session::service::{
    parse_allowed_origins, Authority, SessionService, SessionServiceConfig,
};
use crate::ticketing::door::{Door, DoorAdmissionMode, DoorConsumeRequest};
use crate::ticketing::events::TicketSet;
use crate::ticketing::payments::PaymentPolicy;
use crate::ticketing::v2::{now_ms, TicketV2};
use crate::ticketing::watcher_auth::WatcherToken;
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use hash_market::sezs::{nest_sezs, SezsService};
use serde_json::Value;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::net::TcpListener;
use tokio::sync::oneshot;

// A door consume carries the proof bundle (several KB of hex) plus the
// consent and auth envelope. 8 KiB rejected every real consume.
const MAX_BODY: usize = 256 * 1024;

pub struct SezsApp {
    session: Arc<SessionService>,
    tickets: Arc<TicketSet>,
    door: Arc<Door>,
    email: Option<Arc<EmailAuth>>,
    payroll: Option<Arc<PayrollService>>,
    auction: Option<Arc<AuctionService>>,
    watcher: Option<Arc<WatcherToken>>,
}

impl SezsApp {
    pub fn from_env(state_dir: PathBuf) -> anyhow::Result<Self> {
        let contracts = parse_contracts(
            &std::env::var("SEZS_EVENT_CONTRACTS")
                .or_else(|_| std::env::var("SEZS_EVENT_CONTRACT"))
                .unwrap_or_default(),
        );
        let lcd = std::env::var("SEZS_EVENT_LCD")
            .or_else(|_| std::env::var("SEZS_LCD"))
            .unwrap_or_else(|_| "https://api.terp.network".into());
        let role_reader = if contracts.is_empty() {
            None
        } else {
            Some(MainnetRoleReader::new(lcd, contracts))
        };
        let session = SessionService::new(SessionServiceConfig {
            allowed_origins: parse_allowed_origins(
                std::env::var("SEZS_ALLOWED_ORIGINS").ok().as_deref(),
            ),
            rp_id: std::env::var("SEZS_WEBAUTHN_RP_ID").unwrap_or_default(),
            role_reader,
            db_path: std::env::var("SEZS_SESSION_DB")
                .unwrap_or_else(|_| state_dir.join("sessions.sqlite").to_string_lossy().into()),
            state_dir: Some(state_dir.clone()),
            session_secret: std::env::var("SEZS_SESSION_SECRET")
                .ok()
                .map(|s| s.into_bytes()),
            session_secret_file: std::env::var("SEZS_SESSION_SECRET_FILE").ok(),
            cookie_name: std::env::var("SEZS_COOKIE_NAME")
                .unwrap_or_else(|_| "sezs_session".into()),
            cookie_path: std::env::var("SEZS_COOKIE_PATH").unwrap_or_else(|_| "/".into()),
            secure_cookie: match std::env::var("SEZS_COOKIE_SECURE").ok().as_deref() {
                Some("1") => Some(true),
                Some("0") => Some(false),
                _ => None,
            },
            trust_proxy: std::env::var("SEZS_TRUST_PROXY").ok().as_deref() == Some("1"),
        })?;
        let policy = Arc::new(PaymentPolicy::from_env()?);
        println!("sezs-server: {}", policy.summary());
        policy.oracle.spawn_refresh();
        let tickets = TicketSet::from_env(&state_dir, policy)?;
        println!("sezs-server: events {}", tickets.ids().join(","));
        Ok(Self {
            session: Arc::new(session),
            tickets: Arc::new(tickets),
            door: Arc::new(
                Door::open(&state_dir.join("door-admissions.sqlite"), DoorAdmissionMode::from_env())
                    .map_err(|e| anyhow::anyhow!("door db: {}", e.code()))?,
            ),
            email: email_from_env(&state_dir)?,
            payroll: Some(Arc::new(payroll_from_env(&state_dir)?)),
            auction: Some(Arc::new(auction_from_env(&state_dir)?)),
            watcher: WatcherToken::from_env()?.map(Arc::new),
        })
    }

    pub fn new_for_tests(session: SessionService, tickets: TicketV2) -> Self {
        Self::new_for_tests_events(session, TicketSet::single(tickets))
    }

    /// Several events behind one API (multi-event tests).
    pub fn new_for_tests_events(session: SessionService, tickets: TicketSet) -> Self {
        Self {
            session: Arc::new(session),
            tickets: Arc::new(tickets),
            door: Arc::new(Door::new()),
            email: None,
            payroll: None,
            auction: None,
            watcher: None,
        }
    }

    /// Open the payment watcher channel with this bearer token (tests; production
    /// reads `SEZS_WATCHER_TOKEN_FILE`).
    pub fn with_watcher_token(mut self, token: &str) -> Self {
        if let Ok(wt) = WatcherToken::new(token) {
            self.watcher = Some(Arc::new(wt));
        }
        self
    }

    pub fn with_door(mut self, door: Door) -> Self {
        self.door = Arc::new(door);
        self
    }

    /// Attach email auth for tests or an explicit enable path. Production
    /// `from_env` only constructs this when `SEZS_EMAIL_ENABLE=1`.
    pub fn with_email(mut self, email: EmailAuth) -> Self {
        self.email = Some(Arc::new(email));
        self
    }

    pub fn with_payroll(mut self, payroll: PayrollService) -> Self {
        self.payroll = Some(Arc::new(payroll));
        self
    }

    pub fn with_auction(mut self, auction: AuctionService) -> Self {
        self.auction = Some(Arc::new(auction));
        self
    }

    pub fn door(&self) -> Arc<Door> {
        self.door.clone()
    }

    /// The first (or only) event.
    pub fn tickets(&self) -> Arc<TicketV2> {
        self.tickets.default_event()
    }

    pub fn ticket_set(&self) -> Arc<TicketSet> {
        self.tickets.clone()
    }
}

impl SezsService for SezsApp {
    fn routes(&self) -> Router {
        let state = Arc::new(self.clone_handles());
        Router::new()
            .route(
                "/session/health",
                get(session_dispatch).options(session_dispatch),
            )
            .route(
                "/session/challenge",
                post(session_dispatch).options(session_dispatch),
            )
            .route(
                "/session/verify",
                post(session_dispatch).options(session_dispatch),
            )
            .route(
                "/session/me",
                get(session_dispatch).options(session_dispatch),
            )
            .route(
                "/session/logout",
                post(session_dispatch).options(session_dispatch),
            )
            .route("/v2/event/roles", get(session_dispatch))
            .route("/v2/invoice", post(ticket_dispatch))
            .route("/v2/leaves", get(ticket_dispatch))
            .route("/v2/envelope", get(ticket_dispatch).post(ticket_dispatch))
            .route("/v2/paid", get(ticket_dispatch).post(ticket_dispatch))
            .route("/v2/seen", post(ticket_dispatch))
            .route("/v2/cancel", post(ticket_dispatch))
            .route("/v2/refund", post(ticket_dispatch))
            .route("/v2/refund/invalid-link", post(ticket_dispatch))
            .route("/v2/links/ambassador", post(ticket_dispatch))
            .route("/v2/links/delegate", post(ticket_dispatch))
            .route("/v2/links/share", post(ticket_dispatch))
            .route("/v2/links/telemetry", get(ticket_dispatch))
            .route("/v2/door/consume", post(ticket_dispatch))
            .route("/v2/door/config", get(ticket_dispatch))
            .route("/door/consume", post(ticket_dispatch))
            .route("/pay/health", get(pay_dispatch))
            .route("/pay/quote", get(pay_dispatch))
            .route("/pay/instruct", get(pay_dispatch))
            .route("/pay/poll", get(pay_dispatch))
            .route("/pay/ticket", get(pay_dispatch).post(pay_dispatch))
            .route("/pay/watch", post(pay_dispatch))
            .route("/auth/email/health", get(email_dispatch))
            .route("/auth/email/request", post(email_dispatch))
            .route("/auth/email/verify", post(email_dispatch))
            .route("/auth/email/session", get(email_dispatch))
            .route("/auth/email/logout", post(email_dispatch))
            .route("/auth/email/bind-challenge", post(email_dispatch))
            .route("/auth/email/bind", post(email_dispatch))
            .route("/payroll/state", get(payroll_dispatch))
            .route("/payroll/invites", post(payroll_dispatch))
            .route("/payroll/register", post(payroll_dispatch))
            .route("/payroll/amounts", post(payroll_dispatch))
            .route("/payroll/batches", post(payroll_dispatch))
            .route("/payroll/batches/frost", post(payroll_dispatch))
            .route("/payroll/batches/execute", post(payroll_dispatch))
            // matchit 0.7 (axum 0.7) parameters are `:name`, not `{name}`.
            .route("/auctions", get(auction_dispatch).post(auction_dispatch))
            .route("/auctions/:id", get(auction_dispatch))
            .route("/auctions/:id/:action", post(auction_dispatch))
            .with_state(state)
    }
}

struct Handles {
    session: Arc<SessionService>,
    tickets: Arc<TicketSet>,
    door: Arc<Door>,
    email: Option<Arc<EmailAuth>>,
    payroll: Option<Arc<PayrollService>>,
    auction: Option<Arc<AuctionService>>,
    watcher: Option<Arc<WatcherToken>>,
}

impl SezsApp {
    fn clone_handles(&self) -> Handles {
        Handles {
            session: self.session.clone(),
            tickets: self.tickets.clone(),
            door: self.door.clone(),
            email: self.email.clone(),
            payroll: self.payroll.clone(),
            auction: self.auction.clone(),
            watcher: self.watcher.clone(),
        }
    }
}

fn headers_of(map: &HeaderMap) -> Vec<(String, String)> {
    map.iter()
        .filter_map(|(k, v)| Some((k.as_str().to_string(), v.to_str().ok()?.to_string())))
        .collect()
}

fn json_response(status: u16, body: Value, extra: Vec<(String, String)>) -> Response {
    let mut builder = Response::builder()
        .status(StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR))
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::CACHE_CONTROL, "no-store");
    for (k, v) in extra {
        builder = builder.header(k, v);
    }
    builder
        .body(axum::body::Body::from(body.to_string()))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

async fn session_dispatch(State(h): State<Arc<Handles>>, req: Request) -> Response {
    let method = req.method().as_str().to_string();
    let path = req.uri().path().to_string();
    let url = req
        .uri()
        .path_and_query()
        .map(|p| p.as_str().to_string())
        .unwrap_or_else(|| path.clone());
    let headers = headers_of(req.headers());
    let mut body = Value::Null;
    if method == "POST" {
        match read_json(req).await {
            Ok(v) => body = v,
            Err(resp) => return resp,
        }
    }
    let remote = "local";
    let full = if path.starts_with("/sezs/") {
        path.clone()
    } else {
        format!("/sezs{path}")
    };
    let result = match (method.as_str(), full.as_str()) {
        ("GET", "/sezs/session/health") => h.session.health(),
        ("POST", "/sezs/session/challenge") => h.session.challenge(&headers, remote, &body),
        ("POST", "/sezs/session/verify") => h.session.verify(&headers, remote, &body).await,
        ("GET", "/sezs/session/me") => h.session.me(&headers, &url).await,
        ("POST", "/sezs/session/logout") => h.session.logout(&headers),
        ("GET", "/sezs/v2/event/roles") => h.session.event_roles(&headers, remote, &url).await,
        _ => {
            return json_response(
                404,
                serde_json::json!({"ok": false, "error": "not_found"}),
                vec![],
            )
        }
    };
    json_response(result.status, result.body, result.headers)
}

async fn ticket_dispatch(State(h): State<Arc<Handles>>, req: Request) -> Response {
    let method = req.method().clone();
    let uri = req.uri().clone();
    let headers = headers_of(req.headers());
    let path = uri.path().to_string();
    let query = uri.query().unwrap_or("").to_string();
    let mut body = serde_json::json!({});
    if method == Method::POST {
        match read_json(req).await {
            Ok(v) => body = v,
            Err(resp) => return resp,
        }
        if let Some(refused) = refuse_secret_fields(&body) {
            return json_response(400, refused, vec![]);
        }
    }
    let full = if path.starts_with("/sezs/") {
        path.clone()
    } else {
        format!("/sezs{path}")
    };
    let now = now_ms();
    // Payment status is set only by the payment watcher (SEZS-0010: the
    // browser must not assert payment). Without the watcher's token on a
    // direct loopback call these routes do not exist.
    if method == Method::POST && matches!(full.as_str(), "/sezs/v2/paid" | "/sezs/v2/seen") {
        let ok = h.watcher.as_ref().map(|w| w.authorizes(&headers)).unwrap_or(false);
        if !ok {
            return json_response(404, serde_json::json!({"ok": false, "error": "not_found"}), vec![]);
        }
    }
    // Door authority is server-derived from the session cookie; a request
    // header never grants it (the removed Node desk's `canDoor`).
    let role = if matches!(
        full.as_str(),
        "/sezs/v2/door/consume" | "/sezs/door/consume"
    ) {
        let contract = query_contract(&query);
        door_role(&h.session.authority(&headers, &contract).await)
    } else {
        "guest"
    };
    if matches!(
        full.as_str(),
        "/sezs/v2/links/ambassador" | "/sezs/v2/links/telemetry"
    ) {
        let contract = query_contract(&query);
        let auth = h.session.authority(&headers, &contract).await;
        if !is_coordinator(&auth) {
            return json_response(
                403,
                serde_json::json!({"ok": false, "error": "coordinator_required"}),
                vec![],
            );
        }
    }
    // Pick the event this request is about (one tree per event, B5).
    let qparam = |k: &str| -> Option<String> {
        query
            .split('&')
            .find_map(|p| p.strip_prefix(k).and_then(|r| r.strip_prefix('=')).map(|s| s.to_string()))
    };
    let set = &h.tickets;
    let by_c = |c: &str| set.by_commitment(c).unwrap_or_else(|| set.default_event());
    let t: Arc<TicketV2> = match (method.as_str(), full.as_str()) {
        ("POST", "/sezs/v2/invoice") => match body.get("eventId").and_then(|v| v.as_str()) {
            Some(id) => match set.by_event(id) {
                Some(t) => t,
                None => {
                    return json_response(400, serde_json::json!({"ok": false, "error": "wrong_event"}), vec![])
                }
            },
            None if set.is_multi() => {
                return json_response(400, serde_json::json!({"ok": false, "error": "event_required", "events": set.ids()}), vec![])
            }
            None => set.default_event(),
        },
        ("POST", "/sezs/v2/links/ambassador" | "/sezs/v2/links/delegate") => {
            match body.get("eventId").and_then(|v| v.as_str()) {
                Some(id) => match set.by_event(id) {
                    Some(t) => t,
                    None => {
                        return json_response(
                            400,
                            serde_json::json!({"ok": false, "error": "wrong_event"}),
                            vec![],
                        )
                    }
                },
                None => set.default_event(),
            }
        }
        ("GET", "/sezs/v2/links/telemetry") => match qparam("eventId").or_else(|| qparam("event")) {
            Some(id) => match set.by_event(&id) {
                Some(t) => t,
                None => {
                    return json_response(
                        400,
                        serde_json::json!({"ok": false, "error": "wrong_event"}),
                        vec![],
                    )
                }
            },
            None => set.default_event(),
        },
        ("GET", "/sezs/v2/leaves") => match qparam("eventId").or_else(|| qparam("event")) {
            Some(id) => match set.by_event(&id) {
                Some(t) => t,
                None => {
                    return json_response(400, serde_json::json!({"ok": false, "error": "wrong_event"}), vec![])
                }
            },
            None => set.default_event(),
        },
        ("GET", "/sezs/v2/envelope") => qparam("invoice")
            .and_then(|id| set.by_invoice(&id))
            .unwrap_or_else(|| set.default_event()),
        ("POST", "/sezs/v2/envelope") => body
            .get("invoiceId")
            .and_then(|v| v.as_str())
            .and_then(|id| set.by_invoice(id))
            .unwrap_or_else(|| set.default_event()),
        ("GET", "/sezs/v2/paid") => by_c(&qparam("commitment").unwrap_or_default()),
        _ => by_c(
            body.get("commitment")
                .and_then(|v| v.as_str())
                .unwrap_or(""),
        ),
    };
    let out = match (method.as_str(), full.as_str()) {
        ("POST", "/sezs/v2/invoice") => {
            let r = t.issue_invoice(&body, now);
            if r.get("ok").and_then(|v| v.as_bool()) == Some(true) {
                if let Some(c) = r
                    .get("invoice")
                    .and_then(|i| i.get("commitment"))
                    .and_then(|v| v.as_str())
                {
                    h.door.on_invoice_issued(c);
                }
            }
            r
        }
        ("GET", "/sezs/v2/leaves") => {
            let mut v = t.leaves();
            v["events"] = serde_json::json!(set.ids());
            v
        },
        ("GET", "/sezs/v2/envelope") => {
            let id = query
                .split('&')
                .find_map(|p| p.strip_prefix("invoice="))
                .unwrap_or("");
            t.get_envelopes(id)
        }
        ("POST", "/sezs/v2/envelope") => t.put_envelope(&body, now),
        ("GET", "/sezs/v2/paid") => {
            let c = query
                .split('&')
                .find_map(|p| p.strip_prefix("commitment="))
                .unwrap_or("");
            match t.invoice_by_commitment(c) {
                Some(inv) => {
                    serde_json::json!({"ok": true, "status": inv.status, "commitment": inv.commitment})
                }
                None => serde_json::json!({"ok": false, "error": "unknown_invoice"}),
            }
        }
        ("POST", "/sezs/v2/paid") | ("POST", "/sezs/v2/seen") if full.ends_with("/seen") => {
            let c = body
                .get("commitment")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            t.mark_seen(
                c,
                body.get("txid").and_then(|v| v.as_str()),
                body.get("rail").and_then(|v| v.as_str()),
                now,
            )
        }
        ("POST", "/sezs/v2/paid") => {
            // The watcher reports zatoshis; cents-only reports are lab tooling.
            let (r, newly_paid) = if let Some(zat) = body.get("amountZat").and_then(|v| v.as_u64()) {
                let link_input = crate::ticketing::referrals::LinkInput {
                    cert_fragment: body
                        .get("link")
                        .or_else(|| body.get("linkCert"))
                        .and_then(|v| v.as_str()),
                    link_tag: body.get("linkTag").and_then(|v| v.as_str()),
                    diversifier: body.get("diversifier").and_then(|v| v.as_str()),
                };
                let r = t.record_zec_payment_with_link(
                    body.get("commitment").and_then(|v| v.as_str()).unwrap_or(""),
                    body.get("txid").and_then(|v| v.as_str()).unwrap_or(""),
                    zat,
                    body.get("height").and_then(|v| v.as_i64()),
                    link_input,
                    now,
                );
                let paid = r.get("paid").and_then(|v| v.as_bool()) == Some(true);
                (r, paid)
            } else if t.policy().is_production() {
                (serde_json::json!({"ok": false, "error": "amount_zat_required"}), false)
            } else {
                let r = t.ingest_paid_leaf(&body, now);
                let ok = r.get("ok").and_then(|v| v.as_bool()) == Some(true);
                (r, ok)
            };
            if newly_paid {
                if let Some(c) = body.get("commitment").and_then(|v| v.as_str()) {
                    h.door.on_paid(c);
                }
            }
            r
        }
        ("POST", "/sezs/v2/cancel") => {
            let c = body
                .get("commitment")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let token = body.get("refundToken").and_then(|v| v.as_str()).unwrap_or("");
            let Some(inv) = t.invoice_by_commitment(c) else {
                return json_response(400, serde_json::json!({"ok": false, "error": "no_payment"}), vec![]);
            };
            if inv.status == "paid" {
                // A paid ticket must go through refund so the 20% processing
                // fee cannot be avoided by cancelling it.
                return json_response(400, serde_json::json!({"ok": false, "error": "use_refund"}), vec![]);
            }
            if !t.refund_token_ok(c, token) {
                return json_response(400, serde_json::json!({"ok": false, "error": "not_owner"}), vec![]);
            }
            match h.door.cancel(c) {
                Ok(()) => {
                    let _ = t.void_invoice(&inv.id);
                    serde_json::json!({"ok": true, "cancelled": true, "p3": h.door.p3()})
                }
                Err(e) => serde_json::json!({"ok": false, "error": e}),
            }
        }
        ("POST", "/sezs/v2/refund") => {
            let c = body
                .get("commitment")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let token = body.get("refundToken").and_then(|v| v.as_str()).unwrap_or("");
            let Some(inv) = t.invoice_by_commitment(c) else {
                let already = h.door.refunded(c);
                let error = if already { "already_refunded" } else { "no_payment" };
                return json_response(if already { 409 } else { 400 }, serde_json::json!({"ok": false, "error": error}), vec![]);
            };
            if inv.status != "paid" {
                return json_response(400, serde_json::json!({"ok": false, "error": "not_paid"}), vec![]);
            }
            if !t.refund_token_ok(c, token) {
                return json_response(400, serde_json::json!({"ok": false, "error": "not_owner"}), vec![]);
            }
            match h.door.refund(c) {
                Ok(()) => {
                    let (refund_cents, fee_cents) = crate::ticketing::v2::refund_split(inv.amount_cents);
                    let _ = t.void_invoice(&inv.id);
                    serde_json::json!({
                        "ok": true,
                        "refunded": true,
                        "p3": h.door.p3(),
                        "amountCents": inv.amount_cents,
                        "refundCents": refund_cents,
                        "feeCents": fee_cents,
                        "feeBps": crate::ticketing::v2::REFUND_FEE_BPS,
                    })
                }
                Err(e) => serde_json::json!({"ok": false, "error": e}),
            }
        }
        ("POST", "/sezs/v2/links/ambassador") => t.mint_ambassador_link(&body, now),
        ("POST", "/sezs/v2/links/delegate") => t.delegate_child_link(&body, now),
        ("POST", "/sezs/v2/links/share") => t.create_purchaser_share_link(&body, now),
        ("POST", "/sezs/v2/refund/invalid-link") => t.claim_invalid_link_refund(&body, now),
        ("GET", "/sezs/v2/links/telemetry") => t.link_telemetry(),
        ("POST", "/sezs/v2/door/consume") | ("POST", "/sezs/door/consume") => {
            // The v3 client sends `{consume: {commitment, proof, consent, nullifier}}`;
            // the flat form is kept for older scripts.
            let nested = body.get("consume");
            let field = |k: &str| {
                body.get(k)
                    .or_else(|| nested.and_then(|v| v.get(k)))
                    .and_then(|v| v.as_str())
            };
            let c = field("commitment")
                .or_else(|| field("ticket"))
                .unwrap_or("");
            let req = DoorConsumeRequest {
                commitment: c,
                role: SessionRole::parse(role),
                proof: field("proof"),
                consent: field("consent").or_else(|| field("consentSig")),
                nullifier: field("nullifier"),
            };
            match h.door.consume_with(req) {
                Ok(()) => serde_json::json!({"ok": true, "admitted": true, "p1": h.door.p1()}),
                Err(e) => serde_json::json!({"ok": false, "error": e.code()}),
            }
        }
        ("GET", "/sezs/v2/door/config") => {
            // The print-consent client needs the door authority key and the
            // event origin it was instantiated with. They are deployment
            // facts, not server secrets: a public key and a URL.
            let mut cfg = serde_json::json!({
                "ok": true,
                "service": "sezs-ticketing",
                "suite": crate::ticketing::SUITE,
                // Prices, rails and network; never the destination.
                "payments": t.policy().to_json(),
                "events": set.ids(),
            });
            for (field, var) in [
                ("domain", "SEZS_EVENT_DOMAIN"),
                ("doorAuthPubkey", "SEZS_DOOR_AUTH_PUBKEY"),
                ("eventId", "SEZS_EVENT_ID"),
            ] {
                if let Ok(v) = std::env::var(var) {
                    if !v.trim().is_empty() {
                        cfg[field] = serde_json::Value::String(v.trim().to_string());
                    }
                }
            }
            cfg
        }
        _ => serde_json::json!({"ok": false, "error": "not_found"}),
    };
    let status = if out.get("ok").and_then(|v| v.as_bool()) == Some(true) {
        200
    } else if out.get("error").and_then(|v| v.as_str()) == Some("not_found") {
        404
    } else if matches!(
        out.get("error").and_then(|v| v.as_str()),
        Some("not_usher") | Some("usher_cannot_issue") | Some("usher_cannot_forge")
    ) {
        403
    } else {
        400
    };
    json_response(status, out, vec![])
}

async fn pay_dispatch(req: Request) -> Response {
    // EVM / hash-market pay rails are lab-only; production is ZEC-only.
    if std::env::var("SEZS_ENV").ok().as_deref() == Some("production") {
        return json_response(404, serde_json::json!({"ok": false, "error": "not_found"}), vec![]);
    }
    let method = req.method().as_str().to_string();
    let path = req
        .uri()
        .path_and_query()
        .map(|p| p.as_str().to_string())
        .unwrap_or_else(|| req.uri().path().to_string());
    let full = if path.starts_with("/sezs/") {
        path
    } else if path.starts_with("/pay") {
        format!("/sezs{path}")
    } else {
        format!("/sezs/pay{path}")
    };
    let body = if method == "POST" {
        match read_json(req).await {
            Ok(v) => v.to_string(),
            Err(resp) => return resp,
        }
    } else {
        String::new()
    };
    match hash_market::onboard_authz::sezs_pay::try_handle(&method, &full, &body) {
        Some(r) => json_response(
            r.status,
            serde_json::from_str(&r.body).unwrap_or(serde_json::json!({"raw": r.body})),
            vec![],
        ),
        None => json_response(
            404,
            serde_json::json!({"ok": false, "error": "not_found"}),
            vec![],
        ),
    }
}

/// `usher`, `coordinator`, and `admin` may admit at the door (Node `canDoor`).
fn door_role(auth: &Authority) -> &'static str {
    match auth.role() {
        Some("usher" | "coordinator" | "admin" | "frost_admin") => "usher",
        _ => "guest",
    }
}

fn is_coordinator(auth: &Authority) -> bool {
    matches!(auth.role(), Some("coordinator" | "admin" | "frost_admin"))
}

/// `?contract=` selects which allowed event contract the role is read from;
/// empty means every configured contract.
fn query_contract(query: &str) -> String {
    query
        .split('&')
        .find_map(|p| p.strip_prefix("contract="))
        .map(|v| v.to_string())
        .unwrap_or_default()
}

async fn read_json(req: Request) -> Result<Value, Response> {
    if let Some(len) = req
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<usize>().ok())
    {
        if len > MAX_BODY {
            return Err(json_response(
                413,
                serde_json::json!({"ok": false, "error": "payload_too_large"}),
                vec![("connection".into(), "close".into())],
            ));
        }
    }
    let bytes = axum::body::to_bytes(req.into_body(), MAX_BODY)
        .await
        .map_err(|_| {
            json_response(
                413,
                serde_json::json!({"ok": false, "error": "payload_too_large"}),
                vec![("connection".into(), "close".into())],
            )
        })?;
    if bytes.is_empty() {
        return Ok(serde_json::json!({}));
    }
    serde_json::from_slice(&bytes).map_err(|_| {
        json_response(
            400,
            serde_json::json!({"ok": false, "error": "bad_json"}),
            vec![],
        )
    })
}

fn auction_from_env(state_dir: &std::path::Path) -> anyhow::Result<AuctionService> {
    let mut cfg = AuctionServiceConfig::default();
    cfg.path = std::env::var("SEZS_AUCTION_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|_| state_dir.join("auctions.json"));
    cfg.dev_coordinator = matches!(
        std::env::var("SEZS_PAYROLL_DEV_COORDINATOR")
            .ok()
            .as_deref(),
        Some("1") | Some("true") | Some("yes")
    );
    AuctionService::new(cfg).map_err(|e| anyhow::anyhow!(e))
}

async fn auction_dispatch(State(h): State<Arc<Handles>>, req: Request) -> Response {
    let Some(auction) = h.auction.as_ref() else {
        return json_response(
            404,
            serde_json::json!({"ok": false, "error": "not_found"}),
            vec![],
        );
    };
    let method = req.method().as_str().to_string();
    let path = req.uri().path().to_string();
    let query = req.uri().query().unwrap_or("").to_string();
    let headers = headers_of(req.headers());
    let mut body = serde_json::json!({});
    if method == "POST" {
        match read_json(req).await {
            Ok(v) => body = v,
            Err(resp) => return resp,
        }
        if let Some(refused) = refuse_secret_fields(&body) {
            return json_response(400, refused, vec![]);
        }
    }
    let full = if path.starts_with("/sezs/") {
        path
    } else {
        format!("/sezs{path}")
    };
    let watcher_note_ok = method == "POST"
        && full.ends_with("/note")
        && h.watcher.as_ref().is_some_and(|w| w.authorizes(&headers));
    let auth = if watcher_note_ok {
        Authority::Member {
            role: "coordinator".into(),
            subject: "sezs-zec-watcher".into(),
            kind: "watcher".into(),
            source: "watcher_token".into(),
            live: true,
        }
    } else {
        h.session.authority(&headers, &query_contract(&query)).await
    };
    let result = auction.handle(&method, &full, &auth, &body);
    json_response(result.status, result.body, vec![])
}

fn payroll_from_env(state_dir: &std::path::Path) -> anyhow::Result<PayrollService> {
    let mut cfg = PayrollServiceConfig::default();
    cfg.path = std::env::var("SEZS_PAYROLL_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|_| state_dir.join("payroll.json"));
    // Dev only: `PayrollService::new` drops this in release builds.
    cfg.dev_coordinator = matches!(
        std::env::var("SEZS_PAYROLL_DEV_COORDINATOR")
            .ok()
            .as_deref(),
        Some("1") | Some("true") | Some("yes")
    );
    if let Ok(local) = std::env::var("SEZS_SPLASH_APP") {
        cfg.share_local = local;
    }
    PayrollService::new(cfg).map_err(|e| anyhow::anyhow!(e))
}

async fn payroll_dispatch(State(h): State<Arc<Handles>>, req: Request) -> Response {
    let Some(payroll) = h.payroll.as_ref() else {
        return json_response(
            404,
            serde_json::json!({"ok": false, "error": "not_found"}),
            vec![],
        );
    };
    let method = req.method().as_str().to_string();
    let path = req.uri().path().to_string();
    let query = req.uri().query().unwrap_or("").to_string();
    let headers = headers_of(req.headers());
    let mut body = serde_json::json!({});
    if method == "POST" {
        match read_json(req).await {
            Ok(v) => body = v,
            Err(resp) => return resp,
        }
        if let Some(refused) = refuse_secret_fields(&body) {
            return json_response(400, refused, vec![]);
        }
    }
    let full = if path.starts_with("/sezs/") {
        path
    } else {
        format!("/sezs{path}")
    };
    // Registration is keyed by its invite key and needs no session; every
    // other payroll route takes its authority from the session cookie.
    let auth = if full == "/sezs/payroll/register" {
        Authority::Anonymous
    } else {
        h.session.authority(&headers, &query_contract(&query)).await
    };
    let result = payroll.handle(&method, &full, &auth, &body);
    json_response(result.status, result.body, result.headers)
}

const EMAIL_MAX_BODY: usize = 4096;

fn email_from_env(
    state_dir: &std::path::Path,
) -> anyhow::Result<Option<std::sync::Arc<EmailAuth>>> {
    if !matches!(
        std::env::var("SEZS_EMAIL_ENABLE").ok().as_deref(),
        Some("1") | Some("true") | Some("yes")
    ) {
        return Ok(None);
    }
    let env: Vec<(String, String)> = std::env::vars().collect();
    let env_refs: Vec<(&str, String)> = env.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
    let provider = create_email_provider_from_env(&env_refs, Some(&state_dir.join("email-outbox")));
    let mut cfg = EmailAuthConfig::default();
    cfg.provider = std::sync::Arc::from(provider);
    cfg.db_path = std::env::var("SEZS_EMAIL_DB")
        .unwrap_or_else(|_| state_dir.join("email-auth.sqlite").to_string_lossy().into());
    cfg.state_dir = Some(state_dir.to_path_buf());
    cfg.session_secret = std::env::var("SEZS_EMAIL_SESSION_SECRET")
        .ok()
        .map(|s| s.into_bytes());
    cfg.pow_bits = std::env::var("SEZS_EMAIL_POW_BITS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    cfg.trust_proxy = std::env::var("SEZS_TRUST_PROXY").ok().as_deref() == Some("1");
    cfg.cookie_path = std::env::var("SEZS_COOKIE_PATH").unwrap_or_else(|_| "/".into());
    if let Ok(origins) = std::env::var("SEZS_EMAIL_ALLOWED_ORIGINS") {
        cfg.allowed_origins = crate::email::service::parse_allowed_origins(Some(&origins));
    }
    Ok(Some(std::sync::Arc::new(EmailAuth::new(cfg)?)))
}

async fn email_dispatch(State(h): State<Arc<Handles>>, req: Request) -> Response {
    let Some(email) = h.email.as_ref() else {
        return json_response(
            404,
            serde_json::json!({"ok": false, "error": "not_found"}),
            vec![],
        );
    };
    let method = req.method().as_str().to_string();
    let path = req.uri().path().to_string();
    let headers = headers_of(req.headers());
    let mut body = serde_json::json!({});
    if method == "POST" {
        // 4 KiB cap (Node email-server).
        if let Some(len) = req
            .headers()
            .get(header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<usize>().ok())
        {
            if len > EMAIL_MAX_BODY {
                return json_response(
                    413,
                    serde_json::json!({"ok": false, "error": "payload_too_large"}),
                    vec![("connection".into(), "close".into())],
                );
            }
        }
        let bytes = axum::body::to_bytes(req.into_body(), EMAIL_MAX_BODY)
            .await
            .map_err(|_| ())
            .ok();
        let Some(bytes) = bytes else {
            return json_response(
                413,
                serde_json::json!({"ok": false, "error": "payload_too_large"}),
                vec![("connection".into(), "close".into())],
            );
        };
        if !bytes.is_empty() {
            match serde_json::from_slice(&bytes) {
                Ok(v) => body = v,
                Err(_) => {
                    return json_response(
                        400,
                        serde_json::json!({"ok": false, "error": "bad_json"}),
                        vec![],
                    )
                }
            }
            if let Some(refused) = refuse_secret_fields(&body) {
                return json_response(400, refused, vec![]);
            }
        }
    }
    let full = if path.starts_with("/sezs/") {
        path
    } else {
        format!("/sezs{path}")
    };
    let result = email.handle(&method, &full, &headers, "local", &body);
    json_response(result.status, result.body, result.headers)
}

/// One-bind SEZS process: `/sezs` + `/itl` alias, no second frost listener.
pub async fn spawn_sezs_http(host: &str, port: u16, app: SezsApp) -> anyhow::Result<SpawnedSezs> {
    if refuse_non_loopback(host) {
        anyhow::bail!("sezs-server: refusing non-loopback bind without SEZS_ALLOW_NON_LOOPBACK=1");
    }
    let svc: Arc<dyn SezsService> = Arc::new(app);
    let router = nest_sezs(Router::new(), svc);
    let addr: SocketAddr = format!("{host}:{port}").parse()?;
    let listener = TcpListener::bind(addr).await?;
    let local = listener.local_addr()?;
    let (tx, rx) = oneshot::channel::<()>();
    let join = tokio::spawn(async move {
        let _ = axum::serve(listener, router)
            .with_graceful_shutdown(async move {
                let _ = rx.await;
            })
            .await;
    });
    Ok(SpawnedSezs {
        local,
        shutdown: Some(tx),
        join: Some(join),
    })
}

pub struct SpawnedSezs {
    pub local: SocketAddr,
    shutdown: Option<oneshot::Sender<()>>,
    join: Option<tokio::task::JoinHandle<()>>,
}

impl SpawnedSezs {
    pub async fn close(mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
        if let Some(join) = self.join.take() {
            let _ = join.await;
        }
    }
}
