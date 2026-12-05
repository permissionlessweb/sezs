//! Rust leg of the e2e environment suite: talk to the *running* ephemeral env
//! (scripts/e2e/env.sh up) through a cw-orch `Daemon`, the same environment
//! type the sezs-orch deploy suite used to put the contracts there.
//!
//! Skips (passes with a note) unless `SEZS_E2E_MANIFEST` points at a live
//! env manifest; `scripts/e2e/env-test.sh` always sets it.
//!
//!   SEZS_E2E_MANIFEST=/tmp/sezs-e2e-…/manifest.json \
//!     cargo test --release -p sezs-orch --test e2e_env -- --nocapture

use cw_orch::daemon::queriers::CosmWasmBase;
use cw_orch::prelude::*;
use serde_json::Value;
use sezs_orch::networks::{chain_info_owned, SEZS_LOCAL_1};

fn manifest() -> Option<Value> {
    let p = std::env::var("SEZS_E2E_MANIFEST").ok()?;
    Some(serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok()?)
}

fn s<'a>(v: &'a Value, path: &str) -> &'a str {
    let mut cur = v;
    for k in path.split('.') {
        cur = &cur[k];
    }
    cur.as_str().unwrap_or_default()
}

fn daemon(m: &Value) -> Daemon {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let mut info = chain_info_owned(SEZS_LOCAL_1);
    info.chain_id = s(m, "chain.chainId").to_string();
    info.grpc_urls = vec![s(m, "urls.grpc").to_string()];
    info.rpc_urls = vec![s(m, "urls.rpc").to_string()];
    info.lcd_url = Some(s(m, "urls.lcd").to_string());
    // Read-only checks sign as the env's throwaway guest key (never printed).
    let mnemonic = std::fs::read_to_string(format!("{}/guest.mnemonic", s(m, "keyring.home")))
        .expect("guest mnemonic in env keyring");
    let mut b = DaemonBuilder::new(info);
    b.load_network(false).is_test(true).mnemonic(mnemonic.trim());
    b.build().expect("cw-orch Daemon against the e2e chain")
}

#[test]
fn e2e_env_chain_contracts_and_roles() {
    let Some(m) = manifest() else {
        eprintln!("SEZS_E2E_MANIFEST not set: no live env, skipping");
        return;
    };
    let chain = daemon(&m);

    // The chain is live and producing blocks.
    let h1 = chain.block_info().unwrap().height;
    chain.wait_blocks(1).unwrap();
    let h2 = chain.block_info().unwrap().height;
    assert!(h2 > h1, "chain is not producing blocks ({h1} -> {h2})");

    // Genesis funded the env's role accounts.
    let guest = Addr::unchecked(s(&m, "accounts.guest.address"));
    let bal = chain.balance(&guest, Some("uterp".into())).unwrap();
    assert!(bal.first().map(|c| !c.amount.is_zero()).unwrap_or(false), "guest not funded");

    // sezs-orch put the event contract on this chain.
    let event = s(&m, "contracts.event");
    let wasm = CosmWasmBase::new(&chain);
    let info = wasm.contract_info(&Addr::unchecked(event)).unwrap();
    assert!(info.code_id > 0, "event contract has no code id");

    // The coordinator the payroll scenarios signed in as is a coordinator on chain.
    let roles: Value = wasm
        .smart_query(&Addr::unchecked(event), &serde_json::json!({"roles": {}}))
        .unwrap();
    let coord = s(&m, "accounts.coord.address");
    let roles_txt = roles.to_string();
    let coord_group = s(&m, "contracts.coordinators");
    assert!(
        roles_txt.contains(coord) || (!coord_group.is_empty() && roles_txt.contains(coord_group)),
        "event roles do not reference the coordinator or its group: {roles_txt}"
    );
    if !coord_group.is_empty() {
        let members: Value = wasm
            .smart_query(&Addr::unchecked(coord_group), &serde_json::json!({"list_members": {}}))
            .unwrap_or(Value::Null);
        if !members.is_null() {
            assert!(members.to_string().contains(coord), "coord not in coordinators group: {members}");
        }
    }

    // Every seeded scenario is recorded in the manifest.
    let sc = m["scenarios"].as_object().expect("scenarios");
    for id in ["event-created", "artist-registration", "artist-payout", "tickets-purchased", "ticket-transfer", "cancel-refund", "email-signin"] {
        assert!(sc.contains_key(id), "scenario {id} missing");
    }
    eprintln!("e2e_env: height {h2}, event {event} code {}, {} scenarios", info.code_id, sc.len());
}
