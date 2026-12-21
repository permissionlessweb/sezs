//! Ticket payment policy: rails, destinations, prices and ZEC quotes.
//!
//! Production (`SEZS_ENV=production`) is ZEC-only on mainnet:
//! - the only rail is `zec`; Penumbra and the EVM pay routes are off;
//! - the destination (`SEZS_TICKET_ZEC_DEST`) must be a mainnet shielded
//!   address (`u1…` or `zs1…`); a lab, regtest or testnet address refuses boot;
//! - every invoice carries a ZEC amount quoted from a USD price
//!   (`SEZS_ZEC_PRICE_SOURCE`, default `kraken,coinbase`); with no fresh
//!   price the server refuses to issue rather than guess.
//!
//! Prices (cents): online ZEC 2000 (`SEZS_TICKET_ZEC_CENTS`), door 4000
//! (`SEZS_DOOR_PRICE_CENTS`), and a door rebate of 1000 for a guest who shows
//! an installed ZEC wallet (`SEZS_DOOR_ZEC_WALLET_REBATE_CENTS`). A payment
//! settles when the total received for the invoice reaches the quote less
//! `SEZS_ZEC_UNDERPAY_BPS` (default 100 = 1%). Quotes live
//! `SEZS_ZEC_QUOTE_TTL_SECS` (default 1800); an expired quote with nothing
//! received is re-quoted when the buyer asks again.

use std::sync::{Arc, RwLock};
use std::time::Duration;

pub const ZAT_PER_ZEC: u64 = 100_000_000;
/// Sanity band for a fetched ZEC/USD price, in cents ($1 .. $100,000).
pub const RATE_MIN_CENTS: i64 = 100;
pub const RATE_MAX_CENTS: i64 = 10_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Env {
    Lab,
    Production,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    Online,
    Door,
}

impl Channel {
    pub fn parse(s: Option<&str>) -> Option<Self> {
        match s.map(str::trim) {
            None | Some("") | Some("online") => Some(Channel::Online),
            Some("door") => Some(Channel::Door),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Channel::Online => "online",
            Channel::Door => "door",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pricing {
    pub online_zec_cents: i64,
    pub door_cents: i64,
    pub door_zec_wallet_rebate_cents: i64,
    pub underpay_bps: i64,
    pub quote_ttl_ms: i64,
}

impl Default for Pricing {
    fn default() -> Self {
        Self {
            online_zec_cents: 2000,
            door_cents: 4000,
            door_zec_wallet_rebate_cents: 1000,
            underpay_bps: 100,
            quote_ttl_ms: 30 * 60 * 1000,
        }
    }
}

impl Pricing {
    pub fn cents_for(&self, rail: &str, channel: Channel) -> i64 {
        match channel {
            Channel::Door => self.door_cents,
            Channel::Online if rail == "zec" => self.online_zec_cents,
            Channel::Online => super::v2::price_cents(rail),
        }
    }

    /// Smallest total that settles a quote of `amount_zat`.
    pub fn min_accept_zat(&self, amount_zat: u64) -> u64 {
        let bps = self.underpay_bps.clamp(0, 10_000) as u64;
        amount_zat - (amount_zat * bps) / 10_000
    }

    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "onlineZecCents": self.online_zec_cents,
            "doorCents": self.door_cents,
            "doorZecWalletRebateCents": self.door_zec_wallet_rebate_cents,
            "underpayBps": self.underpay_bps,
            "quoteTtlSecs": self.quote_ttl_ms / 1000,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum PriceSource {
    /// USD cents per ZEC. Lab and emergency override only.
    Fixed(i64),
    Kraken,
    Coinbase,
    Coingecko,
}

impl PriceSource {
    fn url(&self) -> Option<&'static str> {
        match self {
            PriceSource::Fixed(_) => None,
            PriceSource::Kraken => Some("https://api.kraken.com/0/public/Ticker?pair=ZECUSD"),
            PriceSource::Coinbase => Some("https://api.coinbase.com/v2/prices/ZEC-USD/spot"),
            PriceSource::Coingecko => {
                Some("https://api.coingecko.com/api/v3/simple/price?ids=zcash&vs_currencies=usd")
            }
        }
    }

    fn name(&self) -> &'static str {
        match self {
            PriceSource::Fixed(_) => "fixed",
            PriceSource::Kraken => "kraken",
            PriceSource::Coinbase => "coinbase",
            PriceSource::Coingecko => "coingecko",
        }
    }

    fn parse_body(&self, body: &serde_json::Value) -> Option<f64> {
        match self {
            PriceSource::Fixed(c) => Some(*c as f64 / 100.0),
            PriceSource::Kraken => parse_kraken(body),
            PriceSource::Coinbase => parse_coinbase(body),
            PriceSource::Coingecko => parse_coingecko(body),
        }
    }
}

pub fn parse_kraken(v: &serde_json::Value) -> Option<f64> {
    if v.get("error").and_then(|e| e.as_array()).map(|a| !a.is_empty()).unwrap_or(false) {
        return None;
    }
    let result = v.get("result")?.as_object()?;
    let (_, pair) = result.iter().next()?;
    pair.get("c")?.get(0)?.as_str()?.parse().ok()
}

pub fn parse_coinbase(v: &serde_json::Value) -> Option<f64> {
    v.get("data")?.get("amount")?.as_str()?.parse().ok()
}

pub fn parse_coingecko(v: &serde_json::Value) -> Option<f64> {
    v.get("zcash")?.get("usd")?.as_f64()
}

fn usd_to_cents(usd: f64) -> Option<i64> {
    if !usd.is_finite() || usd <= 0.0 {
        return None;
    }
    let c = (usd * 100.0).round() as i64;
    (RATE_MIN_CENTS..=RATE_MAX_CENTS).contains(&c).then_some(c)
}

/// ZEC/USD price, cached. A quote is refused when the price is older than
/// `max_age_ms` (fail closed).
pub struct PriceOracle {
    sources: Vec<PriceSource>,
    max_age_ms: i64,
    last: RwLock<Option<(i64, i64)>>,
}

impl PriceOracle {
    pub fn fixed(usd_cents_per_zec: i64) -> Self {
        Self {
            sources: vec![PriceSource::Fixed(usd_cents_per_zec)],
            max_age_ms: i64::MAX,
            last: RwLock::new(None),
        }
    }

    /// `kraken,coinbase`, `coingecko`, or `fixed:41.25` (USD per ZEC).
    pub fn parse(spec: &str, max_age_ms: i64) -> anyhow::Result<Self> {
        let mut sources = Vec::new();
        for part in spec.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let src = match part {
                "kraken" => PriceSource::Kraken,
                "coinbase" => PriceSource::Coinbase,
                "coingecko" => PriceSource::Coingecko,
                p if p.starts_with("fixed:") => {
                    let usd: f64 = p["fixed:".len()..]
                        .parse()
                        .map_err(|_| anyhow::anyhow!("bad fixed price {p}"))?;
                    PriceSource::Fixed(
                        usd_to_cents(usd).ok_or_else(|| anyhow::anyhow!("fixed price out of range"))?,
                    )
                }
                other => anyhow::bail!("unknown ZEC price source {other}"),
            };
            sources.push(src);
        }
        anyhow::ensure!(!sources.is_empty(), "SEZS_ZEC_PRICE_SOURCE is empty");
        Ok(Self {
            sources,
            max_age_ms,
            last: RwLock::new(None),
        })
    }

    pub fn is_fixed(&self) -> bool {
        matches!(self.sources.first(), Some(PriceSource::Fixed(_)))
    }

    pub fn describe(&self) -> String {
        self.sources.iter().map(|s| s.name()).collect::<Vec<_>>().join(",")
    }

    pub fn set(&self, usd_cents_per_zec: i64, now_ms: i64) {
        if let Ok(mut g) = self.last.write() {
            *g = Some((usd_cents_per_zec, now_ms));
        }
    }

    pub fn rate_cents(&self, now_ms: i64) -> Option<i64> {
        if let Some(PriceSource::Fixed(c)) = self.sources.first() {
            return Some(*c);
        }
        let g = self.last.read().ok()?;
        let (rate, at) = (*g)?;
        (now_ms.saturating_sub(at) <= self.max_age_ms).then_some(rate)
    }

    /// (zatoshis, usd cents per ZEC) for a price in USD cents, rounded up.
    pub fn quote_zat(&self, price_cents: i64, now_ms: i64) -> Option<(u64, i64)> {
        let rate = self.rate_cents(now_ms)?;
        if price_cents <= 0 || rate <= 0 {
            return None;
        }
        let num = price_cents as u128 * ZAT_PER_ZEC as u128;
        let zat = num.div_ceil(rate as u128) as u64;
        Some((zat, rate))
    }

    /// First source that answers with a sane price wins.
    pub async fn refresh(&self, client: &reqwest::Client, now_ms: i64) -> Result<i64, String> {
        let mut errors = Vec::new();
        for src in &self.sources {
            let Some(url) = src.url() else {
                continue;
            };
            let got = fetch_source_cents(client, src, url).await;
            match got {
                Ok(c) => {
                    self.set(c, now_ms);
                    return Ok(c);
                }
                Err(e) => errors.push(format!("{}: {e}", src.name())),
            }
        }
        Err(errors.join("; "))
    }

    /// Refresh every 60 s on the current tokio runtime (no-op for a fixed price).
    pub fn spawn_refresh(self: &Arc<Self>) {
        if self.is_fixed() {
            return;
        }
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let me = self.clone();
        handle.spawn(async move {
            let Ok(client) = reqwest::Client::builder()
                .timeout(Duration::from_secs(8))
                .user_agent("sezs-server")
                .build()
            else {
                return;
            };
            refresh_loop(me, client).await;
        });
    }
}

async fn fetch_source_cents(
    client: &reqwest::Client,
    src: &PriceSource,
    url: &str,
) -> Result<i64, String> {
    let r = client.get(url).send().await.map_err(|e| e.to_string())?;
    if !r.status().is_success() {
        return Err(format!("http {}", r.status()));
    }
    let v: serde_json::Value = r.json().await.map_err(|e| e.to_string())?;
    src.parse_body(&v)
        .and_then(usd_to_cents)
        .ok_or_else(|| "unparseable or out of range".to_string())
}

async fn refresh_loop(me: Arc<PriceOracle>, client: reqwest::Client) {
    loop {
        if let Err(e) = me.refresh(&client, super::v2::now_ms()).await {
            eprintln!("sezs-server: ZEC price refresh failed ({e}); quotes refuse once the price is stale");
        }
        tokio::time::sleep(Duration::from_secs(60)).await;
    }
}

/// Mainnet shielded address that can carry a memo: unified `u1…` or Sapling `zs1…`.
pub fn is_mainnet_zec(dest: &str) -> bool {
    let d = dest.trim();
    (d.starts_with("u1") || d.starts_with("zs1"))
        && d.len() >= 70
        && d.chars().all(|c| c.is_ascii_alphanumeric())
        && !d.contains("labonly")
}

fn lab_dest_ok(rail: &str, dest: &str) -> bool {
    match rail {
        "zec" => {
            dest.starts_with("uregtest1")
                || dest.starts_with("utest")
                || dest.starts_with("zs1")
                || dest.starts_with("u1")
        }
        "penumbra" => dest.starts_with("penumbratest1") || dest.starts_with("penumbra1"),
        _ => false,
    }
}

pub struct PaymentPolicy {
    pub env: Env,
    pub rails: Vec<String>,
    pub zec_dest: String,
    pub um_dest: String,
    pub pricing: Pricing,
    pub oracle: Arc<PriceOracle>,
}

fn env_i64(name: &str, default: i64) -> anyhow::Result<i64> {
    match std::env::var(name) {
        Ok(v) if !v.trim().is_empty() => v
            .trim()
            .parse()
            .map_err(|_| anyhow::anyhow!("{name} must be an integer")),
        _ => Ok(default),
    }
}

impl PaymentPolicy {
    /// Lab defaults: ZEC + Penumbra, lab destinations unless set, $40/ZEC fixed.
    pub fn lab() -> Self {
        Self {
            env: Env::Lab,
            rails: vec!["zec".into(), "penumbra".into()],
            zec_dest: std::env::var("SEZS_TICKET_ZEC_DEST")
                .unwrap_or_else(|_| super::v2::LAB_ZEC.into()),
            um_dest: std::env::var("SEZS_TICKET_UM_DEST")
                .unwrap_or_else(|_| super::v2::LAB_UM.into()),
            pricing: Pricing::default(),
            oracle: Arc::new(PriceOracle::fixed(4000)),
        }
    }

    /// Production with an explicit destination and oracle (tests, tools).
    pub fn production(zec_dest: &str, oracle: PriceOracle) -> anyhow::Result<Self> {
        anyhow::ensure!(
            is_mainnet_zec(zec_dest),
            "production needs a mainnet shielded ZEC destination (u1… or zs1…); lab, regtest and testnet addresses are refused"
        );
        Ok(Self {
            env: Env::Production,
            rails: vec!["zec".into()],
            zec_dest: zec_dest.trim().into(),
            um_dest: String::new(),
            pricing: Pricing::default(),
            oracle: Arc::new(oracle),
        })
    }

    pub fn from_env() -> anyhow::Result<Self> {
        let production = std::env::var("SEZS_ENV").ok().as_deref() == Some("production");
        let pricing = Pricing {
            online_zec_cents: env_i64("SEZS_TICKET_ZEC_CENTS", 2000)?,
            door_cents: env_i64("SEZS_DOOR_PRICE_CENTS", 4000)?,
            door_zec_wallet_rebate_cents: env_i64("SEZS_DOOR_ZEC_WALLET_REBATE_CENTS", 1000)?,
            underpay_bps: env_i64("SEZS_ZEC_UNDERPAY_BPS", 100)?,
            quote_ttl_ms: env_i64("SEZS_ZEC_QUOTE_TTL_SECS", 1800)? * 1000,
        };
        anyhow::ensure!(
            (0..=1000).contains(&pricing.underpay_bps),
            "SEZS_ZEC_UNDERPAY_BPS must be 0..=1000"
        );
        let max_age_ms = env_i64("SEZS_ZEC_PRICE_MAX_AGE_SECS", 600)? * 1000;
        if !production {
            let mut p = Self::lab();
            if let Ok(r) = std::env::var("SEZS_TICKET_RAILS") {
                p.rails = r.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
            }
            if let Ok(spec) = std::env::var("SEZS_ZEC_PRICE_SOURCE") {
                p.oracle = Arc::new(PriceOracle::parse(&spec, max_age_ms)?);
            }
            p.pricing = pricing;
            return Ok(p);
        }
        let rails = std::env::var("SEZS_TICKET_RAILS").unwrap_or_else(|_| "zec".into());
        anyhow::ensure!(
            rails.split(',').map(str::trim).filter(|s| !s.is_empty()).eq(["zec"]),
            "production is ZEC-only: SEZS_TICKET_RAILS must be zec"
        );
        let dest = std::env::var("SEZS_TICKET_ZEC_DEST").unwrap_or_default();
        let spec = std::env::var("SEZS_ZEC_PRICE_SOURCE").unwrap_or_else(|_| "kraken,coinbase".into());
        let mut p = Self::production(&dest, PriceOracle::parse(&spec, max_age_ms)?)?;
        p.pricing = pricing;
        Ok(p)
    }

    pub fn is_production(&self) -> bool {
        self.env == Env::Production
    }

    pub fn rail_enabled(&self, rail: &str) -> bool {
        self.rails.iter().any(|r| r == rail)
    }

    pub fn dest_for(&self, rail: &str) -> String {
        match rail {
            "zec" => self.zec_dest.clone(),
            "penumbra" => self.um_dest.clone(),
            _ => String::new(),
        }
    }

    pub fn dest_ok(&self, rail: &str, dest: &str) -> bool {
        match self.env {
            Env::Production => rail == "zec" && is_mainnet_zec(dest),
            Env::Lab => lab_dest_ok(rail, dest),
        }
    }

    /// Public facts for clients: no destination, no key material.
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "network": if self.is_production() { "mainnet" } else { "lab" },
            "rails": self.rails,
            "pricing": self.pricing.to_json(),
            "priceSource": self.oracle.describe(),
        })
    }

    /// One line for the boot log. The destination is shortened.
    pub fn summary(&self) -> String {
        let d = &self.zec_dest;
        let short = if d.len() > 12 { format!("{}…{}", &d[..6], &d[d.len() - 4..]) } else { d.clone() };
        format!(
            "payments: env={} rails={} zec_dest={} price_source={} online={}c door={}c rebate={}c underpay={}bps",
            if self.is_production() { "production" } else { "lab" },
            self.rails.join(","),
            short,
            self.oracle.describe(),
            self.pricing.online_zec_cents,
            self.pricing.door_cents,
            self.pricing.door_zec_wallet_rebate_cents,
            self.pricing.underpay_bps,
        )
    }
}

/// Decimal ZEC for a ZIP-321 `amount=` (no trailing zeros).
pub fn zat_to_zec_str(zat: u64) -> String {
    let whole = zat / ZAT_PER_ZEC;
    let frac = format!("{:08}", zat % ZAT_PER_ZEC);
    let frac = frac.trim_end_matches('0');
    if frac.is_empty() {
        whole.to_string()
    } else {
        format!("{whole}.{frac}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const U1: &str = "u1qqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqq";

    #[test]
    fn production_refuses_lab_test_and_missing_destinations() {
        for bad in [
            "",
            super::super::v2::LAB_ZEC,
            "utest1qqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqq",
            "uregtest1qqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqq",
            "t1Xqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqq",
            "u1short",
        ] {
            assert!(PaymentPolicy::production(bad, PriceOracle::fixed(4000)).is_err(), "{bad}");
        }
        let p = PaymentPolicy::production(U1, PriceOracle::fixed(4000)).unwrap();
        assert!(p.rail_enabled("zec"));
        assert!(!p.rail_enabled("penumbra"));
        assert!(!p.dest_ok("penumbra", "penumbra1abc"));
        assert!(!p.dest_ok("zec", super::super::v2::LAB_ZEC));
    }

    #[test]
    fn quotes_round_up_to_the_zatoshi() {
        let o = PriceOracle::fixed(4000);
        assert_eq!(o.quote_zat(2000, 0), Some((50_000_000, 4000)));
        let o = PriceOracle::fixed(3333);
        // 2000 * 1e8 / 3333 = 60006000.6… -> 60006001
        assert_eq!(o.quote_zat(2000, 0).unwrap().0, 60_006_001);
        assert_eq!(zat_to_zec_str(50_000_000), "0.5");
        assert_eq!(zat_to_zec_str(60_006_001), "0.60006001");
        assert_eq!(zat_to_zec_str(200_000_000), "2");
    }

    #[test]
    fn stale_price_refuses_to_quote() {
        let o = PriceOracle::parse("kraken", 600_000).unwrap();
        assert_eq!(o.quote_zat(2000, 1_000), None);
        o.set(4000, 1_000);
        assert!(o.quote_zat(2000, 1_000 + 600_000).is_some());
        assert_eq!(o.quote_zat(2000, 1_000 + 600_001), None);
    }

    #[test]
    fn price_sources_parse() {
        let k = serde_json::json!({"error": [], "result": {"XZECZUSD": {"c": ["41.23", "1.0"]}}});
        assert_eq!(parse_kraken(&k), Some(41.23));
        assert_eq!(parse_kraken(&serde_json::json!({"error": ["EQuery:Unknown asset pair"]})), None);
        let c = serde_json::json!({"data": {"base": "ZEC", "currency": "USD", "amount": "40.99"}});
        assert_eq!(parse_coinbase(&c), Some(40.99));
        let g = serde_json::json!({"zcash": {"usd": 39.5}});
        assert_eq!(parse_coingecko(&g), Some(39.5));
        assert_eq!(usd_to_cents(0.0), None);
        assert_eq!(usd_to_cents(1_000_000.0), None);
        assert_eq!(usd_to_cents(41.235), Some(4124));
        assert!(PriceOracle::parse("fixed:41.25", 0).unwrap().is_fixed());
        assert!(PriceOracle::parse("bitstamp", 0).is_err());
    }

    #[test]
    fn underpay_tolerance_and_door_prices() {
        let p = Pricing::default();
        assert_eq!(p.min_accept_zat(50_000_000), 49_500_000);
        assert_eq!(p.cents_for("zec", Channel::Online), 2000);
        assert_eq!(p.cents_for("zec", Channel::Door), 4000);
        assert_eq!(p.door_zec_wallet_rebate_cents, 1000);
        assert_eq!(Channel::parse(Some("door")), Some(Channel::Door));
        assert_eq!(Channel::parse(None), Some(Channel::Online));
        assert_eq!(Channel::parse(Some("vip")), None);
    }

    #[test]
    fn public_json_has_no_destination() {
        let p = PaymentPolicy::production(U1, PriceOracle::fixed(4000)).unwrap();
        let j = p.to_json().to_string();
        assert!(!j.contains("u1qq"));
        assert!(p.summary().contains("u1qqqq…qqqq"));
    }
}
