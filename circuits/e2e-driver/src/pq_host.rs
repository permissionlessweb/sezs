//! Upload the meter, store a Flock footer, and execute the two host imports.

use crate::chain::{self, Terpd};
use base64::Engine;
use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;

const FROM: &str = "curator";

pub fn deploy(terpd: &Terpd) -> Result<String, String> {
    let wasm = std::env::var("SEZS_PQ_HOST_WASM")
        .map_err(|_| "SEZS_PQ_HOST_WASM is not set")?;
    let path = PathBuf::from(&wasm);
    let bytes = fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    if bytes.len() < 4 || &bytes[0..4] != b"\0asm" {
        return Err(format!("{} is not a wasm module", path.display()));
    }
    let stored = terpd.tx(FROM, &["tx".into(), "wasm".into(), "store".into(), wasm])?;
    let code_id = chain::event_attr(&stored, "store_code", "code_id").ok_or_else(|| {
        format!(
            "store_code has no code_id (events: {})",
            chain::event_types(&stored).join(",")
        )
    })?;
    let instantiated = terpd.tx(
        FROM,
        &[
            "tx".into(),
            "wasm".into(),
            "instantiate".into(),
            code_id,
            "{}".into(),
            "--label".into(),
            "pq-host-meter".into(),
            "--no-admin".into(),
        ],
    )?;
    chain::event_attr(&instantiated, "instantiate", "_contract_address").ok_or_else(|| {
        format!(
            "instantiate has no _contract_address (events: {})",
            chain::event_types(&instantiated).join(",")
        )
    })
}

pub fn ragu(terpd: &Terpd, meter: &str, envelope: &[u8]) -> Result<Value, String> {
    if envelope.len() < 10 || &envelope[0..4] != b"RAGU" {
        return Err(format!(
            "ragu envelope is {} bytes and does not start with RAGU",
            envelope.len()
        ));
    }
    let msg = json!({
        "ragu": {
            "envelope": base64::engine::general_purpose::STANDARD.encode(envelope),
        }
    });
    terpd.execute(meter, FROM, &msg)
}

/// Store the footer, then verify `proof` against `instances` at the new zkid.
pub fn ligerito(
    terpd: &Terpd,
    meter: &str,
    params: &[u8],
    vk_body: &[u8],
    proof: &[u8],
    instances: &[u8],
) -> Result<(u64, Value), String> {
    let dir = std::env::temp_dir().join("sezs-pq-host-meter");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let params_path = dir.join("params.bin");
    let vk_path = dir.join("vk-body.bin");
    fs::write(&params_path, params).map_err(|e| e.to_string())?;
    fs::write(&vk_path, vk_body).map_err(|e| e.to_string())?;
    let stored = terpd.tx(
        FROM,
        &[
            "tx".into(),
            "wasm".into(),
            "store-full-circuit".into(),
            params_path.display().to_string(),
            vk_path.display().to_string(),
            "--circuit-type".into(),
            "3".into(),
            "--curve-type".into(),
            "7".into(),
            "--k".into(),
            "1".into(),
        ],
    )?;
    let zkid_s = chain::event_attr(&stored, "store_full_circuit", "zk_id").ok_or_else(|| {
        format!(
            "store_full_circuit has no zk_id (events: {})",
            chain::event_types(&stored).join(",")
        )
    })?;
    let zkid: u64 = zkid_s
        .parse()
        .map_err(|_| format!("zk_id is not a number: {zkid_s}"))?;
    let msg = json!({
        "ligerito": {
            "zkid": zkid,
            "proof": base64::engine::general_purpose::STANDARD.encode(proof),
            "instances": base64::engine::general_purpose::STANDARD.encode(instances),
        }
    });
    let tx = terpd.execute(meter, FROM, &msg)?;
    Ok((zkid, tx))
}
