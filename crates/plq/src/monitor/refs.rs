//! Live CoinGecko references per Phoenix market, by the report's tiers.
//!
//! - A: the token's main Solana pool, from CoinGecko onchain (`/pools/multi`, batched), and its
//!   last 1-minute candle for the range.
//! - B: CoinGecko's coin price (`/simple/price`, batched).
//! - C and D: no live CoinGecko price.

use std::{
    collections::HashMap,
    thread::sleep,
    time::{Duration, Instant},
};

use anyhow::{Result, anyhow, bail};
use serde::{Deserialize, Serialize};

use crate::{
    coingecko::{
        Access, ApiKey, CG_BASE, GT_BASE, KEY_HEADER, PRO_BASE, PRO_KEY_HEADER, TokenSide,
    },
    reference::{MarketEntry, MarketRef, Tier, tokens_per_unit},
};

/// What a market is watched against.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LiveRef {
    Pool { pool: String, token: TokenSide },
    Coin { coin_id: String },
    None { why: &'static str },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Watch {
    pub symbol: String,
    /// `None`: Phoenix lists the market but `markets.json` doesn't (no liquidation in the
    /// report's window), so it has no tier yet.
    pub tier: Option<Tier>,
    pub reference: LiveRef,
    /// Reference-coin tokens in one unit of the Phoenix market.
    pub scale: f64,
}

pub const NO_REF_RWA: &str = "stock, ETF or commodity: CoinGecko has no live price for it";
pub const NO_REF_UNMAPPED: &str = "FX or not on CoinGecko";
pub const NO_REF_UNLISTED: &str = "not in markets.json yet";

/// The watch for `symbol` from the report's market list.
pub fn watch(symbol: &str, markets: &[MarketEntry]) -> Watch {
    let Some(m) = markets.iter().find(|m| m.symbol == symbol) else {
        return Watch {
            symbol: symbol.to_string(),
            tier: None,
            reference: LiveRef::None {
                why: NO_REF_UNLISTED,
            },
            scale: 1.0,
        };
    };
    let (reference, coin) = match &m.reference {
        MarketRef::SolanaPool {
            pool,
            token,
            coin_id,
            ..
        } => (
            LiveRef::Pool {
                pool: pool.clone(),
                token: *token,
            },
            Some(coin_id.as_str()),
        ),
        MarketRef::CoinHourly { coin_id } => (
            LiveRef::Coin {
                coin_id: coin_id.clone(),
            },
            Some(coin_id.as_str()),
        ),
        MarketRef::Rwa { .. } => (LiveRef::None { why: NO_REF_RWA }, None),
        MarketRef::Unmapped => (
            LiveRef::None {
                why: NO_REF_UNMAPPED,
            },
            None,
        ),
    };
    Watch {
        symbol: symbol.to_string(),
        tier: Some(m.tier),
        reference,
        scale: f64::from(tokens_per_unit(symbol, coin)),
    }
}

/// One pool's last complete minute.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Minute {
    pub t: i64,
    pub low: f64,
    pub high: f64,
}

/// Prices in dollars per reference token, unscaled.
#[derive(Debug, Default, Clone)]
pub struct Prices {
    pub pools: HashMap<String, f64>,
    pub coins: HashMap<String, f64>,
    pub minutes: HashMap<String, Minute>,
}

impl Prices {
    /// `w`'s reference price in dollars per Phoenix unit.
    pub fn reference(&self, w: &Watch) -> Option<f64> {
        let p = match &w.reference {
            LiveRef::Pool { pool, .. } => self.pools.get(pool),
            LiveRef::Coin { coin_id } => self.coins.get(coin_id),
            LiveRef::None { .. } => None,
        }?;
        Some(p * w.scale)
    }

    pub fn minute(&self, w: &Watch) -> Option<Minute> {
        let LiveRef::Pool { pool, .. } = &w.reference else {
            return None;
        };
        self.minutes.get(pool).map(|m| Minute {
            low: m.low * w.scale,
            high: m.high * w.scale,
            ..*m
        })
    }
}

/// `/onchain/networks/solana/pools/multi` takes at most 30 addresses.
const POOLS_PER_CALL: usize = 30;
const COINS_PER_CALL: usize = 100;

/// Calls CoinGecko for live prices. Retries a connection error or 5xx twice within the cycle;
/// after a 429 it stops calling for a cooldown that doubles while 429s continue, so the
/// monitor stays well inside the plan's rate limit and a missed read just leaves a gap.
pub struct Live {
    access: Access,
    http: reqwest::blocking::Client,
    cooldown_until: Option<Instant>,
    rate_limited: u32,
}

#[derive(Debug, Deserialize)]
struct MultiPools {
    data: Vec<MultiPool>,
}

#[derive(Debug, Deserialize)]
struct MultiPool {
    attributes: MultiPoolAttrs,
}

#[derive(Debug, Deserialize)]
struct MultiPoolAttrs {
    address: String,
    base_token_price_usd: Option<String>,
    quote_token_price_usd: Option<String>,
}

#[derive(Debug, Deserialize)]
struct OhlcvResp {
    data: OhlcvData,
}

#[derive(Debug, Deserialize)]
struct OhlcvData {
    attributes: OhlcvAttrs,
}

#[derive(Debug, Deserialize)]
struct OhlcvAttrs {
    ohlcv_list: Vec<[f64; 6]>,
}

#[derive(Debug, Deserialize)]
struct SimplePrice {
    usd: Option<f64>,
}

impl Live {
    pub fn new(access: Access) -> Result<Self> {
        Ok(Self {
            access,
            http: reqwest::blocking::Client::builder()
                .timeout(Duration::from_secs(10))
                .build()?,
            cooldown_until: None,
            rate_limited: 0,
        })
    }

    pub fn access(&self) -> &Access {
        &self.access
    }

    /// Minute candles fetched per cycle, and how far a market must diverge to get one. With a
    /// paid key every tier A pool gets one each cycle; keyless, only pools already diverging,
    /// to stay inside GeckoTerminal's 30 calls a minute.
    pub fn minute_budget(&self) -> (usize, f64) {
        match self.access {
            Access::Pro(_) => (30, 0.0),
            Access::Demo(_) => (10, 100.0),
            Access::Keyless => (3, 200.0),
        }
    }

    fn onchain_url(&self, path: &str) -> String {
        match self.access {
            Access::Pro(_) => format!("{PRO_BASE}/onchain{path}"),
            Access::Demo(_) => format!("{CG_BASE}/onchain{path}"),
            Access::Keyless => format!("{GT_BASE}{path}"),
        }
    }

    fn coin_url(&self, path: &str) -> String {
        match self.access {
            Access::Pro(_) => format!("{PRO_BASE}{path}"),
            _ => format!("{CG_BASE}{path}"),
        }
    }

    pub fn cooling_down(&self) -> bool {
        self.cooldown_until.is_some_and(|t| Instant::now() < t)
    }

    fn get<T: serde::de::DeserializeOwned>(&mut self, url: &str) -> Result<Option<T>> {
        if self.cooling_down() {
            bail!("rate limited: cooling down");
        }
        let mut last = String::new();
        for attempt in 0..3u32 {
            if attempt > 0 {
                sleep(Duration::from_secs(1 << (attempt - 1)));
            }
            let mut req = self
                .http
                .get(url)
                .header("accept", "application/json")
                .header("user-agent", "plq-monitor");
            match &self.access {
                Access::Pro(ApiKey(k)) => req = req.header(PRO_KEY_HEADER, k),
                Access::Demo(ApiKey(k)) => req = req.header(KEY_HEADER, k),
                Access::Keyless => {}
            }
            let resp = match req.send() {
                Ok(r) => r,
                Err(e) => {
                    last = e.without_url().to_string();
                    continue;
                }
            };
            match resp.status().as_u16() {
                200 => {
                    self.rate_limited = 0;
                    return Ok(Some(
                        resp.json().map_err(|e| anyhow!("{}", e.without_url()))?,
                    ));
                }
                404 => return Ok(None),
                429 => {
                    self.rate_limited = (self.rate_limited + 1).min(6);
                    let wait = Duration::from_secs(30 << (self.rate_limited - 1));
                    self.cooldown_until = Some(Instant::now() + wait);
                    bail!("HTTP 429: pausing CoinGecko calls for {}s", wait.as_secs());
                }
                s if s >= 500 => last = format!("HTTP {s}"),
                s => bail!("HTTP {s}"),
            }
        }
        bail!("gave up after 3 attempts: {last}")
    }

    /// Dollar price of each pool's priced token.
    pub fn pool_prices(&mut self, pools: &[(String, TokenSide)]) -> Result<HashMap<String, f64>> {
        let side: HashMap<&str, TokenSide> = pools.iter().map(|(p, s)| (p.as_str(), *s)).collect();
        let mut out = HashMap::new();
        for chunk in pools.chunks(POOLS_PER_CALL) {
            let addrs: Vec<&str> = chunk.iter().map(|(p, _)| p.as_str()).collect();
            let url =
                self.onchain_url(&format!("/networks/solana/pools/multi/{}", addrs.join(",")));
            let Some(resp) = self.get::<MultiPools>(&url)? else {
                continue;
            };
            for p in resp.data {
                let a = p.attributes;
                let px = match side.get(a.address.as_str()) {
                    Some(TokenSide::Base) => a.base_token_price_usd,
                    Some(TokenSide::Quote) => a.quote_token_price_usd,
                    None => continue,
                };
                if let Some(px) = px.and_then(|s| s.parse::<f64>().ok()) {
                    out.insert(a.address, px);
                }
            }
        }
        Ok(out)
    }

    pub fn coin_prices(&mut self, ids: &[String]) -> Result<HashMap<String, f64>> {
        let mut out = HashMap::new();
        for chunk in ids.chunks(COINS_PER_CALL) {
            let url = self.coin_url(&format!(
                "/simple/price?vs_currencies=usd&ids={}",
                chunk.join(",")
            ));
            let Some(resp) = self.get::<HashMap<String, SimplePrice>>(&url)? else {
                continue;
            };
            out.extend(
                resp.into_iter()
                    .filter_map(|(id, p)| p.usd.map(|px| (id, px))),
            );
        }
        Ok(out)
    }

    /// The pool's newest minute candle, if it closed within the last three minutes.
    pub fn last_minute(
        &mut self,
        pool: &str,
        token: TokenSide,
        now: i64,
    ) -> Result<Option<Minute>> {
        let side = match token {
            TokenSide::Base => "base",
            TokenSide::Quote => "quote",
        };
        let url = self.onchain_url(&format!(
            "/networks/solana/pools/{pool}/ohlcv/minute?aggregate=1&limit=1&currency=usd&token={side}"
        ));
        let resp: Option<OhlcvResp> = self.get(&url)?;
        Ok(resp
            .and_then(|r| r.data.attributes.ohlcv_list.into_iter().next())
            .map(|c| Minute {
                t: c[0] as i64,
                high: c[2],
                low: c[3],
            })
            .filter(|m| now - m.t <= 180))
    }
}

/// Identifiers that go into a URL path: ASCII letters, digits, `-` and `_` only.
pub fn safe_id(v: &str) -> bool {
    !v.is_empty()
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}
