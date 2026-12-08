//! LCD broadcast against the ephemeral chain. Secp256k1 keys stay in memory.

use std::process::Command;
use std::thread;
use std::time::Duration;

use base64::Engine;
use cosmrs::bank::MsgSend;
use cosmrs::crypto::secp256k1::SigningKey;
use cosmrs::proto::cosmos::tx::v1beta1::TxRaw;
use cosmrs::tx::{self, Fee, Msg, SignDoc, SignerInfo};
use cosmrs::{AccountId, Any, Coin};
use serde_json::Value;

use crate::{Signer, PUBLIC_KEY_LEN, SIGNATURE_LEN};

const TX_EXT: &str = "/terp.smartaccount.v1beta1.TxExtension";
const MSG_ADD: &str = "/terp.smartaccount.v1beta1.MsgAddAuthenticator";

pub struct Chain {
    pub lcd: String,
    pub chain_id: String,
    pub prefix: String,
}

pub struct Account {
    pub address: String,
    pub key: SigningKey,
    pub number: u64,
    pub sequence: u64,
}

#[derive(Debug)]
pub struct TxOutcome {
    pub code: u32,
    pub gas_used: u64,
    pub tx_bytes: usize,
    pub log: String,
    pub hash: String,
}

impl Chain {
    pub fn account(&self, address: &str, key: SigningKey) -> Result<Account, String> {
        let (number, sequence) = self.auth(address)?;
        Ok(Account {
            address: address.to_string(),
            key,
            number,
            sequence,
        })
    }

    pub fn refresh(&self, account: &mut Account) -> Result<(), String> {
        let (number, sequence) = self.auth(&account.address)?;
        account.number = number;
        account.sequence = sequence;
        Ok(())
    }

    fn auth(&self, address: &str) -> Result<(u64, u64), String> {
        let url = format!("{}/cosmos/auth/v1beta1/accounts/{address}", self.lcd);
        let body = http_get(&url)?;
        let value: Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
        let account = &value["account"];
        let base = if account.get("base_account").is_some() {
            &account["base_account"]
        } else {
            account
        };
        let number = json_u64(&base["account_number"])?;
        let sequence = json_u64(&base["sequence"])?;
        Ok((number, sequence))
    }

    pub fn secp(
        &self,
        account: &mut Account,
        msg: Any,
        gas: u64,
        memo: &str,
        extension: Option<Any>,
    ) -> Result<TxOutcome, String> {
        let bytes = self.sign_secp(account, msg, gas, memo, extension)?;
        let outcome = self.broadcast(&bytes)?;
        if outcome.code == 0 {
            account.sequence += 1;
        }
        Ok(outcome)
    }

    pub fn bonsai(
        &self,
        account: &Account,
        signer: &mut Signer,
        msg: Any,
        gas: u64,
        memo: &str,
        authenticator_id: u64,
        mutate: SigMutate,
    ) -> Result<TxOutcome, String> {
        let bytes = self.sign_bonsai(account, signer, msg, gas, memo, authenticator_id, mutate)?;
        self.broadcast(&bytes)
    }

    fn sign_secp(
        &self,
        account: &Account,
        msg: Any,
        gas: u64,
        memo: &str,
        extension: Option<Any>,
    ) -> Result<Vec<u8>, String> {
        let (body, auth) = self.body_auth(account, msg, gas, memo, extension)?;
        let chain_id = self.chain_id.parse().map_err(|e| format!("chain id: {e}"))?;
        let doc = SignDoc::new(&body, &auth, &chain_id, account.number).map_err(|e| e.to_string())?;
        let raw = doc.sign(&account.key).map_err(|e| e.to_string())?;
        raw.to_bytes().map_err(|e| e.to_string())
    }

    fn sign_bonsai(
        &self,
        account: &Account,
        signer: &mut Signer,
        msg: Any,
        gas: u64,
        memo: &str,
        authenticator_id: u64,
        mutate: SigMutate,
    ) -> Result<Vec<u8>, String> {
        let extension = tx_extension(authenticator_id);
        let (body, auth) = self.body_auth(account, msg, gas, memo, Some(extension))?;
        let chain_id = self.chain_id.parse().map_err(|e| format!("chain id: {e}"))?;
        let doc = SignDoc::new(&body, &auth, &chain_id, account.number).map_err(|e| e.to_string())?;
        let sign_bytes = doc.clone().into_bytes().map_err(|e| e.to_string())?;
        if sign_bytes.len() > 4096 {
            return Err(format!("sign bytes {} exceed the host cap", sign_bytes.len()));
        }
        // Match `mutate` once. A second match cannot see it after OtherKey moves the signer.
        let signature = match mutate {
            SigMutate::OtherKey(mut other) => {
                other.sign(&sign_bytes).map_err(|e| e.to_string())?.to_vec()
            }
            SigMutate::Keep => signer.sign(&sign_bytes).map_err(|e| e.to_string())?.to_vec(),
            SigMutate::FlipLast => {
                let mut signature = signer.sign(&sign_bytes).map_err(|e| e.to_string())?;
                let last = signature.len() - 1;
                signature[last] ^= 0x01;
                signature.to_vec()
            }
            SigMutate::Truncate => {
                let mut short = signer.sign(&sign_bytes).map_err(|e| e.to_string())?.to_vec();
                short.pop();
                return finish_raw(&doc, short);
            }
        };
        if signature.len() != SIGNATURE_LEN {
            return Err("signature length".into());
        }
        finish_raw(&doc, signature)
    }

    fn body_auth(
        &self,
        account: &Account,
        msg: Any,
        gas: u64,
        memo: &str,
        extension: Option<Any>,
    ) -> Result<(tx::Body, tx::AuthInfo), String> {
        self.bodies(account, vec![msg], gas, memo, extension)
    }

    pub(crate) fn direct_doc(
        &self,
        account: &Account,
        msgs: Vec<Any>,
        gas: u64,
        memo: &str,
        extension: Option<Any>,
    ) -> Result<SignDoc, String> {
        let (body, auth) = self.bodies(account, msgs, gas, memo, extension)?;
        let chain_id = self.chain_id.parse().map_err(|e| format!("chain id: {e}"))?;
        SignDoc::new(&body, &auth, &chain_id, account.number).map_err(|e| e.to_string())
    }

    /// Broadcast `signature` over `doc`. A delivered success advances the local sequence.
    pub(crate) fn broadcast_doc(
        &self,
        account: &mut Account,
        doc: &SignDoc,
        signature: Vec<u8>,
    ) -> Result<TxOutcome, String> {
        let bytes = finish_raw(doc, signature)?;
        self.broadcast_bytes(account, bytes)
    }

    pub(crate) fn broadcast_bytes(
        &self,
        account: &mut Account,
        tx_bytes: Vec<u8>,
    ) -> Result<TxOutcome, String> {
        let outcome = self.broadcast(&tx_bytes)?;
        if outcome.code == 0 {
            account.sequence += 1;
        }
        Ok(outcome)
    }

    fn bodies(
        &self,
        account: &Account,
        msgs: Vec<Any>,
        gas: u64,
        memo: &str,
        extension: Option<Any>,
    ) -> Result<(tx::Body, tx::AuthInfo), String> {
        let mut body = tx::Body::new(msgs, memo, 0u32);
        if let Some(ext) = extension {
            body.non_critical_extension_options.push(ext);
        }
        let pubkey = account.key.public_key();
        let signer = SignerInfo::single_direct(Some(pubkey), account.sequence);
        let fee = Fee::from_amount_and_gas(coin(u128::from(gas))?, gas);
        Ok((body, signer.auth_info(fee)))
    }

    fn broadcast(&self, tx_bytes: &[u8]) -> Result<TxOutcome, String> {
        let url = format!("{}/cosmos/tx/v1beta1/txs", self.lcd);
        let payload = serde_json::json!({
            "tx_bytes": base64::engine::general_purpose::STANDARD.encode(tx_bytes),
            "mode": "BROADCAST_MODE_SYNC",
        });
        let response = ureq::post(&url)
            .send_json(payload)
            .map_err(|e| format!("broadcast: {e}"))?;
        let value: Value = response.into_json().map_err(|e| e.to_string())?;
        let code = json_u64(&value["tx_response"]["code"]).unwrap_or(0) as u32;
        let hash = value["tx_response"]["txhash"].as_str().unwrap_or("").to_string();
        let log = value["tx_response"]["raw_log"]
            .as_str()
            .unwrap_or("")
            .chars()
            .take(400)
            .collect();
        if code != 0 || hash.is_empty() {
            return Ok(TxOutcome {
                code: if code == 0 { 1 } else { code },
                gas_used: 0,
                tx_bytes: tx_bytes.len(),
                log,
                hash,
            });
        }
        let indexed = self.poll_tx(&hash)?;
        Ok(TxOutcome {
            code: indexed.0,
            gas_used: indexed.1,
            tx_bytes: tx_bytes.len(),
            log: indexed.2,
            hash,
        })
    }

    fn poll_tx(&self, hash: &str) -> Result<(u32, u64, String), String> {
        let url = format!("{}/cosmos/tx/v1beta1/txs/{hash}", self.lcd);
        for _ in 0..40 {
            thread::sleep(Duration::from_millis(500));
            let Ok(body) = http_get(&url) else { continue };
            let value: Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
            if value.get("tx_response").is_none() {
                continue;
            }
            let code = json_u64(&value["tx_response"]["code"]).unwrap_or(0) as u32;
            let gas = json_u64(&value["tx_response"]["gas_used"]).unwrap_or(0);
            let log = value["tx_response"]["raw_log"]
                .as_str()
                .unwrap_or("")
                .chars()
                .take(400)
                .collect();
            return Ok((code, gas, log));
        }
        Err(format!("tx {hash} was not indexed"))
    }

    pub fn event_attr(&self, hash: &str, event: &str, key: &str) -> Result<String, String> {
        let url = format!("{}/cosmos/tx/v1beta1/txs/{hash}", self.lcd);
        let body = http_get(&url)?;
        let value: Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
        let events = value["tx_response"]["events"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        for ev in events {
            if ev["type"].as_str() != Some(event) {
                continue;
            }
            let attrs = ev["attributes"].as_array().cloned().unwrap_or_default();
            for attr in attrs {
                let Some(raw_key) = attr["key"].as_str() else {
                    continue;
                };
                if event_text(raw_key) == key {
                    let raw_value = attr["value"].as_str().ok_or_else(|| format!("empty {key}"))?;
                    return Ok(event_text(raw_value));
                }
            }
        }
        Err(format!("event {event} missing {key}"))
    }
}

pub enum SigMutate {
    Keep,
    FlipLast,
    Truncate,
    OtherKey(Signer),
}

pub fn bank_send(from: &str, to: &str, amount: u128) -> Result<Any, String> {
    MsgSend {
        from_address: parse_id(from)?,
        to_address: parse_id(to)?,
        amount: vec![coin(amount)?],
    }
    .to_any()
    .map_err(|e| e.to_string())
}

pub fn export_secp(terpd: &str, home: &str, name: &str) -> Result<(String, SigningKey), String> {
    let output = Command::new(terpd)
        .args([
            "keys",
            "export",
            name,
            "--unarmored-hex",
            "--unsafe",
            "--yes",
            "--keyring-backend",
            "test",
            "--home",
            home,
        ])
        .output()
        .map_err(|e| format!("terpd export: {e}"))?;
    if !output.status.success() {
        return Err(format!("terpd export {name} failed"));
    }
    let hex = String::from_utf8_lossy(&output.stdout);
    let hex = hex.trim();
    if hex.len() != 64 {
        return Err(format!("terpd export {name} was not 32 bytes"));
    }
    let bytes = hex::decode(hex).map_err(|_| format!("terpd export {name} was not hex"))?;
    let key = SigningKey::from_slice(&bytes).map_err(|e| e.to_string())?;
    let addr_path = format!("{home}/{name}.addr");
    let expected = std::fs::read_to_string(&addr_path)
        .map_err(|e| format!("read {addr_path}: {e}"))?
        .trim()
        .to_string();
    let derived = key
        .public_key()
        .account_id("terp")
        .map_err(|e| e.to_string())?
        .to_string();
    if derived != expected {
        return Err(format!("derived address for {name} does not match the env file"));
    }
    Ok((expected, key))
}

pub fn add_authenticator(sender: &str, contract: &str, public_key: &[u8; PUBLIC_KEY_LEN]) -> Any {
    // CosmwasmAuthenticator requires params to be a JSON object. The 40-byte
    // key is the `pubkey` field. The outer field is `[]byte`, so that object
    // is base64.
    let inner = serde_json::to_vec(&serde_json::json!({
        "pubkey": base64::engine::general_purpose::STANDARD.encode(public_key),
    }))
    .expect("params json");
    let init = serde_json::json!({
        "contract": contract,
        "params": base64::engine::general_purpose::STANDARD.encode(inner),
    });
    let init_bytes = serde_json::to_vec(&init).expect("init json");
    let mut value = Vec::new();
    write_ld(&mut value, 1, sender.as_bytes());
    write_ld(&mut value, 2, b"CosmwasmAuthenticatorV1");
    write_ld(&mut value, 3, &init_bytes);
    Any {
        type_url: MSG_ADD.into(),
        value,
    }
}

fn tx_extension(id: u64) -> Any {
    let mut packed = Vec::new();
    write_varint(&mut packed, id);
    let mut value = Vec::new();
    write_ld(&mut value, 1, &packed);
    Any {
        type_url: TX_EXT.into(),
        value,
    }
}

fn finish_raw(doc: &SignDoc, signature: Vec<u8>) -> Result<Vec<u8>, String> {
    let raw = tx::Raw::from(TxRaw {
        body_bytes: doc.body_bytes.clone(),
        auth_info_bytes: doc.auth_info_bytes.clone(),
        signatures: vec![signature],
    });
    raw.to_bytes().map_err(|e| e.to_string())
}

fn coin(amount: u128) -> Result<Coin, String> {
    Coin::new(amount, "uterp").map_err(|e| e.to_string())
}

fn parse_id(address: &str) -> Result<AccountId, String> {
    address.parse().map_err(|e| format!("address: {e}"))
}

/// SDK 0.50+ LCD encodes event attribute bytes as standard base64.
/// Plain text is left as-is when it is not valid base64 of printable ASCII.
fn event_text(raw: &str) -> String {
    let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(raw) else {
        return raw.to_string();
    };
    match String::from_utf8(bytes) {
        Ok(text) if !text.is_empty() && text.chars().all(|c| c.is_ascii_graphic() || c == ' ') => {
            text
        }
        _ => raw.to_string(),
    }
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

pub(crate) fn http_get(url: &str) -> Result<String, String> {
    ureq::get(url)
        .call()
        .map_err(|e| format!("GET {url}: {e}"))?
        .into_string()
        .map_err(|e| e.to_string())
}

pub(crate) fn write_varint(out: &mut Vec<u8>, mut n: u64) {
    loop {
        let mut b = (n & 0x7f) as u8;
        n >>= 7;
        if n != 0 {
            b |= 0x80;
        }
        out.push(b);
        if n == 0 {
            break;
        }
    }
}

pub(crate) fn write_ld(out: &mut Vec<u8>, field: u32, bytes: &[u8]) {
    write_varint(out, u64::from((field << 3) | 2));
    write_varint(out, bytes.len() as u64);
    out.extend_from_slice(bytes);
}
