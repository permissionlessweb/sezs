//! sezs-ict-chain: the chain leg of the SEZS ephemeral e2e environment.
//!
//! Spawns a single-validator Terp chain in Docker through **ict-rs**
//! (`TestChain`), funds the env's role addresses at genesis, proves the
//! **ict-rs-cw-orch** bridge by building a cw-orch `Daemon` from the running
//! chain (`daemon_builder_from_chain`) and querying it, writes a chain
//! descriptor (`--out`), then holds the chain until SIGINT/SIGTERM or the
//! stop file appears, and tears every container and network down.
//!
//! The SEZS contracts are deployed by `sezs-orch-deploy` (the cw-orch deploy
//! suite in crates/) against the descriptor this binary writes. Two processes,
//! one chain: ict-rs pins its cw-orch/cosmrs forks by local path while the
//! sezs crates pin the same forks by git rev, so they cannot share one cargo
//! graph yet (see docs/E2E-ENV.md, "Remaining work").
//!
//! Never prints key material. Ports are published on 127.0.0.1 only.
//!
//! Env:
//!   SEZS_E2E_GENESIS_ADDRS          comma list of terp1… addresses to fund
//!   SEZS_E2E_BRIDGE_MNEMONIC_FILE   mnemonic (0600) for the bridge Daemon check
//!   SEZS_E2E_CHAIN_ID               default sezs-local-1 (sezs-orch's local id)
//!   SEZS_E2E_ID                     unique env id (container / network names)
//!   TERP_IMAGE_REPO / TERP_IMAGE_VERSION   terp-core image (ict-rs image_env)

use std::path::PathBuf;
use std::time::{Duration, Instant};

use ict_rs::chain::Chain;
use ict_rs::prelude::{terp_chain_config, GenesisStyle};
use ict_rs::testing::{TestChain, TestChainConfig};
use ict_rs::tx::WalletAmount;
use serde_json::json;

fn env(k: &str) -> Option<String> {
    std::env::var(k).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn arg(name: &str) -> Option<String> {
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        if a == name {
            return it.next();
        }
    }
    None
}

fn write_json(path: &PathBuf, v: &serde_json::Value) -> anyhow::Result<()> {
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(v)?)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    // Loopback publishing is not optional for this environment.
    std::env::set_var("ICT_PUBLISH_HOST", "127.0.0.1");
    std::env::remove_var("ICT_KEEP_CONTAINERS");
    if env("ICT_MOCK").as_deref() == Some("1") {
        anyhow::bail!("sezs-ict-chain refuses ICT_MOCK=1: the environment must run a real chain");
    }

    let out = PathBuf::from(arg("--out").ok_or_else(|| anyhow::anyhow!("--out <chain.json> is required"))?);
    let stop_file = arg("--stop-file").map(PathBuf::from);
    let id = env("SEZS_E2E_ID").unwrap_or_else(|| format!("{}", std::process::id()));
    let test_name = format!("sezs-e2e-{id}");
    let chain_id = env("SEZS_E2E_CHAIN_ID").unwrap_or_else(|| "sezs-local-1".into());

    let wallets: Vec<WalletAmount> = env("SEZS_E2E_GENESIS_ADDRS")
        .unwrap_or_default()
        .split(',')
        .map(|s| s.trim())
        .filter(|s| s.starts_with("terp1"))
        .map(|a| WalletAmount { address: a.to_string(), denom: "uterp".into(), amount: 1_000_000_000_000 })
        .collect();

    let mut cfg = terp_chain_config();
    cfg.chain_id = chain_id.clone();
    cfg.name = "terp".into();
    // terp-core v6.5 images keep the pre-0.50 subcommand names under
    // `terpd genesis` (add-genesis-account / gentx / collect-gentxs), which is
    // ict-rs GenesisStyle::Legacy; terp_chain_config() defaults to Modern.
    cfg.genesis_style = match env("SEZS_E2E_GENESIS_STYLE").as_deref() {
        Some("modern") => GenesisStyle::Modern,
        _ => GenesisStyle::Legacy,
    };
    // cw-orch signs each deploy tx with timeout height = head + 10.
    // terp_chain_config() uses 200ms blocks, so that window is 2 seconds and
    // storing the event wasm expires it (code 30: timeout height behind the
    // block). configure_peers writes timeout_commit from block_time after the
    // 200ms config override, so this value is the one the node runs.
    cfg.block_time = "2s".into();
    // The measured verifying-key body is 178082816 bytes. ValidateBasic reads
    // MAX_CIRCUIT_SIZE; feat/circuit-upload-limit also reads wasm.max_circuit_size.
    // CometBFT v0.40 rejects block.MaxBytes above 104857600, so genesis max_bytes
    // is left alone: 256MiB there prevents the node from starting, and the body
    // is already larger than that cap.
    cfg.env.push(("MAX_CIRCUIT_SIZE".into(), CIRCUIT_BYTE_LIMIT.to_string()));
    if let Some(toml) = cfg.config_file_overrides.get_mut("config/config.toml") {
        toml["rpc"]["max_body_bytes"] = json!(CIRCUIT_BYTE_LIMIT);
        toml["mempool"]["max_tx_bytes"] = json!(CIRCUIT_BYTE_LIMIT);
    }
    if let Some(app) = cfg.config_file_overrides.get_mut("config/app.toml") {
        app["grpc"]["max-recv-msg-size"] = json!(CIRCUIT_BYTE_LIMIT);
        app["grpc"]["max-send-msg-size"] = json!(CIRCUIT_BYTE_LIMIT);
        app["wasm"]["max_circuit_size"] = json!(CIRCUIT_BYTE_LIMIT);
    }
    let image = cfg.images.first().map(|i| format!("{}:{}", i.repository, i.version)).unwrap_or_default();

    let t0 = Instant::now();
    eprintln!("[ict-chain] starting {chain_id} on {image} via ict-rs (test={test_name}, wallets={})", wallets.len());
    let mut tc = match TestChain::setup(
        &test_name,
        TestChainConfig { chain_config: cfg, num_validators: 1, num_full_nodes: 0, genesis_wallets: wallets.clone() },
    )
    .await
    {
        Ok(tc) => tc,
        Err(e) => {
            // setup() failed before a TestChain existed, so nothing owns the
            // containers it may have created: remove them by name here.
            eprintln!("[ict-chain] setup failed: {e}");
            docker_sweep(&test_name);
            let _ = write_json(&out, &json!({"ok": false, "error": format!("ict-rs setup: {e}")}));
            return Err(e.into());
        }
    };

    let result = run(&mut tc, &out, stop_file.as_ref(), &chain_id, &image, &test_name, t0).await;
    if let Err(e) = &result {
        eprintln!("[ict-chain] error: {e:#}");
        let _ = write_json(&out, &json!({"ok": false, "error": format!("{e:#}")}));
    }
    eprintln!("[ict-chain] tearing down containers and network");
    let cleaned = tc.cleanup().await;
    docker_sweep(&test_name);
    cleaned?;
    eprintln!("[ict-chain] down");
    result
}

/// 256MiB. Client `MAX_CIRCUIT_SIZE`, node `wasm.max_circuit_size`, and the
/// mempool, rpc, and grpc caps. Not genesis `max_bytes`: CometBFT v0.40 rejects
/// a block above 104857600 bytes.
const CIRCUIT_BYTE_LIMIT: u64 = 268_435_456;

/// Remove every container / network / volume whose name carries this env's test name.
fn docker_sweep(test_name: &str) {
    let docker = if std::path::Path::new("/usr/local/bin/docker").is_file() { "/usr/local/bin/docker" } else { "docker" };
    let list = |args: &[&str]| -> Vec<String> {
        std::process::Command::new(docker).args(args).output().ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).split_whitespace().map(String::from).collect())
            .unwrap_or_default()
    };
    let filter = format!("name={test_name}");
    for c in list(&["ps", "-aq", "--filter", &filter]) {
        let _ = std::process::Command::new(docker).args(["rm", "-f", &c]).output();
    }
    for n in list(&["network", "ls", "-q", "--filter", &filter]) {
        let _ = std::process::Command::new(docker).args(["network", "rm", &n]).output();
    }
    for v in list(&["volume", "ls", "-q", "--filter", &filter]) {
        let _ = std::process::Command::new(docker).args(["volume", "rm", &v]).output();
    }
}

async fn run(
    tc: &mut TestChain,
    out: &PathBuf,
    stop_file: Option<&PathBuf>,
    chain_id: &str,
    image: &str,
    test_name: &str,
    t0: Instant,
) -> anyhow::Result<()> {
    // Two blocks past genesis before anyone talks to it.
    let h0 = tc.chain.height().await?;
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        let h = tc.chain.height().await.unwrap_or(0);
        if h >= h0 + 2 {
            break;
        }
        if Instant::now() > deadline {
            anyhow::bail!("chain did not produce blocks within 120s");
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }

    let info = ict_rs_cw_orch::chain_info_from_cosmos(&tc.chain)?;
    let node = tc.chain.primary_node()?;
    let containers: Vec<String> = tc.chain.container_ids().into_iter().map(|c| c.0).collect();

    // Bridge proof: a cw-orch Daemon built from the ict-rs chain answers.
    let bridge = match env("SEZS_E2E_BRIDGE_MNEMONIC_FILE") {
        Some(p) => {
            let mnemonic = std::fs::read_to_string(&p)
                .map_err(|e| anyhow::anyhow!("bridge mnemonic file: {}", e.kind()))?
                .trim()
                .to_string();
            let builder = ict_rs_cw_orch::daemon_builder_from_chain(&tc.chain, Some(&mnemonic))?;
            drop(mnemonic);
            tokio::task::spawn_blocking(move || -> anyhow::Result<serde_json::Value> {
                use cw_orch::prelude::*;
                let daemon = builder.build()?;
                let block = daemon.block_info()?;
                let sender = daemon.sender_addr().to_string();
                let bal = daemon.balance(&daemon.sender_addr(), Some("uterp".to_string()))?;
                let uterp = bal.first().map(|c| c.amount.to_string()).unwrap_or_default();
                Ok(json!({
                    "crate": "ict-rs-cw-orch",
                    "fn": "daemon_builder_from_chain",
                    "daemon_ok": true,
                    "height": block.height,
                    "sender": sender,
                    "sender_uterp": uterp,
                }))
            })
            .await??
        }
        None => json!({"crate": "ict-rs-cw-orch", "daemon_ok": false, "reason": "no SEZS_E2E_BRIDGE_MNEMONIC_FILE"}),
    };

    let desc = json!({
        "ok": true,
        "runtime": "ict-rs docker",
        "chainId": chain_id,
        "image": image,
        "testName": test_name,
        "containers": containers,
        "denom": info.gas_denom,
        "gasPrice": info.gas_price,
        "bech32": info.network_info.pub_address_prefix,
        "rpc": info.rpc_urls.first().cloned().unwrap_or_default(),
        "grpc": info.grpc_urls.first().cloned().unwrap_or_default(),
        "lcd": info.lcd_url.clone().unwrap_or_default(),
        "hostPorts": {
            "rpc": node.host_rpc_port, "grpc": node.host_grpc_port,
            "api": node.host_api_port, "p2p": node.host_p2p_port,
        },
        "bridge": bridge,
        "startupSecs": t0.elapsed().as_secs_f64(),
        "pid": std::process::id(),
    });
    write_json(out, &desc)?;
    eprintln!("[ict-chain] ready in {:.1}s: rpc={} grpc={} lcd={}", t0.elapsed().as_secs_f64(),
        desc["rpc"].as_str().unwrap_or(""), desc["grpc"].as_str().unwrap_or(""), desc["lcd"].as_str().unwrap_or(""));

    // Hold until asked to stop.
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => { eprintln!("[ict-chain] SIGINT"); break; }
            _ = term.recv() => { eprintln!("[ict-chain] SIGTERM"); break; }
            _ = tokio::time::sleep(Duration::from_millis(500)) => {
                if let Some(f) = stop_file { if f.exists() { eprintln!("[ict-chain] stop file"); break; } }
            }
        }
    }
    Ok(())
}
