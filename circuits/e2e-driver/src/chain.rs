//! Loopback `terpd` execute and query. Refuses any node that is not loopback.

use serde_json::{json, Value};
use std::process::Command;
use std::thread;
use std::time::Duration;

pub struct Terpd {
    pub bin: String,
    pub node: String,
    pub chain_id: String,
    pub home: String,
}

impl Terpd {
    pub fn from_manifest(m: &Value) -> Result<Self, String> {
        let rpc = m["urls"]["rpc"]
            .as_str()
            .ok_or("manifest.urls.rpc missing")?;
        let node = to_tcp(rpc);
        assert_loopback(&node)?;
        let bin = std::env::var("SEZS_V2_TERPD").map_err(|_| "SEZS_V2_TERPD is not set")?;
        if !std::path::Path::new(&bin).is_file() {
            return Err(format!("terpd not found at {bin}"));
        }
        Ok(Self {
            bin,
            node,
            chain_id: m["chain"]["chainId"]
                .as_str()
                .unwrap_or("sezs-local-1")
                .to_string(),
            home: m["keyring"]["home"]
                .as_str()
                .ok_or("manifest.keyring.home missing")?
                .to_string(),
        })
    }

    pub fn smart(&self, contract: &str, query: &Value) -> Result<Value, String> {
        let out = self.run(&[
            "query",
            "wasm",
            "contract-state",
            "smart",
            contract,
            &query.to_string(),
            "--node",
            &self.node,
            "-o",
            "json",
        ])?;
        let v: Value =
            serde_json::from_str(&out).map_err(|e| format!("query json: {e}: {}", clip(&out)))?;
        Ok(v.get("data").cloned().unwrap_or(v))
    }

    /// Broadcast an execute and wait until it is mined. Returns the mined tx (gas, code, hash).
    pub fn execute(&self, contract: &str, from: &str, msg: &Value) -> Result<Value, String> {
        self.tx(
            from,
            &[
                "tx".into(),
                "wasm".into(),
                "execute".into(),
                contract.into(),
                msg.to_string(),
            ],
        )
    }

    /// Broadcast a tx and wait until it is mined.
    ///
    /// `args` is the command after `terpd`, without fee or key flags.
    /// Gas is `auto` with adjustment 1.6 and prices `0.075uterp`.
    pub fn tx(&self, from: &str, args: &[String]) -> Result<Value, String> {
        let mut owned: Vec<String> = args.to_vec();
        owned.extend([
            "--from".into(),
            from.into(),
            "--keyring-backend".into(),
            "test".into(),
            "--home".into(),
            self.home.clone(),
            "--chain-id".into(),
            self.chain_id.clone(),
            "--node".into(),
            self.node.clone(),
            "--gas".into(),
            "auto".into(),
            "--gas-adjustment".into(),
            "1.6".into(),
            // terp-core charges 0.075 uterp per gas once a tx exceeds the
            // global-fee bypass cap. A consume with a Halo2 proof was rejected
            // as "required: 9692uterp" when the fee was empty.
            "--gas-prices".into(),
            "0.075uterp".into(),
            "-y".into(),
            "-o".into(),
            "json".into(),
            "-b".into(),
            "sync".into(),
        ]);
        let out = self.run_owned(&owned)?;
        let broadcast: Value = serde_json::from_str(&out)
            .map_err(|e| format!("broadcast json: {e}: {}", clip(&out)))?;
        let code = broadcast.get("code").and_then(|c| c.as_u64()).unwrap_or(0);
        if code != 0 {
            return Err(format!(
                "broadcast code {code}: {}",
                clip(
                    broadcast
                        .get("raw_log")
                        .and_then(|v| v.as_str())
                        .unwrap_or(&out)
                )
            ));
        }
        let hash = broadcast
            .get("txhash")
            .and_then(|v| v.as_str())
            .ok_or_else(|| format!("no txhash: {}", clip(&out)))?
            .to_string();
        self.wait_tx(&hash)
    }

    fn wait_tx(&self, hash: &str) -> Result<Value, String> {
        let mut last = String::new();
        for _ in 0..80 {
            match self.run(&["query", "tx", hash, "--node", &self.node, "-o", "json"]) {
                Ok(out) => {
                    let v: Value =
                        serde_json::from_str(&out).map_err(|e| format!("tx json: {e}"))?;
                    let code = v.get("code").and_then(|c| c.as_u64()).unwrap_or(0);
                    if code != 0 {
                        return Err(format!(
                            "tx {hash} code {code}: {}",
                            clip(v.get("raw_log").and_then(|s| s.as_str()).unwrap_or(""))
                        ));
                    }
                    return Ok(v);
                }
                Err(e) => last = e,
            }
            thread::sleep(Duration::from_millis(400));
        }
        Err(format!("tx {hash} not mined: {last}"))
    }

    fn run(&self, args: &[&str]) -> Result<String, String> {
        let owned: Vec<String> = args.iter().map(|s| (*s).to_string()).collect();
        self.run_owned(&owned)
    }

    fn run_owned(&self, args: &[String]) -> Result<String, String> {
        let out = Command::new(&self.bin)
            .args(args)
            .output()
            .map_err(|e| format!("spawn terpd: {e}"))?;
        if out.status.success() {
            return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
        }
        let err = String::from_utf8_lossy(&out.stderr);
        let stdout = String::from_utf8_lossy(&out.stdout);
        Err(format!(
            "terpd {status}: {err} {stdout}",
            status = out.status
        ))
    }
}

/// First matching event attribute. Checks `logs[].events` and top-level `events`.
/// Accepts plain keys and base64 keys from the ABCI event list.
pub fn event_attr(tx: &Value, event_type: &str, key: &str) -> Option<String> {
    if let Some(logs) = tx.get("logs").and_then(|v| v.as_array()) {
        for log in logs {
            if let Some(found) = attr_in(log.get("events"), event_type, key) {
                return Some(found);
            }
        }
    }
    attr_in(tx.get("events"), event_type, key)
}

pub fn event_types(tx: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let push = |events: Option<&Value>, out: &mut Vec<String>| {
        let Some(events) = events.and_then(|v| v.as_array()) else {
            return;
        };
        for event in events {
            if let Some(t) = event.get("type").and_then(|v| v.as_str()) {
                if !out.iter().any(|s| s == t) {
                    out.push(t.to_string());
                }
            }
        }
    };
    if let Some(logs) = tx.get("logs").and_then(|v| v.as_array()) {
        for log in logs {
            push(log.get("events"), &mut out);
        }
    }
    push(tx.get("events"), &mut out);
    out
}

fn attr_in(events: Option<&Value>, event_type: &str, key: &str) -> Option<String> {
    let events = events?.as_array()?;
    for event in events {
        let kind = event.get("type").and_then(|v| v.as_str()).unwrap_or("");
        if kind != event_type {
            continue;
        }
        let attrs = event.get("attributes")?.as_array()?;
        for attr in attrs {
            if let Some(text) = attr.as_str() {
                let (k, v) = text.split_once('=')?;
                let k = k.trim_matches('\'');
                let v = v.trim_matches('\'');
                if key_is(k, key) {
                    return Some(plain(v));
                }
                continue;
            }
            let k = attr.get("key").and_then(|v| v.as_str()).unwrap_or("");
            let v = attr.get("value").and_then(|v| v.as_str()).unwrap_or("");
            if key_is(k, key) {
                return Some(plain(v));
            }
        }
    }
    None
}

fn key_is(got: &str, want: &str) -> bool {
    if got == want {
        return true;
    }
    base64::Engine::decode(&base64::engine::general_purpose::STANDARD, got)
        .ok()
        .is_some_and(|bytes| bytes == want.as_bytes())
}

fn plain(value: &str) -> String {
    if value
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
    {
        return value.to_string();
    }
    base64::Engine::decode(&base64::engine::general_purpose::STANDARD, value)
        .ok()
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .filter(|text| !text.is_empty() && text.chars().all(|c| c.is_ascii_graphic()))
        .unwrap_or_else(|| value.to_string())
}

pub fn gas_used(tx: &Value) -> Option<u64> {
    num(tx.get("gas_used"))
}

pub fn tx_hash(tx: &Value) -> Option<String> {
    tx.get("txhash")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
}

pub fn height(tx: &Value) -> Option<u64> {
    num(tx.get("height"))
}

fn num(v: Option<&Value>) -> Option<u64> {
    let v = v?;
    v.as_u64()
        .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
}

fn to_tcp(rpc: &str) -> String {
    let s = rpc.trim().trim_end_matches('/');
    if let Some(rest) = s.strip_prefix("http://") {
        format!("tcp://{rest}")
    } else if let Some(rest) = s.strip_prefix("https://") {
        format!("tcp://{rest}")
    } else {
        s.to_string()
    }
}

fn assert_loopback(node: &str) -> Result<(), String> {
    if node.contains("127.0.0.1") || node.contains("[::1]") || node.contains("localhost") {
        Ok(())
    } else {
        Err(format!("refusing non-loopback node {node}"))
    }
}

pub fn tx_record(tx: &Value) -> Value {
    json!({
        "hash": tx_hash(tx),
        "height": height(tx),
        "gasUsed": gas_used(tx),
        "code": tx.get("code").and_then(|c| c.as_u64()).unwrap_or(0),
    })
}

fn clip(s: &str) -> String {
    let t = s.trim();
    if t.len() > 2000 {
        format!("{}…", &t[..2000])
    } else {
        t.to_string()
    }
}
