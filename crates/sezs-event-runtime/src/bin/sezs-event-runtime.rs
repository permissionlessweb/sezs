//! Loopback event runtime. Default bind 127.0.0.1:3062.
//!
//! Prints the public node id only. A seed file is written only when
//! `SEZS_EVENT_RUNTIME_IDENTITY` is set.
use sezs_event_runtime::{spawn_runtime, NodeIdentity, RuntimeConfig, INTERACTION};
use std::path::PathBuf;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let host = std::env::var("SEZS_EVENT_RUNTIME_HOST").unwrap_or_else(|_| "127.0.0.1".into());
    let port: u16 = std::env::var("SEZS_EVENT_RUNTIME_PORT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(3062);
    if host != "127.0.0.1"
        && host != "::1"
        && std::env::var("SEZS_ALLOW_NON_LOOPBACK").ok().as_deref() != Some("1")
    {
        anyhow::bail!("event runtime HTTP must bind 127.0.0.1");
    }
    let identity = match std::env::var("SEZS_EVENT_RUNTIME_IDENTITY") {
        Ok(path) => NodeIdentity::load_or_create(&PathBuf::from(path))?,
        Err(_) => NodeIdentity::generate(),
    };
    let node_id = identity.node_id();
    let mut cfg = RuntimeConfig::loopback(port, identity);
    cfg.host = host;
    let spawned = spawn_runtime(cfg).await?;
    println!("node {node_id}");
    eprintln!("sezs-event-runtime listening on http://{}", spawned.local);
    eprintln!("{INTERACTION}");
    tokio::signal::ctrl_c().await?;
    Ok(())
}
