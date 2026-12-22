use sezs_event_runtime::{
    canonical_checkin, spawn_runtime, NodeIdentity, RuntimeConfig, CHECKIN_CONTEXT, SIGNATURE_LEN,
};
use std::os::unix::fs::PermissionsExt;

fn pk() -> [u8; 40] {
    [0xab; 40]
}

#[tokio::test(flavor = "multi_thread")]
async fn native_app_reaches_the_runtime_on_loopback_and_chain_stays_blocked() {
    let identity = NodeIdentity::generate();
    let expected = identity.node_id();
    let server = spawn_runtime(RuntimeConfig::loopback(0, identity))
        .await
        .expect("bind");
    assert!(server.local.ip().is_loopback());
    assert_eq!(server.node_id, expected);
    let base = format!("http://{}", server.local);
    let client = reqwest::Client::new();

    let health = client
        .get(format!("{base}/health"))
        .send()
        .await
        .unwrap()
        .json::<serde_json::Value>()
        .await
        .unwrap();
    assert_eq!(health["service"], "sezs-event-runtime");
    assert_eq!(health["nodeId"], expected);
    assert_eq!(health["chain"], "blocked");

    let ident = client
        .get(format!("{base}/v1/identity"))
        .send()
        .await
        .unwrap()
        .json::<serde_json::Value>()
        .await
        .unwrap();
    assert_eq!(ident["nodeId"], expected);
    assert_eq!(ident["wideArea"], "not-started");

    let instructions = client
        .get(format!("{base}/v1/instructions"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(instructions.contains("127.0.0.1"));
    assert!(instructions.contains("FROST"));
    assert!(instructions.contains("SEZS-USHER-CHECKIN-V1"));

    let event = client
        .post(format!("{base}/v1/events"))
        .json(&serde_json::json!({"id": "e2e-night"}))
        .send()
        .await
        .unwrap()
        .json::<serde_json::Value>()
        .await
        .unwrap();
    assert_eq!(event["ok"], true);
    assert_eq!(event["prepay"], "blocked");

    let text = canonical_checkin("e2e-night", &pk(), "ticket-1", 0).unwrap();
    let body = serde_json::json!({
        "message": text,
        "publicKeyHex": "ab".repeat(40),
        "signatureHex": "cd".repeat(SIGNATURE_LEN),
    });
    let accepted = client
        .post(format!("{base}/v1/checkin"))
        .json(&body)
        .send()
        .await
        .unwrap()
        .json::<serde_json::Value>()
        .await
        .unwrap();
    assert_eq!(accepted["ok"], true, "{accepted}");
    assert_eq!(
        accepted["framedBytes"],
        text.len() + 1 + CHECKIN_CONTEXT.len()
    );
    assert_eq!(accepted["chain"], "blocked");

    let spend = client
        .post(format!("{base}/v1/checkin"))
        .json(&serde_json::json!({
            "message": text,
            "publicKeyHex": "ab".repeat(40),
            "signatureHex": "cd".repeat(SIGNATURE_LEN),
            "context": "ZCASH/PQ/OUT/test\u{0000}\u{0001}",
        }))
        .send()
        .await
        .unwrap()
        .json::<serde_json::Value>()
        .await
        .unwrap();
    assert_eq!(spend["ok"], false);
    assert_eq!(spend["error"], "context");

    let listed = client
        .get(format!("{base}/v1/checkins"))
        .send()
        .await
        .unwrap()
        .json::<serde_json::Value>()
        .await
        .unwrap();
    assert_eq!(listed["checkins"][0]["event"], "e2e-night");
    assert_eq!(listed["checkins"].as_array().unwrap().len(), 1);
}

#[test]
fn identity_file_is_owner_read_write_and_the_node_id_is_stable() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("node.seed");
    let first = NodeIdentity::load_or_create(&path).unwrap();
    let again = NodeIdentity::load_or_create(&path).unwrap();
    assert_eq!(first.node_id(), again.node_id());
    assert_eq!(first.node_id().len(), 64);
    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    let bytes = std::fs::read(&path).unwrap();
    assert_eq!(bytes.len(), 32);
}

#[tokio::test(flavor = "multi_thread")]
async fn bitchat_virtual_ble_sim_runs_real_noise_xx_handshake_and_private_commands() {
    let identity = NodeIdentity::generate();
    let server = spawn_runtime(RuntimeConfig::loopback(0, identity))
        .await
        .expect("bind");
    let base = format!("http://{}", server.local);
    let client = reqwest::Client::new();

    let status = client
        .get(format!("{base}/v1/bitchat/sim/status"))
        .send()
        .await
        .unwrap()
        .json::<serde_json::Value>()
        .await
        .unwrap();
    assert_eq!(status["ok"], true);
    assert_eq!(status["capability"], "bitchat_ble_sim");
    assert_eq!(status["messageCount"], 0);

    // Private command over virtual Noise XX DM succeeds (would be refused on PublicMesh).
    let dm = client
        .post(format!("{base}/v1/bitchat/sim/dm"))
        .json(&serde_json::json!({
            "peerAlias": "guest-alice",
            "text": "ticket buy sezs-night"
        }))
        .send()
        .await
        .unwrap()
        .json::<serde_json::Value>()
        .await
        .unwrap();
    assert_eq!(dm["ok"], true, "{dm}");
    assert_eq!(dm["privacy"], "NoiseXxDm");
    assert_eq!(dm["transport"], "BitchatBle");
    assert!(dm["packetBytes"].as_u64().unwrap_or(0) >= 256);

    let after = client
        .get(format!("{base}/v1/bitchat/sim/status"))
        .send()
        .await
        .unwrap()
        .json::<serde_json::Value>()
        .await
        .unwrap();
    assert_eq!(after["messageCount"], 1);
    assert_eq!(after["peers"].as_array().map(|a| a.len()), Some(1));
}
