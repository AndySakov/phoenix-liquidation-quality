//! Liquidation cost per fill and its aggregates.
//!
//! Loss vs mark is positive when the liquidated trader got a worse price than Phoenix mark:
//! for a sell (closing a long) mark notional minus filled notional, for a buy the reverse.
//! Filled notional is matched quote before the taker fee.
//!
//! Against a tier A reference (a 1-minute pool candle) only the part of the fill beyond the
//! minute's range counts: a sell below the low, a buy above the high. Inside the range a fill
//! can't be told apart from a fair one at this resolution.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use serde::{Deserialize, Serialize};

use crate::{
    decode::{Liquidation, Side},
    reference::{Fill, FillRef, Tier},
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Band {
    pub low: f64,
    pub high: f64,
    /// `(high + low + close) / 3`.
    pub typical: f64,
    pub width_bps: f64,
    /// How far the fill was beyond the range, against the trader; 0 inside it.
    pub beyond_bps: f64,
    pub beyond_usd: f64,
    /// Phoenix mark minus the typical pool price, in bps of the latter.
    pub mark_gap_bps: f64,
    /// Phoenix perp basis at the fill, `mark / spot - 1` in bps, where Phoenix emitted a spot.
    pub basis_bps: Option<f64>,
    /// `beyond_bps` against the range shifted by `basis_bps`; equals `beyond_bps` when the
    /// basis is unknown.
    pub beyond_adj_bps: f64,
}

fn beyond(side: Side, fill_px: f64, low: f64, high: f64) -> f64 {
    match side {
        Side::Sell => (1e4 * (low - fill_px) / low).max(0.0),
        Side::Buy => (1e4 * (fill_px - high) / high).max(0.0),
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Scored {
    pub sig: String,
    pub t: i64,
    pub symbol: String,
    pub side: Side,
    pub tier: Tier,
    pub base_units: f64,
    pub fill_px: f64,
    pub mark_px: f64,
    pub notional_usd: f64,
    pub loss_usd: f64,
    pub bps: f64,
    /// Phoenix's oracle price at the fill, where Phoenix emitted one.
    pub phoenix_spot_px: Option<f64>,
    /// Limit price of the forced IOC order.
    pub limit_px: Option<f64>,
    pub band: Option<Band>,
    /// CoinGecko hourly price nearest the fill (tier B, context only).
    pub hourly_px: Option<f64>,
    pub liquidator: String,
    /// The Phoenix trader account that was liquidated.
    pub liquidated_trader: String,
}

fn pow10(e: i32) -> f64 {
    10f64.powi(e)
}

/// USD per base unit for a price in ticks.
pub fn ticks_to_px(ticks: u64, l: &Liquidation) -> f64 {
    ticks as f64 * f64::from(l.market.tick_size) * pow10(i32::from(l.market.base_lot_decimals))
        / pow10(i32::from(l.market.quote_lot_decimals))
}

/// `None` for a fill that moved no base lots.
pub fn score(f: &Fill) -> Option<Scored> {
    let l = &f.liq;
    if l.base_lots_filled == 0 {
        return None;
    }
    let quote = pow10(i32::from(l.market.quote_lot_decimals));
    let mark_notional =
        l.mark_ticks as f64 * f64::from(l.market.tick_size) * l.base_lots_filled as f64;
    let filled = l.filled_notional as f64;
    let loss = match l.side {
        Side::Sell => mark_notional - filled,
        Side::Buy => filled - mark_notional,
    };
    let base_units = l.base_lots_filled as f64 / pow10(i32::from(l.market.base_lot_decimals));
    let notional_usd = mark_notional / quote;
    let fill_px = filled / quote / base_units;
    let mark_px = notional_usd / base_units;
    let phoenix_spot_px = l.summary.as_ref().map(|s| ticks_to_px(s.spot_ticks, l));
    let band = match &f.reference {
        FillRef::PoolMinute {
            candle: Some(c), ..
        } => {
            let typical = c.typical();
            let beyond_bps = beyond(l.side, fill_px, c.low, c.high);
            let basis = phoenix_spot_px
                .filter(|s| *s > 0.0)
                .map(|spot| mark_px / spot - 1.0);
            let beyond_adj_bps = basis.map_or(beyond_bps, |b| {
                beyond(l.side, fill_px, c.low * (1.0 + b), c.high * (1.0 + b))
            });
            Some(Band {
                low: c.low,
                high: c.high,
                typical,
                width_bps: 1e4 * (c.high - c.low) / typical,
                beyond_bps,
                beyond_usd: beyond_bps / 1e4 * notional_usd,
                mark_gap_bps: 1e4 * (mark_px - typical) / typical,
                basis_bps: basis.map(|b| 1e4 * b),
                beyond_adj_bps,
            })
        }
        _ => None,
    };
    let hourly_px = match &f.reference {
        FillRef::CoinHourly { point: Some(p), .. } => Some(p.price_usd),
        _ => None,
    };
    Some(Scored {
        sig: l.sig.clone(),
        t: l.block_time,
        symbol: l.market.symbol.clone(),
        side: l.side,
        tier: f.tier,
        base_units,
        fill_px,
        mark_px,
        notional_usd,
        loss_usd: loss / quote,
        bps: 1e4 * loss / mark_notional,
        phoenix_spot_px,
        limit_px: l.limit_ticks.map(|t| ticks_to_px(t, l)),
        band,
        hourly_px,
        liquidator: l.liquidator.clone(),
        liquidated_trader: l.liquidated_trader.clone(),
    })
}

/// Score every fill once: an exact repeat of a liquidation row (the same input line twice) is
/// dropped; two fills of one position in one transaction differ in their quantities and both
/// count.
pub fn score_all(fills: &[Fill]) -> Vec<Scored> {
    let mut seen = HashSet::new();
    fills
        .iter()
        .filter(|f| seen.insert(&f.liq))
        .filter_map(score)
        .collect()
}

/// Middle value, or the mean of the two middle values.
pub fn median(xs: &[f64]) -> Option<f64> {
    let mut v = xs.to_vec();
    v.sort_by(f64::total_cmp);
    let n = v.len();
    match n {
        0 => None,
        _ if n % 2 == 1 => Some(v[n / 2]),
        _ => Some((v[n / 2 - 1] + v[n / 2]) / 2.0),
    }
}

/// Nearest-rank percentile on the sorted values: index `min(n - 1, floor(p * n))`.
pub fn percentile(xs: &[f64], p: f64) -> Option<f64> {
    let mut v = xs.to_vec();
    v.sort_by(f64::total_cmp);
    let i = ((p * v.len() as f64) as usize).min(v.len().checked_sub(1)?);
    Some(v[i])
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BandStats {
    pub judged: usize,
    /// Loss vs mark over the judged fills only.
    pub loss_usd: f64,
    pub outside: usize,
    pub worst_beyond_bps: f64,
    pub beyond_usd: f64,
    pub median_width_bps: f64,
    /// Judged fills with a Phoenix basis.
    pub basis_known: usize,
    pub outside_adj: usize,
    pub beyond_adj_usd: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stats {
    pub n: usize,
    pub median_bps: f64,
    pub p90_bps: f64,
    pub worst_bps: f64,
    pub loss_usd: f64,
    pub notional_usd: f64,
    pub better_than_mark: usize,
    pub band: Option<BandStats>,
}

/// `None` for no fills.
pub fn stats(xs: &[&Scored]) -> Option<Stats> {
    let bps: Vec<f64> = xs.iter().map(|s| s.bps).collect();
    let judged: Vec<(&Scored, &Band)> = xs
        .iter()
        .filter_map(|s| s.band.as_ref().map(|b| (*s, b)))
        .collect();
    let band = (!judged.is_empty()).then(|| BandStats {
        judged: judged.len(),
        loss_usd: judged.iter().map(|(s, _)| s.loss_usd).sum(),
        outside: judged.iter().filter(|(_, b)| b.beyond_bps > 0.0).count(),
        worst_beyond_bps: judged.iter().map(|(_, b)| b.beyond_bps).fold(0.0, f64::max),
        beyond_usd: judged.iter().map(|(_, b)| b.beyond_usd).sum(),
        median_width_bps: median(&judged.iter().map(|(_, b)| b.width_bps).collect::<Vec<_>>())
            .unwrap_or(0.0),
        basis_known: judged.iter().filter(|(_, b)| b.basis_bps.is_some()).count(),
        outside_adj: judged
            .iter()
            .filter(|(_, b)| b.beyond_adj_bps > 0.0)
            .count(),
        beyond_adj_usd: judged
            .iter()
            .map(|(s, b)| b.beyond_adj_bps / 1e4 * s.notional_usd)
            .sum(),
    });
    Some(Stats {
        n: xs.len(),
        median_bps: median(&bps)?,
        p90_bps: percentile(&bps, 0.9)?,
        worst_bps: bps.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        loss_usd: xs.iter().map(|s| s.loss_usd).sum(),
        notional_usd: xs.iter().map(|s| s.notional_usd).sum(),
        better_than_mark: bps.iter().filter(|b| **b < 0.0).count(),
        band,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MarketStats {
    pub symbol: String,
    pub tier: Tier,
    #[serde(flatten)]
    pub stats: Stats,
}

/// Per-market stats, largest USD loss vs mark first.
pub fn by_market(scored: &[Scored]) -> Vec<MarketStats> {
    let mut groups: BTreeMap<&str, Vec<&Scored>> = BTreeMap::new();
    for s in scored {
        groups.entry(&s.symbol).or_default().push(s);
    }
    let mut out: Vec<MarketStats> = groups
        .into_iter()
        .filter_map(|(symbol, xs)| {
            Some(MarketStats {
                symbol: symbol.to_string(),
                tier: xs[0].tier,
                stats: stats(&xs)?,
            })
        })
        .collect();
    out.sort_by(|a, b| b.stats.loss_usd.total_cmp(&a.stats.loss_usd));
    out
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Day {
    /// Unix seconds of 00:00 UTC.
    pub day: i64,
    pub n: usize,
    pub notional_usd: f64,
    pub loss_usd: f64,
    pub worst_bps: f64,
}

pub fn by_day(scored: &[Scored]) -> Vec<Day> {
    let mut days: BTreeMap<i64, Vec<&Scored>> = BTreeMap::new();
    for s in scored {
        days.entry(s.t.div_euclid(86400) * 86400)
            .or_default()
            .push(s);
    }
    days.into_iter()
        .map(|(day, xs)| Day {
            day,
            n: xs.len(),
            notional_usd: xs.iter().map(|s| s.notional_usd).sum(),
            loss_usd: xs.iter().map(|s| s.loss_usd).sum(),
            worst_bps: xs.iter().map(|s| s.bps).fold(f64::NEG_INFINITY, f64::max),
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Summary {
    #[serde(flatten)]
    pub stats: Stats,
    pub txs: usize,
    pub markets: usize,
    pub first_t: i64,
    pub last_t: i64,
    pub liquidators: Vec<String>,
    pub by_tier: BTreeMap<String, usize>,
}

pub fn summary(scored: &[Scored]) -> Option<Summary> {
    let all: Vec<&Scored> = scored.iter().collect();
    let mut by_tier = BTreeMap::new();
    for s in scored {
        *by_tier.entry(format!("{:?}", s.tier)).or_insert(0) += 1;
    }
    Some(Summary {
        stats: stats(&all)?,
        txs: scored.iter().map(|s| &s.sig).collect::<BTreeSet<_>>().len(),
        markets: scored
            .iter()
            .map(|s| &s.symbol)
            .collect::<BTreeSet<_>>()
            .len(),
        first_t: scored.iter().map(|s| s.t).min()?,
        last_t: scored.iter().map(|s| s.t).max()?,
        liquidators: scored
            .iter()
            .map(|s| s.liquidator.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect(),
        by_tier,
    })
}
