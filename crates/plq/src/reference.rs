//! Reference prices per market and per fill, by the plan's coverage tiers.
//!
//! - A: Solana-native tokens (and SOL): the 1-minute candle of the token's highest-volume
//!   Solana pool. The only tier precise enough to judge a fill.
//! - B: other crypto, including BTC and ETH: CoinGecko's hourly aggregated price, context only.
//! - C: stocks, ETFs and commodities (`rwa_id`): no CoinGecko minute data; Phoenix's own oracle
//!   price is the only reference.
//! - D: no CoinGecko mapping (FX).

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Result, anyhow};
use serde::{Deserialize, Serialize};

use crate::{
    coingecko::{Client, Coin, Endpoint, MarketChart, Ohlcv, PhoenixTickers, Pools, TokenSide},
    decode::Liquidation,
    score::ticks_to_px,
};

pub const WSOL_MINT: &str = "So11111111111111111111111111111111111111112";
const SOLANA: &str = "solana";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Tier {
    A,
    B,
    C,
    D,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MarketRef {
    SolanaPool {
        coin_id: String,
        mint: String,
        pool: String,
        token: TokenSide,
    },
    CoinHourly {
        coin_id: String,
    },
    Rwa {
        rwa_id: String,
    },
    Unmapped,
}

impl MarketRef {
    pub fn tier(&self) -> Tier {
        match self {
            MarketRef::SolanaPool { .. } => Tier::A,
            MarketRef::CoinHourly { .. } => Tier::B,
            MarketRef::Rwa { .. } => Tier::C,
            MarketRef::Unmapped => Tier::D,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MarketEntry {
    pub symbol: String,
    pub tier: Tier,
    pub reference: MarketRef,
    /// Reference-coin tokens in one unit of the Phoenix market; reference prices are scaled
    /// by it.
    pub tokens_per_unit: u32,
}

/// Phoenix lists some low-priced tokens per thousand with a lowercase `k` (`kPEPE`), while
/// CoinGecko's ticker (`KPEPE`) maps to the per-token coin (`pepe`). A coin whose id already
/// starts with `1000` (`1000bonk`) is priced per thousand.
pub fn tokens_per_unit(symbol: &str, coin_id: Option<&str>) -> u32 {
    let thousand = symbol.strip_prefix('k').is_some_and(|rest| {
        !rest.is_empty()
            && rest
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
    });
    match coin_id {
        Some(id) if thousand && !id.starts_with("1000") => 1000,
        _ => 1,
    }
}

impl MarketRef {
    fn coin_id(&self) -> Option<&str> {
        match self {
            MarketRef::SolanaPool { coin_id, .. } | MarketRef::CoinHourly { coin_id } => {
                Some(coin_id)
            }
            MarketRef::Rwa { .. } | MarketRef::Unmapped => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Candle {
    pub t: i64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
}

impl Candle {
    /// `(high + low + close) / 3`.
    pub fn typical(&self) -> f64 {
        (self.high + self.low + self.close) / 3.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PricePoint {
    pub t: i64,
    pub price_usd: f64,
}

/// The reference attached to one fill. `None` inside a variant means the source had no data
/// for that time (for a pool, no trades in that minute).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FillRef {
    PoolMinute {
        pool: String,
        candle: Option<Candle>,
    },
    CoinHourly {
        coin_id: String,
        point: Option<PricePoint>,
    },
    PhoenixOracle {
        rwa_id: String,
    },
    Unmapped,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Fill {
    #[serde(flatten)]
    pub liq: Liquidation,
    pub tier: Tier,
    pub reference: FillRef,
    /// The reference price is more than [`MAX_REF_MARK_GAP`] from Phoenix mark.
    pub ref_off_mark: bool,
}

/// A reference this far from Phoenix mark is more likely a wrong mapping or `tokens_per_unit`
/// (off by 1000x) than a market move.
pub const MAX_REF_MARK_GAP: f64 = 0.2;

/// Whether `reference` is more than [`MAX_REF_MARK_GAP`] from the fill's mark: the minute's
/// typical price for a pool candle, the hourly price for a coin. `false` without a price.
pub fn ref_off_mark(liq: &Liquidation, reference: &FillRef) -> bool {
    let px = match reference {
        FillRef::PoolMinute {
            candle: Some(c), ..
        } => c.typical(),
        FillRef::CoinHourly { point: Some(p), .. } => p.price_usd,
        _ => return false,
    };
    let mark = ticks_to_px(liq.mark_ticks, liq);
    mark > 0.0 && (px / mark - 1.0).abs() > MAX_REF_MARK_GAP
}

/// Map one Phoenix symbol to its reference using the CoinGecko Phoenix ticker list, matching
/// the ticker symbol case-insensitively.
pub fn resolve_market(
    client: &mut Client,
    tickers: &PhoenixTickers,
    symbol: &str,
) -> Result<MarketRef> {
    let Some(t) = tickers
        .tickers
        .iter()
        .find(|t| t.symbol.eq_ignore_ascii_case(symbol))
    else {
        return Ok(MarketRef::Unmapped);
    };
    if let Some(coin_id) = &t.coin_id {
        if let Some(mint) = solana_native_mint(client, coin_id)? {
            let pools: Option<Pools> = client.get(&Endpoint::TokenPools {
                network: SOLANA.into(),
                mint: mint.clone(),
            })?;
            let top = pools
                .into_iter()
                .flat_map(|p| p.data)
                .max_by(|a, b| a.volume_24h().total_cmp(&b.volume_24h()));
            if let Some(top) = top {
                let token = if top.relationships.base_token.data.id == format!("{SOLANA}_{mint}") {
                    TokenSide::Base
                } else {
                    TokenSide::Quote
                };
                return Ok(MarketRef::SolanaPool {
                    coin_id: coin_id.clone(),
                    mint,
                    pool: top.attributes.address,
                    token,
                });
            }
        }
        return Ok(MarketRef::CoinHourly {
            coin_id: coin_id.clone(),
        });
    }
    if let Some(rwa_id) = &t.rwa_id {
        return Ok(MarketRef::Rwa {
            rwa_id: rwa_id.clone(),
        });
    }
    Ok(MarketRef::Unmapped)
}

fn solana_native_mint(client: &mut Client, coin_id: &str) -> Result<Option<String>> {
    if coin_id == SOLANA {
        return Ok(Some(WSOL_MINT.into()));
    }
    let coin: Option<Coin> = client.get(&Endpoint::Coin { id: coin_id.into() })?;
    Ok(coin.and_then(|c| {
        (c.asset_platform_id.as_deref() == Some(SOLANA))
            .then(|| c.platform_address(SOLANA).map(str::to_string))
            .flatten()
    }))
}

/// The 1-minute candle containing `t`. Candles are fetched an hour at a time, ending at the
/// first full hour at or after the fill's minute: `before_timestamp` is inclusive, so a fill in
/// minute :00 asks for the hour ending at that minute.
pub fn pool_minute(
    client: &mut Client,
    pool: &str,
    token: TokenSide,
    t: i64,
) -> Result<Option<Candle>> {
    let minute = t.div_euclid(60) * 60;
    let ohlcv: Option<Ohlcv> = client.get(&Endpoint::PoolMinutes {
        network: SOLANA.into(),
        pool: pool.into(),
        before: hour_ending_at_or_after(minute),
        token,
    })?;
    Ok(ohlcv.and_then(|o| {
        o.data
            .attributes
            .ohlcv_list
            .iter()
            .find(|r| r[0] as i64 == minute)
            .map(|r| Candle {
                t: minute,
                open: r[1],
                high: r[2],
                low: r[3],
                close: r[4],
                volume: r[5],
            })
    }))
}

pub fn hour_ending_at_or_after(t: i64) -> i64 {
    -(-t).div_euclid(3600) * 3600
}

/// Whole UTC days covering every fill, as `(from, to)` unix seconds.
pub fn chart_window(liqs: &[Liquidation]) -> Option<(i64, i64)> {
    let min = liqs.iter().map(|l| l.block_time).min()?;
    let max = liqs.iter().map(|l| l.block_time).max()?;
    chart_window_of(min, max)
}

pub fn chart_window_of(first: i64, last: i64) -> Option<(i64, i64)> {
    (first <= last).then(|| {
        (
            first.div_euclid(86400) * 86400,
            (last.div_euclid(86400) + 1) * 86400,
        )
    })
}

/// The hourly CoinGecko price closest to `t`, if one lies within 90 minutes.
pub fn nearest_point(chart: &MarketChart, t: i64) -> Option<PricePoint> {
    chart
        .prices
        .iter()
        .map(|p| PricePoint {
            t: (p[0] / 1000.0) as i64,
            price_usd: p[1],
        })
        .min_by_key(|p| (p.t - t).abs())
        .filter(|p| (p.t - t).abs() <= 90 * 60)
}

/// Resolve every market seen in `liqs` and attach a reference to each fill.
pub fn attach(
    client: &mut Client,
    liqs: Vec<Liquidation>,
) -> Result<(Vec<MarketEntry>, Vec<Fill>)> {
    let tickers: PhoenixTickers = client
        .get(&Endpoint::PhoenixTickers)?
        .ok_or_else(|| anyhow!("CoinGecko has no Phoenix exchange"))?;
    let symbols: BTreeSet<&str> = liqs.iter().map(|l| l.market.symbol.as_str()).collect();
    let mut markets = BTreeMap::new();
    for s in symbols {
        markets.insert(s.to_string(), resolve_market(client, &tickers, s)?);
    }
    let window = chart_window(&liqs);
    let mut charts: BTreeMap<String, Option<MarketChart>> = BTreeMap::new();
    let mut fills = Vec::with_capacity(liqs.len());
    for liq in liqs {
        let market = markets
            .get(&liq.market.symbol)
            .ok_or_else(|| anyhow!("unresolved market {}", liq.market.symbol))?;
        let k = f64::from(tokens_per_unit(&liq.market.symbol, market.coin_id()));
        let reference = match market {
            MarketRef::SolanaPool { pool, token, .. } => FillRef::PoolMinute {
                pool: pool.clone(),
                candle: pool_minute(client, pool, *token, liq.block_time)?.map(|c| Candle {
                    open: c.open * k,
                    high: c.high * k,
                    low: c.low * k,
                    close: c.close * k,
                    ..c
                }),
            },
            MarketRef::CoinHourly { coin_id } => {
                if !charts.contains_key(coin_id) {
                    let chart = match window {
                        Some((from, to)) => client.get(&Endpoint::CoinChartRange {
                            id: coin_id.clone(),
                            from,
                            to,
                        })?,
                        None => None,
                    };
                    charts.insert(coin_id.clone(), chart);
                }
                let point = charts
                    .get(coin_id)
                    .and_then(Option::as_ref)
                    .and_then(|c| nearest_point(c, liq.block_time))
                    .map(|p| PricePoint {
                        price_usd: p.price_usd * k,
                        ..p
                    });
                FillRef::CoinHourly {
                    coin_id: coin_id.clone(),
                    point,
                }
            }
            MarketRef::Rwa { rwa_id } => FillRef::PhoenixOracle {
                rwa_id: rwa_id.clone(),
            },
            MarketRef::Unmapped => FillRef::Unmapped,
        };
        fills.push(Fill {
            tier: market.tier(),
            ref_off_mark: ref_off_mark(&liq, &reference),
            liq,
            reference,
        });
    }
    let entries = markets
        .into_iter()
        .map(|(symbol, reference)| MarketEntry {
            tokens_per_unit: tokens_per_unit(&symbol, reference.coin_id()),
            tier: reference.tier(),
            symbol,
            reference,
        })
        .collect();
    Ok((entries, fills))
}
