//! The static dashboard: one HTML file with the page data inlined. No server, no network.

use anyhow::{Result, anyhow};
use serde::Serialize;

use crate::{
    coingecko::{Client, Endpoint, MarketChart, Ohlcv},
    reference::{Candle, MarketRef, chart_window_of, hour_ending_at_or_after},
    report::Report,
    score::Scored,
};

const TEMPLATE: &str = include_str!("../assets/index.html");
const PLACEHOLDER: &str = "__PLQ_DATA__";

/// CoinGecko coins drawn as market context under the daily charts.
pub const OVERLAY: [(&str, &str); 2] = [("solana", "SOL"), ("bitcoin", "BTC")];

#[derive(Debug, Serialize)]
pub struct Series {
    pub coin_id: String,
    pub label: String,
    /// `[unix_seconds, price_usd]`.
    pub points: Vec<(i64, f64)>,
}

#[derive(Debug, Serialize)]
pub struct Drilldown {
    pub pool: String,
    pub fill: Scored,
    /// Pool 1-minute candles within 30 minutes of the fill, oldest first.
    pub candles: Vec<Candle>,
}

#[derive(Debug, Serialize)]
pub struct Page<'a> {
    pub report: &'a Report,
    pub overlay: Vec<Series>,
    pub drilldowns: Vec<Drilldown>,
    pub coingecko_source: &'static str,
    /// Unix seconds up to which every liquidation is in the report.
    pub data_through: i64,
}

/// When the keeper's signatures were listed, if recorded, else the last fill. A listing older
/// than the last fill means the signature list and the report are from different runs.
pub fn data_through(report: &Report, listed_at: Option<i64>) -> Result<i64> {
    let last = report.summary.last_t;
    match listed_at {
        None => Ok(last),
        Some(t) if t >= last => Ok(t),
        Some(t) => Err(anyhow!(
            "signatures listed at {t}, before the last fill at {last}: rerun the refresh"
        )),
    }
}

pub fn overlay(client: &mut Client, report: &Report) -> Result<Vec<Series>> {
    let Some((from, to)) = chart_window_of(report.summary.first_t, report.summary.last_t) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for (id, label) in OVERLAY {
        let chart: Option<MarketChart> = client.get(&Endpoint::CoinChartRange {
            id: id.into(),
            from,
            to,
        })?;
        out.push(Series {
            coin_id: id.into(),
            label: label.into(),
            points: chart
                .map(|c| {
                    c.prices
                        .iter()
                        .map(|p| ((p[0] / 1000.0) as i64, p[1]))
                        .collect()
                })
                .unwrap_or_default(),
        });
    }
    Ok(out)
}

/// Candles within 30 minutes of a tier A fill, from the hour it was judged against and the
/// hours either side.
pub fn drilldown(client: &mut Client, report: &Report, sig: &str) -> Result<Drilldown> {
    let fill = report
        .fills
        .iter()
        .find(|f| f.sig == sig)
        .ok_or_else(|| anyhow!("{sig} is not in the report"))?
        .clone();
    let entry = report
        .market_refs
        .iter()
        .find(|m| m.symbol == fill.symbol)
        .ok_or_else(|| anyhow!("no reference for {}", fill.symbol))?;
    let MarketRef::SolanaPool { pool, token, .. } = &entry.reference else {
        return Err(anyhow!("{sig} is not a tier A fill"));
    };
    let minute = fill.t.div_euclid(60) * 60;
    let mut candles: Vec<Candle> = Vec::new();
    let hour = hour_ending_at_or_after(minute);
    for before in [hour - 3600, hour, hour + 3600] {
        let o: Option<Ohlcv> = client.get(&Endpoint::PoolMinutes {
            network: "solana".into(),
            pool: pool.clone(),
            before,
            token: *token,
        })?;
        for r in o.into_iter().flat_map(|o| o.data.attributes.ohlcv_list) {
            let t = r[0] as i64;
            if (t - minute).abs() <= 30 * 60 && candles.iter().all(|c| c.t != t) {
                candles.push(Candle {
                    t,
                    open: r[1],
                    high: r[2],
                    low: r[3],
                    close: r[4],
                    volume: r[5],
                });
            }
        }
    }
    candles.sort_by_key(|c| c.t);
    Ok(Drilldown {
        pool: pool.clone(),
        fill,
        candles,
    })
}

/// The page, with `page` serialized into the template. `</` is escaped so the JSON can't
/// close its script element.
pub fn render(page: &Page) -> Result<String> {
    let json = serde_json::to_string(page)?.replace("</", "<\\/");
    if !TEMPLATE.contains(PLACEHOLDER) {
        return Err(anyhow!("template has no data placeholder"));
    }
    Ok(TEMPLATE.replacen(PLACEHOLDER, &json, 1))
}
