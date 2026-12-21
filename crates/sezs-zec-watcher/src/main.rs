//! sezs-zec-watcher: init | run | once | status
//!
//!   sezs-zec-watcher init --birthday <height>   create the view-only wallet
//!   sezs-zec-watcher run                        sync + report forever
//!   sezs-zec-watcher once                       one sync + report round
//!   sezs-zec-watcher status                     heights and counts (no keys)

use anyhow::{bail, Result};
use sezs_zec_watcher::config::{check_private_dir, read_private, Config};
use sezs_zec_watcher::report::{Outcome, Reported, Reporter, ScanHit};
use sezs_zec_watcher::scan;
use std::time::Duration;
use zcash_client_backend::data_api::WalletRead;

async fn round(cfg: &Config, reporter: &Reporter) -> Result<()> {
    let mut client = scan::connect(&cfg.lightwalletd).await?;
    let tip = scan::check_chain(&mut client, cfg.network).await?;
    let mut db = scan::open_db(cfg)?;
    scan::sync_once(cfg, &mut client, &mut db).await?;
    let scanned = db
        .chain_height()
        .map_err(|e| anyhow::anyhow!("{e}"))?
        .map(u32::from)
        .unwrap_or(0);
    let mut reported = Reported::load(&cfg.reported_file())?;
    let hits = scan::scan_hits(cfg, scanned.min(tip), cfg.min_conf)?;
    let mut changed = false;
    let fresh: Vec<_> = hits.iter().filter(|h| !reported.keys.contains(&h.key())).collect();
    for hit in fresh {
        let (tag, outcome) = match hit {
            ScanHit::Ticket(t) => (
                format!("tx {} commitment {}… {} zat at {}", t.txid, &t.commitment[..12], t.amount_zat, t.height),
                reporter.report(t).await,
            ),
            ScanHit::Bid(b) => (
                format!("tx {} auction {}… bidder {}… {} zat at {}", b.txid, &b.auction_id[..12], &b.bidder_tag[..12], b.amount_zat, b.height),
                reporter.report_bid(b).await,
            ),
        };
        match outcome {
            Outcome::Done(what) => {
                println!("reported {tag}: {what}");
                reported.keys.insert(hit.key());
                changed = true;
            }
            Outcome::Rejected(why) => {
                eprintln!("REVIEW {tag}: server refused ({why}); payment needs a manual refund or follow-up");
                reported.keys.insert(hit.key());
                changed = true;
            }
            Outcome::Retry(why) => eprintln!("retry {tag}: {why}"),
        }
    }
    if changed {
        reported.save(&cfg.reported_file())?;
    }
    println!("round ok: chain tip {tip}, scanned {scanned}, payments seen {}, reported {}", hits.len(), reported.keys.len());
    Ok(())
}

async fn run_loop(cfg: &Config, reporter: &Reporter) -> Result<()> {
    loop {
        if let Err(e) = round(cfg, reporter).await {
            eprintln!("round failed: {e:#}");
        }
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(cfg.poll_secs)) => {}
            _ = tokio::signal::ctrl_c() => return Ok(()),
        }
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cfg = Config::from_env()?;
    match args.first().map(String::as_str) {
        Some("init") => {
            let birthday = args
                .iter()
                .position(|a| a == "--birthday")
                .and_then(|i| args.get(i + 1))
                .and_then(|s| s.parse::<u32>().ok())
                .ok_or_else(|| anyhow::anyhow!("init needs --birthday <block height before the first ticket payment>"))?;
            scan::init(&cfg, birthday).await?;
            println!("initialised view-only wallet at {} (birthday {birthday})", cfg.wallet_db().display());
        }
        Some(cmd @ ("run" | "once")) => {
            check_private_dir(&cfg.wallet_dir)?;
            if !cfg.wallet_db().exists() {
                bail!("no wallet at {}; run `sezs-zec-watcher init --birthday <height>` first", cfg.wallet_db().display());
            }
            let reporter = Reporter::new(&cfg.server, read_private(&cfg.token_file)?)?;
            println!(
                "sezs-zec-watcher: network {:?}, lightwalletd {}, server {}, min_conf {}",
                cfg.network, cfg.lightwalletd, cfg.server, cfg.min_conf
            );
            if cmd == "once" {
                return round(&cfg, &reporter).await;
            }
            return run_loop(&cfg, &reporter).await;
        }
        Some("status") => {
            let db = scan::open_db(&cfg)?;
            let scanned = db.chain_height().map_err(|e| anyhow::anyhow!("{e}"))?;
            let reported = Reported::load(&cfg.reported_file())?;
            println!("wallet {}: scanned to {:?}, reported {}", cfg.wallet_db().display(), scanned.map(u32::from), reported.keys.len());
        }
        _ => bail!("usage: sezs-zec-watcher init --birthday <height> | run | once | status"),
    }
    Ok(())
}
