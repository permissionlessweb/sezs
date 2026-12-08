//! BPQ revoke and the Ed448 authenticator, on a real chain.
//!
//! The policy-check number is the gas delta of two bonsai bank sends, one
//! before `MsgRevokeClassical` and one after. The unit-test figure 1147 metered
//! `AccountAuth` plus `Admit` against a fake code-hash map. The after-send is
//! the same two calls with the wasm code-hash read.

use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use base64::Engine;
use cosmrs::cosmwasm::{MsgInstantiateContract, MsgStoreCode};
use cosmrs::tx::Msg;
use serde_json::{json, Value};

use crate::chain::{self, Chain, SigMutate};
use crate::{Signer, DEFAULT_HARD_STOP};

const BONSAI_CODE_HASH: &str = "f5751c21647e7c0055e78e1b219bb72016ac8a37cbed929a4aca558971985cbe";
const STORE_GAS: u64 = 40_000_000;
const EXEC_GAS: u64 = 3_000_000;
const ED448_GAS: u64 = 20_000_000;
const MSG_REMOVE: &str = "/terp.smartaccount.v1beta1.MsgRemoveAuthenticator";
const MSG_REVOKE: &str = "/terp.smartaccount.v1beta1.MsgRevokeClassical";
const MSG_DEACTIVATE: &str = "/terp.smartaccount.v1beta1.MsgDeactivateBPQ";
const MSG_ADD: &str = "/terp.smartaccount.v1beta1.MsgAddAuthenticator";

pub fn run(manifest: &Path, artifacts: &Path, terpd: &str, ed448_wasm: &Path) -> Result<(), String> {
    let manifest_json: Value = serde_json::from_str(
        &fs::read_to_string(manifest).map_err(|e| format!("manifest: {e}"))?,
    )
    .map_err(|e| e.to_string())?;
    let root = manifest.parent().ok_or("manifest has no parent")?;
    let chain = Chain {
        lcd: str_at(&manifest_json, &["urls", "lcd"])?.to_string(),
        chain_id: str_at(&manifest_json, &["chain", "chainId"])?.to_string(),
        prefix: "terp".into(),
    };
    let home = str_at(&manifest_json, &["keyring", "home"])?;
    let (guest_addr, guest_key) = chain::export_secp(terpd, home, "guest")?;
    let (artist_addr, artist_key) = chain::export_secp(terpd, home, "artist")?;
    if guest_addr != str_at(&manifest_json, &["accounts", "guest", "address"])? {
        return Err("guest address mismatch".into());
    }
    let mut guest = chain.account(&guest_addr, guest_key)?;
    let artist = chain.account(&artist_addr, artist_key)?;
    let sender = guest.address.clone();

    let bonsai_wasm = fs::read(artifacts.join("terp_bonsai.wasm")).map_err(|e| e.to_string())?;
    let ed_wasm = fs::read(ed448_wasm).map_err(|e| format!("ed448 wasm: {e}"))?;
    let script = root.join("ed448_sign.py");
    fs::write(&script, include_str!("ed448_sign.py")).map_err(|e| e.to_string())?;
    let (ed_seed, ed_pub) = ed448_keygen(&script, &root.join("keys/ed448"))?;
    let payer = Signer::keygen(&root.join("keys/bpq-payer"), DEFAULT_HARD_STOP)?;
    let payer_pk = payer.public_key();

    let bonsai_code = store(&chain, &mut guest, &bonsai_wasm, "store-bonsai")?;
    let got_hash = code_hash(&chain, bonsai_code)?;
    if got_hash != BONSAI_CODE_HASH {
        return Err(format!("bonsai code hash {got_hash}"));
    }
    let ed_code = store(&chain, &mut guest, &ed_wasm, "store-ed448")?;
    let bonsai_init = serde_json::to_vec(&json!({
        "pubkey": b64(&payer_pk),
    }))
    .map_err(|e| e.to_string())?;
    let bonsai_addr = instantiate(&chain, &mut guest, bonsai_code, &bonsai_init, "terp-bonsai")?;
    let ed_addr = instantiate(&chain, &mut guest, ed_code, b"{}", "ed448-auth")?;

    let secp_pk = guest.key.public_key().to_bytes();
    if secp_pk.len() != 33 {
        return Err(format!("secp pubkey is {} bytes", secp_pk.len()));
    }
    let bonsai_params = serde_json::to_vec(&json!({"pubkey": b64(&payer_pk)})).map_err(|e| e.to_string())?;
    let ed_params = serde_json::to_vec(&json!({"pubkey": b64(&ed_pub)})).map_err(|e| e.to_string())?;

    let add_bonsai = secp(
        &chain,
        &mut guest,
        wasm_add(&sender, &bonsai_addr, &bonsai_params),
        "add-bonsai",
    )?;
    expect_ok("add bonsai", &add_bonsai)?;
    let bonsai_id: u64 = chain
        .event_attr(&add_bonsai.hash, "message", "authenticator_id")?
        .parse()
        .map_err(|e| format!("bonsai id: {e}"))?;

    let add_ed = secp(
        &chain,
        &mut guest,
        wasm_add(&sender, &ed_addr, &ed_params),
        "add-ed448",
    )?;
    expect_ok("add ed448", &add_ed)?;
    let ed_id: u64 = chain
        .event_attr(&add_ed.hash, "message", "authenticator_id")?
        .parse()
        .map_err(|e| format!("ed448 id: {e}"))?;

    let mut dirty = ed_pub.clone();
    dirty[56] |= 0x01;
    let dirty_params = serde_json::to_vec(&json!({"pubkey": b64(&dirty)})).map_err(|e| e.to_string())?;
    let dirty_add = secp(
        &chain,
        &mut guest,
        wasm_add(&sender, &ed_addr, &dirty_params),
        "add-ed448-dirty",
    )?;
    expect_log("dirty ed448 point", &dirty_add, "canonical")?;

    let ed_ok = ed448_bank(&chain, &mut guest, &script, &ed_seed, &artist.address, ed_id, false, "ed448-ok")?;
    expect_ok("ed448 bank send", &ed_ok)?;
    let ed_bad = ed448_bank(&chain, &mut guest, &script, &ed_seed, &artist.address, ed_id, true, "ed448-bad")?;
    expect_reject("flipped ed448 signature", &ed_bad)?;

    let mut payer_mut = payer;
    chain.refresh(&mut guest)?;
    let before = chain.bonsai(
        &guest,
        &mut payer_mut,
        chain::bank_send(&sender, &artist.address, 1)?,
        EXEC_GAS,
        "bpq-send-before",
        bonsai_id,
        SigMutate::Keep,
    )?;
    expect_ok("bonsai send before revoke", &before)?;

    let leaf = secp(
        &chain,
        &mut guest,
        add_msg(&sender, "AnyOf", &anyof(&secp_pk)),
        "add-anyof",
    )?;
    expect_ok("add classical composite", &leaf)?;
    let leaf_id: u64 = chain
        .event_attr(&leaf.hash, "message", "authenticator_id")?
        .parse()
        .map_err(|e| format!("anyof id: {e}"))?;
    let leaf_revoke = secp(&chain, &mut guest, revoke(&sender), "revoke-blocked")?;
    expect_log("composite classical leaf", &leaf_revoke, "signature verification authenticator is not allowed")?;
    let drop_leaf = secp(&chain, &mut guest, remove(&sender, leaf_id), "drop-anyof")?;
    expect_ok("remove classical composite", &drop_leaf)?;

    let revoked = secp(&chain, &mut guest, revoke(&sender), "revoke")?;
    expect_ok("revoke classical", &revoked)?;
    if pubkey_type(&chain, &sender)?.is_some() {
        return Err("revoke left a public key on the account".into());
    }

    let no_ext = secp(&chain, &mut guest, chain::bank_send(&sender, &artist.address, 1)?, "no-ext")?;
    expect_reject("no-extension send", &no_ext)?;
    let classical = secp_signed_as_auth(&chain, &mut guest, bonsai_id, &artist.address)?;
    expect_reject("classical signature on bonsai id", &classical)?;
    let add_sig = bonsai_msg(
        &chain,
        &mut guest,
        &mut payer_mut,
        add_msg(&sender, "SignatureVerification", &secp_pk),
        bonsai_id,
        "add-secp",
    )?;
    expect_log("add classical leaf", &add_sig, "signature verification authenticator is not allowed")?;
    let add_any = bonsai_msg(
        &chain,
        &mut guest,
        &mut payer_mut,
        add_msg(&sender, "AnyOf", &anyof(&secp_pk)),
        bonsai_id,
        "add-anyof-late",
    )?;
    expect_log("add composite leaf", &add_any, "signature verification authenticator is not allowed")?;
    let select_ed = ed448_bank(&chain, &mut guest, &script, &ed_seed, &artist.address, ed_id, false, "ed448-revoked")?;
    expect_log("revoked account selects ed448", &select_ed, "a top-level bonsai authenticator is required")?;

    chain.refresh(&mut guest)?;
    let after = chain.bonsai(
        &guest,
        &mut payer_mut,
        chain::bank_send(&sender, &artist.address, 1)?,
        EXEC_GAS,
        "bpq-send-after.",
        bonsai_id,
        SigMutate::Keep,
    )?;
    expect_ok("bonsai send after revoke", &after)?;
    if pubkey_type(&chain, &sender)?.is_some() {
        return Err("bonsai send restored a public key".into());
    }
    let policy = after.gas_used as i64 - before.gas_used as i64;

    let remove_last = bonsai_msg(
        &chain,
        &mut guest,
        &mut payer_mut,
        remove(&sender, bonsai_id),
        bonsai_id,
        "remove-last",
    )?;
    expect_log("remove last bonsai", &remove_last, "cannot remove the last post-quantum authenticator")?;

    let off = secp(&chain, &mut guest, deactivate(&sender), "deactivate")?;
    expect_ok("deactivate", &off)?;
    let removed = secp(&chain, &mut guest, remove(&sender, bonsai_id), "remove-after-off")?;
    expect_ok("remove after deactivate", &removed)?;

    let add_again = secp(
        &chain,
        &mut guest,
        wasm_add(&sender, &bonsai_addr, &bonsai_params),
        "add-bonsai-2",
    )?;
    expect_ok("add bonsai again", &add_again)?;
    let bonsai_id_2: u64 = chain
        .event_attr(&add_again.hash, "message", "authenticator_id")?
        .parse()
        .map_err(|e| format!("bonsai id 2: {e}"))?;
    let revoked_2 = secp(&chain, &mut guest, revoke(&sender), "revoke-2")?;
    expect_ok("revoke again", &revoked_2)?;
    let listed = authenticator_rows(&chain, &sender)?;
    if !listed.iter().any(|(id, _)| *id == bonsai_id_2) {
        return Err(format!("id {bonsai_id_2} missing after second revoke: {listed:?}"));
    }

    let same_secp = secp_msgs(
        &chain,
        &mut guest,
        vec![deactivate(&sender), remove(&sender, bonsai_id_2)],
        None,
        "same-secp",
    )?;
    expect_reject("same-tx deactivate+remove without pq auth", &same_secp)?;
    let same_pq = bonsai_msgs(
        &chain,
        &mut guest,
        &mut payer_mut,
        vec![deactivate(&sender), remove(&sender, bonsai_id_2)],
        &[bonsai_id_2, bonsai_id_2],
        "same-pq",
    )?;
    let report = json!({
        "image_note": "caller supplies the chain; this run does not pick a tag",
        "bonsai_code_hash": got_hash,
        "bpq_policy_check_gas": policy,
        "bonsai_send_before_revoke": {"sdk_gas": before.gas_used, "tx_bytes": before.tx_bytes},
        "bonsai_send_after_revoke": {"sdk_gas": after.gas_used, "tx_bytes": after.tx_bytes},
        "ed448_accept": {"sdk_gas": ed_ok.gas_used, "tx_bytes": ed_ok.tx_bytes},
        "unit_test_fake_lookup_gas": 1147,
        "rejects": {
            "dirty_point": dirty_add.code,
            "flipped_ed448": ed_bad.code,
            "classical_leaf_blocks_revoke": leaf_revoke.code,
            "no_extension": no_ext.code,
            "classical_signature": classical.code,
            "add_classical": add_sig.code,
            "add_composite": add_any.code,
            "select_ed448_while_revoked": select_ed.code,
            "remove_last": remove_last.code,
            "same_tx_secp": same_secp.code,
        },
        "same_tx_pq": {
            "code": same_pq.code,
            "sdk_gas": same_pq.gas_used,
            "hash": same_pq.hash,
            "log": same_pq.log,
        },
    });
    println!("{}", serde_json::to_string(&report).map_err(|e| e.to_string())?);
    expect_ok("same-tx deactivate+remove with bonsai", &same_pq)?;
    Ok(())
}

fn store(chain: &Chain, account: &mut chain::Account, wasm: &[u8], memo: &str) -> Result<u64, String> {
    let msg = MsgStoreCode {
        sender: account.address.parse().map_err(|e| format!("sender: {e}"))?,
        wasm_byte_code: wasm.to_vec(),
        instantiate_permission: None,
    }
    .to_any()
    .map_err(|e| e.to_string())?;
    let tx = secp_gas(chain, account, msg, STORE_GAS, memo)?;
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
    let tx = secp_gas(chain, account, tx_msg, EXEC_GAS, label)?;
    expect_ok(label, &tx)?;
    chain.event_attr(&tx.hash, "instantiate", "_contract_address")
}

fn secp(chain: &Chain, account: &mut chain::Account, msg: cosmrs::Any, memo: &str) -> Result<chain::TxOutcome, String> {
    secp_gas(chain, account, msg, EXEC_GAS, memo)
}

fn secp_gas(
    chain: &Chain,
    account: &mut chain::Account,
    msg: cosmrs::Any,
    gas: u64,
    memo: &str,
) -> Result<chain::TxOutcome, String> {
    chain.refresh(account)?;
    let tx = chain.secp(account, msg, gas, memo, None)?;
    if tx.code != 0 {
        let _ = chain.refresh(account);
    }
    Ok(tx)
}

fn secp_msgs(
    chain: &Chain,
    account: &mut chain::Account,
    msgs: Vec<cosmrs::Any>,
    extension: Option<cosmrs::Any>,
    memo: &str,
) -> Result<chain::TxOutcome, String> {
    chain.refresh(account)?;
    let doc = chain.direct_doc(account, msgs, EXEC_GAS, memo, extension)?;
    let raw = doc.sign(&account.key).map_err(|e| e.to_string())?;
    let tx_bytes = raw.to_bytes().map_err(|e| e.to_string())?;
    let tx = chain.broadcast_bytes(account, tx_bytes)?;
    if tx.code != 0 {
        let _ = chain.refresh(account);
    }
    Ok(tx)
}

fn secp_signed_as_auth(
    chain: &Chain,
    account: &mut chain::Account,
    id: u64,
    to: &str,
) -> Result<chain::TxOutcome, String> {
    secp_msgs(
        chain,
        account,
        vec![chain::bank_send(&account.address, to, 1)?],
        Some(extension(&[id])),
        "secp-on-auth",
    )
}

fn ed448_bank(
    chain: &Chain,
    account: &mut chain::Account,
    script: &Path,
    seed: &Path,
    to: &str,
    id: u64,
    flip: bool,
    memo: &str,
) -> Result<chain::TxOutcome, String> {
    chain.refresh(account)?;
    let doc = chain.direct_doc(
        account,
        vec![chain::bank_send(&account.address, to, 1)?],
        ED448_GAS,
        memo,
        Some(extension(&[id])),
    )?;
    let sign_bytes = doc.clone().into_bytes().map_err(|e| e.to_string())?;
    let mut sig = ed448_sign(script, seed, &sign_bytes)?;
    if flip {
        let last = sig.len() - 1;
        sig[last] ^= 0x01;
    }
    let tx = chain.broadcast_doc(account, &doc, sig)?;
    if tx.code != 0 {
        let _ = chain.refresh(account);
    }
    Ok(tx)
}

fn bonsai_msg(
    chain: &Chain,
    account: &mut chain::Account,
    payer: &mut Signer,
    msg: cosmrs::Any,
    id: u64,
    memo: &str,
) -> Result<chain::TxOutcome, String> {
    bonsai_msgs(chain, account, payer, vec![msg], &[id], memo)
}

fn bonsai_msgs(
    chain: &Chain,
    account: &mut chain::Account,
    payer: &mut Signer,
    msgs: Vec<cosmrs::Any>,
    ids: &[u64],
    memo: &str,
) -> Result<chain::TxOutcome, String> {
    chain.refresh(account)?;
    let doc = chain.direct_doc(account, msgs, EXEC_GAS, memo, Some(extension(ids)))?;
    let sign_bytes = doc.clone().into_bytes().map_err(|e| e.to_string())?;
    let sig = payer.sign(&sign_bytes).map_err(|e| e.to_string())?;
    if sig.len() != crate::SIGNATURE_LEN {
        return Err("bonsai signature length".into());
    }
    let tx = chain.broadcast_doc(account, &doc, sig.to_vec())?;
    if tx.code != 0 {
        let _ = chain.refresh(account);
    }
    Ok(tx)
}

fn ed448_keygen(script: &Path, dir: &Path) -> Result<(std::path::PathBuf, Vec<u8>), String> {
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let seed = dir.join("seed");
    let pub_path = dir.join("pub");
    let output = Command::new("python3")
        .args([script.to_str().ok_or("script path")?, "keygen", seed.to_str().unwrap(), pub_path.to_str().unwrap()])
        .output()
        .map_err(|e| format!("ed448 keygen: {e}"))?;
    if !output.status.success() {
        return Err("ed448 keygen failed".into());
    }
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&seed, fs::Permissions::from_mode(0o600)).map_err(|e| e.to_string())?;
    let pub_bytes = fs::read(&pub_path).map_err(|e| e.to_string())?;
    if pub_bytes.len() != 57 {
        return Err(format!("ed448 public key is {} bytes", pub_bytes.len()));
    }
    Ok((seed, pub_bytes))
}

fn ed448_sign(script: &Path, seed: &Path, message: &[u8]) -> Result<Vec<u8>, String> {
    let mut child = Command::new("python3")
        .arg(script)
        .arg("sign")
        .arg(seed)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("ed448 sign: {e}"))?;
    child
        .stdin
        .take()
        .ok_or("ed448 sign stdin")?
        .write_all(message)
        .map_err(|e| e.to_string())?;
    let output = child.wait_with_output().map_err(|e| e.to_string())?;
    if !output.status.success() || output.stdout.len() != 114 {
        return Err(format!("ed448 sign failed, {} bytes", output.stdout.len()));
    }
    Ok(output.stdout)
}

fn code_hash(chain: &Chain, code_id: u64) -> Result<String, String> {
    let body = chain::http_get(&format!("{}/cosmwasm/wasm/v1/code/{code_id}", chain.lcd))?;
    let value: Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
    let raw = value["code_info"]["data_hash"]
        .as_str()
        .ok_or("code info has no data_hash")?;
    Ok(normalize_hash(raw))
}

fn normalize_hash(raw: &str) -> String {
    let text = raw.trim();
    if text.len() == 64 && text.chars().all(|c| c.is_ascii_hexdigit()) {
        return text.to_ascii_lowercase();
    }
    if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(text) {
        if bytes.len() == 32 {
            return hex::encode(bytes);
        }
    }
    text.to_ascii_lowercase()
}

fn authenticator_rows(chain: &Chain, address: &str) -> Result<Vec<(u64, String)>, String> {
    let body = chain::http_get(&format!(
        "{}/terp/smartaccount/authenticators/{address}",
        chain.lcd
    ))?;
    let value: Value = serde_json::from_str(&body).map_err(|e| format!("authenticators: {e}: {body}"))?;
    let rows = value["account_authenticators"].as_array().cloned().unwrap_or_default();
    let mut out = Vec::new();
    for row in rows {
        let id = json_u64(&row["id"])?;
        let typ = row["type"].as_str().unwrap_or("").to_string();
        out.push((id, typ));
    }
    Ok(out)
}

fn json_u64(value: &Value) -> Result<u64, String> {
    if let Some(n) = value.as_u64() {
        return Ok(n);
    }
    if let Some(s) = value.as_str() {
        return s.parse().map_err(|e| format!("u64: {e}"));
    }
    Err("missing u64".into())
}

fn pubkey_type(chain: &Chain, address: &str) -> Result<Option<String>, String> {
    let body = chain::http_get(&format!("{}/cosmos/auth/v1beta1/accounts/{address}", chain.lcd))?;
    let value: Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
    let account = &value["account"];
    let base = if account.get("base_account").is_some() {
        &account["base_account"]
    } else {
        account
    };
    let key = &base["pub_key"];
    if key.is_null() || key.as_object().map(|o| o.is_empty()).unwrap_or(false) {
        return Ok(None);
    }
    Ok(Some(key["@type"].as_str().unwrap_or("present").to_string()))
}

fn wasm_add(sender: &str, contract: &str, params_json: &[u8]) -> cosmrs::Any {
    let init = serde_json::to_vec(&json!({
        "contract": contract,
        "params": b64(params_json),
    }))
    .expect("init json");
    add_msg(sender, "CosmwasmAuthenticatorV1", &init)
}

fn add_msg(sender: &str, typ: &str, data: &[u8]) -> cosmrs::Any {
    let mut value = Vec::new();
    chain::write_ld(&mut value, 1, sender.as_bytes());
    chain::write_ld(&mut value, 2, typ.as_bytes());
    chain::write_ld(&mut value, 3, data);
    cosmrs::Any {
        type_url: MSG_ADD.into(),
        value,
    }
}

fn remove(sender: &str, id: u64) -> cosmrs::Any {
    let mut value = Vec::new();
    chain::write_ld(&mut value, 1, sender.as_bytes());
    chain::write_varint(&mut value, u64::from(2u32 << 3));
    chain::write_varint(&mut value, id);
    cosmrs::Any {
        type_url: MSG_REMOVE.into(),
        value,
    }
}

fn revoke(signer: &str) -> cosmrs::Any {
    named(MSG_REVOKE, signer)
}

fn deactivate(signer: &str) -> cosmrs::Any {
    named(MSG_DEACTIVATE, signer)
}

fn named(type_url: &str, signer: &str) -> cosmrs::Any {
    let mut value = Vec::new();
    chain::write_ld(&mut value, 1, signer.as_bytes());
    cosmrs::Any {
        type_url: type_url.into(),
        value,
    }
}

fn anyof(pk33: &[u8]) -> Vec<u8> {
    // AnyOf rejects a single child. Both children are classical, so the
    // composite is still a classical leaf.
    let child = json!({"type": "SignatureVerification", "config": b64(pk33)});
    serde_json::to_vec(&json!([child.clone(), child])).expect("anyof json")
}

fn extension(ids: &[u64]) -> cosmrs::Any {
    let mut packed = Vec::new();
    for id in ids {
        chain::write_varint(&mut packed, *id);
    }
    let mut value = Vec::new();
    chain::write_ld(&mut value, 1, &packed);
    cosmrs::Any {
        type_url: "/terp.smartaccount.v1beta1.TxExtension".into(),
        value,
    }
}

fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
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

fn expect_log(what: &str, tx: &chain::TxOutcome, needle: &str) -> Result<(), String> {
    if tx.code == 0 || !tx.log.contains(needle) {
        return Err(format!("{what} code {} log {}", tx.code, tx.log));
    }
    Ok(())
}

fn str_at<'a>(value: &'a Value, path: &[&str]) -> Result<&'a str, String> {
    let mut cur = value;
    for key in path {
        cur = cur.get(*key).ok_or_else(|| format!("manifest missing {}", path.join(".")))?;
    }
    cur.as_str()
        .ok_or_else(|| format!("manifest {} is not a string", path.join(".")))
}
