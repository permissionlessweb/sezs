//! Chain scenarios. A missing artifact or a skipped check is a failure.

use std::fs;
use std::path::Path;

use base64::Engine;
use cosmrs::cosmwasm::{MsgExecuteContract, MsgInstantiateContract, MsgStoreCode};
use cosmrs::tx::Msg;
use serde_json::{json, Value};

use crate::chain::{self, Chain, SigMutate};
use crate::{canonical_checkin, frame_checkin, Signer, DEFAULT_HARD_STOP, SIGNATURE_LEN};

const STORE_GAS: u64 = 40_000_000;
const EXEC_GAS: u64 = 2_000_000;

pub fn run(manifest: &Path, artifacts: &Path, terpd: &str) -> Result<(), String> {
    prove_ceiling()?;

    let manifest_json: Value = serde_json::from_str(
        &fs::read_to_string(manifest).map_err(|e| format!("manifest: {e}"))?,
    )
    .map_err(|e| e.to_string())?;
    let root = manifest
        .parent()
        .ok_or("manifest has no parent")?
        .to_path_buf();
    let lcd = str_at(&manifest_json, &["urls", "lcd"])?;
    let chain_id = str_at(&manifest_json, &["chain", "chainId"])?;
    let home = str_at(&manifest_json, &["keyring", "home"])?;
    let artist_addr = str_at(&manifest_json, &["accounts", "artist", "address"])?;

    let chain = Chain {
        lcd: lcd.to_string(),
        chain_id: chain_id.to_string(),
        prefix: "terp".into(),
    };
    let (guest_addr, guest_key) = chain::export_secp(terpd, home, "guest")?;
    let (artist_from_key, artist_key) = chain::export_secp(terpd, home, "artist")?;
    if guest_addr != str_at(&manifest_json, &["accounts", "guest", "address"])? {
        return Err("guest address mismatch".into());
    }
    if artist_from_key != artist_addr {
        return Err("artist address mismatch".into());
    }
    let mut guest = chain.account(&guest_addr, guest_key)?;
    let mut artist = chain.account(artist_addr, artist_key)?;

    let auth_wasm = read_wasm(
        artifacts,
        &["terp_bonsai.wasm", "bonsai_authenticator.wasm", "bonsai-authenticator.wasm"],
    )?;
    let usher_wasm = read_wasm(artifacts, &["bonsai_usher.wasm", "bonsai-usher.wasm"])?;

    let mut payer = Signer::keygen(&root.join("keys/bonsai-payer"), DEFAULT_HARD_STOP)?;
    let payer_pk = payer.public_key();
    let mut usher_key = Signer::keygen(&root.join("keys/bonsai-usher"), DEFAULT_HARD_STOP)?;
    let usher_pk = usher_key.public_key();
    let usher_hex = hex::encode(usher_pk);

    let auth_code = store_code(&chain, &mut guest, &auth_wasm, "store authenticator")?;
    let auth_init = serde_json::to_vec(&json!({
        "pubkey": base64::engine::general_purpose::STANDARD.encode(payer_pk),
    }))
    .map_err(|e| e.to_string())?;
    let auth_addr = instantiate(
        &chain,
        &mut guest,
        auth_code,
        &auth_init,
        "terp-bonsai",
    )?;
    let usher_code = store_code(&chain, &mut guest, &usher_wasm, "store usher")?;
    let usher_msg = serde_json::to_vec(&json!({ "public_key": usher_hex })).map_err(|e| e.to_string())?;
    let usher_addr = instantiate(&chain, &mut guest, usher_code, &usher_msg, "bonsai-usher")?;

    let guest_sender = guest.address.clone();
    let add = chain.secp(
        &mut guest,
        chain::add_authenticator(&guest_sender, &auth_addr, &payer_pk),
        EXEC_GAS,
        "add-bonsai",
        None,
    )?;
    expect_ok("add authenticator", &add)?;
    let auth_id: u64 = chain
        .event_attr(&add.hash, "message", "authenticator_id")?
        .parse()
        .map_err(|e| format!("authenticator id: {e}"))?;

    chain.refresh(&mut guest)?;
    let ok = chain.bonsai(
        &guest,
        &mut payer,
        bank(&guest.address, artist_addr)?,
        EXEC_GAS,
        "bonsai-ok",
        auth_id,
        SigMutate::Keep,
    )?;
    expect_ok("bonsai bank send", &ok)?;

    chain.refresh(&mut guest)?;
    let flipped = chain.bonsai(
        &guest,
        &mut payer,
        bank(&guest.address, artist_addr)?,
        EXEC_GAS,
        "bonsai-flip",
        auth_id,
        SigMutate::FlipLast,
    )?;
    expect_reject("flipped signature", &flipped)?;

    chain.refresh(&mut guest)?;
    let truncated = chain.bonsai(
        &guest,
        &mut payer,
        bank(&guest.address, artist_addr)?,
        EXEC_GAS,
        "bonsai-trunc",
        auth_id,
        SigMutate::Truncate,
    )?;
    expect_reject("truncated signature", &truncated)?;

    let mut wrong = Signer::keygen(&root.join("keys/bonsai-wrong"), 1)?;
    chain.refresh(&mut guest)?;
    let wrong_tx = chain.bonsai(
        &guest,
        &mut payer,
        bank(&guest.address, artist_addr)?,
        EXEC_GAS,
        "bonsai-wrong-key",
        auth_id,
        SigMutate::OtherKey(wrong),
    )?;
    expect_reject("wrong key", &wrong_tx)?;
    // The moved signer is the ceiling-1 key. Reopen it and refuse the next signature.
    wrong = Signer::open(&root.join("keys/bonsai-wrong"))?;
    if wrong.sign(b"second").is_ok() {
        return Err("ceiling 1 released a second signature".into());
    }

    chain.refresh(&mut artist)?;
    let baseline = chain.secp(
        &mut artist,
        bank(artist_addr, &guest.address)?,
        400_000,
        "secp-baseline",
        None,
    )?;
    expect_ok("secp256k1 bank send", &baseline)?;

    let text = canonical_checkin("e2e-bonsai", &usher_hex, "t-1", 1);
    let framed = frame_checkin(text.as_bytes())?;
    let signature = usher_key.sign(&framed).map_err(|e| e.to_string())?;
    if !zpq_sha2_160::verify(&usher_pk, &framed, &signature) {
        return Err("relay rejected a signature it just produced".into());
    }
    if zpq_sha2_160::verify(&usher_pk, text.as_bytes(), &signature) {
        return Err("relay accepted an unframed check-in".into());
    }
    let mut flipped_sig = signature;
    flipped_sig[SIGNATURE_LEN - 1] ^= 0x01;
    if zpq_sha2_160::verify(&usher_pk, &framed, &flipped_sig) {
        return Err("relay accepted a flipped signature".into());
    }
    // Flip first. A later replay of the accepted text would fail before verify.
    chain.refresh(&mut guest)?;
    let flipped_in = execute_checkin(&chain, &mut guest, &usher_addr, &flipped_sig, 1)?;
    expect_reject("flipped check-in", &flipped_in)?;
    chain.refresh(&mut guest)?;
    let check_in = execute_checkin(&chain, &mut guest, &usher_addr, &signature, 1)?;
    expect_ok("usher check-in", &check_in)?;

    let report = json!({
        "authenticator_bank_send": {"sdk_gas": ok.gas_used, "tx_bytes": ok.tx_bytes},
        "secp256k1_bank_send": {"sdk_gas": baseline.gas_used, "tx_bytes": baseline.tx_bytes},
        "usher_check_in": {"sdk_gas": check_in.gas_used, "tx_bytes": check_in.tx_bytes},
        "rejects": {
            "flipped": flipped.code,
            "truncated": truncated.code,
            "wrong_key": wrong_tx.code,
            "flipped_check_in": flipped_in.code,
        },
        "signer_ceiling_1": "refused",
        "authenticator_id": auth_id,
        "note": "ZPQ-SHA2-160 is research code. Do not protect anything of value with it.",
    });
    let path = root.join("bonsai-gas.json");
    fs::write(&path, serde_json::to_vec_pretty(&report).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    println!("{}", serde_json::to_string(&report).map_err(|e| e.to_string())?);
    Ok(())
}

fn prove_ceiling() -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!(
        "bonsai-ceiling-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    let mut signer = Signer::keygen(&dir, 1).map_err(|e| e.to_string())?;
    signer.sign(b"first").map_err(|e| e.to_string())?;
    match signer.sign(b"second") {
        Err(crate::SignError::Budget) => {}
        Ok(_) => return Err("ceiling 1 released a second signature".into()),
        Err(err) => return Err(err.to_string()),
    }
    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

fn store_code(chain: &Chain, account: &mut chain::Account, wasm: &[u8], memo: &str) -> Result<u64, String> {
    let msg = MsgStoreCode {
        sender: account.address.parse().map_err(|e| format!("sender: {e}"))?,
        wasm_byte_code: wasm.to_vec(),
        instantiate_permission: None,
    }
    .to_any()
    .map_err(|e| e.to_string())?;
    let tx = chain.secp(account, msg, STORE_GAS, memo, None)?;
    expect_ok(memo, &tx)?;
    chain
        .event_attr(&tx.hash, "store_code", "code_id")?
        .parse()
        .map_err(|e| format!("code id: {e}"))
}

fn instantiate(
    chain: &Chain,
    account: &mut chain::Account,
    code_id: u64,
    msg: &[u8],
    label: &str,
) -> Result<String, String> {
    let tx_msg = MsgInstantiateContract {
        sender: account.address.parse().map_err(|e| format!("sender: {e}"))?,
        admin: None,
        code_id,
        label: Some(label.into()),
        msg: msg.to_vec(),
        funds: vec![],
    }
    .to_any()
    .map_err(|e| e.to_string())?;
    let tx = chain.secp(account, tx_msg, EXEC_GAS, label, None)?;
    expect_ok(label, &tx)?;
    chain.event_attr(&tx.hash, "instantiate", "_contract_address")
}

fn execute_checkin(
    chain: &Chain,
    account: &mut chain::Account,
    contract: &str,
    signature: &[u8],
    nonce: u64,
) -> Result<chain::TxOutcome, String> {
    let msg = serde_json::to_vec(&json!({
        "check_in": {
            "event_id": "e2e-bonsai",
            "ticket_id": "t-1",
            "nonce": nonce,
            "signature": base64::engine::general_purpose::STANDARD.encode(signature),
        }
    }))
    .map_err(|e| e.to_string())?;
    let tx_msg = MsgExecuteContract {
        sender: account.address.parse().map_err(|e| format!("sender: {e}"))?,
        contract: contract.parse().map_err(|e| format!("contract: {e}"))?,
        msg,
        funds: vec![],
    }
    .to_any()
    .map_err(|e| e.to_string())?;
    chain.secp(account, tx_msg, EXEC_GAS, "usher-check-in", None)
}

fn bank(from: &str, to: &str) -> Result<cosmrs::Any, String> {
    chain::bank_send(from, to, 1)
}

fn expect_ok(what: &str, tx: &chain::TxOutcome) -> Result<(), String> {
    if tx.code != 0 {
        return Err(format!("{what} failed code {} {}", tx.code, tx.log));
    }
    Ok(())
}

fn expect_reject(what: &str, tx: &chain::TxOutcome) -> Result<(), String> {
    if tx.code == 0 {
        return Err(format!("{what} was accepted"));
    }
    Ok(())
}

fn read_wasm(dir: &Path, names: &[&str]) -> Result<Vec<u8>, String> {
    for name in names {
        let path = dir.join(name);
        if path.is_file() {
            return fs::read(&path).map_err(|e| format!("read {}: {e}", path.display()));
        }
    }
    Err(format!("missing {} in {}", names[0], dir.display()))
}

fn str_at<'a>(value: &'a Value, path: &[&str]) -> Result<&'a str, String> {
    let mut cur = value;
    for key in path {
        cur = cur.get(*key).ok_or_else(|| format!("manifest missing {}", path.join(".")))?;
    }
    cur.as_str().ok_or_else(|| format!("manifest {} is not a string", path.join(".")))
}
