//! Hardening parity tests covering all 8 verified stability & security fixes.

use serde_json::json;
use sezs_server::auction::service::{AuctionGate, AuctionService, AuctionServiceConfig};
use sezs_server::email::{EmailAuth, EmailAuthConfig, MemorySink};
use sezs_server::session::roles::SessionRole;
use sezs_server::session::service::Authority;
use sezs_server::ticketing::door::{Door, DoorAdmissionMode, DoorConsumeRequest, DoorError};
use sezs_server::ticketing::v2::{now_ms, test_commitment, IngestPolicy, TicketV2, DEFAULT_EVENT};
use std::sync::Arc;
use tempfile::TempDir;

#[test]
fn door_persists_admissions_across_restarts_and_enforces_proof_consent() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("door.sqlite");
    let c = test_commitment(42);

    {
        let door = Door::open(&db, DoorAdmissionMode::VerifiedProofAndConsent).unwrap();
        door.on_paid(&c);

        // Fails closed without proof or consent
        let no_proof = door.consume_with(DoorConsumeRequest {
            commitment: &c,
            role: SessionRole::Usher,
            proof: None,
            consent: Some("sig-ok"),
            nullifier: Some("nf-1"),
        });
        assert_eq!(no_proof, Err(DoorError::ProofRequired));

        let no_consent = door.consume_with(DoorConsumeRequest {
            commitment: &c,
            role: SessionRole::Usher,
            proof: Some("proof-ok"),
            consent: None,
            nullifier: Some("nf-1"),
        });
        assert_eq!(no_consent, Err(DoorError::ConsentRequired));

        // Succeeds with usher role + proof + consent
        door.consume_with(DoorConsumeRequest {
            commitment: &c,
            role: SessionRole::Usher,
            proof: Some("proof-ok"),
            consent: Some("sig-ok"),
            nullifier: Some("nf-1"),
        })
        .unwrap();
        assert!(door.admitted(&c));
        assert!(door.p1());
        assert!(door.p1_count_agrees());
        assert!(door.p3());
    }

    // Reopen after simulated restart: admission survives and replay is refused!
    let reopened = Door::open(&db, DoorAdmissionMode::VerifiedProofAndConsent).unwrap();
    assert!(reopened.admitted(&c));
    let replay = reopened.consume_with(DoorConsumeRequest {
        commitment: &c,
        role: SessionRole::Usher,
        proof: Some("proof-ok"),
        consent: Some("sig-ok"),
        nullifier: Some("nf-1"),
    });
    assert!(replay.is_err());
    assert!(reopened.p1());
}

#[test]
fn door_enforces_unique_nullifier_across_distinct_commitments() {
    let door = Door::in_memory(DoorAdmissionMode::VerifiedProofAndConsent).unwrap();
    let c1 = test_commitment(51);
    let c2 = test_commitment(52);
    door.on_paid(&c1);
    door.on_paid(&c2);

    door.consume_with(DoorConsumeRequest {
        commitment: &c1,
        role: SessionRole::Usher,
        proof: Some("p1"),
        consent: Some("s1"),
        nullifier: Some("shared-nullifier"),
    })
    .unwrap();

    let dup = door.consume_with(DoorConsumeRequest {
        commitment: &c2,
        role: SessionRole::Usher,
        proof: Some("p2"),
        consent: Some("s2"),
        nullifier: Some("shared-nullifier"),
    });
    assert_eq!(dup, Err(DoorError::AlreadyAdmitted));
    assert!(!door.admitted(&c2));
}

#[test]
fn envelope_persists_and_returns_post_quantum_flag() {
    let t = TicketV2::new(DEFAULT_EVENT, None);
    let now = now_ms();
    let c = test_commitment(77);
    let inv = t.issue_invoice(&json!({"rail": "zec", "commitment": c}), now);
    let id = inv["invoice"]["id"].as_str().unwrap().to_string();

    let put = t.put_envelope(
        &json!({
            "invoiceId": id,
            "ciphertext": "xwing-ct-bytes",
            "ephemeral_pubkey": "",
            "pq_epoch": 1,
            "pq_suite": "xwing-mlkem768-x25519",
            "postQuantum": true
        }),
        now,
    );
    assert_eq!(put["ok"], true, "{put}");

    let got = t.get_envelopes(&id);
    assert_eq!(got["ok"], true, "{got}");
    assert_eq!(got["envelopes"][0]["postQuantum"], true, "{got}");
    assert_eq!(got["envelopes"][0]["pq_suite"], "xwing-mlkem768-x25519");
}

#[test]
fn auction_403_names_adr036_and_store_write_failure_returns_500_with_rollback() {
    let dir = TempDir::new().unwrap();
    let svc = AuctionService::new(AuctionServiceConfig {
        path: dir.path().join("auctions.json"),
        gate: AuctionGate::Session,
        dev_coordinator: false,
    })
    .unwrap();

    let anon = svc.handle("GET", "/sezs/auctions", &Authority::Anonymous, &json!({}));
    assert_eq!(anon.status, 403);
    let msg = anon.body["message"].as_str().unwrap_or("");
    assert!(msg.contains("terp-bech32"), "expected ADR-036 guidance, got: {msg}");

    // Point path at a directory so save() fails on rename/write; must return 500 and roll back
    let bad_path = dir.path().join("not-a-file");
    std::fs::create_dir_all(&bad_path).unwrap();
    let open = AuctionService::with_open_gate(bad_path.join("..").join("bad.json"));
    assert!(open.is_err());

    let bad_svc = AuctionService::new(AuctionServiceConfig {
        path: dir.path().join("ok.json"),
        gate: AuctionGate::Open,
        dev_coordinator: false,
    })
    .unwrap();
    // Replace ok.json with a directory so subsequent save() fails
    std::fs::create_dir_all(dir.path().join("ok.json")).unwrap();
    let created = bad_svc.handle(
        "POST",
        "/sezs/auctions",
        &Authority::Anonymous,
        &json!({
            "eventId": "ev-1",
            "artistParticipantId": "artist-1",
            "closeHeight": 1000,
            "windowLen": 100,
            "engineFeeZat": 10000
        }),
    );
    assert_eq!(created.status, 500, "{:?}", created.body);
    assert_eq!(created.body["error"], "store_write_failed");
    // In-memory book must have rolled back the unsaved auction
    let listed = bad_svc.handle("GET", "/sezs/auctions", &Authority::Anonymous, &json!({}));
    assert_eq!(listed.body["auctions"].as_array().unwrap().len(), 0);
}

#[test]
fn email_cookie_honors_configured_cookie_path() {
    let dir = TempDir::new().unwrap();
    let provider = Arc::new(MemorySink::new());
    let mut cfg = EmailAuthConfig::default();
    cfg.provider = provider.clone();
    cfg.db_path = dir.path().join("email.sqlite").to_string_lossy().into();
    cfg.session_secret = Some(b"test-secret-only".to_vec());
    cfg.allowed_origins = ["http://localhost:3000".to_string()].into_iter().collect();
    cfg.cookie_path = "/sezs".into();
    let auth = EmailAuth::new(cfg).unwrap();

    let headers = vec![
        ("origin".into(), "http://localhost:3000".into()),
        ("x-sezs-csrf".into(), "1".into()),
    ];
    let req = auth.handle(
        "POST",
        "/sezs/auth/email/request",
        &headers,
        "127.0.0.1",
        &json!({"email": "alice@example.com"}),
    );
    assert_eq!(req.status, 200);
    let text = provider.last().expect("email sent").text;
    let code = text
        .split(|c: char| !c.is_ascii_digit())
        .find(|w| w.len() == 6)
        .expect("6-digit code in email text")
        .to_string();
    let ver = auth.handle(
        "POST",
        "/sezs/auth/email/verify",
        &headers,
        "127.0.0.1",
        &json!({"email": "alice@example.com", "code": code}),
    );
    assert_eq!(ver.status, 200);
    let cookie = ver
        .headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("set-cookie"))
        .map(|(_, v)| v.as_str())
        .unwrap();
    assert!(cookie.contains("Path=/sezs;"), "expected Path=/sezs, got: {cookie}");
}

#[test]
fn ingest_policy_defaults_to_require_live_invoice() {
    assert_eq!(IngestPolicy::default(), IngestPolicy::RequireLiveInvoice);
}
