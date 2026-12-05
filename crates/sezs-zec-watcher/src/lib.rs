//! SEZS ZEC payment watcher.
//!
//! View-only: it holds a Zcash full viewing key (UFVK), never a spending key.
//! It scans mainnet compact blocks from a lightwalletd server, fetches the full
//! transactions that pay the event wallet, reads each memo and, for a memo
//! `sezs1:<commitment>`, reports `{commitment, txid, amountZat, height}` to
//! sezs-server's loopback watcher channel once the payment has
//! `SEZS_ZEC_MIN_CONF` confirmations. sezs-server decides whether that settles
//! the invoice (quote, underpay tolerance); the watcher only reports.

pub mod config;
pub mod memo;
pub mod params;
pub mod report;
pub mod scan;
