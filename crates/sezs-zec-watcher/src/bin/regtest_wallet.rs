//! sezs-zec-regtest-wallet: the e2e env's Zcash wallet (regtest only).
//!
//! A real librustzcash wallet (zcash_client_sqlite): it holds a spending key,
//! scans compact blocks from lightwalletd, builds transactions with real
//! Orchard proofs and broadcasts them through lightwalletd. Built only with
//! `--features regtest`; it refuses anything but a loopback lightwalletd.
//!
//!   keygen  --dir D                     new seed (0600) + account; prints UA, t-addr; writes ufvk (0600)
//!   init    --dir D --birthday H        create the wallet DB from D/seed
//!   address --dir D [--transparent]     print the UA (or its transparent receiver)
//!   sync    --dir D
//!   balance --dir D                     JSON balances (zatoshis)
//!   shield-coinbase --dir D             coinbase UTXOs -> own Orchard (ZIP 213), prints txid
//!   send    --dir D --to ADDR --zat N [--memo TEXT]   prints txid
//!
//! Env: SEZS_ZEC_LIGHTWALLETD=http://127.0.0.1:<port>. Seeds are never printed.

use anyhow::{anyhow, bail, ensure, Context, Result};
use rand::{rand_core::UnwrapErr, rngs::SysRng};
use secrecy::SecretVec;
use sezs_zec_watcher::config::check_loopback;
use sezs_zec_watcher::params::WatchParams;
use sezs_zec_watcher::scan::{connect, MemCache};
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use zcash_client_backend::data_api::wallet::{
    create_proposed_transactions, input_selection::GreedyInputSelector, propose_shielding,
    propose_standard_transfer_to_address, ConfirmationsPolicy, SpendingKeys,
};
use zcash_client_backend::data_api::{AccountBirthday, WalletRead, WalletWrite};
use zcash_client_backend::proto::service;
use zcash_client_backend::wallet::OvkPolicy;
use zcash_client_sqlite::{util::SystemClock, wallet::init::init_wallet_db, WalletDb};
use zcash_keys::address::Address;
use zcash_keys::keys::{UnifiedAddressRequest, UnifiedSpendingKey};
use zcash_client_backend::fees::StandardFeeRule;
use zcash_protocol::consensus::{BlockHeight, BranchId};
use zcash_protocol::memo::{Memo, MemoBytes};
use zcash_protocol::value::Zatoshis;
use zcash_protocol::ShieldedPool;
use zip32::AccountId;

type Db = WalletDb<rusqlite::Connection, WatchParams, SystemClock, UnwrapErr<SysRng>>;

fn params() -> WatchParams {
    WatchParams::Regtest(sezs_zec_watcher::params::regtest())
}

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

fn lwd() -> Result<String> {
    let url = std::env::var("SEZS_ZEC_LIGHTWALLETD").context("SEZS_ZEC_LIGHTWALLETD is required")?;
    check_loopback(&url).map_err(|_| anyhow!("regtest lightwalletd must be http://127.0.0.1:<port>"))?;
    Ok(url)
}

fn write_private(path: &Path, data: &[u8]) -> Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)
        .with_context(|| format!("create {}", path.display()))?;
    f.write_all(data)?;
    Ok(())
}

fn read_seed(dir: &Path) -> Result<SecretVec<u8>> {
    let p = dir.join("seed");
    sezs_zec_watcher::config::check_private_file(&p)?;
    let hexed = zeroize::Zeroizing::new(std::fs::read_to_string(&p)?);
    let bytes = hex::decode(hexed.trim()).map_err(|_| anyhow!("{} is not hex", p.display()))?;
    Ok(SecretVec::new(bytes))
}

fn usk(dir: &Path) -> Result<UnifiedSpendingKey> {
    use secrecy::ExposeSecret;
    let seed = read_seed(dir)?;
    UnifiedSpendingKey::from_seed(&params(), seed.expose_secret(), AccountId::ZERO)
        .map_err(|e| anyhow!("derive spending key: {e:?}"))
}

fn open(dir: &Path) -> Result<Db> {
    WalletDb::for_path(dir.join("wallet.sqlite"), params(), SystemClock, UnwrapErr(SysRng))
        .map_err(|e| anyhow!("open wallet db: {e}"))
}

fn account(db: &Db) -> Result<zcash_client_sqlite::AccountUuid> {
    db.get_account_ids()?.first().copied().ok_or_else(|| anyhow!("wallet has no account; run init"))
}

fn ua_string(dir: &Path) -> Result<String> {
    let u = usk(dir)?;
    let ufvk = u.to_unified_full_viewing_key();
    let (ua, _) = ufvk
        .default_address(UnifiedAddressRequest::ALLOW_ALL)
        .map_err(|e| anyhow!("address: {e:?}"))?;
    Ok(ua.encode(&params()))
}

fn t_addr_string(dir: &Path) -> Result<String> {
    use zcash_keys::encoding::AddressCodec;
    let u = usk(dir)?;
    let ufvk = u.to_unified_full_viewing_key();
    let (ua, _) = ufvk
        .default_address(UnifiedAddressRequest::ALLOW_ALL)
        .map_err(|e| anyhow!("address: {e:?}"))?;
    let t = ua.transparent().ok_or_else(|| anyhow!("no transparent receiver"))?;
    Ok(t.encode(&params()))
}

async fn sync(dir: &Path) -> Result<()> {
    let mut client = connect(&lwd()?).await?;
    let mut db = open(dir)?;
    let cache = MemCache::default();
    zcash_client_backend::sync::run(&mut client, &params(), &cache, &mut db, 1000)
        .await
        .map_err(|e| anyhow!("sync: {e}"))?;
    sezs_zec_watcher::scan::enhance(&mut client, &mut db, params()).await
}

async fn broadcast(db: &Db, txids: impl IntoIterator<Item = zcash_primitives::transaction::TxId>) -> Result<Vec<String>> {
    let mut client = connect(&lwd()?).await?;
    let mut out = Vec::new();
    for txid in txids {
        let tx = db.get_transaction(txid)?.ok_or_else(|| anyhow!("built tx {txid} is not in the wallet"))?;
        let mut raw = Vec::new();
        tx.write(&mut raw)?;
        let r = client
            .send_transaction(service::RawTransaction { data: raw, height: 0 })
            .await?
            .into_inner();
        ensure!(r.error_code == 0, "lightwalletd refused {txid}: {} {}", r.error_code, r.error_message);
        out.push(txid.to_string());
    }
    Ok(out)
}

fn prover() -> zcash_proofs::prover::LocalTxProver {
    zcash_proofs::prover::LocalTxProver::bundled()
}

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = args.first().cloned().unwrap_or_default();
    let dir = PathBuf::from(arg(&args, "--dir").ok_or_else(|| anyhow!("--dir <wallet dir> is required"))?);
    match cmd.as_str() {
        "keygen" => {
            use std::os::unix::fs::PermissionsExt;
            std::fs::create_dir_all(&dir)?;
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
            let mut seed = zeroize::Zeroizing::new([0u8; 32]);
            rand::TryRng::try_fill_bytes(&mut SysRng, &mut seed[..]).map_err(|e| anyhow!("rng: {e:?}"))?;
            write_private(&dir.join("seed"), hex::encode(&seed[..]).as_bytes())?;
            let ufvk = usk(&dir)?.to_unified_full_viewing_key().encode(&params()).map_err(|e| anyhow!("encode ufvk: {e:?}"))?;
            write_private(&dir.join("ufvk"), ufvk.as_bytes())?;
            println!("{}", serde_json::json!({"ua": ua_string(&dir)?, "taddr": t_addr_string(&dir)?, "ufvkFile": dir.join("ufvk")}));
        }
        "init" => {
            let birthday: u32 = arg(&args, "--birthday").and_then(|s| s.parse().ok()).ok_or_else(|| anyhow!("--birthday <height>"))?;
            let mut client = connect(&lwd()?).await?;
            let tip = client.get_latest_block(service::ChainSpec::default()).await?.into_inner().height as u32;
            // lightwalletd treats height 0 as "unset", so the earliest usable birthday is 2.
            let birthday = birthday.max(2).min(tip.max(2));
            let ts = client
                .get_tree_state(service::BlockId { height: u64::from(birthday - 1), ..Default::default() })
                .await?
                .into_inner();
            let bday = AccountBirthday::from_treestate(ts, Some(BlockHeight::from_u32(tip)))
                .map_err(|_| anyhow!("unusable tree state"))?;
            let mut db = open(&dir)?;
            init_wallet_db(&mut db, None).map_err(|e| anyhow!("init wallet db: {e}"))?;
            let seed = read_seed(&dir)?;
            db.create_account("sezs-e2e", &seed, &bday, None).map_err(|e| anyhow!("create account: {e}"))?;
            println!("{}", serde_json::json!({"ok": true, "birthday": birthday}));
        }
        "address" => {
            if args.iter().any(|a| a == "--transparent") {
                println!("{}", t_addr_string(&dir)?);
            } else {
                println!("{}", ua_string(&dir)?);
            }
        }
        "sync" => {
            sync(&dir).await?;
            let db = open(&dir)?;
            println!("{}", serde_json::json!({"ok": true, "height": db.chain_height()?.map(u32::from)}));
        }
        "balance" => {
            let db = open(&dir)?;
            let s = db.get_wallet_summary(ConfirmationsPolicy::MIN)?.ok_or_else(|| anyhow!("wallet not synced"))?;
            let id = account(&db)?;
            let b = s.account_balances().get(&id).ok_or_else(|| anyhow!("no balance for account"))?;
            println!(
                "{}",
                serde_json::json!({
                    "height": u32::from(s.chain_tip_height()),
                    "orchardSpendable": u64::from(b.orchard_balance().spendable_value()),
                    "orchardTotal": u64::from(b.orchard_balance().total()),
                    "saplingTotal": u64::from(b.sapling_balance().total()),
                    "unshielded": u64::from(b.unshielded_balance().total()),
                    "total": u64::from(b.total()),
                })
            );
        }
        "shield-coinbase" => {
            // lightwalletd's UTXO feed carries no tx index, so the wallet cannot tell
            // coinbase from other transparent outputs. Coinbase maturity (100 blocks)
            // is therefore enforced here through the confirmations policy: only
            // outputs with >= 100 confirmations are selected; zakurad enforces ZIP 213.
            let mut db = open(&dir)?;
            let p = params();
            let taddr = Address::decode(&p, &t_addr_string(&dir)?)
                .and_then(|a| match a { Address::Transparent(t) => Some(t), _ => None })
                .ok_or_else(|| anyhow!("own transparent address"))?;
            let id = account(&db)?;
            let selector = GreedyInputSelector::new();
            let change = zcash_client_backend::fees::standard::SingleOutputChangeStrategy::new(
                StandardFeeRule::Zip317, None, ShieldedPool::Orchard,
                zcash_client_backend::fees::DustOutputPolicy::default(),
            );
            let mature = ConfirmationsPolicy::new_symmetrical(NonZeroU32::new(100).unwrap(), false);
            let proposal = propose_shielding::<_, _, _, _, std::convert::Infallible>(
                &mut db, &p, &selector, &change, Zatoshis::const_from_u64(10_000), &[taddr], id,
                mature, zcash_client_backend::data_api::CoinbaseFilter::AllTransparentOutputs, None,
            )
            .map_err(|e| anyhow!("propose shielding: {e}"))?;
            let txids = create_proposed_transactions::<_, _, std::convert::Infallible, _, std::convert::Infallible, _>(
                &mut db, &p, &SystemClock, &mut UnwrapErr(SysRng), &prover(), &prover(),
                &SpendingKeys::from_unified_spending_key(usk(&dir)?), OvkPolicy::Sender, &proposal, None,
            )
            .map_err(|e| anyhow!("build shielding tx: {e}"))?;
            let sent = broadcast(&db, txids).await?;
            println!("{}", serde_json::json!({"ok": true, "txids": sent}));
        }
        "send" => {
            let p = params();
            let to_s = arg(&args, "--to").ok_or_else(|| anyhow!("--to <address>"))?;
            let to = Address::decode(&p, &to_s).ok_or_else(|| anyhow!("--to is not a regtest address"))?;
            let zat: u64 = arg(&args, "--zat").and_then(|s| s.parse().ok()).ok_or_else(|| anyhow!("--zat <zatoshis>"))?;
            let memo = match arg(&args, "--memo") {
                Some(m) => Some(MemoBytes::from(Memo::from_bytes(m.as_bytes()).map_err(|e| anyhow!("memo: {e:?}"))?)),
                None => None,
            };
            let mut db = open(&dir)?;
            let id = account(&db)?;
            let proposal = propose_standard_transfer_to_address::<_, _, std::convert::Infallible>(
                &mut db, &p, StandardFeeRule::Zip317, id, ConfirmationsPolicy::MIN, &to,
                Zatoshis::from_u64(zat).map_err(|_| anyhow!("bad amount"))?, memo, None,
                ShieldedPool::Orchard, None, None,
            )
            .map_err(|e| anyhow!("propose transfer: {e}"))?;
            let txids = create_proposed_transactions::<_, _, std::convert::Infallible, _, std::convert::Infallible, _>(
                &mut db, &p, &SystemClock, &mut UnwrapErr(SysRng), &prover(), &prover(),
                &SpendingKeys::from_unified_spending_key(usk(&dir)?), OvkPolicy::Sender, &proposal, None,
            )
            .map_err(|e| anyhow!("build transfer: {e}"))?;
            let sent = broadcast(&db, txids).await?;
            println!("{}", serde_json::json!({"ok": true, "txids": sent}));
        }
        _ => bail!("usage: sezs-zec-regtest-wallet keygen|init|address|sync|balance|shield-coinbase|send --dir <dir> ..."),
    }
    let _ = BranchId::Nu6;
    Ok(())
}
