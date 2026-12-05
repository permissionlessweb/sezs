//! Shared helpers for tests that need a real signed-in session: a mock LCD
//! serving the event contract `roles {}` view, a one-bind app wired to it,
//! and an ADR-036 login that returns the issued `sezs_session` cookie.
#![allow(dead_code)]

use sezs_server::payroll::PayrollService;
use sezs_server::session::adr036::{new_admin, sign_adr036};
use sezs_server::session::roles::MainnetRoleReader;
use sezs_server::session::service::{SessionService, SessionServiceConfig};
use sezs_server::ticketing::v2::{TicketV2, DEFAULT_EVENT};
use sezs_server::{spawn_sezs_http, SezsApp, SpawnedSezs};
use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::sync::Arc;
use tempfile::TempDir;

pub const ORIGIN: &str = "https://permissionless.money";
pub const EVENT_A: &str = "terp1qf4plkes8hmtpdjp06qmggdd69z067gt2jz6ffgymunxmwcj5p6s60vkyz";
pub const EVENT_B: &str = "terp1tz0setr8vkh9udp8xyxgpqc89ns27k4d0jx2h942hr0ax63yjhmqx7ajem";

/// Per-contract `roles {}` answer; `None` makes the LCD answer 500.
pub type RolesTable = HashMap<String, Option<serde_json::Value>>;

pub struct MockLcd {
    pub url: String,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
}

impl Drop for MockLcd {
    fn drop(&mut self) {
        if let Some(tx) = self.stop.take() {
            let _ = tx.send(());
        }
    }
}

pub async fn start_mock_lcd(table: RolesTable) -> MockLcd {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr: SocketAddr = listener.local_addr().unwrap();
    let (tx, mut rx) = tokio::sync::oneshot::channel::<()>();
    let table = Arc::new(table);
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut rx => break,
                acc = listener.accept() => {
                    let Ok((mut stream, _)) = acc else { continue };
                    let table = table.clone();
                    tokio::spawn(async move {
                        let mut buf = vec![0u8; 8192];
                        let n = stream.read(&mut buf).await.unwrap_or(0);
                        let req = String::from_utf8_lossy(&buf[..n]);
                        let path = req.lines().next().unwrap_or("").split_whitespace().nth(1).unwrap_or("").to_string();
                        let re = regex::Regex::new(r"/contract/(terp1[a-z0-9]+)/smart/").unwrap();
                        let contract = re.captures(&path).and_then(|c| c.get(1).map(|m| m.as_str().to_string()));
                        let (code, body) = match contract.and_then(|c| table.get(&c).cloned()) {
                            Some(Some(data)) => (200, serde_json::json!({"data": data}).to_string()),
                            Some(None) => (500, serde_json::json!({"code": 13, "message": "lcd down"}).to_string()),
                            None => (404, serde_json::json!({"code": 5, "message": "not found"}).to_string()),
                        };
                        let resp = format!(
                            "HTTP/1.1 {code} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = stream.write_all(resp.as_bytes()).await;
                    });
                }
            }
        }
    });
    MockLcd {
        url: format!("http://127.0.0.1:{}", addr.port()),
        stop: Some(tx),
    }
}

pub fn roles(coordinators: &[&str], ushers: &[&str]) -> Option<serde_json::Value> {
    Some(serde_json::json!({
        "curators": [],
        "coordinators": coordinators,
        "ushers": ushers,
    }))
}

/// One-bind app whose sessions resolve roles live from `lcd` for `contracts`.
pub fn live_role_app(dir: &TempDir, lcd: &str, contracts: &[&str]) -> SezsApp {
    let mut origins = HashSet::new();
    origins.insert(ORIGIN.to_string());
    let session = SessionService::new(SessionServiceConfig {
        allowed_origins: origins,
        rp_id: "permissionless.money".into(),
        role_reader: Some(MainnetRoleReader::new(
            lcd.to_string(),
            contracts.iter().map(|c| c.to_string()).collect(),
        )),
        db_path: dir.path().join("s.sqlite").to_string_lossy().into(),
        state_dir: Some(dir.path().to_path_buf()),
        session_secret: Some(vec![9u8; 32]),
        session_secret_file: None,
        cookie_name: "sezs_session".into(),
        cookie_path: "/".into(),
        secure_cookie: Some(false),
        trust_proxy: false,
    })
    .expect("session");
    let tickets = TicketV2::new(DEFAULT_EVENT, Some(dir.path().to_path_buf()));
    SezsApp::new_for_tests(session, tickets).with_watcher_token(WATCHER_TOKEN)
}

/// Bearer token the test apps accept on the payment watcher channel.
pub const WATCHER_TOKEN: &str = "test-watcher-token-0123456789abcdef";

pub async fn spawn_with_payroll(app: SezsApp, payroll: PayrollService) -> SpawnedSezs {
    spawn_sezs_http("127.0.0.1", 0, app.with_payroll(payroll))
        .await
        .expect("bind")
}

pub fn csrf_headers() -> reqwest::header::HeaderMap {
    let mut h = reqwest::header::HeaderMap::new();
    h.insert("content-type", "application/json".parse().unwrap());
    h.insert("origin", ORIGIN.parse().unwrap());
    h.insert("x-sezs-frost", "1".parse().unwrap());
    h
}

/// A fresh terp-bech32 key pair: (secret, address).
pub fn wallet() -> (Vec<u8>, String) {
    let (secret, address, _) = new_admin().unwrap();
    (secret.to_vec(), address)
}

/// Sign in with ADR-036 through `/sezs/session/{challenge,verify}`; returns
/// the verify body and the `sezs_session=…` cookie pair to replay.
pub async fn adr036_login(
    client: &reqwest::Client,
    base: &str,
    secret: &[u8],
    address: &str,
) -> (serde_json::Value, Option<String>) {
    let ch: serde_json::Value = client
        .post(format!("{base}/sezs/session/challenge"))
        .headers(csrf_headers())
        .json(&serde_json::json!({"origin": ORIGIN, "kind": "adr036", "artist_id": address}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(ch["ok"], true, "{ch}");
    let msg = ch["message"].as_str().unwrap().as_bytes().to_vec();
    let (pub_key, signature) = sign_adr036(address, &msg, secret).unwrap();
    let res = client
        .post(format!("{base}/sezs/session/verify"))
        .headers(csrf_headers())
        .json(&serde_json::json!({
            "origin": ORIGIN,
            "nonce": ch["nonce"],
            "ts": ch["ts"],
            "method": "adr036",
            "artist_id": address,
            "pub_key": {"type": "tendermint/PubKeySecp256k1", "value": pub_key},
            "signature": signature,
        }))
        .send()
        .await
        .unwrap();
    let cookie = res
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find(|v| v.starts_with("sezs_session="))
        .and_then(|v| v.split(';').next())
        .filter(|v| v.len() > "sezs_session=".len())
        .map(|v| v.to_string());
    let body: serde_json::Value = res.json().await.unwrap();
    (body, cookie)
}
