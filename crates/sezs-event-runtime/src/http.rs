//! Loopback HTTP for the native app and for the outpost's upstream post.
use crate::frame::{accept_checkin, CHECKIN_CONTEXT};
use crate::identity::NodeIdentity;
use axum::extract::{Request, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use tokio::sync::oneshot;

pub const INTERACTION: &str = "\
SEZS event runtime, local skeleton.\n\
1. This process binds 127.0.0.1 only. The native app uses that socket while the room is offline.\n\
2. GET /health and GET /v1/identity. The node id is the ed25519 public key. Wide-area iroh is not started.\n\
3. POST /v1/events with {\"id\":\"<event>\"}. Prepay stays blocked. The ZEC watcher is not called.\n\
4. POST /v1/checkin with the unframed SEZS-USHER-CHECKIN-V1 text, a 40-byte public key hex, and a 7812-byte signature hex. The runtime frames [len] || context || text. It does not call zpq_verify. Chain submission stays blocked.\n\
5. The door radio is sezs-outpost. This process does not scan Bluetooth and does not connect to a Zigner.\n\
6. FROST payouts stay in the hash-market runtime. This process does not sign them.\n\
";

pub struct RuntimeConfig {
    pub host: String,
    pub port: u16,
    pub identity: NodeIdentity,
    pub allow_non_loopback: bool,
}

impl RuntimeConfig {
    pub fn loopback(port: u16, identity: NodeIdentity) -> Self {
        Self {
            host: "127.0.0.1".into(),
            port,
            identity,
            allow_non_loopback: false,
        }
    }
}

#[derive(Clone)]
struct AppState {
    node_id: String,
    events: Arc<Mutex<Vec<String>>>,
    checkins: Arc<Mutex<Vec<CheckinRecord>>>,
}

struct CheckinRecord {
    framed_bytes: usize,
    event_hint: String,
}

pub struct SpawnedRuntime {
    pub local: SocketAddr,
    pub node_id: String,
    shutdown: Option<oneshot::Sender<()>>,
}

impl Drop for SpawnedRuntime {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
    }
}

fn json_resp(status: u16, body: Value) -> Response {
    Response::builder()
        .status(StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR))
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::CACHE_CONTROL, "no-store")
        .body(axum::body::Body::from(body.to_string()))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

async fn read_json(req: Request) -> Result<Value, Response> {
    let bytes = axum::body::to_bytes(req.into_body(), 64 * 1024)
        .await
        .map_err(|_| json_resp(400, json!({"ok": false, "error": "bad_request"})))?;
    if bytes.is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_slice(&bytes)
        .map_err(|_| json_resp(400, json!({"ok": false, "error": "bad_request"})))
}

async fn health(State(s): State<Arc<AppState>>) -> Response {
    json_resp(
        200,
        json!({
            "ok": true,
            "service": "sezs-event-runtime",
            "nodeId": s.node_id,
            "bind": "loopback",
            "chain": "blocked",
            "radio": "not-this-process",
        }),
    )
}

async fn identity(State(s): State<Arc<AppState>>) -> Response {
    json_resp(
        200,
        json!({
            "ok": true,
            "nodeId": s.node_id,
            "identity": "ed25519-public-key",
            "wideArea": "not-started",
            "wideAreaReason": "F1 names an iroh endpoint. This skeleton does not open one.",
        }),
    )
}

async fn instructions() -> Response {
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store")
        .body(axum::body::Body::from(INTERACTION))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

async fn create_event(State(s): State<Arc<AppState>>, req: Request) -> Response {
    let body = match read_json(req).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    let id = body.get("id").and_then(|v| v.as_str()).unwrap_or("");
    if id.is_empty() || id.contains('\n') || id.contains('\r') {
        return json_resp(200, json!({"ok": false, "error": "event id"}));
    }
    s.events.lock().expect("events").push(id.to_string());
    json_resp(
        200,
        json!({
            "ok": true,
            "id": id,
            "prepay": "blocked",
            "prepayReason": "ZEC watcher is not called. A paid event is not invented.",
        }),
    )
}

async fn checkin(State(s): State<Arc<AppState>>, req: Request) -> Response {
    let body = match read_json(req).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    let message = body.get("message").and_then(|v| v.as_str()).unwrap_or("");
    let public_key = body
        .get("publicKeyHex")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let signature = body
        .get("signatureHex")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let context = body
        .get("context")
        .and_then(|v| v.as_str())
        .map(|s| s.as_bytes().to_vec())
        .unwrap_or_else(|| CHECKIN_CONTEXT.to_vec());
    match accept_checkin(message, public_key, signature, &context) {
        Ok(framed) => {
            let event_hint = message
                .split('\n')
                .find_map(|line| line.strip_prefix("event: "))
                .unwrap_or("")
                .to_string();
            s.checkins.lock().expect("checkins").push(CheckinRecord {
                framed_bytes: framed.framed.len(),
                event_hint,
            });
            json_resp(
                200,
                json!({
                    "ok": true,
                    "framedBytes": framed.framed.len(),
                    "publicKeyBytes": framed.public_key.len(),
                    "chain": "blocked",
                    "chainReason": "no chain client in this skeleton. bonsai_verify is not called.",
                }),
            )
        }
        Err(err) => json_resp(200, json!({"ok": false, "error": err})),
    }
}

async fn checkins(State(s): State<Arc<AppState>>) -> Response {
    let rows = s
        .checkins
        .lock()
        .expect("checkins")
        .iter()
        .map(|row| json!({"framedBytes": row.framed_bytes, "event": row.event_hint}))
        .collect::<Vec<_>>();
    json_resp(200, json!({"ok": true, "checkins": rows}))
}

fn router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/v1/identity", get(identity))
        .route("/v1/instructions", get(instructions))
        .route("/v1/events", post(create_event))
        .route("/v1/checkin", post(checkin))
        .route("/v1/checkins", get(checkins))
        .with_state(state)
}

pub async fn spawn_runtime(cfg: RuntimeConfig) -> anyhow::Result<SpawnedRuntime> {
    if cfg.host != "127.0.0.1" && cfg.host != "::1" && !cfg.allow_non_loopback {
        anyhow::bail!("runtime_bind_not_loopback");
    }
    let node_id = cfg.identity.node_id();
    let state = Arc::new(AppState {
        node_id: node_id.clone(),
        events: Arc::new(Mutex::new(Vec::new())),
        checkins: Arc::new(Mutex::new(Vec::new())),
    });
    let listener = tokio::net::TcpListener::bind((cfg.host.as_str(), cfg.port)).await?;
    let local = listener.local_addr()?;
    let (tx, rx) = oneshot::channel::<()>();
    let app = router(state);
    tokio::spawn(async move {
        let _ = axum::serve(listener, app.into_make_service())
            .with_graceful_shutdown(async {
                let _ = rx.await;
            })
            .await;
    });
    Ok(SpawnedRuntime {
        local,
        node_id,
        shutdown: Some(tx),
    })
}
