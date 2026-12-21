use axum::{routing::post, Json, Router};
use ed25519_dalek::SigningKey;
use rand::rngs::OsRng;
use serde_json::json;
use sezs_event_runtime::bitchat::{
    fragment_packet, pad_bucket, unpad_bucket, AnnouncePayload, BitchatError, BitchatPacket,
    FragmentReassembler, HandshakeOutcome, NoiseIdentity, NoisePayload, NoisePubKey,
    NoiseSessionManager, PacketType, PeerId, ReplayWindow, MAX_FRAGMENT_PAYLOAD,
    PADDING_BUCKET_BYTES,
};
use sezs_event_runtime::meshcore::{
    chunk_channel_text, drain_offline_queue, FrameDecoder, FrameMode, HostCommand, MeshCoreError,
    RadioFrame, TxtType, CMD_EXPORT_PRIVATE_KEY, MAX_CHANNEL_TEXT_CHARS, SERIAL_HOST_TO_RADIO,
};
use sezs_event_runtime::router::{
    parse_command, Command, CommandRouter, ParseOutcome, RouterReply, REFUSE_PRIVATE_ON_PUBLIC,
};
use sezs_event_runtime::sidecar::{
    is_loopback_url, redact_secrets, LlmSidecar, SidecarAdvice, SidecarConfig,
};
use sezs_event_runtime::store::{
    Nullifier, OfflineStore, Role, RoleAssignment, SignedEventSnapshot, StoreError,
};
use sezs_event_runtime::transport::{
    BitchatBleTransport, InboundEnvelope, MeshCoreTransport, OutboundEnvelope, PeerAddress,
    PrivacyClass, SimTransport, Transport, TransportKind,
};
use sezs_event_runtime::{spawn_runtime, NodeIdentity, RuntimeConfig};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

#[test]
fn bitchat_packet_announce_fragmentation_and_padding() {
    let noise_id = NoiseIdentity::generate().unwrap();
    let sign_key = SigningKey::generate(&mut OsRng);
    let announce = AnnouncePayload {
        nickname: "SEZs-Door".into(),
        noise_pub: noise_id.public_key(),
        signing_pub: sign_key.verifying_key().to_bytes(),
    };
    let pkt = BitchatPacket {
        msg_type: PacketType::Announce,
        ttl: 3,
        timestamp_ms: 1_700_000_000_000,
        sender_id: noise_id.peer_id(),
        recipient_id: None,
        payload: announce.encode().unwrap(),
        signature: None,
    };
    let wire = pkt.encode(Some(&sign_key)).unwrap();
    let decoded = BitchatPacket::decode(&wire).unwrap();
    let verified = AnnouncePayload::decode_and_verify(&decoded).unwrap();
    assert_eq!(verified.nickname, "SEZs-Door");
    assert_eq!(verified.noise_pub, noise_id.public_key());

    // Tampered sender_id must fail PeerIdentityMismatch
    let mut forged = decoded.clone();
    forged.sender_id = PeerId::from_bytes([0xde; 8]);
    assert!(matches!(
        AnnouncePayload::decode_and_verify(&forged),
        Err(BitchatError::PeerIdentityMismatch)
    ));

    // Low-order Curve25519 key rejected
    assert!(matches!(
        NoisePubKey::from_bytes([0u8; 32]),
        Err(BitchatError::InvalidNoisePubKey)
    ));

    // 256-byte bucket padding
    let padded = pad_bucket(b"hello world").unwrap();
    assert_eq!(padded.len(), PADDING_BUCKET_BYTES);
    assert_eq!(unpad_bucket(&padded).unwrap(), b"hello world");

    // Fragmentation <= 469 bytes and reassembly
    let big_wire = vec![0x5Au8; 1500];
    let frags = fragment_packet(
        [1, 2, 3, 4, 5, 6, 7, 8],
        noise_id.peer_id(),
        None,
        1000,
        &big_wire,
    )
    .unwrap();
    assert!(frags.len() >= 4);
    for f in &frags {
        assert!(f.payload.len() <= MAX_FRAGMENT_PAYLOAD);
    }
    let mut reassembler = FragmentReassembler::new();
    let mut out = None;
    for f in frags.iter().rev() {
        out = reassembler.ingest(f, 1005).unwrap();
    }
    assert_eq!(out.unwrap(), big_wire);
}

#[test]
fn bitchat_noise_xx_handshake_dm_roundtrip_and_replay_rejection() {
    let alice_id = NoiseIdentity::generate().unwrap();
    let bob_id = NoiseIdentity::generate().unwrap();
    let alice_peer = alice_id.peer_id();
    let bob_peer = bob_id.peer_id();

    let mut alice = NoiseSessionManager::new(alice_id);
    let mut bob = NoiseSessionManager::new(bob_id);

    // 1. Alice -> Bob: e
    let msg1 = alice.initiate(bob_peer).unwrap();
    // 2. Bob -> Alice: e, ee, s, es
    let msg2 = match bob.on_handshake(alice_peer, &msg1, 1000).unwrap() {
        HandshakeOutcome::SendMessage(m) => m,
        other => panic!("expected SendMessage, got {other:?}"),
    };
    // 3. Alice -> Bob: s, se (Alice is now established)
    let msg3 = match alice.on_handshake(bob_peer, &msg2, 1001).unwrap() {
        HandshakeOutcome::Established { reply: Some(m), .. } => m,
        other => panic!("expected Established with msg3, got {other:?}"),
    };
    // Bob processes msg3 -> Established
    assert!(matches!(
        bob.on_handshake(alice_peer, &msg3, 1002).unwrap(),
        HandshakeOutcome::Established { reply: None, .. }
    ));
    assert!(alice.is_established(bob_peer));
    assert!(bob.is_established(alice_peer));

    // Encrypted DM round-trip (Alice -> Bob)
    let dm = NoisePayload::PrivateMessage {
        message_id: "m1".into(),
        content: "ticket buy ev1".into(),
    };
    let wire1 = alice.seal_dm(bob_peer, &dm).unwrap();
    let wire2 = alice.seal_dm(
        bob_peer,
        &NoisePayload::PrivateMessage {
            message_id: "m2".into(),
            content: "invite new 2".into(),
        },
    )
    .unwrap();

    // Out-of-order delivery (wire2 then wire1) succeeds within 1024-nonce window
    assert!(matches!(
        bob.open_dm(alice_peer, &wire2).unwrap(),
        NoisePayload::PrivateMessage { ref content, .. } if content == "invite new 2"
    ));
    assert_eq!(bob.open_dm(alice_peer, &wire1).unwrap(), dm);

    // Replaying wire1 is rejected!
    assert!(matches!(
        bob.open_dm(alice_peer, &wire1),
        Err(BitchatError::ReplayRejected(0))
    ));

    // Sliding window rejects stale nonces > 1024 behind highest
    let mut rw = ReplayWindow::new();
    rw.record(2000).unwrap();
    assert!(!rw.would_accept(500));
    assert!(rw.would_accept(1500));
    rw.record(1500).unwrap();
    assert!(!rw.would_accept(1500));
}

#[test]
fn meshcore_companion_framing_and_drain_loop() {
    let app_start = HostCommand::AppStart {
        app_ver: 3,
        app_name: "SEZs".into(),
    }
    .encode_wire(FrameMode::SerialTcp)
    .unwrap();
    assert_eq!(app_start[0], SERIAL_HOST_TO_RADIO);
    let len = u16::from_le_bytes([app_start[1], app_start[2]]) as usize;
    assert_eq!(len, app_start.len() - 3);

    let send_dm = HostCommand::SendTxtMsg {
        txt_type: TxtType::Plain,
        attempt: 0,
        timestamp: 12345,
        pubkey_prefix: [1, 2, 3, 4, 5, 6],
        text: "door status".into(),
    }
    .encode_wire(FrameMode::BleNus)
    .unwrap();
    assert_eq!(send_dm[0], 2);

    // Forbidden key export opcode rejected on decode
    assert!(matches!(
        RadioFrame::decode_payload(&[CMD_EXPORT_PRIVATE_KEY]),
        Err(MeshCoreError::ForbiddenKeyOpcode(23))
    ));

    // SerialTcp incremental decode of ContactMsg + ChannelMsg + NoMoreMsgs
    let msg1 = RadioFrame::ContactMsg {
        pubkey_prefix: [0xaa; 6],
        path_len: 1,
        txt_type: TxtType::Plain,
        timestamp: 42,
        snr_quarter_db: Some(24),
        text: "status".into(),
    };
    let msg2 = RadioFrame::ChannelMsg {
        channel_idx: 0,
        path_len: 2,
        txt_type: TxtType::Plain,
        timestamp: 43,
        snr_quarter_db: None,
        text: "events".into(),
    };
    let mut stream = msg1.encode_wire(FrameMode::SerialTcp).unwrap();
    stream.extend_from_slice(&msg2.encode_wire(FrameMode::SerialTcp).unwrap());

    let mut dec = FrameDecoder::new();
    dec.push(&stream[..4]);
    assert!(dec.next_radio_frame(FrameMode::SerialTcp).unwrap().is_none());
    dec.push(&stream[4..]);
    assert_eq!(
        dec.next_radio_frame(FrameMode::SerialTcp).unwrap(),
        Some(msg1.clone())
    );
    assert_eq!(
        dec.next_radio_frame(FrameMode::SerialTcp).unwrap(),
        Some(msg2.clone())
    );

    // 16-message RX drain loop stops at NoMoreMsgs
    let mut queue = vec![msg1, msg2, RadioFrame::NoMoreMsgs].into_iter();
    let drained = drain_offline_queue(|cmd| {
        assert_eq!(*cmd, HostCommand::SyncNextMessage);
        Ok(queue.next().unwrap_or(RadioFrame::NoMoreMsgs))
    })
    .unwrap();
    assert_eq!(drained.len(), 2);

    // Channel text chunking respects 133-char LoRa limit
    let long = "a".repeat(300);
    let chunks = chunk_channel_text(&long);
    assert_eq!(chunks.len(), 3);
    for c in &chunks {
        assert!(c.chars().count() <= MAX_CHANNEL_TEXT_CHARS);
    }
}

#[test]
fn command_parser_supports_bare_bang_and_slash_syntaxes() {
    assert_eq!(
        parse_command("ticket buy ev1"),
        ParseOutcome::Parsed(Command::TicketBuy {
            event_id: "ev1".into()
        })
    );
    assert_eq!(
        parse_command("!ticket buy ev1"),
        ParseOutcome::Parsed(Command::TicketBuy {
            event_id: "ev1".into()
        })
    );
    assert_eq!(
        parse_command("/ticket buy ev1"),
        ParseOutcome::Parsed(Command::TicketBuy {
            event_id: "ev1".into()
        })
    );
    assert_eq!(
        parse_command("invite new 3"),
        ParseOutcome::Parsed(Command::InviteNew { count: 3 })
    );
    assert_eq!(
        parse_command("!refund ref-99"),
        ParseOutcome::Parsed(Command::Refund {
            ticket_ref: "ref-99".into()
        })
    );
    assert_eq!(
        parse_command("/door status ev1"),
        ParseOutcome::Parsed(Command::DoorStatus {
            event_id: Some("ev1".into())
        })
    );
    assert_eq!(
        parse_command("hello can you help me find the door"),
        ParseOutcome::FreeText
    );
}

#[tokio::test]
async fn privacy_class_enforcement_and_offline_sqlite_double_admit() {
    let coord_sk = SigningKey::generate(&mut OsRng);
    let coord_vk = coord_sk.verifying_key();
    let usher_peer = PeerAddress::Bitchat(PeerId::from_bytes([0x11; 8]));

    let snap = SignedEventSnapshot::sign(
        "ev1",
        "SEZs Dakar Night",
        "aa".repeat(32),
        vec![RoleAssignment {
            peer_id: usher_peer.canonical_id(),
            role: Role::Usher,
        }],
        1_700_000_000_000,
        &coord_sk,
    );

    let mut store = OfflineStore::open_in_memory().unwrap();
    // Tampered snapshot must be rejected
    let mut bad_snap = snap.clone();
    bad_snap.title = "Evil Event".into();
    assert!(matches!(
        store.load_signed_snapshot(&bad_snap, &coord_vk),
        Err(StoreError::InvalidSnapshotSignature)
    ));
    // Valid snapshot loads atomically
    store.load_signed_snapshot(&snap, &coord_vk).unwrap();

    // Direct nullifier double-admit test + store-and-forward queue replay
    let nullifier = Nullifier::from_hex(&"bb".repeat(32)).unwrap();
    store
        .admit_nullifier("ev1", nullifier, &usher_peer.canonical_id(), 100)
        .unwrap();
    assert!(matches!(
        store.admit_nullifier("ev1", nullifier, &usher_peer.canonical_id(), 101),
        Err(StoreError::DuplicateNullifier { .. })
    ));

    // Idempotent queue insert & replay
    assert!(store
        .enqueue_intent("k1", "ticket_buy", r#"{"ev":"ev1"}"#, 200)
        .unwrap());
    assert!(!store
        .enqueue_intent("k1", "ticket_buy", r#"{"ev":"ev1"}"#, 201)
        .unwrap());
    let (synced, failed) = store.replay_pending(300, |_| true).unwrap();
    assert_eq!((synced, failed), (1, 0));
    assert!(store.pending_intents(10).unwrap().is_empty());

    let router = CommandRouter::new(Arc::new(Mutex::new(store)), None);
    let secret_nullifier = "cc".repeat(32);

    // PublicMesh and MeshCoreRadioDm MUST refuse private commands with ZERO echo
    for privacy in [PrivacyClass::PublicMesh, PrivacyClass::MeshCoreRadioDm] {
        let env = InboundEnvelope {
            transport: TransportKind::MeshCoreCompanion,
            privacy,
            sender: PeerAddress::MeshCore([0x01; 6]),
            message_id: None,
            text: format!("checkin ev1 {secret_nullifier}"),
            timestamp_ms: 500,
        };
        let reply = router.handle(&env).await;
        assert_eq!(reply, RouterReply::Refused(REFUSE_PRIVATE_ON_PUBLIC.into()));
        assert!(!reply.text().contains(&secret_nullifier));
    }

    // NoiseXxDm and WebAuthenticated accept private commands
    let dm_env = InboundEnvelope {
        transport: TransportKind::BitchatBle,
        privacy: PrivacyClass::NoiseXxDm,
        sender: usher_peer.clone(),
        message_id: Some("dm-1".into()),
        text: format!("checkin ev1 {secret_nullifier}"),
        timestamp_ms: 501,
    };
    assert!(matches!(router.handle(&dm_env).await, RouterReply::Ok(_)));
    // Second checkin with same nullifier rejected offline!
    assert!(matches!(
        router.handle(&dm_env).await,
        RouterReply::Refused(msg) if msg.contains("already admitted")
    ));

    let web_env = InboundEnvelope {
        transport: TransportKind::WebChat,
        privacy: PrivacyClass::WebAuthenticated,
        sender: PeerAddress::WebSession("sess-1".into()),
        message_id: None,
        text: "/ticket buy ev1".into(),
        timestamp_ms: 502,
    };
    assert!(matches!(router.handle(&web_env).await, RouterReply::Ok(_)));
}

#[tokio::test]
async fn sidecar_redaction_deterministic_bypass_and_fail_closed() {
    // Secret redaction
    let raw = "help sezs1:deadbeef u1abcdef123456 https://sezs.app/t#secretfrag 0123456789abcdef0123456789abcdef";
    let redacted = redact_secrets(raw);
    assert!(!redacted.contains("deadbeef"));
    assert!(!redacted.contains("u1abcdef"));
    assert!(!redacted.contains("secretfrag"));
    assert!(!redacted.contains("0123456789abcdef0123456789abcdef"));
    assert!(is_loopback_url("http://127.0.0.1:8790"));
    assert!(!is_loopback_url("https://api.openai.com"));

    // Fail-closed when sidecar is offline (unreachable local port)
    let offline_sidecar = LlmSidecar::new(SidecarConfig {
        decision_url: "http://127.0.0.1:1".into(),
        chat_url: "http://127.0.0.1:1".into(),
        timeout_ms: 150,
        ..SidecarConfig::default()
    });
    assert_eq!(
        offline_sidecar.advise("where is the entrance").await,
        SidecarAdvice::FallbackMenu
    );

    // Mock local /v1/systemone server to verify deterministic bypass + free-text routing
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_ref = calls.clone();
    let app = Router::new().route(
        "/v1/systemone",
        post(move |Json(_body): Json<serde_json::Value>| {
            let c = calls_ref.clone();
            async move {
                c.fetch_add(1, Ordering::SeqCst);
                Json(json!({
                    "intent": "buy_ticket",
                    "suggested_command": "ticket buy ev1",
                    "explanation": "Use ticket buy in a private DM."
                }))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let sidecar = LlmSidecar::new(SidecarConfig {
        decision_url: format!("http://{addr}"),
        chat_url: format!("http://{addr}"),
        timeout_ms: 1000,
        ..SidecarConfig::default()
    });
    let router = CommandRouter::new(
        Arc::new(Mutex::new(OfflineStore::open_in_memory().unwrap())),
        Some(sidecar),
    );

    // Exact command MUST bypass sidecar (0 LLM calls)
    let cmd_env = InboundEnvelope {
        transport: TransportKind::BitchatBle,
        privacy: PrivacyClass::NoiseXxDm,
        sender: PeerAddress::Bitchat(PeerId::from_bytes([1; 8])),
        message_id: None,
        text: "status".into(),
        timestamp_ms: 10,
    };
    assert!(matches!(router.handle(&cmd_env).await, RouterReply::Ok(_)));
    assert_eq!(calls.load(Ordering::SeqCst), 0);

    // Free text consults sidecar and returns advisory suggestion
    let free_env = InboundEnvelope {
        text: "how do I get a ticket?".into(),
        ..cmd_env
    };
    let reply = router.handle(&free_env).await;
    assert!(matches!(reply, RouterReply::Advisory(ref s) if s.contains("ticket buy ev1")));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn end_to_end_transports_and_http_chat_command() {
    // 1. BitchatBleTransport handshake + DM -> CommandRouter
    let server_id = NoiseIdentity::generate().unwrap();
    let client_id = NoiseIdentity::generate().unwrap();
    let server_peer = server_id.peer_id();
    let client_peer = client_id.peer_id();

    let ble = BitchatBleTransport::new(NoiseSessionManager::new(server_id));
    let mut client = NoiseSessionManager::new(client_id);

    let m1 = client.initiate(server_peer).unwrap();
    let p1 = BitchatPacket {
        msg_type: PacketType::NoiseHandshake,
        ttl: 3,
        timestamp_ms: 1,
        sender_id: client_peer,
        recipient_id: Some(server_peer),
        payload: m1,
        signature: None,
    }
    .encode(None)
    .unwrap();
    ble.ingest_wire(&p1, 1).unwrap();
    let resp_wire = ble.take_outbound_wire().pop().unwrap();
    let resp_pkt = BitchatPacket::decode(&resp_wire).unwrap();
    let m3 = match client.on_handshake(server_peer, &resp_pkt.payload, 2).unwrap() {
        HandshakeOutcome::Established { reply: Some(m), .. } => m,
        other => panic!("unexpected {other:?}"),
    };
    let p3 = BitchatPacket {
        msg_type: PacketType::NoiseHandshake,
        ttl: 3,
        timestamp_ms: 3,
        sender_id: client_peer,
        recipient_id: Some(server_peer),
        payload: m3,
        signature: None,
    }
    .encode(None)
    .unwrap();
    ble.ingest_wire(&p3, 3).unwrap();

    let dm_wire = client
        .seal_dm(
            server_peer,
            &NoisePayload::PrivateMessage {
                message_id: "dm-9".into(),
                content: "status".into(),
            },
        )
        .unwrap();
    let dm_pkt = BitchatPacket {
        msg_type: PacketType::NoiseEncrypted,
        ttl: 3,
        timestamp_ms: 4,
        sender_id: client_peer,
        recipient_id: Some(server_peer),
        payload: dm_wire,
        signature: None,
    }
    .encode(None)
    .unwrap();
    ble.ingest_wire(&dm_pkt, 4).unwrap();
    let inbound = ble.recv().await.unwrap().unwrap();
    assert_eq!(inbound.privacy, PrivacyClass::NoiseXxDm);
    assert_eq!(inbound.text, "status");

    // 2. MeshCoreTransport tags contact DMs as MeshCoreRadioDm
    let mc = MeshCoreTransport::new(FrameMode::SerialTcp);
    let radio_bytes = RadioFrame::ContactMsg {
        pubkey_prefix: [7; 6],
        path_len: 1,
        txt_type: TxtType::Plain,
        timestamp: 99,
        snr_quarter_db: None,
        text: "events".into(),
    }
    .encode_wire(FrameMode::SerialTcp)
    .unwrap();
    mc.ingest_radio_bytes(&radio_bytes).unwrap();
    let mc_in = mc.recv().await.unwrap().unwrap();
    assert_eq!(mc_in.privacy, PrivacyClass::MeshCoreRadioDm);

    // 3. SimTransport round-trip
    let sim = SimTransport::new(TransportKind::Simulator);
    sim.send(OutboundEnvelope {
        recipient: PeerAddress::WebSession("w1".into()),
        privacy: PrivacyClass::WebAuthenticated,
        reply_to: None,
        text: "ok".into(),
    })
    .await
    .unwrap();
    assert_eq!(sim.take_outbound().len(), 1);

    // 4. Loopback HTTP /v1/chat/command
    let spawned = spawn_runtime(RuntimeConfig::loopback(0, NodeIdentity::generate()))
        .await
        .unwrap();
    let http = reqwest::Client::new();
    let res: serde_json::Value = http
        .post(format!("http://{}/v1/chat/command", spawned.local))
        .json(&json!({"text": "/ticket buy ev1", "authenticated": false}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(res["ok"], false);
    assert_eq!(res["kind"], "refused");
}
