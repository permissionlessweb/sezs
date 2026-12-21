//! Chain side: lightwalletd connection, compact-block sync, transaction
//! enhancement (to read memos), and memo-matched receipts from the wallet DB.

use crate::config::{check_private_dir, read_private, Config, Net};
use crate::memo::{bid_of, commitment_of, link_tag_of, memo_text};
use crate::report::{BidHit, Hit, ScanHit};
use anyhow::{anyhow, ensure, Context, Result};
use rand::{rand_core::UnwrapErr, rngs::SysRng};
use std::collections::{BTreeMap, BTreeSet};
use std::convert::Infallible;
use std::sync::Mutex;
use std::time::Duration;
use tonic::transport::{Channel, ClientTlsConfig, Endpoint};
use zcash_client_backend::data_api::chain::{error as chain_error, BlockCache, BlockSource};
use zcash_client_backend::data_api::scanning::ScanRange;
use zcash_client_backend::data_api::wallet::decrypt_and_store_transaction;
use zcash_client_backend::data_api::{
    AccountBirthday, AccountPurpose, TransactionDataRequest, TransactionStatus, WalletRead,
    WalletWrite,
};
use zcash_client_backend::proto::compact_formats::CompactBlock;
use zcash_client_backend::proto::service::{
    self, compact_tx_streamer_client::CompactTxStreamerClient,
};
use zcash_client_sqlite::{util::SystemClock, wallet::init::init_wallet_db, WalletDb};
use zcash_keys::keys::UnifiedFullViewingKey;
use zcash_primitives::transaction::{Transaction, TxId};
use crate::params::WatchParams;
use zcash_protocol::consensus::{BlockHeight, BranchId, Network};

pub type Db = WalletDb<rusqlite::Connection, WatchParams, SystemClock, UnwrapErr<SysRng>>;
pub type Client = CompactTxStreamerClient<Channel>;

pub fn params(net: Net) -> WatchParams {
    match net {
        Net::Main => WatchParams::Std(Network::MainNetwork),
        Net::Test => WatchParams::Std(Network::TestNetwork),
        #[cfg(feature = "regtest")]
        Net::Regtest => WatchParams::Regtest(crate::params::regtest()),
    }
}

pub async fn connect(url: &str) -> Result<Client> {
    let mut ep = Endpoint::from_shared(url.to_string())
        .context("SEZS_ZEC_LIGHTWALLETD is not a URL")?
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(120));
    if let Some(rest) = url.strip_prefix("https://") {
        let host = rest.split([':', '/']).next().unwrap_or("").to_string();
        ep = ep.tls_config(
            ClientTlsConfig::new()
                .domain_name(host)
                .assume_http2(true)
                .with_webpki_roots(),
        )?;
    }
    Ok(CompactTxStreamerClient::new(ep.connect().await?))
}

/// The server must serve the chain we expect (lightwalletd says "main"/"test").
pub async fn check_chain(client: &mut Client, net: Net) -> Result<u32> {
    let info = client.get_lightd_info(service::Empty {}).await?.into_inner();
    let ok = match net {
        Net::Main => info.chain_name == "main",
        Net::Test => info.chain_name == "test",
        // zakurad reports its regtest chain as "test"; the URL is loopback-only (config).
        #[cfg(feature = "regtest")]
        Net::Regtest => info.chain_name == "regtest" || info.chain_name == "test",
    };
    let want = match net {
        Net::Main => "main",
        Net::Test => "test",
        #[cfg(feature = "regtest")]
        Net::Regtest => "regtest",
    };
    ensure!(
        ok,
        "lightwalletd serves chain {:?}, expected {want}",
        info.chain_name
    );
    let tip = client
        .get_latest_block(service::ChainSpec::default())
        .await?
        .into_inner()
        .height;
    Ok(u32::try_from(tip)?)
}

pub fn open_db(cfg: &Config) -> Result<Db> {
    WalletDb::for_path(cfg.wallet_db(), params(cfg.network), SystemClock, UnwrapErr(SysRng))
        .map_err(|e| anyhow!("open wallet db: {e}"))
}

/// Parse a UFVK for the configured network. Errors never echo the key.
pub fn parse_ufvk(s: &str, net: Net) -> Result<UnifiedFullViewingKey> {
    let lower = s.to_ascii_lowercase();
    ensure!(
        !(lower.starts_with("secret-") || lower.contains("spending") || lower.split_whitespace().count() >= 12),
        "the key file looks like a spending key or seed phrase; the watcher takes a full viewing key (uview1...) only"
    );
    UnifiedFullViewingKey::decode(&params(net), s).map_err(|_| {
        anyhow!(
            "the key file does not hold a {} unified full viewing key (uview1... for mainnet)",
            match net {
                Net::Main => "mainnet",
                Net::Test => "testnet",
                #[cfg(feature = "regtest")]
                Net::Regtest => "regtest",
            }
        )
    })
}

/// Create the view-only wallet: UFVK from its file, birthday tree state from lightwalletd.
pub async fn init(cfg: &Config, birthday: u32) -> Result<()> {
    check_private_dir(&cfg.wallet_dir)?;
    ensure!(
        !cfg.wallet_db().exists(),
        "{} already exists; the watcher is initialised",
        cfg.wallet_db().display()
    );
    let ufvk_text = read_private(&cfg.ufvk_file)?;
    let ufvk = parse_ufvk(&ufvk_text, cfg.network)?;
    drop(ufvk_text);
    let mut client = connect(&cfg.lightwalletd).await?;
    let tip = check_chain(&mut client, cfg.network).await?;
    ensure!(birthday > 1 && birthday <= tip, "birthday {birthday} must be at or below the chain tip {tip}");
    let ts = client
        .get_tree_state(service::BlockId {
            height: u64::from(birthday - 1),
            ..Default::default()
        })
        .await?
        .into_inner();
    let birthday = AccountBirthday::from_treestate(ts, Some(BlockHeight::from_u32(tip)))
        .map_err(|_| anyhow!("lightwalletd returned an unusable tree state"))?;
    let mut db = open_db(cfg)?;
    init_wallet_db(&mut db, None).map_err(|e| anyhow!("init wallet db: {e}"))?;
    db.import_account_ufvk("sezs-event-wallet", &ufvk, &birthday, AccountPurpose::ViewOnly, None)
        .map_err(|e| anyhow!("import viewing key: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(cfg.wallet_db(), std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

/// Compact blocks held only for one sync round.
#[derive(Default)]
pub struct MemCache {
    blocks: Mutex<Vec<CompactBlock>>,
}

fn h(b: &CompactBlock) -> BlockHeight {
    BlockHeight::from_u32(b.height as u32)
}

impl BlockSource for MemCache {
    type Error = Infallible;

    fn with_blocks<F, WalletErrT>(
        &self,
        from_height: Option<BlockHeight>,
        limit: Option<usize>,
        mut with_block: F,
    ) -> Result<(), chain_error::Error<WalletErrT, Self::Error>>
    where
        F: FnMut(CompactBlock) -> Result<(), chain_error::Error<WalletErrT, Self::Error>>,
    {
        let mut blocks: Vec<CompactBlock> = self
            .blocks
            .lock()
            .expect("cache lock")
            .iter()
            .filter(|b| from_height.is_none_or(|f| h(b) >= f))
            .cloned()
            .collect();
        blocks.sort_by_key(|b| b.height);
        for b in blocks.into_iter().take(limit.unwrap_or(usize::MAX)) {
            with_block(b)?;
        }
        Ok(())
    }
}

#[async_trait::async_trait]
impl BlockCache for MemCache {
    fn get_tip_height(&self, range: Option<&ScanRange>) -> Result<Option<BlockHeight>, Self::Error> {
        let g = self.blocks.lock().expect("cache lock");
        Ok(g
            .iter()
            .filter(|b| range.is_none_or(|r| r.block_range().contains(&h(b))))
            .map(h)
            .max())
    }

    async fn read(&self, range: &ScanRange) -> Result<Vec<CompactBlock>, Self::Error> {
        let mut v: Vec<CompactBlock> = self
            .blocks
            .lock()
            .expect("cache lock")
            .iter()
            .filter(|b| range.block_range().contains(&h(b)))
            .cloned()
            .collect();
        v.sort_by_key(|b| b.height);
        Ok(v)
    }

    async fn insert(&self, mut compact_blocks: Vec<CompactBlock>) -> Result<(), Self::Error> {
        self.blocks.lock().expect("cache lock").append(&mut compact_blocks);
        Ok(())
    }

    async fn delete(&self, range: ScanRange) -> Result<(), Self::Error> {
        self.blocks
            .lock()
            .expect("cache lock")
            .retain(|b| !range.block_range().contains(&h(b)));
        Ok(())
    }
}

async fn fetch_tx(
    client: &mut Client,
    net: WatchParams,
    tip: BlockHeight,
    txid: TxId,
) -> Result<Option<(Transaction, Option<BlockHeight>)>> {
    let req = service::TxFilter {
        hash: txid.as_ref().to_vec(),
        ..Default::default()
    };
    let raw = match client.get_transaction(req).await {
        Ok(r) => r.into_inner(),
        Err(s) if s.code() == tonic::Code::NotFound => return Ok(None),
        Err(s) => return Err(s.into()),
    };
    let mined = (raw.height > 0 && raw.height <= u64::from(u32::MAX))
        .then(|| BlockHeight::from_u32(raw.height as u32));
    let tx = Transaction::read(&raw.data[..], BranchId::for_height(&net, mined.unwrap_or(tip)))?;
    Ok(Some((tx, mined)))
}

/// Fetch full transactions the scan flagged, so their memos are stored.
pub async fn enhance(client: &mut Client, db: &mut Db, net: WatchParams) -> Result<()> {
    let Some(tip) = db.chain_height().map_err(|e| anyhow!("{e}"))? else {
        return Ok(());
    };
    let mut done = BTreeSet::new();
    loop {
        let mut fresh = false;
        for req in db.transaction_data_requests().map_err(|e| anyhow!("{e}"))? {
            if !done.insert(req.clone()) {
                continue;
            }
            fresh = true;
            match &req {
                TransactionDataRequest::GetStatus(txid) => {
                    let status = match fetch_tx(client, net, tip, *txid).await? {
                        None => TransactionStatus::TxidNotRecognized,
                        Some((_, None)) => TransactionStatus::NotInMainChain,
                        Some((_, Some(h))) => TransactionStatus::Mined(h),
                    };
                    db.set_transaction_status(*txid, status).map_err(|e| anyhow!("{e}"))?;
                }
                TransactionDataRequest::Enhancement(txid) => match fetch_tx(client, net, tip, *txid).await? {
                    None => db
                        .set_transaction_status(*txid, TransactionStatus::TxidNotRecognized)
                        .map_err(|e| anyhow!("{e}"))?,
                    Some((tx, mined)) => decrypt_and_store_transaction(&net, db, &tx, mined)
                        .map_err(|e| anyhow!("decrypt tx: {e}"))?,
                },
                #[allow(unreachable_patterns)]
                _ => {}
            }
        }
        if !fresh {
            return Ok(());
        }
    }
}

/// One sync round: scan to the tip, then enhance.
pub async fn sync_once(cfg: &Config, client: &mut Client, db: &mut Db) -> Result<()> {
    let net = params(cfg.network);
    let cache = MemCache::default();
    zcash_client_backend::sync::run(client, &net, &cache, db, 1000)
        .await
        .map_err(|e| anyhow!("sync: {e}"))?;
    enhance(client, db, net).await
}

/// Display order (reversed) hex of a stored txid.
fn txid_hex(bytes: &[u8]) -> String {
    let mut b = bytes.to_vec();
    b.reverse();
    hex::encode(b)
}

/// Memo-matched receipts with at least `min_conf` confirmations at `tip`,
/// summed per (txid, commitment).
pub fn hits(cfg: &Config, tip: u32, min_conf: u32) -> Result<Vec<Hit>> {
    let conn = rusqlite::Connection::open_with_flags(
        cfg.wallet_db(),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?;
    hits_from(&conn, tip, min_conf)
}

fn has_diversifier_column(conn: &rusqlite::Connection) -> bool {
    let Ok(mut stmt) = conn.prepare("PRAGMA table_info(v_received_outputs)") else {
        return false;
    };
    stmt.query_map([], |r| r.get::<_, String>(1))
        .map(|rows| rows.flatten().any(|name| name == "diversifier"))
        .unwrap_or(false)
}

fn parse_diversifier_value(val: rusqlite::types::Value) -> Option<String> {
    match val {
        rusqlite::types::Value::Blob(bytes) if bytes.len() == 11 => Some(hex::encode(bytes)),
        rusqlite::types::Value::Text(s) => {
            let t = s.trim().to_ascii_lowercase();
            (t.len() == 22 && t.chars().all(|c| c.is_ascii_hexdigit())).then_some(t)
        }
        _ => None,
    }
}

pub fn scan_hits(cfg: &Config, tip: u32, min_conf: u32) -> Result<Vec<ScanHit>> {
    let conn = rusqlite::Connection::open_with_flags(
        cfg.wallet_db(),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?;
    scan_hits_from(&conn, tip, min_conf)
}

pub fn hits_from(conn: &rusqlite::Connection, tip: u32, min_conf: u32) -> Result<Vec<Hit>> {
    Ok(scan_hits_from(conn, tip, min_conf)?
        .into_iter()
        .filter_map(|h| match h {
            ScanHit::Ticket(t) => Some(t),
            ScanHit::Bid(_) => None,
        })
        .collect())
}

pub fn scan_hits_from(conn: &rusqlite::Connection, tip: u32, min_conf: u32) -> Result<Vec<ScanHit>> {
    let with_div = has_diversifier_column(conn);
    let sql = if with_div {
        "SELECT t.txid, t.mined_height, ro.value, ro.memo, ro.diversifier
         FROM v_received_outputs ro
         JOIN transactions t ON t.id_tx = ro.transaction_id
         WHERE ro.is_change = 0 AND ro.memo IS NOT NULL AND t.mined_height IS NOT NULL"
    } else {
        "SELECT t.txid, t.mined_height, ro.value, ro.memo, NULL
         FROM v_received_outputs ro
         JOIN transactions t ON t.id_tx = ro.transaction_id
         WHERE ro.is_change = 0 AND ro.memo IS NOT NULL AND t.mined_height IS NOT NULL"
    };
    let mut stmt = conn.prepare(sql)?;
    struct HitAccum {
        amount_zat: u64,
        height: u32,
        link_tag: Option<String>,
        diversifier: Option<String>,
    }
    let mut ticket_sums: BTreeMap<(String, String), HitAccum> = BTreeMap::new();
    let mut bid_sums: BTreeMap<(String, String, String), (u64, u32)> = BTreeMap::new();
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, Vec<u8>>(0)?,
            r.get::<_, u32>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, Vec<u8>>(3)?,
            r.get::<_, rusqlite::types::Value>(4)?,
        ))
    })?;
    for row in rows {
        let (txid, height, value, memo, div_val) = row?;
        if height + min_conf > tip + 1 {
            continue;
        }
        let Some(text) = memo_text(&memo) else {
            continue;
        };
        let zat = u64::try_from(value).unwrap_or(0);
        if let Some(c) = commitment_of(&text) {
            let tag = link_tag_of(&text);
            let div = parse_diversifier_value(div_val);
            let e = ticket_sums.entry((txid_hex(&txid), c)).or_insert(HitAccum {
                amount_zat: 0,
                height,
                link_tag: None,
                diversifier: None,
            });
            e.amount_zat += zat;
            if e.link_tag.is_none() {
                e.link_tag = tag;
            }
            if e.diversifier.is_none() {
                e.diversifier = div;
            }
        } else if let Some((auction_id, bidder_tag)) = bid_of(&text) {
            let e = bid_sums
                .entry((txid_hex(&txid), auction_id, bidder_tag))
                .or_insert((0, height));
            e.0 += zat;
        }
    }
    let mut out = Vec::with_capacity(ticket_sums.len() + bid_sums.len());
    for ((txid, commitment), acc) in ticket_sums {
        out.push(ScanHit::Ticket(Hit {
            commitment,
            txid,
            amount_zat: acc.amount_zat,
            height: acc.height,
            link_tag: acc.link_tag,
            diversifier: acc.diversifier,
        }));
    }
    for ((txid, auction_id, bidder_tag), (amount_zat, height)) in bid_sums {
        out.push(ScanHit::Bid(BidHit {
            auction_id,
            bidder_tag,
            txid,
            amount_zat,
            height,
        }));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const C: &str = "912fa2e76e7b76fd58491f66e500d34a2fffc885512c3446c969e0c796d2451d";

    fn memo(s: &str) -> Vec<u8> {
        let mut m = s.as_bytes().to_vec();
        m.resize(512, 0);
        m
    }

    /// Same columns the queries read; the real views come from zcash_client_sqlite.
    fn fake_wallet() -> rusqlite::Connection {
        let c = rusqlite::Connection::open_in_memory().unwrap();
        c.execute_batch(
            "CREATE TABLE transactions (id_tx INTEGER PRIMARY KEY, txid BLOB, mined_height INTEGER);
             CREATE TABLE v_received_outputs (transaction_id INTEGER, value INTEGER, is_change INTEGER, memo BLOB);",
        )
        .unwrap();
        c
    }

    #[test]
    fn sums_outputs_per_tx_and_waits_for_confirmations() {
        let c = fake_wallet();
        let tx1 = vec![1u8; 32];
        let tx2 = vec![2u8; 32];
        c.execute("INSERT INTO transactions VALUES (1, ?1, 100)", [&tx1]).unwrap();
        c.execute("INSERT INTO transactions VALUES (2, ?1, 105)", [&tx2]).unwrap();
        let m = memo(&format!("sezs1:{C}"));
        for (tx, v, change, mm) in [
            (1, 30_000_000i64, 0, m.clone()),
            (1, 20_000_000, 0, m.clone()),
            (1, 5, 1, m.clone()),
            (1, 7, 0, memo("hello")),
            (2, 50_000_000, 0, m.clone()),
        ] {
            c.execute(
                "INSERT INTO v_received_outputs VALUES (?1, ?2, ?3, ?4)",
                rusqlite::params![tx, v, change, mm],
            )
            .unwrap();
        }
        // tip 106, 3 confirmations: tx at 100 counts, tx at 105 (2 conf) waits.
        let hits = hits_from(&c, 106, 3).unwrap();
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert_eq!(hits[0].amount_zat, 50_000_000);
        assert_eq!(hits[0].commitment, C);
        assert_eq!(hits[0].txid, "01".repeat(32));
        assert_eq!(hits[0].height, 100);
        assert_eq!(hits[0].link_tag, None);
        assert_eq!(hits[0].diversifier, None);
        assert_eq!(hits_from(&c, 107, 3).unwrap().len(), 2);
    }

    #[test]
    fn extracts_memo_link_tag_and_optional_diversifier() {
        let c = rusqlite::Connection::open_in_memory().unwrap();
        c.execute_batch(
            "CREATE TABLE transactions (id_tx INTEGER PRIMARY KEY, txid BLOB, mined_height INTEGER);
             CREATE TABLE v_received_outputs (transaction_id INTEGER, value INTEGER, is_change INTEGER, memo BLOB, diversifier BLOB);",
        )
        .unwrap();
        let tx1 = vec![9u8; 32];
        let div = vec![0xABu8; 11];
        c.execute("INSERT INTO transactions VALUES (1, ?1, 200)", [&tx1]).unwrap();
        let m = memo(&format!("sezs1:{C};l:0123456789abcdef"));
        c.execute(
            "INSERT INTO v_received_outputs VALUES (1, 100000000, 0, ?1, ?2)",
            rusqlite::params![m, div],
        )
        .unwrap();
        let hits = hits_from(&c, 205, 3).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].link_tag.as_deref(), Some("0123456789abcdef"));
        assert_eq!(hits[0].diversifier.as_deref(), Some("ababababababababababab"));
    }

    #[test]
    fn query_matches_the_real_wallet_schema() {
        let dir = std::env::temp_dir().join(format!("sezs-watcher-schema-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("wallet.sqlite");
        let _ = std::fs::remove_file(&path);
        let mut db = WalletDb::for_path(&path, params(Net::Main), SystemClock, UnwrapErr(SysRng)).unwrap();
        init_wallet_db(&mut db, None).unwrap();
        let conn = rusqlite::Connection::open(&path).unwrap();
        assert!(hits_from(&conn, 3_000_000, 3).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn extracts_auction_bid_memos_alongside_tickets() {
        let c = fake_wallet();
        let tx1 = vec![0xaa; 32];
        let tx2 = vec![0xbb; 32];
        c.execute("INSERT INTO transactions VALUES (1, ?1, 100)", [&tx1]).unwrap();
        c.execute("INSERT INTO transactions VALUES (2, ?1, 101)", [&tx2]).unwrap();
        let auction = "11".repeat(16);
        let bidder = "22".repeat(32);
        let bid_memo = memo(&format!("{}:{auction}:{bidder}", crate::memo::AUCTION_MEMO_TAG));
        let ticket_memo = memo(&format!("sezs1:{C}"));
        c.execute(
            "INSERT INTO v_received_outputs VALUES (1, 125000, 0, ?1)",
            rusqlite::params![bid_memo],
        )
        .unwrap();
        c.execute(
            "INSERT INTO v_received_outputs VALUES (2, 500000, 0, ?1)",
            rusqlite::params![ticket_memo],
        )
        .unwrap();
        let all = scan_hits_from(&c, 106, 3).unwrap();
        assert_eq!(all.len(), 2, "{all:?}");
        assert!(all.iter().any(|h| matches!(
            h,
            ScanHit::Bid(b) if b.auction_id == auction && b.bidder_tag == bidder && b.amount_zat == 125_000
        )));
        assert!(all.iter().any(|h| matches!(
            h,
            ScanHit::Ticket(t) if t.commitment == C && t.amount_zat == 500_000
        )));
    }

    #[test]
    fn spending_keys_and_seeds_are_refused() {
        assert!(parse_ufvk("secret-extended-key-main1qqq", Net::Main).is_err());
        let seed = "abandon ".repeat(24);
        let e = parse_ufvk(seed.trim(), Net::Main).unwrap_err().to_string();
        assert!(!e.contains("abandon"));
        let e = parse_ufvk("uview1notarealkey", Net::Main).unwrap_err().to_string();
        assert!(!e.contains("notarealkey"));
    }
}
