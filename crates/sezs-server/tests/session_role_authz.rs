//! Coordinator and door authority come from the signed-in session, never from
//! a client header. Mirrors the removed Node desk (`requireCoordinator` →
//! `resolveLiveRole` on the session's address against the event contract).

mod common;

use common::*;
use serde_json::{json, Value};
use sezs_server::payroll::{PayrollService, PayrollServiceConfig};
use sezs_server::ticketing::v2::test_commitment;
use tempfile::TempDir;

const ZEC: &str = "u1testzecaddrxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx";
const TADDR: &str = "tmtesttransparentaddr000000000001";
const UM: &str = "penumbra1qurswpc8qurswpc8qurswpc8qurswpc8qurswpc8qurswpc8qursceg62w";

/// Every Admin › Participants call the web client makes, with a body that
/// would succeed for a coordinator.
fn gated_routes() -> Vec<(&'static str, &'static str, Value)> {
    vec![
        ("GET", "/sezs/payroll/state", json!({})),
        (
            "POST",
            "/sezs/payroll/invites",
            json!({"role": "artist", "label": "x"}),
        ),
        (
            "POST",
            "/sezs/payroll/amounts",
            json!({"roleAmounts": {"artist": "1"}}),
        ),
        ("POST", "/sezs/payroll/batches", json!({"note": "n"})),
        (
            "POST",
            "/sezs/payroll/batches/frost",
            json!({"batchId": "b"}),
        ),
        (
            "POST",
            "/sezs/payroll/batches/execute",
            json!({"batchId": "b"}),
        ),
    ]
}

fn session_payroll(dir: &TempDir) -> PayrollService {
    PayrollService::new(PayrollServiceConfig {
        path: dir.path().join("payroll.json"),
        ..PayrollServiceConfig::default()
    })
    .unwrap()
}

async fn call(
    client: &reqwest::Client,
    base: &str,
    method: &str,
    path: &str,
    body: &Value,
    cookie: Option<&str>,
    role_header: Option<&str>,
) -> (u16, Value) {
    let url = format!("{base}{path}");
    let mut req = if method == "GET" {
        client.get(url)
    } else {
        client.post(url).json(body)
    };
    if let Some(c) = cookie {
        req = req.header("cookie", c);
    }
    if let Some(r) = role_header {
        req = req.header("x-sezs-role", r);
    }
    let res = req.send().await.unwrap();
    let status = res.status().as_u16();
    let text = res.text().await.unwrap_or_default();
    let body = serde_json::from_str::<Value>(&text)
        .unwrap_or_else(|_| json!({"_unparsed": text}));
    (status, body)
}

#[tokio::test(flavor = "multi_thread")]
async fn coordinator_session_runs_the_participants_flow() {
    let (coord_secret, coord) = wallet();
    let lcd = start_mock_lcd([(EVENT_A.to_string(), roles(&[&coord], &[]))].into()).await;
    let dir = TempDir::new().unwrap();
    let server = spawn_with_payroll(
        live_role_app(&dir, &lcd.url, &[EVENT_A]),
        session_payroll(&dir),
    )
    .await;
    let base = format!("http://{}", server.local);
    let client = reqwest::Client::new();

    let (vf, cookie) = adr036_login(&client, &base, &coord_secret, &coord).await;
    assert_eq!(vf["ok"], true, "{vf}");
    assert_eq!(vf["role"], "coordinator");
    let cookie = cookie.expect("session cookie");
    let c = Some(cookie.as_str());

    let me: Value = client
        .get(format!("{base}/sezs/session/me"))
        .header("cookie", &cookie)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(me["role"], "coordinator", "{me}");
    assert_eq!(me["source"], "event_roles");

    let (s, st) = call(
        &client,
        &base,
        "GET",
        "/sezs/payroll/state",
        &json!({}),
        c,
        None,
    )
    .await;
    assert_eq!(s, 200, "{st}");
    assert_eq!(st["ok"], true);

    let (s, iv) = call(
        &client,
        &base,
        "POST",
        "/sezs/payroll/invites",
        &json!({"role": "artist", "label": "set"}),
        c,
        None,
    )
    .await;
    assert_eq!(s, 200, "{iv}");
    let key = iv["key"].as_str().unwrap().to_string();

    // Registration stays public: the invite key is the credential.
    let (s, rv) = call(
        &client,
        &base,
        "POST",
        "/sezs/payroll/register",
        &json!({"registrationKey": key, "displayName": "Asha", "zec": ZEC, "zecTransparent": TADDR, "um": UM}),
        None,
        None,
    )
    .await;
    assert_eq!(s, 200, "{rv}");
    assert_eq!(rv["ok"], true, "{rv}");
    let pid = rv["participant"]["id"].as_str().unwrap().to_string();

    let (_, av) = call(
        &client,
        &base,
        "POST",
        "/sezs/payroll/amounts",
        &json!({"roleAmounts": {"artist": "12"}, "amounts": [{"id": pid, "amount": "12"}]}),
        c,
        None,
    )
    .await;
    assert_eq!(av["ok"], true, "{av}");
    let (_, bv) = call(
        &client,
        &base,
        "POST",
        "/sezs/payroll/batches",
        &json!({"note": "one"}),
        c,
        None,
    )
    .await;
    assert_eq!(bv["ok"], true, "{bv}");
    let batch_id = bv["batch"]["id"].as_str().unwrap().to_string();
    let (_, fv) = call(
        &client,
        &base,
        "POST",
        "/sezs/payroll/batches/frost",
        &json!({"batchId": batch_id}),
        c,
        None,
    )
    .await;
    assert_eq!(fv["ok"], true, "{fv}");
    assert_eq!(fv["batch"]["status"], "signed");
    let (_, dv) = call(
        &client,
        &base,
        "POST",
        "/sezs/payroll/batches/execute",
        &json!({
            "batchId": batch_id,
            "payout": {"ok": true, "execution": {
                "kind": "local-chain",
                "frostGate": "approval-gated-treasury",
                "zec": [{"participantId": pid, "txid": "ab".repeat(32)}],
                "um": [{"participantId": pid, "txid": "cd".repeat(32)}]
            }}
        }),
        c,
        None,
    )
    .await;
    assert_eq!(dv["ok"], true, "{dv}");
    assert_eq!(dv["batch"]["status"], "executed");

    // Logging out revokes the session server-side; the old cookie is dead.
    let out = client
        .post(format!("{base}/sezs/session/logout"))
        .headers(csrf_headers())
        .header("cookie", &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(out.status(), 200);
    let (s, v) = call(
        &client,
        &base,
        "GET",
        "/sezs/payroll/state",
        &json!({}),
        c,
        Some("coordinator"),
    )
    .await;
    assert_eq!(s, 403);
    assert_eq!(v["error"], "not_member");

    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_role_header_never_grants_coordinator() {
    let (coord_secret, coord) = wallet();
    let (guest_secret, guest) = wallet();
    let lcd = start_mock_lcd([(EVENT_A.to_string(), roles(&[&coord], &[]))].into()).await;
    let dir = TempDir::new().unwrap();
    let server = spawn_with_payroll(
        live_role_app(&dir, &lcd.url, &[EVENT_A]),
        session_payroll(&dir),
    )
    .await;
    let base = format!("http://{}", server.local);
    let client = reqwest::Client::new();

    // No session at all, with every role a client might claim.
    for (m, p, b) in gated_routes() {
        for claim in [
            None,
            Some("coordinator"),
            Some("admin"),
            Some("frost_admin"),
        ] {
            let (s, v) = call(&client, &base, m, p, &b, None, claim).await;
            assert_eq!(s, 403, "{m} {p} {claim:?} {v}");
            assert_eq!(v["error"], "not_member", "{m} {p}");
        }
    }

    // A forged cookie value is not a session.
    let (s, v) = call(
        &client,
        &base,
        "GET",
        "/sezs/payroll/state",
        &json!({}),
        Some("sezs_session=forged.token.value"),
        Some("coordinator"),
    )
    .await;
    assert_eq!(s, 403);
    assert_eq!(v["error"], "not_member");

    // A real session for an address the event contract does not list.
    let (vf, cookie) = adr036_login(&client, &base, &guest_secret, &guest).await;
    assert_eq!(vf["ok"], true, "{vf}");
    assert_eq!(vf["role"], "guest");
    let cookie = cookie.expect("cookie");
    for (m, p, b) in gated_routes() {
        for claim in [None, Some("coordinator"), Some("admin")] {
            let (s, v) = call(&client, &base, m, p, &b, Some(&cookie), claim).await;
            assert_eq!(s, 403, "{m} {p} {claim:?} {v}");
            assert_eq!(v["error"], "not_coordinator", "{m} {p}");
        }
    }

    // The coordinator's own session still works with no header.
    let (_, ccookie) = adr036_login(&client, &base, &coord_secret, &coord).await;
    let (s, _) = call(
        &client,
        &base,
        "GET",
        "/sezs/payroll/state",
        &json!({}),
        ccookie.as_deref(),
        None,
    )
    .await;
    assert_eq!(s, 200);

    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn usher_session_is_refused_payroll_but_admits_at_the_door() {
    let (usher_secret, usher) = wallet();
    let (guest_secret, guest) = wallet();
    let lcd = start_mock_lcd([(EVENT_A.to_string(), roles(&[], &[&usher]))].into()).await;
    let dir = TempDir::new().unwrap();
    let server = spawn_with_payroll(
        live_role_app(&dir, &lcd.url, &[EVENT_A]),
        session_payroll(&dir),
    )
    .await;
    let base = format!("http://{}", server.local);
    let client = reqwest::Client::new();

    let (vf, ucookie) = adr036_login(&client, &base, &usher_secret, &usher).await;
    assert_eq!(vf["role"], "usher", "{vf}");
    let ucookie = ucookie.expect("cookie");
    let (s, v) = call(
        &client,
        &base,
        "GET",
        "/sezs/payroll/state",
        &json!({}),
        Some(&ucookie),
        Some("coordinator"),
    )
    .await;
    assert_eq!(s, 403);
    assert_eq!(v["error"], "usher_forbidden");

    // Make a paid ticket to admit.
    let c = test_commitment(21);
    let (_, iv) = call(
        &client,
        &base,
        "POST",
        "/sezs/v2/invoice",
        &json!({"rail": "zec", "commitment": c}),
        None,
        None,
    )
    .await;
    let cents = iv["invoice"]["amountCents"].as_i64().unwrap();
    let pv: Value = client
        .post(format!("{base}/sezs/v2/paid"))
        .header("authorization", format!("Bearer {WATCHER_TOKEN}"))
        .json(&json!({"commitment": c, "txid": "tx-door", "rail": "zec", "height": 1, "amountCents": cents}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(pv["ok"], true, "{pv}");

    // The header alone, or on a guest session, does not make an usher.
    let (s, _) = call(
        &client,
        &base,
        "POST",
        "/sezs/v2/door/consume",
        &json!({"commitment": c}),
        None,
        Some("usher"),
    )
    .await;
    assert_eq!(s, 403);
    let (_, gcookie) = adr036_login(&client, &base, &guest_secret, &guest).await;
    let (s, _) = call(
        &client,
        &base,
        "POST",
        "/sezs/v2/door/consume",
        &json!({"commitment": c}),
        gcookie.as_deref(),
        Some("usher"),
    )
    .await;
    assert_eq!(s, 403);

    let (s, av) = call(
        &client,
        &base,
        "POST",
        "/sezs/v2/door/consume",
        &json!({"commitment": c}),
        Some(&ucookie),
        None,
    )
    .await;
    assert_eq!(s, 200, "{av}");
    assert_eq!(av["admitted"], true);
    assert_eq!(av["p1"], true);
    let (s, tv) = call(
        &client,
        &base,
        "POST",
        "/sezs/door/consume",
        &json!({"commitment": c}),
        Some(&ucookie),
        None,
    )
    .await;
    assert_eq!(s, 400, "{tv}");
    assert_eq!(tv["error"], "cannot_admit");

    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_role_lookup_fails_closed() {
    let (coord_secret, coord) = wallet();
    // Coordinator on A; B's LCD query errors. Login resolves on A first.
    let lcd = start_mock_lcd(
        [
            (EVENT_A.to_string(), roles(&[&coord], &[])),
            (EVENT_B.to_string(), None),
        ]
        .into(),
    )
    .await;
    let dir = TempDir::new().unwrap();
    let server = spawn_with_payroll(
        live_role_app(&dir, &lcd.url, &[EVENT_A, EVENT_B]),
        session_payroll(&dir),
    )
    .await;
    let base = format!("http://{}", server.local);
    let client = reqwest::Client::new();

    let (vf, cookie) = adr036_login(&client, &base, &coord_secret, &coord).await;
    assert_eq!(vf["role"], "coordinator", "{vf}");
    let cookie = cookie.expect("cookie");
    let path = format!("/sezs/payroll/state?contract={EVENT_B}");
    let (s, v) = call(
        &client,
        &base,
        "GET",
        &path,
        &json!({}),
        Some(&cookie),
        Some("coordinator"),
    )
    .await;
    assert_eq!(s, 503, "{v}");
    assert_eq!(v["error"], "role_query_failed");

    // An unknown contract is not a lookup: it resolves to guest.
    let path = "/sezs/payroll/state?contract=terp1qqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqq29z9u7";
    let (s, v) = call(&client, &base, "GET", path, &json!({}), Some(&cookie), None).await;
    assert_eq!(s, 403, "{v}");
    assert_eq!(v["error"], "not_coordinator");

    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn without_an_event_contract_every_session_is_a_guest() {
    let (secret, addr) = wallet();
    let lcd = start_mock_lcd([(EVENT_A.to_string(), roles(&[&addr], &[]))].into()).await;
    let dir = TempDir::new().unwrap();
    // Reader configured with no contracts: nothing to read a role from.
    let server =
        spawn_with_payroll(live_role_app(&dir, &lcd.url, &[]), session_payroll(&dir)).await;
    let base = format!("http://{}", server.local);
    let client = reqwest::Client::new();
    let (vf, cookie) = adr036_login(&client, &base, &secret, &addr).await;
    assert_eq!(vf["ok"], true, "{vf}");
    let (s, v) = call(
        &client,
        &base,
        "GET",
        "/sezs/payroll/state",
        &json!({}),
        cookie.as_deref(),
        Some("coordinator"),
    )
    .await;
    assert_eq!(s, 403);
    assert_eq!(v["error"], "not_coordinator");
    server.close().await;
}
