//! Loopback-only Bluetooth outpost. Default bind 127.0.0.1:3061.
//!
//! `SEZS_OUTPOST_TRANSPORT=test` selects the in-memory double.
//! Any other value uses the GATT central. `SEZS_OUTPOST_PROBE=1`
//! prints the adapter probe and exits. `SEZS_OUTPOST_SCAN=1` discovers
//! the zcinti service and still connects only to `SEZS_OUTPOST_CONNECT`.
use sezs_outpost::{
    probe_adapters, spawn_outpost_http, DoorTransport, GattCentral, GrantStore, OutpostConfig,
};
use std::path::PathBuf;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let host = std::env::var("SEZS_OUTPOST_HOST").unwrap_or_else(|_| "127.0.0.1".into());
    let port: u16 = std::env::var("SEZS_BLE_HELPER_PORT")
        .or_else(|_| std::env::var("SEZS_OUTPOST_PORT"))
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(3061);
    if host != "127.0.0.1"
        && host != "::1"
        && std::env::var("SEZS_ALLOW_NON_LOOPBACK").ok().as_deref() != Some("1")
    {
        anyhow::bail!("outpost HTTP must bind 127.0.0.1");
    }
    let test_transport = std::env::var("SEZS_OUTPOST_TRANSPORT").ok().as_deref() == Some("test");
    let probe_only = std::env::var("SEZS_OUTPOST_PROBE").ok().as_deref() == Some("1");
    let scan = std::env::var("SEZS_OUTPOST_SCAN").ok().as_deref() == Some("1");
    if probe_only && test_transport {
        anyhow::bail!("probe asks the radio, not the in-memory test transport");
    }
    let transport = if test_transport {
        DoorTransport::in_memory()
    } else {
        match probe_adapters().await {
            Ok(names) => {
                if probe_only {
                    println!("adapters {}", names.len());
                    for name in &names {
                        println!("adapter {name}");
                    }
                    return Ok(());
                }
                DoorTransport::Gatt(GattCentral::ready(
                    names,
                    scan,
                    std::env::var("SEZS_OUTPOST_CONNECT").ok(),
                ))
            }
            Err(err) => {
                if probe_only {
                    println!("radio_blocked {err}");
                    std::process::exit(2);
                }
                DoorTransport::Gatt(GattCentral::blocked(err))
            }
        }
    };
    #[cfg(feature = "gatt")]
    if scan {
        if let DoorTransport::Gatt(central) = &transport {
            let central = central.clone();
            tokio::spawn(async move {
                if let Err(err) = sezs_outpost::gatt_session::serve(central).await {
                    eprintln!("gatt session stopped: {err}");
                }
            });
        }
    }
    let store = GrantStore::open(std::env::var("SEZS_OUTPOST_STORE").ok().map(PathBuf::from));
    let mut cfg = OutpostConfig::loopback(port, store);
    cfg.host = host.clone();
    cfg.transport = transport;
    let spawned = spawn_outpost_http(cfg).await?;
    eprintln!(
        "sezs-outpost listening on http://{} transport {}",
        spawned.local,
        if test_transport {
            "in-memory-test"
        } else {
            "gatt"
        }
    );
    tokio::signal::ctrl_c().await?;
    Ok(())
}
