//! End-to-end tests for RedPallas one-hop referrals, anti-DDoS checkout gating,
//! 95% invalid-link refunds, and privacy-preserving scalper-enabler telemetry.

mod common;

use sezs_server::spawn_sezs_http;
use sezs_server::ticketing::referrals::{
    CheckoutLink, DelegationDepth, LinkOrigin, RefundSchedule,
};
use sezs_server::ticketing::v2::{commitment_of, test_commitment, TicketV2, DEFAULT_EVENT};
use std::collections::HashMap;
use tempfile::TempDir;

const TEST_SECRET_HEX: &str = "0100000000000000000000000000000000000000000000000000000000000000";
const FRESH_SHIELDED_ADDR: &str =
    "uregtest1freshrefundaddress000000000000000000000000000000000000000000";

#[test]
fn redpallas_one_hop_delegation_verifies_offline_and_blinds_issuer_key() {
    let t = TicketV2::new(DEFAULT_EVENT, None);
    let now = 1_700_000_000_000i64;

    let root1 = t.mint_ambassador_link(
        &serde_json::json!({"fanOut": 2, "maxUses": 5, "ttlMs": 3_600_000}),
        now,
    );
    assert_eq!(root1["ok"], true, "{root1}");
    let root2 = t.mint_ambassador_link(
        &serde_json::json!({"fanOut": 2, "maxUses": 5, "ttlMs": 3_600_000}),
        now,
    );
    assert_eq!(root2["ok"], true, "{root2}");

    // Rerandomized Pallas SpendAuth verification keys must differ across certs from the same issuer.
    assert_ne!(
        root1["link"]["cert"]["issuerRk"],
        root2["link"]["cert"]["issuerRk"],
        "issuer_rk must be rerandomized per certificate"
    );

    // Offline verification with zero server state.
    let frag1 = root1["link"]["fragment"].as_str().unwrap();
    let parsed_root = CheckoutLink::decode_fragment(frag1).unwrap();
    assert!(parsed_root.verify_offline(now + 1000).is_ok());

    // Tampered certificate must fail offline RedPallas signature check.
    let mut tampered = parsed_root.clone();
    tampered.max_uses = 999;
    assert!(tampered.verify_offline(now + 1000).is_err());

    // Delegate 2 children (fanOut = 2) -> both verify offline and bind ONLY to direct parent_hash.
    let child1 = t.delegate_child_link(
        &serde_json::json!({"parent": frag1, "maxUses": 2, "ttlMs": 1_800_000}),
        now,
    );
    assert_eq!(child1["ok"], true, "{child1}");
    let child2 = t.delegate_child_link(
        &serde_json::json!({"parent": frag1, "maxUses": 2, "ttlMs": 1_800_000}),
        now,
    );
    assert_eq!(child2["ok"], true, "{child2}");

    let child1_cert = CheckoutLink::decode_fragment(child1["link"]["fragment"].as_str().unwrap()).unwrap();
    assert!(child1_cert.verify_offline(now + 1000).is_ok());
    assert_eq!(child1_cert.depth, DelegationDepth::OneHop);
    assert_eq!(child1_cert.max_children, 0);
    assert_eq!(
        child1_cert.origin,
        LinkOrigin::DelegatedChild {
            parent_hash: parsed_root.link_hash(),
        }
    );

    // 3rd child exceeds fan-out n=2.
    let child3 = t.delegate_child_link(
        &serde_json::json!({"parent": frag1, "maxUses": 1, "ttlMs": 1_800_000}),
        now,
    );
    assert_eq!(child3["ok"], false);
    assert_eq!(child3["error"], "fan_out_exhausted");

    // Multi-hop delegation from OneHop child is structurally forbidden.
    let grandchild = t.delegate_child_link(
        &serde_json::json!({"parent": child1["link"]["fragment"], "maxUses": 1, "ttlMs": 1_800_000}),
        now,
    );
    assert_eq!(grandchild["ok"], false);
    assert_eq!(grandchild["error"], "max_depth_exceeded");
}

#[test]
fn expired_and_exhausted_links_rejected_at_invoice_and_watcher_ingest() {
    let t = TicketV2::new(DEFAULT_EVENT, None);
    let now = 1_700_000_000_000i64;

    // Mint an ambassador root with maxUses=1 and short TTL.
    let root = t.mint_ambassador_link(
        &serde_json::json!({"fanOut": 2, "maxUses": 1, "ttlMs": 60_000}),
        now,
    );
    let root_frag = root["link"]["fragment"].as_str().unwrap();
    let root_tag = root["link"]["linkTag"].as_str().unwrap();

    // First checkout consumes the single allowed use and binds ;l:<tag> into the Zcash memo.
    let c1 = test_commitment(10);
    let inv1 = t.issue_invoice(
        &serde_json::json!({"rail": "zec", "commitment": c1, "link": root_frag}),
        now,
    );
    assert_eq!(inv1["ok"], true, "{inv1}");
    let memo1 = inv1["invoice"]["memo"].as_str().unwrap();
    assert!(memo1.contains(&format!(";l:{root_tag}")), "memo missing link tag: {memo1}");

    // Second checkout on the same exhausted link is rejected.
    let c2 = test_commitment(11);
    let inv2 = t.issue_invoice(
        &serde_json::json!({"rail": "zec", "commitment": c2, "link": root_frag}),
        now + 1000,
    );
    assert_eq!(inv2["ok"], false);
    assert_eq!(inv2["error"], "exhausted_link");

    // Payment arriving at watcher after expiry or with exhausted link is NEVER admitted
    // to guest leaves; it enters InvalidLinkRefundEligible with 95% refund / 5% slash.
    let spoof_c = commitment_of(TEST_SECRET_HEX, "ga", DEFAULT_EVENT).unwrap();
    let paid = t.record_zec_payment_with_link(
        &format!("sezs1:{spoof_c};l:{root_tag}"),
        &"aa".repeat(32),
        100_000_000,
        Some(500),
        sezs_server::ticketing::referrals::LinkInput {
            cert_fragment: None,
            link_tag: Some(root_tag),
            diversifier: None,
        },
        now + 120_000, // expired!
    );
    assert_eq!(paid["ok"], true, "{paid}");
    assert_eq!(paid["paid"], false);
    assert_eq!(paid["admitted"], false);
    assert_eq!(paid["invalidLinkRefundEligible"], true);
    assert_eq!(paid["reason"], "expired_link");
    assert_eq!(paid["refundZat"], 95_000_000);
    assert_eq!(paid["feeZat"], 5_000_000);
    assert_eq!(paid["feeBps"], 500);

    // Guest leaf tree must remain empty (spoofed/expired payment NOT admitted).
    assert_eq!(t.leaves()["leafCount"], 0);

    // Buyer claims 95% refund by proving ownership of the ticket commitment secret
    // and submitting a fresh shielded refund address.
    let bad_claim = t.claim_invalid_link_refund(
        &serde_json::json!({
            "commitment": spoof_c,
            "refundAddress": FRESH_SHIELDED_ADDR,
            "proof": {
                "kind": "commitment_preimage",
                "preimage": "0200000000000000000000000000000000000000000000000000000000000000"
            }
        }),
        now + 121_000,
    );
    assert_eq!(bad_claim["ok"], false);
    assert_eq!(bad_claim["error"], "invalid_commitment_proof");

    let bad_addr = t.claim_invalid_link_refund(
        &serde_json::json!({
            "commitment": spoof_c,
            "refundAddress": "t1transparentnotallowed",
            "proof": { "kind": "commitment_preimage", "preimage": TEST_SECRET_HEX }
        }),
        now + 121_000,
    );
    assert_eq!(bad_addr["ok"], false);
    assert_eq!(bad_addr["error"], "invalid_refund_address");

    let good_claim = t.claim_invalid_link_refund(
        &serde_json::json!({
            "commitment": spoof_c,
            "refundAddress": FRESH_SHIELDED_ADDR,
            "proof": { "kind": "commitment_preimage", "preimage": TEST_SECRET_HEX }
        }),
        now + 122_000,
    );
    assert_eq!(good_claim["ok"], true, "{good_claim}");
    assert_eq!(good_claim["claim"]["refundZat"], 95_000_000);
    assert_eq!(good_claim["claim"]["feeZat"], 5_000_000);
    assert_eq!(good_claim["claim"]["status"], "queued_for_frost");

    // Second claim must fail with already_claimed.
    let double_claim = t.claim_invalid_link_refund(
        &serde_json::json!({
            "commitment": spoof_c,
            "refundAddress": FRESH_SHIELDED_ADDR,
            "proof": { "kind": "commitment_preimage", "preimage": TEST_SECRET_HEX }
        }),
        now + 123_000,
    );
    assert_eq!(double_claim["ok"], false);
    assert_eq!(double_claim["error"], "already_claimed");
}

#[test]
fn diversifier_binding_purchaser_share_isolation_and_scalper_telemetry() {
    let t = TicketV2::new(DEFAULT_EVENT, None);
    t.configure_referral_limits(50, 60_000, 60_000, 50, 3);
    let now = 1_700_000_000_000i64;

    // Mint an ambassador root with a per-link Orchard diversifier & diversified destination.
    let div_hex = "ababababababababababab";
    let div_dest = "uregtest1diversifiedambassadoraddr00000000000000000000000000";
    let root = t.mint_ambassador_link(
        &serde_json::json!({
            "fanOut": 2,
            "maxUses": 2,
            "ttlMs": 3_600_000,
            "diversifier": div_hex,
            "destOverride": div_dest
        }),
        now,
    );
    assert_eq!(root["ok"], true, "{root}");
    let root_hash = root["link"]["linkHash"].as_str().unwrap();

    // Buyer checks out using the diversifier binding -> invoice uses diversified dest!
    let buyer_c = test_commitment(42);
    let inv = t.issue_invoice(
        &serde_json::json!({"rail": "zec", "commitment": buyer_c, "diversifier": div_hex}),
        now,
    );
    assert_eq!(inv["ok"], true, "{inv}");
    assert_eq!(inv["invoice"]["dest"], div_dest);
    let refund_token = inv["invoice"]["refundToken"].as_str().unwrap();
    let quoted_zat = inv["invoice"]["amountZat"].as_u64().unwrap();

    // Watcher reports payment via diversifier -> admitted to guest leaves!
    let paid = t.record_zec_payment_with_link(
        &buyer_c,
        &"bb".repeat(32),
        quoted_zat,
        Some(100),
        sezs_server::ticketing::referrals::LinkInput {
            cert_fragment: None,
            link_tag: None,
            diversifier: Some(div_hex),
        },
        now + 1000,
    );
    assert_eq!(paid["ok"], true, "{paid}");
    assert_eq!(paid["paid"], true);
    assert_eq!(t.leaves()["leafCount"], 1);

    // Paid purchaser creates a privately linkable share link authorized by refundToken.
    let share = t.create_purchaser_share_link(
        &serde_json::json!({
            "commitment": buyer_c,
            "refundToken": refund_token,
            "fanOut": 2,
            "maxUses": 2,
            "ttlMs": 3_600_000
        }),
        now + 2000,
    );
    assert_eq!(share["ok"], true, "{share}");
    let share_cert = CheckoutLink::decode_fragment(share["link"]["fragment"].as_str().unwrap()).unwrap();
    // Purchaser share parent_hash MUST NOT equal the ambassador root hash (no multi-hop graph!).
    assert_ne!(
        share_cert.origin.parent_hash().map(|h| h.to_hex()).as_deref(),
        Some(root_hash)
    );

    // Trigger scalper-enabler burst on the exhausted ambassador link (3+ abuse signals).
    let _inv_use2 = t.issue_invoice(
        &serde_json::json!({"rail": "zec", "commitment": test_commitment(43), "diversifier": div_hex}),
        now + 3000,
    );
    for i in 0..3u8 {
        let _ = t.issue_invoice(
            &serde_json::json!({"rail": "zec", "commitment": test_commitment(50 + i), "diversifier": div_hex}),
            now + 4000 + i64::from(i),
        );
    }

    let telem = t.link_telemetry();
    assert_eq!(telem["ok"], true);
    assert_eq!(telem["flaggedCount"], 1, "{telem}");
    // Telemetry JSON must NEVER contain buyer commitments (zero buyer PII).
    let telem_str = telem.to_string();
    assert!(!telem_str.contains(&buyer_c), "telemetry leaked buyer commitment!");
}

#[test]
fn invoice_rate_limit_and_pending_cap_block_ddos_burst() {
    let t = TicketV2::new(DEFAULT_EVENT, None);
    // Strict anti-DDoS limits: max 2 pending invoices, max 2 requests per window.
    t.configure_referral_limits(2, 10_000, 60_000, 2, 3);
    let now = 1_700_000_000_000i64;

    let r1 = t.issue_invoice(
        &serde_json::json!({"rail": "zec", "commitment": test_commitment(60)}),
        now,
    );
    assert_eq!(r1["ok"], true);
    let r2 = t.issue_invoice(
        &serde_json::json!({"rail": "zec", "commitment": test_commitment(61)}),
        now + 100,
    );
    assert_eq!(r2["ok"], true);

    // 3rd hits pending invoice cap.
    let r3 = t.issue_invoice(
        &serde_json::json!({"rail": "zec", "commitment": test_commitment(62)}),
        now + 200,
    );
    assert_eq!(r3["ok"], false);
    assert_eq!(r3["error"], "pending_invoice_cap_reached");

    // After pending TTL (10_000 ms) expires, stale pending invoices are swept,
    // but within the 60_000 ms rate window the 3rd request still hits rate_limited.
    let r4 = t.issue_invoice(
        &serde_json::json!({"rail": "zec", "commitment": test_commitment(63)}),
        now + 15_000,
    );
    assert_eq!(r4["ok"], false);
    assert_eq!(r4["error"], "rate_limited");

    // After the rate window passes, a fresh invoice succeeds cleanly.
    let r5 = t.issue_invoice(
        &serde_json::json!({"rail": "zec", "commitment": test_commitment(64)}),
        now + 70_000,
    );
    assert_eq!(r5["ok"], true, "{r5}");
}

#[test]
fn refund_schedule_math_is_exact() {
    assert_eq!(RefundSchedule::VoluntaryBuyer80.fee_bps(), 2000);
    assert_eq!(RefundSchedule::VoluntaryBuyer80.split_u64(100_000), (80_000, 20_000));
    assert_eq!(RefundSchedule::InvalidLinkSlashed95.fee_bps(), 500);
    assert_eq!(RefundSchedule::InvalidLinkSlashed95.split_u64(100_000), (95_000, 5_000));
}

#[tokio::test]
async fn http_routes_enforce_coordinator_gate_and_end_to_end_referral_flow() {
    let dir = TempDir::new().unwrap();
    let (coord_sk, coord_addr) = common::wallet();
    let (guest_sk, guest_addr) = common::wallet();

    let mut table = HashMap::new();
    table.insert(common::EVENT_A.to_string(), common::roles(&[&coord_addr], &[]));
    let lcd = common::start_mock_lcd(table).await;
    let app = common::live_role_app(&dir, &lcd.url, &[common::EVENT_A]);
    let spawned = spawn_sezs_http("127.0.0.1", 0, app).await.unwrap();
    let base = format!("http://{}", spawned.local);
    let client = reqwest::Client::new();

    let (_, coord_cookie) = common::adr036_login(&client, &base, &coord_sk, &coord_addr).await;
    let (_, guest_cookie) = common::adr036_login(&client, &base, &guest_sk, &guest_addr).await;
    let coord_cookie = coord_cookie.expect("coord session cookie");
    let guest_cookie = guest_cookie.expect("guest session cookie");

    // Guest is forbidden (403) from minting ambassador root links or reading telemetry.
    let guest_mint = client
        .post(format!("{base}/sezs/v2/links/ambassador?contract={}", common::EVENT_A))
        .header("cookie", &guest_cookie)
        .json(&serde_json::json!({"fanOut": 3, "maxUses": 5}))
        .send()
        .await
        .unwrap();
    assert_eq!(guest_mint.status().as_u16(), 403);

    let guest_telem = client
        .get(format!("{base}/sezs/v2/links/telemetry?contract={}", common::EVENT_A))
        .header("cookie", &guest_cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(guest_telem.status().as_u16(), 403);

    // Coordinator mints ambassador root link -> 200.
    let mint_resp: serde_json::Value = client
        .post(format!("{base}/sezs/v2/links/ambassador?contract={}", common::EVENT_A))
        .header("cookie", &coord_cookie)
        .json(&serde_json::json!({"fanOut": 2, "maxUses": 2}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(mint_resp["ok"], true, "{mint_resp}");
    let root_frag = mint_resp["link"]["fragment"].as_str().unwrap();

    // Ambassador delegates 1-hop child link over HTTP (no coordinator session needed).
    let child_resp: serde_json::Value = client
        .post(format!("{base}/sezs/v2/links/delegate"))
        .json(&serde_json::json!({"parent": root_frag, "maxUses": 1}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(child_resp["ok"], true, "{child_resp}");
    let child_frag = child_resp["link"]["fragment"].as_str().unwrap();

    // Spoofed/unlinked payment arriving on watcher route is routed to 95% refund, NOT admitted.
    let spoof_c = commitment_of(TEST_SECRET_HEX, "ga", DEFAULT_EVENT).unwrap();
    let watcher_resp: serde_json::Value = client
        .post(format!("{base}/sezs/v2/paid"))
        .bearer_auth(common::WATCHER_TOKEN)
        .json(&serde_json::json!({
            "commitment": spoof_c,
            "txid": "cc".repeat(32),
            "amountZat": 200_000_000u64,
            "height": 1000,
            "linkTag": "deadbeefcafebabe"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(watcher_resp["invalidLinkRefundEligible"], true, "{watcher_resp}");
    assert_eq!(watcher_resp["refundZat"], 190_000_000);
    assert_eq!(watcher_resp["feeZat"], 10_000_000);

    // Buyer claims 95% refund over HTTP.
    let claim_resp: serde_json::Value = client
        .post(format!("{base}/sezs/v2/refund/invalid-link"))
        .json(&serde_json::json!({
            "commitment": spoof_c,
            "refundAddress": FRESH_SHIELDED_ADDR,
            "proof": { "kind": "commitment_preimage", "preimage": TEST_SECRET_HEX }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(claim_resp["ok"], true, "{claim_resp}");
    assert_eq!(claim_resp["claim"]["refundZat"], 190_000_000);

    // Valid checkout with child link -> paid -> purchaser creates share link over HTTP.
    let buyer_c = test_commitment(88);
    let inv_resp: serde_json::Value = client
        .post(format!("{base}/sezs/v2/invoice"))
        .json(&serde_json::json!({"rail": "zec", "commitment": buyer_c, "link": child_frag}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(inv_resp["ok"], true, "{inv_resp}");
    let refund_token = inv_resp["invoice"]["refundToken"].as_str().unwrap();
    let amount_zat = inv_resp["invoice"]["amountZat"].as_u64().unwrap();
    let link_tag = inv_resp["invoice"]["linkTag"].as_str().unwrap();

    let paid_resp: serde_json::Value = client
        .post(format!("{base}/sezs/v2/paid"))
        .bearer_auth(common::WATCHER_TOKEN)
        .json(&serde_json::json!({
            "commitment": buyer_c,
            "txid": "dd".repeat(32),
            "amountZat": amount_zat,
            "height": 1001,
            "linkTag": link_tag
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(paid_resp["paid"], true, "{paid_resp}");

    let share_resp: serde_json::Value = client
        .post(format!("{base}/sezs/v2/links/share"))
        .json(&serde_json::json!({
            "commitment": buyer_c,
            "refundToken": refund_token,
            "fanOut": 2,
            "maxUses": 2
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(share_resp["ok"], true, "{share_resp}");

    // Coordinator reads telemetry -> 200 with 3 minted links (root, child, purchaser share).
    let coord_telem: serde_json::Value = client
        .get(format!("{base}/sezs/v2/links/telemetry?contract={}", common::EVENT_A))
        .header("cookie", &coord_cookie)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(coord_telem["ok"], true, "{coord_telem}");
    assert_eq!(coord_telem["linkCount"], 3);
}
