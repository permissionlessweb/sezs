//! Chicago and Baltimore on one server: separate trees, one API, one watcher.

mod common;

use common::*;
use serde_json::{json, Value};
use sezs_server::ticketing::payments::{PaymentPolicy, PriceOracle};
use sezs_server::ticketing::{test_commitment, TicketSet, TicketV2};
use sezs_server::{spawn_sezs_http, SezsApp};
use sezs_server::session::service::{SessionService, SessionServiceConfig};
use std::collections::HashSet;
use std::sync::Arc;
use tempfile::TempDir;

const U1: &str = "u1qqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqq";
const TX: &str = "cc33cc33cc33cc33cc33cc33cc33cc33cc33cc33cc33cc33cc33cc33cc33cc33";

fn set(dir: &TempDir) -> TicketSet {
    let policy = Arc::new(PaymentPolicy::production(U1, PriceOracle::fixed(4000)).unwrap());
    let ev = |id: &str| {
        let d = dir.path().join("events").join(id);
        std::fs::create_dir_all(&d).unwrap();
        TicketV2::with_policy(id, Some(d), policy.clone())
    };
    TicketSet::new(vec![ev("sezs-chicago"), ev("sezs-baltimore")]).unwrap()
}

fn app(dir: &TempDir) -> SezsApp {
    let session = SessionService::new(SessionServiceConfig {
        allowed_origins: HashSet::new(),
        rp_id: String::new(),
        role_reader: None,
        db_path: dir.path().join("s.sqlite").to_string_lossy().into(),
        state_dir: Some(dir.path().to_path_buf()),
        session_secret: Some(vec![7u8; 32]),
        session_secret_file: None,
        cookie_name: "sezs_session".into(),
        cookie_path: "/".into(),
        secure_cookie: Some(false),
        trust_proxy: false,
    })
    .expect("session");
    SezsApp::new_for_tests_events(session, set(dir)).with_watcher_token(WATCHER_TOKEN)
}

async fn post(client: &reqwest::Client, url: String, body: Value, auth: bool) -> (u16, Value) {
    let mut r = client.post(url).json(&body);
    if auth {
        r = r.header("authorization", format!("Bearer {WATCHER_TOKEN}"));
    }
    let res = r.send().await.unwrap();
    (res.status().as_u16(), res.json().await.unwrap_or(Value::Null))
}

#[test]
fn duplicate_or_bad_event_ids_are_refused() {
    let p = Arc::new(PaymentPolicy::lab());
    let a = TicketV2::with_policy("sezs-chicago", None, p.clone());
    let b = TicketV2::with_policy("sezs-chicago", None, p.clone());
    assert!(TicketSet::new(vec![a, b]).is_err());
    assert!(TicketSet::new(vec![TicketV2::with_policy("Bad Id", None, p)]).is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn two_cities_one_api_separate_trees() {
    let dir = TempDir::new().unwrap();
    let server = spawn_sezs_http("127.0.0.1", 0, app(&dir)).await.unwrap();
    let base = format!("http://{}", server.local);
    let client = reqwest::Client::new();
    let (chi, bal) = (test_commitment(31), test_commitment(32));

    let (s, v) = post(&client, format!("{base}/sezs/v2/invoice"), json!({"rail": "zec", "commitment": chi}), false).await;
    assert_eq!((s, v["error"].as_str()), (400, Some("event_required")), "{v}");
    let (s, v) = post(&client, format!("{base}/sezs/v2/invoice"), json!({"rail": "zec", "commitment": chi, "eventId": "sezs-philly"}), false).await;
    assert_eq!((s, v["error"].as_str()), (400, Some("wrong_event")));
    let (s, v) = post(&client, format!("{base}/sezs/v2/invoice"), json!({"rail": "zec", "commitment": chi, "eventId": "sezs-chicago"}), false).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["invoice"]["eventId"], "sezs-chicago");
    let (s, _) = post(&client, format!("{base}/sezs/v2/invoice"), json!({"rail": "zec", "commitment": bal, "eventId": "sezs-baltimore"}), false).await;
    assert_eq!(s, 200);

    // The watcher pays the Chicago ticket; only Chicago's tree grows.
    let (s, v) = post(&client, format!("{base}/sezs/v2/paid"), json!({"commitment": chi, "txid": TX, "amountZat": 50_000_000u64, "height": 5}), true).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["paid"], true);
    let leaves = |ev: &'static str| {
        let client = client.clone();
        let base = base.clone();
        async move {
            client.get(format!("{base}/sezs/v2/leaves?eventId={ev}")).send().await.unwrap().json::<Value>().await.unwrap()
        }
    };
    let c = leaves("sezs-chicago").await;
    let b = leaves("sezs-baltimore").await;
    assert_eq!(c["leafCount"], 1, "{c}");
    assert_eq!(b["leafCount"], 0, "{b}");
    assert_eq!(c["events"], json!(["sezs-chicago", "sezs-baltimore"]));
    assert_ne!(c["root"], b["root"]);

    let st: Value = client.get(format!("{base}/sezs/v2/paid?commitment={bal}")).send().await.unwrap().json().await.unwrap();
    assert_eq!(st["status"], "pending");
    let cfg: Value = client.get(format!("{base}/sezs/v2/door/config")).send().await.unwrap().json().await.unwrap();
    assert_eq!(cfg["payments"]["network"], "mainnet");
    assert_eq!(cfg["payments"]["rails"], json!(["zec"]));
    assert_eq!(cfg["payments"]["pricing"]["doorCents"], 4000);
    assert_eq!(cfg["payments"]["pricing"]["doorZecWalletRebateCents"], 1000);
    assert!(!cfg.to_string().contains("u1qq"));
    server.close().await;

    // State is per event and survives a restart.
    assert!(dir.path().join("events/sezs-chicago").exists());
    let again = set(&dir);
    assert_eq!(again.by_event("sezs-chicago").unwrap().snapshot_leaves().len(), 1);
    assert_eq!(again.by_event("sezs-baltimore").unwrap().snapshot_leaves().len(), 0);
}
