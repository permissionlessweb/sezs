//! Auction HTTP: the book moves, the chain spend does not.
use serde_json::json;
use sezs_server::auction::{AuctionService, GAS_PER_BID_TX};
use sezs_server::session::service::{SessionService, SessionServiceConfig};
use sezs_server::ticketing::v2::{TicketV2, DEFAULT_EVENT};
use sezs_server::{spawn_sezs_http, SezsApp};
use std::collections::HashSet;
use tempfile::TempDir;

fn session_app(dir: &TempDir) -> SezsApp {
    let session = SessionService::new(SessionServiceConfig {
        allowed_origins: HashSet::new(),
        rp_id: String::new(),
        role_reader: None,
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
    SezsApp::new_for_tests(session, tickets)
}

fn hex_byte(b: u8) -> String {
    hex::encode([b; 32])
}

#[tokio::test(flavor = "multi_thread")]
async fn http_authorizes_refund_and_payout_then_refuses_the_chain() {
    let dir = TempDir::new().unwrap();
    let auction = AuctionService::with_open_gate(dir.path().join("auctions.json")).unwrap();
    let server = spawn_sezs_http("127.0.0.1", 0, session_app(&dir).with_auction(auction))
        .await
        .expect("bind");
    let base = format!("http://{}", server.local);
    let client = reqwest::Client::new();

    let created_res = client
        .post(format!("{base}/sezs/auctions"))
        .json(&json!({"eventId": "event-1", "artistParticipantId": "prt-1", "closeHeight": 10}))
        .send()
        .await
        .unwrap();
    let created_status = created_res.status();
    let created_text = created_res.text().await.unwrap();
    assert!(
        created_status.is_success(),
        "create {created_status}: {created_text}"
    );
    let created: serde_json::Value = serde_json::from_str(&created_text).unwrap();
    assert_eq!(created["ok"], true, "{created}");
    let id = created["auction"]["id"].as_str().unwrap().to_string();
    assert_eq!(created["auction"]["custody"]["shares"], "not-stored");
    assert_eq!(created["auction"]["phase"]["kind"], "creating");

    let key = hex_byte(0x11);
    let armed_res = client
        .post(format!("{base}/sezs/auctions/{id}/artist-key"))
        .json(&json!({"artistKeyId": key}))
        .send()
        .await
        .unwrap();
    let armed_status = armed_res.status();
    let armed_text = armed_res.text().await.unwrap();
    assert!(armed_status.is_success(), "artist-key {armed_status}: {armed_text}");
    let armed: serde_json::Value = serde_json::from_str(&armed_text).unwrap();
    assert_eq!(armed["ok"], true, "{armed}");
    let again = client
        .post(format!("{base}/sezs/auctions/{id}/artist-key"))
        .json(&json!({"artistKeyId": hex_byte(0x22)}))
        .send()
        .await
        .unwrap()
        .json::<serde_json::Value>()
        .await
        .unwrap();
    assert_eq!(again["error"], "artist_key_once");

    let opened = client
        .post(format!("{base}/sezs/auctions/{id}/open"))
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json::<serde_json::Value>()
        .await
        .unwrap();
    assert_eq!(opened["auction"]["phase"]["kind"], "open", "{opened}");
    let inner_sess = opened["auction"]["inner"]["sessionId"].as_str().unwrap().to_string();

    let b1 = hex_byte(0xaa);
    let b2 = hex_byte(0xbb);
    let note = |txid: &str, tag: &str, zat: u64| {
        json!({"txid": txid, "memo": format!("sezsb1:{id}:{tag}"), "zat": zat, "height": 1})
    };
    for (tx, tag, zat) in [
        (hex_byte(1), b1.as_str(), 200_000u64),
        (hex_byte(2), b1.as_str(), 150_000u64),
        (hex_byte(3), b2.as_str(), 200_000u64),
    ] {
        let r = client
            .post(format!("{base}/sezs/auctions/{id}/note"))
            .json(&note(&tx, tag, zat))
            .send()
            .await
            .unwrap()
            .json::<serde_json::Value>()
            .await
            .unwrap();
        assert_eq!(r["ok"], true, "{r}");
    }
    let outers = opened_outers(
        &client
            .get(format!("{base}/sezs/auctions/{id}"))
            .send()
            .await
            .unwrap()
            .json::<serde_json::Value>()
            .await
            .unwrap(),
    );
    assert_eq!(outers.len(), 2);
    assert_ne!(outers[0]["sessionId"].as_str().unwrap(), inner_sess);
    assert_eq!(
        outers[0]["nestedPositionId"],
        opened["auction"]["inner"]["nestedPositionId"]
    );

    client
        .post(format!("{base}/sezs/auctions/{id}/tick"))
        .json(&json!({"height": 10}))
        .send()
        .await
        .unwrap();
    client
        .post(format!("{base}/sezs/auctions/{id}/close"))
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    let chosen = client
        .post(format!("{base}/sezs/auctions/{id}/choose"))
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json::<serde_json::Value>()
        .await
        .unwrap();
    assert_eq!(chosen["auction"]["phase"]["kind"], "winnerChosen", "{chosen}");
    assert_eq!(chosen["auction"]["phase"]["winner"], b1);

    client
        .post(format!("{base}/sezs/auctions/{id}/approve"))
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    let early = client
        .post(format!("{base}/sezs/auctions/{id}/pay"))
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json::<serde_json::Value>()
        .await
        .unwrap();
    assert_eq!(early["error"], "inner_required", "{early}");

    client
        .post(format!("{base}/sezs/auctions/{id}/inner-sign"))
        .json(&json!({"bidderTag": b1}))
        .send()
        .await
        .unwrap();
    let pay = client
        .post(format!("{base}/sezs/auctions/{id}/pay"))
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json::<serde_json::Value>()
        .await
        .unwrap();
    assert_eq!(pay["error"], "chain_unavailable", "{pay}");
    assert_eq!(pay["authorization"]["kind"], "artistPayment");
    assert_eq!(pay["authorization"]["amountZat"], 350_000);
    assert_eq!(pay["authorization"]["rail"], "shielded");
    assert_eq!(pay["auction"]["paidAmount"], 0);
    assert_eq!(pay["auction"]["phase"]["payout"], "transferApproved");

    let refund = client
        .post(format!("{base}/sezs/auctions/{id}/refund"))
        .json(&json!({"bidderTag": b2}))
        .send()
        .await
        .unwrap()
        .json::<serde_json::Value>()
        .await
        .unwrap();
    assert_eq!(refund["error"], "chain_unavailable", "{refund}");
    assert_eq!(refund["authorization"]["kind"], "refund");
    assert_eq!(refund["authorization"]["artistInner"], "idle");
    assert_eq!(
        refund["authorization"]["amountZat"],
        200_000 - GAS_PER_BID_TX
    );
    let pending = refund["auction"]["phase"]["refunds"]["pending"]
        .as_array()
        .unwrap();
    assert!(pending.iter().any(|v| v.as_str() == Some(b2.as_str())));
}

fn opened_outers(body: &serde_json::Value) -> Vec<serde_json::Value> {
    body["auction"]["outers"]
        .as_array()
        .unwrap()
        .clone()
}
