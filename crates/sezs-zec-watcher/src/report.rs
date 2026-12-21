//! Reporting payments to sezs-server and remembering what was reported.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::Path;

/// One memo-matched payment: all outputs of `txid` to the wallet that name
/// `commitment`, summed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hit {
    pub commitment: String,
    pub txid: String,
    pub amount_zat: u64,
    pub height: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link_tag: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diversifier: Option<String>,
}

impl Hit {
    pub fn key(&self) -> String {
        format!("{}:{}", self.txid, self.commitment)
    }
}

/// One confirmed auction bid memo (`64eca326e18e27e66a3fc8ed146d55c0:<auction>:<tag>`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BidHit {
    pub auction_id: String,
    pub bidder_tag: String,
    pub txid: String,
    pub amount_zat: u64,
    pub height: u32,
}

impl BidHit {
    pub fn key(&self) -> String {
        format!("bid:{}:{}:{}", self.txid, self.auction_id, self.bidder_tag)
    }
}

/// Discriminated union of confirmed Zcash receipts discovered by the watcher.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScanHit {
    Ticket(Hit),
    Bid(BidHit),
}

impl ScanHit {
    pub fn key(&self) -> String {
        match self {
            Self::Ticket(h) => h.key(),
            Self::Bid(b) => b.key(),
        }
    }
}

/// What to do after the server answered a report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Recorded (settled, underpaid or already known). Don't report again.
    Done(String),
    /// Will never succeed (unknown invoice, bad memo). Don't report again; log for review.
    Rejected(String),
    /// Try again next round (server down, tree full, price issue).
    Retry(String),
}

pub fn classify(status: u16, body: &serde_json::Value) -> Outcome {
    let ok = body.get("ok").and_then(|v| v.as_bool()) == Some(true);
    let err = body.get("error").and_then(|v| v.as_str()).unwrap_or("").to_string();
    if status == 200 && ok {
        let what = if body.get("paid").and_then(|v| v.as_bool()) == Some(true) {
            "paid"
        } else if body
            .get("invalidLinkRefundEligible")
            .and_then(|v| v.as_bool())
            == Some(true)
        {
            "invalid_link_refund_eligible"
        } else if body.get("underpaid").and_then(|v| v.as_bool()) == Some(true) {
            "underpaid"
        } else {
            "already"
        };
        return Outcome::Done(what.into());
    }
    match err.as_str() {
        "unknown_invoice"
        | "bad_commitment"
        | "bad_txid"
        | "wrong_rail"
        | "no_quote"
        | "not_found"
        | "bad_memo"
        | "bad_bidder_tag"
        | "not_bidding" => {
            Outcome::Rejected(err)
        }
        "" => Outcome::Retry(format!("http {status}")),
        _ => Outcome::Retry(err),
    }
}

pub struct Reporter {
    client: reqwest::Client,
    server: String,
    token: zeroize::Zeroizing<String>,
}

impl Reporter {
    pub fn new(server: &str, token: zeroize::Zeroizing<String>) -> Result<Self> {
        crate::config::check_loopback(server)?;
        Ok(Self {
            client: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(10))
                .no_proxy()
                .build()?,
            server: server.trim_end_matches('/').to_string(),
            token,
        })
    }

    pub async fn report(&self, hit: &Hit) -> Outcome {
        let mut body = serde_json::json!({
            "commitment": hit.commitment,
            "txid": hit.txid,
            "amountZat": hit.amount_zat,
            "height": hit.height,
            "rail": "zec",
        });
        if let Some(ref tag) = hit.link_tag {
            body["linkTag"] = serde_json::json!(tag);
        }
        if let Some(ref div) = hit.diversifier {
            body["diversifier"] = serde_json::json!(div);
        }
        let res = self
            .client
            .post(format!("{}/sezs/v2/paid", self.server))
            .bearer_auth(self.token.as_str())
            .json(&body)
            .send()
            .await;
        match res {
            Ok(r) => {
                let status = r.status().as_u16();
                let v = r.json::<serde_json::Value>().await.unwrap_or(serde_json::Value::Null);
                if status == 404 && v.get("error").and_then(|e| e.as_str()) == Some("not_found") {
                    return Outcome::Retry("watcher channel closed (token mismatch or SEZS_WATCHER_TOKEN_FILE unset on the server)".into());
                }
                classify(status, &v)
            }
            Err(e) => Outcome::Retry(format!("server unreachable: {e}")),
        }
    }

    pub async fn report_bid(&self, bid: &BidHit) -> Outcome {
        let memo = format!(
            "{}:{}:{}",
            crate::memo::AUCTION_MEMO_TAG,
            bid.auction_id,
            bid.bidder_tag
        );
        let body = serde_json::json!({
            "txid": bid.txid,
            "bidderTag": bid.bidder_tag,
            "amountZat": bid.amount_zat,
            "height": bid.height,
            "memo": memo,
        });
        let res = self
            .client
            .post(format!("{}/sezs/auctions/{}/note", self.server, bid.auction_id))
            .bearer_auth(self.token.as_str())
            .json(&body)
            .send()
            .await;
        match res {
            Ok(r) => {
                let status = r.status().as_u16();
                let v = r.json::<serde_json::Value>().await.unwrap_or(serde_json::Value::Null);
                if status == 403 {
                    return Outcome::Retry("watcher rejected on auction note (token mismatch or SEZS_WATCHER_TOKEN_FILE unset)".into());
                }
                classify(status, &v)
            }
            Err(e) => Outcome::Retry(format!("server unreachable: {e}")),
        }
    }
}

/// Keys already reported, persisted so a restart doesn't re-report history.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Reported {
    pub keys: BTreeSet<String>,
}

impl Reported {
    pub fn load(path: &Path) -> Result<Self> {
        match std::fs::read_to_string(path) {
            Ok(s) => serde_json::from_str(&s).context("reported.json"),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.into()),
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn classifies_server_answers() {
        assert_eq!(classify(200, &json!({"ok": true, "paid": true})), Outcome::Done("paid".into()));
        assert_eq!(classify(200, &json!({"ok": true, "paid": false, "underpaid": true})), Outcome::Done("underpaid".into()));
        assert_eq!(classify(200, &json!({"ok": true, "already": true})), Outcome::Done("already".into()));
        assert_eq!(
            classify(200, &json!({"ok": true, "paid": false, "invalidLinkRefundEligible": true})),
            Outcome::Done("invalid_link_refund_eligible".into())
        );
        assert_eq!(classify(400, &json!({"ok": false, "error": "unknown_invoice"})), Outcome::Rejected("unknown_invoice".into()));
        assert_eq!(classify(400, &json!({"ok": false, "error": "tree_full"})), Outcome::Retry("tree_full".into()));
        assert_eq!(classify(502, &json!(null)), Outcome::Retry("http 502".into()));
    }

    #[test]
    fn reported_round_trips() {
        let d = tempfile::TempDir::new().unwrap();
        let p = d.path().join("reported.json");
        let mut r = Reported::load(&p).unwrap();
        r.keys.insert("tx:c".into());
        r.save(&p).unwrap();
        assert!(Reported::load(&p).unwrap().keys.contains("tx:c"));
    }

    #[test]
    fn reporter_refuses_public_servers() {
        assert!(Reporter::new("https://permissionless.money", zeroize::Zeroizing::new("t".into())).is_err());
    }
}
