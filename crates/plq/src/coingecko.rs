//! CoinGecko API access with a disk cache.
//!
//! With `COINGECKO_API_KEY` set, requests go to the Demo API (`api.coingecko.com/api/v3`, key
//! in the `x-cg-demo-api-key` header, onchain data under `/onchain`). Without it, coin data
//! comes from the keyless CoinGecko API and onchain pool data from GeckoTerminal's keyless API,
//! CoinGecko's own source for `/onchain`. The key is only ever sent as a header: it never
//! appears in a URL, a cache file name, a log line or `Debug` output.

use std::{
    collections::HashMap,
    fmt, fs,
    path::PathBuf,
    thread::sleep,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, de::DeserializeOwned};

const CG_BASE: &str = "https://api.coingecko.com/api/v3";
const GT_BASE: &str = "https://api.geckoterminal.com/api/v2";
const KEY_HEADER: &str = "x-cg-demo-api-key";
pub const KEY_ENV: &str = "COINGECKO_API_KEY";

#[derive(Clone)]
pub struct ApiKey(String);

impl fmt::Debug for ApiKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ApiKey(<redacted>)")
    }
}

#[derive(Debug, Clone)]
pub enum Access {
    Demo(ApiKey),
    Keyless,
}

impl Access {
    pub fn from_env() -> Self {
        match std::env::var(KEY_ENV) {
            Ok(k) if !k.trim().is_empty() => Access::demo(k.trim()),
            _ => Access::Keyless,
        }
    }

    pub fn demo(key: impl Into<String>) -> Self {
        Access::Demo(ApiKey(key.into()))
    }

    pub fn label(&self) -> &'static str {
        match self {
            Access::Demo(_) => "CoinGecko Demo API",
            Access::Keyless => "keyless CoinGecko API and GeckoTerminal API",
        }
    }
}

/// Which side of a pool the priced token is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TokenSide {
    Base,
    Quote,
}

impl TokenSide {
    fn as_str(self) -> &'static str {
        match self {
            TokenSide::Base => "base",
            TokenSide::Quote => "quote",
        }
    }
}

/// One CoinGecko request. Each maps to a fixed cache file name, independent of access mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Endpoint {
    PhoenixTickers,
    Coin {
        id: String,
    },
    CoinChartRange {
        id: String,
        from: i64,
        to: i64,
    },
    TokenPools {
        network: String,
        mint: String,
    },
    /// Sixty 1-minute candles ending before `before` (unix seconds).
    PoolMinutes {
        network: String,
        pool: String,
        before: i64,
        token: TokenSide,
    },
}

/// Identifiers come from API responses and end up in URLs and cache file names, so only
/// ASCII letters, digits, `-` and `_` are accepted.
fn check_id(field: &str, v: &str) -> Result<()> {
    let ok = !v.is_empty()
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if !ok {
        bail!("refusing {field} {v:?}: only ASCII letters, digits, '-' and '_' are allowed");
    }
    Ok(())
}

impl Endpoint {
    pub fn validate(&self) -> Result<()> {
        match self {
            Endpoint::PhoenixTickers => Ok(()),
            Endpoint::Coin { id } | Endpoint::CoinChartRange { id, .. } => check_id("coin id", id),
            Endpoint::TokenPools { network, mint } => {
                check_id("network", network)?;
                check_id("mint", mint)
            }
            Endpoint::PoolMinutes { network, pool, .. } => {
                check_id("network", network)?;
                check_id("pool", pool)
            }
        }
    }

    fn onchain(&self) -> bool {
        matches!(
            self,
            Endpoint::TokenPools { .. } | Endpoint::PoolMinutes { .. }
        )
    }

    fn path(&self) -> String {
        match self {
            Endpoint::PhoenixTickers => "/derivatives/exchanges/phoenix?include_tickers=all".into(),
            Endpoint::Coin { id } => format!(
                "/coins/{id}?localization=false&tickers=false&market_data=false&community_data=false&developer_data=false"
            ),
            Endpoint::CoinChartRange { id, from, to } => {
                format!("/coins/{id}/market_chart/range?vs_currency=usd&from={from}&to={to}")
            }
            Endpoint::TokenPools { network, mint } => {
                format!("/networks/{network}/tokens/{mint}/pools?page=1")
            }
            Endpoint::PoolMinutes {
                network,
                pool,
                before,
                token,
            } => format!(
                "/networks/{network}/pools/{pool}/ohlcv/minute?aggregate=1&before_timestamp={before}&limit=60&currency=usd&token={}",
                token.as_str()
            ),
        }
    }

    /// Cache file name. Solana is the default network and is left out, so names match the
    /// files recorded by the prototype.
    pub fn cache_name(&self) -> String {
        let net = |n: &str| {
            if n == "solana" {
                String::new()
            } else {
                format!("{n}_")
            }
        };
        match self {
            Endpoint::PhoenixTickers => "derivatives_exchange_phoenix.json".into(),
            Endpoint::Coin { id } => format!("coin_{id}.json"),
            Endpoint::CoinChartRange { id, from, to } => format!("chart_{id}_{from}_{to}.json"),
            Endpoint::TokenPools { network, mint } => format!("pools_{}{mint}.json", net(network)),
            Endpoint::PoolMinutes {
                network,
                pool,
                before,
                token,
            } => format!(
                "ohlcv_{}{pool}_{before}_{}.json",
                net(network),
                token.as_str()
            ),
        }
    }

    /// Full URL for `access`. The key is not part of it.
    pub fn url(&self, access: &Access) -> String {
        match (access, self.onchain()) {
            (Access::Demo(_), true) => format!("{CG_BASE}/onchain{}", self.path()),
            (Access::Keyless, true) => format!("{GT_BASE}{}", self.path()),
            (_, false) => format!("{CG_BASE}{}", self.path()),
        }
    }

    fn host(&self, access: &Access) -> &'static str {
        match (access, self.onchain()) {
            (Access::Keyless, true) => "geckoterminal",
            _ => "coingecko",
        }
    }
}

pub struct Client {
    access: Access,
    http: reqwest::blocking::Client,
    cache: PathBuf,
    offline: bool,
    last_call: HashMap<&'static str, Instant>,
}

impl Client {
    pub fn new(access: Access, cache: impl Into<PathBuf>, offline: bool) -> Self {
        Self {
            access,
            http: reqwest::blocking::Client::new(),
            cache: cache.into(),
            offline,
            last_call: HashMap::new(),
        }
    }

    pub fn access(&self) -> &Access {
        &self.access
    }

    /// Cached response, else fetch and cache it. `None` means CoinGecko answered 404, which is
    /// cached too, so offline runs reproduce it. A 404 cached for a pool or token that was not
    /// yet indexed stays until its file is deleted.
    pub fn get<T: DeserializeOwned>(&mut self, ep: &Endpoint) -> Result<Option<T>> {
        ep.validate()?;
        let path = self.cache.join(ep.cache_name());
        let bytes = match fs::read(&path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if self.offline {
                    bail!("{} is not cached and offline mode is set", ep.cache_name());
                }
                let b = self.fetch(ep)?;
                fs::create_dir_all(&self.cache)?;
                fs::write(&path, &b)?;
                b
            }
            Err(e) => return Err(e).with_context(|| format!("read {}", path.display())),
        };
        serde_json::from_slice(&bytes).with_context(|| format!("parse {}", path.display()))
    }

    fn pace(&mut self, host: &'static str) {
        let gap = match (&self.access, host) {
            (Access::Demo(_), _) => Duration::from_millis(700),
            (Access::Keyless, "geckoterminal") => Duration::from_millis(2500),
            (Access::Keyless, _) => Duration::from_secs(4),
        };
        if let Some(t) = self.last_call.get(host) {
            let since = t.elapsed();
            if since < gap {
                sleep(gap - since);
            }
        }
        self.last_call.insert(host, Instant::now());
    }

    fn fetch(&mut self, ep: &Endpoint) -> Result<Vec<u8>> {
        let url = ep.url(&self.access);
        let host = ep.host(&self.access);
        for attempt in 1..=5u64 {
            self.pace(host);
            let mut req = self
                .http
                .get(&url)
                .header("accept", "application/json")
                .header("user-agent", "plq");
            if let Access::Demo(ApiKey(k)) = &self.access {
                req = req.header(KEY_HEADER, k);
            }
            let resp = req.send().with_context(|| format!("GET {url}"))?;
            match resp.status().as_u16() {
                200 => return Ok(resp.bytes()?.to_vec()),
                404 => return Ok(b"null".to_vec()),
                429 => {
                    eprintln!("429 from {host}, backing off (attempt {attempt})");
                    sleep(Duration::from_secs(20 * attempt));
                }
                s => bail!("GET {url}: HTTP {s}"),
            }
        }
        bail!("GET {url}: rate limited 5 times")
    }
}

#[derive(Debug, Deserialize)]
pub struct PhoenixTickers {
    pub tickers: Vec<Ticker>,
}

#[derive(Debug, Deserialize)]
pub struct Ticker {
    pub symbol: String,
    pub coin_id: Option<String>,
    pub rwa_id: Option<String>,
    pub index: Option<f64>,
    pub index_basis_percentage: Option<f64>,
    pub funding_rate: Option<f64>,
    pub open_interest_usd: Option<f64>,
}

#[derive(Debug, Deserialize)]
pub struct Coin {
    pub id: String,
    pub asset_platform_id: Option<String>,
    #[serde(default)]
    pub platforms: HashMap<String, Option<String>>,
}

impl Coin {
    pub fn platform_address(&self, platform: &str) -> Option<&str> {
        self.platforms
            .get(platform)
            .and_then(|a| a.as_deref())
            .filter(|a| !a.is_empty())
    }
}

#[derive(Debug, Deserialize)]
pub struct Pools {
    pub data: Vec<Pool>,
}

#[derive(Debug, Deserialize)]
pub struct Pool {
    pub attributes: PoolAttributes,
    pub relationships: PoolRelationships,
}

#[derive(Debug, Deserialize)]
pub struct PoolAttributes {
    pub address: String,
    pub volume_usd: PoolVolume,
}

#[derive(Debug, Deserialize)]
pub struct PoolVolume {
    pub h24: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct PoolRelationships {
    pub base_token: Relation,
}

#[derive(Debug, Deserialize)]
pub struct Relation {
    pub data: RelationData,
}

#[derive(Debug, Deserialize)]
pub struct RelationData {
    pub id: String,
}

impl Pool {
    pub fn volume_24h(&self) -> f64 {
        self.attributes
            .volume_usd
            .h24
            .as_deref()
            .and_then(|v| v.parse().ok())
            .unwrap_or(0.0)
    }
}

#[derive(Debug, Deserialize)]
pub struct Ohlcv {
    pub data: OhlcvData,
}

#[derive(Debug, Deserialize)]
pub struct OhlcvData {
    pub attributes: OhlcvAttributes,
}

#[derive(Debug, Deserialize)]
pub struct OhlcvAttributes {
    /// `[unix_seconds, open, high, low, close, volume]`, newest first, minutes with no trades
    /// left out.
    pub ohlcv_list: Vec<[f64; 6]>,
}

#[derive(Debug, Deserialize)]
pub struct MarketChart {
    /// `[unix_millis, price_usd]`.
    pub prices: Vec<[f64; 2]>,
}
