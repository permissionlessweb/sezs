//! Loopback HTTP & WebSocket web chat server for the offline-first SEZs event runtime.
use crate::bitchat::{
    BitchatError, BitchatPacket, HandshakeOutcome, NoiseIdentity, NoisePayload,
    NoiseSessionManager, PacketType,
};
use std::collections::HashMap;
use crate::frame::{accept_checkin, CHECKIN_CONTEXT};
use crate::identity::NodeIdentity;
use crate::router::{CommandRouter, RouterReply};
use crate::sidecar::LlmSidecar;
use crate::store::OfflineStore;
use crate::transport::{InboundEnvelope, PeerAddress, PrivacyClass, TransportKind};
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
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
SEZS event runtime (offline-first MeshCore-BitChat + web chat + local LLM sidecar).\n\
1. Binds 127.0.0.1 by default for local web chat (/ws/chat, POST /v1/chat/command) and native app.\n\
2. GET /health and GET /v1/identity expose the Ed25519 node id.\n\
3. POST /v1/events, POST /v1/checkin (SEZS-USHER-CHECKIN-V1), and GET /v1/checkins stay compatible with local usher flows.\n\
4. Commands accept /verb (web chat), !verb, or bare verb (Bitchat Noise DMs).\n\
5. Private commands (ticket, invite, refund, checkin) require NoiseXxDm or WebAuthenticated.\n\
6. FROST payouts stay in the hash-market runtime. This process does not sign them.\n\
";

pub struct RuntimeConfig {
    pub host: String,
    pub port: u16,
    pub identity: NodeIdentity,
    pub allow_non_loopback: bool,
    pub store: Option<Arc<Mutex<OfflineStore>>>,
    pub sidecar: Option<LlmSidecar>,
}

impl RuntimeConfig {
    pub fn loopback(port: u16, identity: NodeIdentity) -> Self {
        Self {
            host: "127.0.0.1".into(),
            port,
            identity,
            allow_non_loopback: false,
            store: None,
            sidecar: None,
        }
    }
}

#[derive(Clone)]
struct AppState {
    node_id: String,
    events: Arc<Mutex<Vec<String>>>,
    checkins: Arc<Mutex<Vec<CheckinRecord>>>,
    command_router: Arc<CommandRouter>,
    bitchat_sim: Arc<Mutex<BitchatSimBus>>,
}

struct SimDmOutcome {
    peer_id: crate::bitchat::PeerId,
    packet_bytes: usize,
    plaintext: String,
    message_id: String,
}

/// Instance-scoped virtual BitChat BLE loopback bus (inspired by upstream
/// BitChat's `SimulatedMesh` + `MockBLEBus`). Drives real `NoiseSessionManager`
/// handshakes and v2.0 `BitchatPacket` wire encode/decode without physical BLE.
struct BitchatSimBus {
    runtime: NoiseSessionManager,
    peers: HashMap<String, NoiseSessionManager>,
    message_count: u64,
}

impl BitchatSimBus {
    fn new() -> Result<Self, BitchatError> {
        let id = NoiseIdentity::generate()?;
        Ok(Self {
            runtime: NoiseSessionManager::new(id),
            peers: HashMap::new(),
            message_count: 0,
        })
    }

    fn ensure_peer(&mut self, alias: &str) -> Result<(), BitchatError> {
        if self.peers.contains_key(alias) {
            return Ok(());
        }
        let peer_id = NoiseIdentity::generate()?;
        let mut peer_mgr = NoiseSessionManager::new(peer_id);
        let runtime_pid = self.runtime.local_peer_id();
        let peer_pid = peer_mgr.local_peer_id();

        let m1 = peer_mgr.initiate(runtime_pid)?;
        let m2 = match self.runtime.on_handshake(peer_pid, &m1, 0)? {
            HandshakeOutcome::SendMessage(bytes) => bytes,
            HandshakeOutcome::Established { .. } => return Err(BitchatError::SessionNotReady),
        };
        let m3 = match peer_mgr.on_handshake(runtime_pid, &m2, 0)? {
            HandshakeOutcome::Established { reply: Some(bytes), .. } => bytes,
            HandshakeOutcome::SendMessage(_) | HandshakeOutcome::Established { reply: None, .. } => {
                return Err(BitchatError::SessionNotReady);
            }
        };
        let _ = self.runtime.on_handshake(peer_pid, &m3, 0)?;
        self.peers.insert(alias.to_string(), peer_mgr);
        Ok(())
    }

    fn send_dm(&mut self, alias: &str, text: &str) -> Result<SimDmOutcome, BitchatError> {
        self.ensure_peer(alias)?;
        let runtime_pid = self.runtime.local_peer_id();
        self.message_count = self.message_count.saturating_add(1);
        let message_id = format!("sim-{}", self.message_count);
        let peer_mgr = self.peers.get_mut(alias).ok_or(BitchatError::SessionNotReady)?;
        let peer_pid = peer_mgr.local_peer_id();
        let sealed = peer_mgr.seal_dm(
            runtime_pid,
            &NoisePayload::PrivateMessage {
                message_id: message_id.clone(),
                content: text.to_string(),
            },
        )?;
        let pkt = BitchatPacket {
            msg_type: PacketType::NoiseEncrypted,
            ttl: 1,
            timestamp_ms: 0,
            sender_id: peer_pid,
            recipient_id: Some(runtime_pid),
            payload: sealed,
            signature: None,
        };
        let wire = pkt.encode(None)?;
        let decoded = BitchatPacket::decode(&wire)?;
        let opened = self.runtime.open_dm(decoded.sender_id, &decoded.payload)?;
        let plaintext = match opened {
            NoisePayload::PrivateMessage { content, .. } => content,
            NoisePayload::Delivered { .. } | NoisePayload::ReadReceipt { .. } => {
                return Err(BitchatError::InvalidTlv("expected PrivateMessage"));
            }
        };
        Ok(SimDmOutcome {
            peer_id: decoded.sender_id,
            packet_bytes: wire.len(),
            plaintext,
            message_id,
        })
    }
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

async fn read_json(req: Request) -> Option<Value> {
    let bytes = axum::body::to_bytes(req.into_body(), 64 * 1024).await.ok()?;
    if bytes.is_empty() {
        return Some(json!({}));
    }
    serde_json::from_slice(&bytes).ok()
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
            "radio": "modular",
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
            "wideAreaReason": "Offline-first local runtime.",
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
    let Some(body) = read_json(req).await else {
        return json_resp(400, json!({"ok": false, "error": "bad_request"}));
    };
    let id = body.get("id").and_then(|v| v.as_str()).unwrap_or("");
    if id.is_empty() || id.contains('\n') || id.contains('\r') {
        return json_resp(200, json!({"ok": false, "error": "event id"}));
    }
    if let Ok(mut events) = s.events.lock() {
        events.push(id.to_string());
    }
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
    let Some(body) = read_json(req).await else {
        return json_resp(400, json!({"ok": false, "error": "bad_request"}));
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
            if let Ok(mut checkins) = s.checkins.lock() {
                checkins.push(CheckinRecord {
                    framed_bytes: framed.framed.len(),
                    event_hint,
                });
            }
            json_resp(
                200,
                json!({
                    "ok": true,
                    "framedBytes": framed.framed.len(),
                    "publicKeyBytes": framed.public_key.len(),
                    "chain": "blocked",
                    "chainReason": "no chain client in this offline runtime. bonsai_verify is not called.",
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
        .map(|guard| {
            guard
                .iter()
                .map(|row| json!({"framedBytes": row.framed_bytes, "event": row.event_hint}))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    json_resp(200, json!({"ok": true, "checkins": rows}))
}

async fn chat_command(State(s): State<Arc<AppState>>, req: Request) -> Response {
    let Some(body) = read_json(req).await else {
        return json_resp(400, json!({"ok": false, "error": "bad_request"}));
    };
    let text = body.get("text").and_then(|v| v.as_str()).unwrap_or("");
    let session_id = body
        .get("sessionId")
        .and_then(|v| v.as_str())
        .unwrap_or("web-anon");
    let authenticated = body
        .get("authenticated")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let privacy = if authenticated {
        PrivacyClass::WebAuthenticated
    } else {
        PrivacyClass::PublicMesh
    };
    let env = InboundEnvelope {
        transport: TransportKind::WebChat,
        privacy,
        sender: PeerAddress::WebSession(session_id.to_string()),
        message_id: None,
        text: text.to_string(),
        timestamp_ms: 0,
    };
    let reply = s.command_router.handle(&env).await;
    let (ok, kind) = match &reply {
        RouterReply::Ok(_) => (true, "ok"),
        RouterReply::Advisory(_) => (true, "advisory"),
        RouterReply::Refused(_) => (false, "refused"),
    };
    json_resp(
        200,
        json!({
            "ok": ok,
            "kind": kind,
            "reply": reply.text(),
        }),
    )
}

async fn ws_chat(ws: WebSocketUpgrade, State(s): State<Arc<AppState>>) -> Response {
    ws.on_upgrade(move |socket| handle_ws_socket(socket, s))
}

async fn handle_ws_socket(mut socket: WebSocket, state: Arc<AppState>) {
    while let Some(Ok(msg)) = socket.recv().await {
        if let Message::Text(text) = msg {
            let env = InboundEnvelope {
                transport: TransportKind::WebChat,
                privacy: PrivacyClass::WebAuthenticated,
                sender: PeerAddress::WebSession("ws-local".into()),
                message_id: None,
                text,
                timestamp_ms: 0,
            };
            let reply = state.command_router.handle(&env).await;
            let payload = json!({ "reply": reply.text() }).to_string();
            if socket.send(Message::Text(payload)).await.is_err() {
                break;
            }
        }
    }
}


async fn bitchat_sim_status(State(s): State<Arc<AppState>>) -> Response {
    let Ok(bus) = s.bitchat_sim.lock() else {
        return json_resp(500, json!({"ok": false, "error": "sim_lock_poisoned"}));
    };
    let mut peers: Vec<Value> = bus
        .peers
        .iter()
        .map(|(alias, mgr)| json!({"alias": alias, "peerIdHex": mgr.local_peer_id().to_hex()}))
        .collect();
    peers.sort_by(|a, b| a["alias"].as_str().cmp(&b["alias"].as_str()));
    json_resp(
        200,
        json!({
            "ok": true,
            "capability": "bitchat_ble_sim",
            "nodeId": s.node_id,
            "runtimePeerIdHex": bus.runtime.local_peer_id().to_hex(),
            "peers": peers,
            "messageCount": bus.message_count,
        }),
    )
}

async fn bitchat_sim_dm(State(s): State<Arc<AppState>>, req: Request) -> Response {
    let Some(body) = read_json(req).await else {
        return json_resp(400, json!({"ok": false, "error": "bad_request"}));
    };
    let alias = body.get("peerAlias").and_then(|v| v.as_str()).unwrap_or("guest-sim");
    let text = body.get("text").and_then(|v| v.as_str()).unwrap_or("");
    if text.trim().is_empty() {
        return json_resp(400, json!({"ok": false, "error": "missing_text"}));
    }
    let dm = {
        let Ok(mut bus) = s.bitchat_sim.lock() else {
            return json_resp(500, json!({"ok": false, "error": "sim_lock_poisoned"}));
        };
        match bus.send_dm(alias, text) {
            Ok(outcome) => outcome,
            Err(err) => return json_resp(400, json!({"ok": false, "error": err.to_string()})),
        }
    };
    let env = InboundEnvelope {
        transport: TransportKind::BitchatBle,
        privacy: PrivacyClass::NoiseXxDm,
        sender: PeerAddress::Bitchat(dm.peer_id),
        message_id: Some(dm.message_id),
        text: dm.plaintext,
        timestamp_ms: 0,
    };
    let reply = s.command_router.handle(&env).await;
    let (ok, kind) = match &reply {
        RouterReply::Ok(_) => (true, "ok"),
        RouterReply::Advisory(_) => (true, "advisory"),
        RouterReply::Refused(_) => (false, "refused"),
    };
    json_resp(
        200,
        json!({
            "ok": ok,
            "kind": kind,
            "reply": reply.text(),
            "peerAlias": alias,
            "peerIdHex": dm.peer_id.to_hex(),
            "packetBytes": dm.packet_bytes,
            "transport": "BitchatBle",
            "privacy": "NoiseXxDm",
        }),
    )
}

fn router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/v1/identity", get(identity))
        .route("/v1/instructions", get(instructions))
        .route("/v1/events", post(create_event))
        .route("/v1/checkin", post(checkin))
        .route("/v1/checkins", get(checkins))
        .route("/v1/chat/command", post(chat_command))
        .route("/ws/chat", get(ws_chat))
        .route("/v1/bitchat/sim/status", get(bitchat_sim_status))
        .route("/v1/bitchat/sim/dm", post(bitchat_sim_dm))
        .with_state(state)
}

pub async fn spawn_runtime(cfg: RuntimeConfig) -> anyhow::Result<SpawnedRuntime> {
    if cfg.host != "127.0.0.1" && cfg.host != "::1" && !cfg.allow_non_loopback {
        anyhow::bail!("runtime_bind_not_loopback");
    }
    let node_id = cfg.identity.node_id();
    let store = match cfg.store {
        Some(s) => s,
        None => Arc::new(Mutex::new(OfflineStore::open_in_memory()?)),
    };
    let command_router = Arc::new(CommandRouter::new(store, cfg.sidecar));
    let bitchat_sim = Arc::new(Mutex::new(BitchatSimBus::new()?));
    let state = Arc::new(AppState {
        node_id: node_id.clone(),
        events: Arc::new(Mutex::new(Vec::new())),
        checkins: Arc::new(Mutex::new(Vec::new())),
        command_router,
        bitchat_sim,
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
