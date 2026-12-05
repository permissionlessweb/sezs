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
        let out = self.run(&[
            "tx",
            "wasm",
            "execute",
            contract,
            &msg.to_string(),
            "--from",
            from,
            "--keyring-backend",
            "test",
            "--home",
            &self.home,
            "--chain-id",
            &self.chain_id,
            "--node",
            &self.node,
            "--gas",
            "auto",
            "--gas-adjustment",
            "1.6",
            // terp-core:local-arm64 charges 0.075 uterp per gas once a tx
            // exceeds the global-fee bypass cap. A consume with a Halo2 proof
            // was rejected as "required: 9692uterp" when the fee was empty.
            "--gas-prices",
            "0.075uterp",
            "-y",
            "-o",
            "json",
            "-b",
            "sync",
        ])?;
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
                        .unwrap_or("")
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
        for _ in 0..40 {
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
    if t.len() > 400 {
        format!("{}…", &t[..400])
    } else {
        t.to_string()
    }
}
