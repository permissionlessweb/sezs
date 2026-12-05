//! ZEC mainnet ticket payments: quotes, watcher reports, underpay, door price.

use sezs_server::ticketing::payments::{PaymentPolicy, PriceOracle};
use sezs_server::ticketing::{test_commitment, TicketV2, DEFAULT_EVENT};
use serde_json::json;
use std::sync::Arc;
use tempfile::TempDir;

const U1: &str = "u1qqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqq";
const TX1: &str = "aa11aa11aa11aa11aa11aa11aa11aa11aa11aa11aa11aa11aa11aa11aa11aa11";
const TX2: &str = "bb22bb22bb22bb22bb22bb22bb22bb22bb22bb22bb22bb22bb22bb22bb22bb22";

fn prod(dir: Option<&TempDir>, oracle: PriceOracle) -> TicketV2 {
    let policy = Arc::new(PaymentPolicy::production(U1, oracle).unwrap());
    TicketV2::with_policy(DEFAULT_EVENT, dir.map(|d| d.path().to_path_buf()), policy)
}

#[test]
fn invoice_quotes_twenty_dollars_in_zec_with_amount_in_the_uri() {
    let s = prod(None, PriceOracle::fixed(4000));
    let c = test_commitment(1);
    let r = s.issue_invoice(&json!({"rail": "zec", "commitment": c}), 1_000);
    assert_eq!(r["ok"], true, "{r}");
    let inv = &r["invoice"];
    assert_eq!(inv["amountCents"], 2000);
    assert_eq!(inv["amountZat"], 50_000_000);
    assert_eq!(inv["zecUsdCents"], 4000);
    assert_eq!(inv["channel"], "online");
    assert_eq!(inv["dest"], U1);
    let uri = inv["uri"].as_str().unwrap();
    assert!(uri.starts_with(&format!("zcash:{U1}?amount=0.5&memo=sezs1:{c}")), "{uri}");
}

#[test]
fn production_is_zec_only() {
    let s = prod(None, PriceOracle::fixed(4000));
    let r = s.issue_invoice(&json!({"rail": "penumbra", "commitment": test_commitment(2)}), 0);
    assert_eq!(r["error"], "bad_rail");
    let r = s.issue_invoice(&json!({"rail": "eth", "commitment": test_commitment(2)}), 0);
    assert_eq!(r["error"], "bad_rail");
}

#[test]
fn door_channel_is_priced_at_forty_dollars() {
    let s = prod(None, PriceOracle::fixed(4000));
    let r = s.issue_invoice(&json!({"rail": "zec", "commitment": test_commitment(3), "channel": "door"}), 0);
    assert_eq!(r["invoice"]["amountCents"], 4000, "{r}");
    assert_eq!(r["invoice"]["amountZat"], 100_000_000);
    assert_eq!(r["invoice"]["channel"], "door");
    let bad = s.issue_invoice(&json!({"rail": "zec", "commitment": test_commitment(4), "channel": "vip"}), 0);
    assert_eq!(bad["error"], "bad_channel");
}

#[test]
fn no_fresh_price_means_no_invoice() {
    let s = prod(None, PriceOracle::parse("kraken", 600_000).unwrap());
    let r = s.issue_invoice(&json!({"rail": "zec", "commitment": test_commitment(5)}), 0);
    assert_eq!(r["error"], "price_unavailable");
}

#[test]
fn watcher_payment_settles_within_tolerance_and_is_idempotent() {
    let s = prod(None, PriceOracle::fixed(4000));
    let c = test_commitment(6);
    s.issue_invoice(&json!({"rail": "zec", "commitment": c}), 0);
    // 1% under the 0.5 ZEC quote still settles.
    let r = s.record_zec_payment(&c, TX1, 49_500_000, Some(10), 1);
    assert_eq!(r["paid"], true, "{r}");
    assert_eq!(r["leafCount"], 1);
    assert_eq!(s.invoice_by_commitment(&c).unwrap().status, "paid");
    let again = s.record_zec_payment(&c, TX1, 49_500_000, Some(10), 2);
    assert_eq!(again["already"], true);
    assert_eq!(s.snapshot_leaves().len(), 1);
}

#[test]
fn underpayment_waits_and_a_top_up_settles() {
    let s = prod(None, PriceOracle::fixed(4000));
    let c = test_commitment(7);
    s.issue_invoice(&json!({"rail": "zec", "commitment": c}), 0);
    let r = s.record_zec_payment(&c, TX1, 30_000_000, Some(10), 1);
    assert_eq!(r["underpaid"], true, "{r}");
    assert_eq!(r["paid"], false);
    assert!(s.snapshot_leaves().is_empty());
    assert_eq!(s.invoice_by_commitment(&c).unwrap().status, "underpaid");
    let r = s.record_zec_payment(&c, TX2, 20_000_000, Some(11), 2);
    assert_eq!(r["paid"], true, "{r}");
    assert_eq!(r["receivedZat"], 50_000_000);
}

#[test]
fn payments_never_create_invoices_or_accept_bad_txids() {
    let s = prod(None, PriceOracle::fixed(4000));
    let r = s.record_zec_payment(&test_commitment(8), TX1, 50_000_000, Some(1), 0);
    assert_eq!(r["error"], "unknown_invoice");
    assert!(s.snapshot_leaves().is_empty());
    let c = test_commitment(9);
    s.issue_invoice(&json!({"rail": "zec", "commitment": c}), 0);
    assert_eq!(s.record_zec_payment(&c, "not-hex", 50_000_000, None, 0)["error"], "bad_txid");
}

#[test]
fn expired_quote_with_nothing_received_is_requoted() {
    let oracle = PriceOracle::parse("kraken", i64::MAX).unwrap();
    oracle.set(4000, 0);
    let s = prod(None, oracle);
    let c = test_commitment(10);
    let first = s.issue_invoice(&json!({"rail": "zec", "commitment": c}), 0);
    assert_eq!(first["invoice"]["amountZat"], 50_000_000);
    s.policy().oracle.set(5000, 31 * 60 * 1000);
    let again = s.issue_invoice(&json!({"rail": "zec", "commitment": c}), 31 * 60 * 1000);
    assert_eq!(again["reused"], true);
    assert_eq!(again["invoice"]["amountZat"], 40_000_000, "{again}");
    assert!(again["invoice"]["uri"].as_str().unwrap().contains("amount=0.4&"));
}

#[test]
fn a_pending_invoice_survives_a_restart() {
    let dir = TempDir::new().unwrap();
    let c = test_commitment(12);
    {
        let s = prod(Some(&dir), PriceOracle::fixed(4000));
        assert_eq!(s.issue_invoice(&json!({"rail": "zec", "commitment": c}), 0)["ok"], true);
    }
    let s = prod(Some(&dir), PriceOracle::fixed(4000));
    let r = s.record_zec_payment(&c, TX1, 50_000_000, Some(3), 1);
    assert_eq!(r["paid"], true, "{r}");
}
