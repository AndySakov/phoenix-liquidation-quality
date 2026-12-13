//! CoinGecko API access with a disk cache.
//!
//! With `COINGECKO_PRO_API_KEY` set (a paid key, such as the hackathon's Analyst plan), requests
//! go to the Pro API (`pro-api.coingecko.com/api/v3`, key in the `x-cg-pro-api-key` header,
//! onchain data under `/onchain`). Else, with `COINGECKO_API_KEY` set, they go to the Demo API
//! (`api.coingecko.com/api/v3`, key in the `x-cg-demo-api-key` header). Without either, coin
//! data comes from the keyless CoinGecko API and onchain pool data from GeckoTerminal's keyless
//! API, CoinGecko's own source for `/onchain`. A key is only ever sent as a header: it never
//! appears in a URL, a cache file name, a log line or `Debug` output.

use std::{
    collections::{HashMap, HashSet},
    fmt, fs,
    path::PathBuf,
    thread::sleep,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, de::DeserializeOwned};

const CG_BASE: &str = "https://api.coingecko.com/api/v3";
const GT_BASE: &str = "https://api.geckoterminal.com/api/v2";
const PRO_BASE: &str = "https://pro-api.coingecko.com/api/v3";
const KEY_HEADER: &str = "x-cg-demo-api-key";
const PRO_KEY_HEADER: &str = "x-cg-pro-api-key";
pub const KEY_ENV: &str = "COINGECKO_API_KEY";
pub const PRO_KEY_ENV: &str = "COINGECKO_PRO_API_KEY";

#[derive(Clone)]
pub struct ApiKey(String);

impl fmt::Debug for ApiKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ApiKey(<redacted>)")
    }
}

#[derive(Debug, Clone)]
pub enum Access {
    Pro(ApiKey),
    Demo(ApiKey),
    Keyless,
}

impl Access {
    /// `COINGECKO_PRO_API_KEY` first, then `COINGECKO_API_KEY`, else keyless.
    pub fn from_env() -> Self {
        let var = |name: &str| {
            std::env::var(name)
                .ok()
                .map(|k| k.trim().to_string())
                .filter(|k| !k.is_empty())
        };
        if let Some(k) = var(PRO_KEY_ENV) {
            Access::pro(k)
        } else if let Some(k) = var(KEY_ENV) {
            Access::demo(k)
        } else {
            Access::Keyless
        }
    }

    pub fn pro(key: impl Into<String>) -> Self {
        Access::Pro(ApiKey(key.into()))
    }

    pub fn demo(key: impl Into<String>) -> Self {
        Access::Demo(ApiKey(key.into()))
    }

    pub fn label(&self) -> &'static str {
        match self {
            Access::Pro(_) => "CoinGecko Pro API",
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

    pub fn onchain(&self) -> bool {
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
            (Access::Pro(_), true) => format!("{PRO_BASE}/onchain{}", self.path()),
            (Access::Pro(_), false) => format!("{PRO_BASE}{}", self.path()),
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
    refetch_onchain: bool,
    refetched: HashSet<String>,
    last_call: HashMap<&'static str, Instant>,
}

impl Client {
    pub fn new(access: Access, cache: impl Into<PathBuf>, offline: bool) -> Self {
        Self {
            access,
            http: reqwest::blocking::Client::new(),
            cache: cache.into(),
            offline,
            refetch_onchain: false,
            refetched: HashSet::new(),
            last_call: HashMap::new(),
        }
    }

    /// Fetch onchain responses (token pools, pool candles) again once per run, overwriting the
    /// cache, so data cached from GeckoTerminal can be replaced with the CoinGecko API's own.
    /// Ignored offline.
    pub fn refetch_onchain(mut self, on: bool) -> Self {
        self.refetch_onchain = on;
        self
    }

    pub fn access(&self) -> &Access {
        &self.access
    }

    /// Cached response, else fetch and cache it. `None` means CoinGecko answered 404, which is
    /// cached too, so offline runs reproduce it. A 404 cached for a pool or token that was not
    /// yet indexed stays until its file is deleted.
    pub fn get<T: DeserializeOwned>(&mut self, ep: &Endpoint) -> Result<Option<T>> {
        ep.validate()?;
        let name = ep.cache_name();
        let path = self.cache.join(&name);
        if self.refetch_onchain && !self.offline && ep.onchain() && !self.refetched.contains(&name)
        {
            let b = self.fetch(ep)?;
            fs::create_dir_all(&self.cache)?;
            fs::write(&path, &b)?;
            self.refetched.insert(name);
            return serde_json::from_slice(&b).with_context(|| format!("parse {}", path.display()));
        }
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
            (Access::Pro(_), _) => Duration::from_millis(150),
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
        let key = match &self.access {
            Access::Pro(ApiKey(k)) => Some((PRO_KEY_HEADER, k.clone())),
            Access::Demo(ApiKey(k)) => Some((KEY_HEADER, k.clone())),
            Access::Keyless => None,
        };
        let http = self.http.clone();
        let body = get_with_retries(&BACKOFF, |n| {
            self.pace(host);
            let mut req = http
                .get(&url)
                .header("accept", "application/json")
                .header("user-agent", "plq");
            if let Some((name, k)) = &key {
                req = req.header(*name, k);
            }
            let outcome = attempt(req);
            if let Some(why) = outcome.retry_reason() {
                eprintln!("GET {url}: {why} (attempt {n} of {})", BACKOFF.attempts);
            }
            outcome
        })
        .with_context(|| format!("GET {url}"))?;
        Ok(body.unwrap_or_else(|| b"null".to_vec()))
    }
}

/// How often and how long to wait between attempts at one request.
struct Backoff {
    attempts: u64,
    /// After a connection error or 5xx: doubles on each attempt.
    transient: Duration,
    /// After a 429: grows linearly, since rate limits reset per minute.
    rate_limited: Duration,
}

const BACKOFF: Backoff = Backoff {
    attempts: 6,
    transient: Duration::from_secs(2),
    rate_limited: Duration::from_secs(20),
};

/// What one HTTP attempt came back with.
enum Outcome {
    Body(Vec<u8>),
    NotFound,
    /// Connection reset, timeout or a body cut off mid-read: worth another try.
    Transport(String),
    Status(u16),
}

impl Outcome {
    fn retry_reason(&self) -> Option<String> {
        match self {
            Outcome::Transport(e) => Some(e.clone()),
            Outcome::Status(s) if *s == 429 || *s >= 500 => Some(format!("HTTP {s}")),
            _ => None,
        }
    }
}

fn attempt(req: reqwest::blocking::RequestBuilder) -> Outcome {
    let resp = match req.send() {
        Ok(r) => r,
        Err(e) => return Outcome::Transport(e.without_url().to_string()),
    };
    match resp.status().as_u16() {
        200 => match resp.bytes() {
            Ok(b) => Outcome::Body(b.to_vec()),
            Err(e) => Outcome::Transport(e.without_url().to_string()),
        },
        404 => Outcome::NotFound,
        s => Outcome::Status(s),
    }
}

/// Run `try_once` (given the attempt number, from 1) until it returns a body or a 404 (`None`),
/// waiting between attempts after a connection error, a 429 or a 5xx. Any other status fails at
/// once: a bad key or a bad request does not get better by asking again.
fn get_with_retries(
    backoff: &Backoff,
    mut try_once: impl FnMut(u64) -> Outcome,
) -> Result<Option<Vec<u8>>> {
    let mut last = String::new();
    for n in 1..=backoff.attempts {
        let wait = match try_once(n) {
            Outcome::Body(b) => return Ok(Some(b)),
            Outcome::NotFound => return Ok(None),
            Outcome::Status(429) => {
                last = "HTTP 429".into();
                backoff.rate_limited * n as u32
            }
            Outcome::Status(s) if s >= 500 => {
                last = format!("HTTP {s}");
                backoff.transient * 2u32.pow(n as u32 - 1)
            }
            Outcome::Status(s) => bail!("HTTP {s}"),
            Outcome::Transport(e) => {
                last = e;
                backoff.transient * 2u32.pow(n as u32 - 1)
            }
        };
        if n < backoff.attempts {
            sleep(wait);
        }
    }
    bail!("gave up after {} attempts: {last}", backoff.attempts)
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

#[cfg(test)]
mod tests {
    use std::{
        io::{Read, Write},
        net::TcpListener,
        thread,
    };

    use super::*;

    const NO_WAIT: Backoff = Backoff {
        attempts: 6,
        transient: Duration::ZERO,
        rate_limited: Duration::ZERO,
    };

    enum Reply {
        /// Read the request, then close the connection without answering.
        Hangup,
        Status(u16, &'static str),
    }

    /// Serve one connection per reply, in order; returns the URL and how many requests arrived.
    fn serve(replies: Vec<Reply>) -> (String, thread::JoinHandle<usize>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/x", listener.local_addr().unwrap());
        let handle = thread::spawn(move || {
            let mut served = 0;
            for reply in replies {
                let (mut conn, _) = listener.accept().unwrap();
                let mut buf = [0u8; 4096];
                let _ = conn.read(&mut buf).unwrap();
                served += 1;
                if let Reply::Status(code, body) = reply {
                    let head = format!(
                        "HTTP/1.1 {code} X\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                        body.len()
                    );
                    conn.write_all(head.as_bytes()).unwrap();
                    conn.write_all(body.as_bytes()).unwrap();
                }
            }
            served
        });
        (url, handle)
    }

    fn get(url: &str, backoff: &Backoff) -> Result<Option<Vec<u8>>> {
        let http = reqwest::blocking::Client::new();
        get_with_retries(backoff, |_| attempt(http.get(url)))
    }

    #[test]
    fn a_dropped_connection_a_429_and_a_503_are_retried_until_the_body_arrives() {
        let (url, server) = serve(vec![
            Reply::Hangup,
            Reply::Status(429, ""),
            Reply::Status(503, "busy"),
            Reply::Status(200, r#"{"ok":true}"#),
        ]);
        let body = get(&url, &NO_WAIT).unwrap();
        assert_eq!(body.as_deref(), Some(&br#"{"ok":true}"#[..]));
        assert_eq!(server.join().unwrap(), 4);
    }

    #[test]
    fn a_404_is_none_without_a_retry() {
        let (url, server) = serve(vec![Reply::Status(404, "")]);
        assert_eq!(get(&url, &NO_WAIT).unwrap(), None);
        assert_eq!(server.join().unwrap(), 1);
    }

    #[test]
    fn a_401_fails_at_once() {
        let (url, server) = serve(vec![Reply::Status(401, "bad key")]);
        let err = get(&url, &NO_WAIT).unwrap_err();
        assert_eq!(err.to_string(), "HTTP 401");
        assert_eq!(server.join().unwrap(), 1);
    }

    #[test]
    fn repeated_connection_failures_give_up_after_the_last_attempt() {
        let backoff = Backoff {
            attempts: 3,
            ..NO_WAIT
        };
        let (url, server) = serve(vec![Reply::Hangup, Reply::Hangup, Reply::Hangup]);
        let err = get(&url, &backoff).unwrap_err().to_string();
        assert!(err.starts_with("gave up after 3 attempts: "), "{err}");
        assert_eq!(server.join().unwrap(), 3);
    }

    #[test]
    fn waits_double_after_connection_errors_and_grow_linearly_after_429() {
        let mut replies = vec![
            Outcome::Transport("reset".into()),
            Outcome::Status(502),
            Outcome::Status(429),
            Outcome::Status(429),
        ]
        .into_iter();
        let backoff = Backoff {
            attempts: 5,
            transient: Duration::from_millis(10),
            rate_limited: Duration::from_millis(15),
        };
        let start = Instant::now();
        let body = get_with_retries(&backoff, |_| {
            replies.next().unwrap_or(Outcome::Body(b"1".to_vec()))
        })
        .unwrap();
        assert_eq!(body, Some(b"1".to_vec()));
        // 10 + 20 after the transient failures, then 15 * 3 + 15 * 4 after the 429s.
        assert!(start.elapsed() >= Duration::from_millis(135));
    }
}
