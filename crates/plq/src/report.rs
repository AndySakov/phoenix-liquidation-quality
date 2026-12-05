//! The scored dataset the dashboard is built from.

use std::fmt::Write as _;

use anyhow::{Result, anyhow};
use serde::{Deserialize, Serialize};

use crate::{
    reference::{Fill, MarketEntry},
    score::{self, Day, MarketStats, Scored, Summary},
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub summary: Summary,
    pub markets: Vec<MarketStats>,
    pub market_refs: Vec<MarketEntry>,
    pub days: Vec<Day>,
    pub fills: Vec<Scored>,
}

pub fn build(fills: &[Fill], market_refs: Vec<MarketEntry>) -> Result<Report> {
    let scored = score::score_all(fills);
    Ok(Report {
        summary: score::summary(&scored).ok_or_else(|| anyhow!("no fills to score"))?,
        markets: score::by_market(&scored),
        market_refs,
        days: score::by_day(&scored),
        fills: scored,
    })
}

/// Plain-text tables: fill vs mark per market, then fill vs the tier A pool band.
pub fn table(r: &Report) -> String {
    let mut s = String::new();
    let s_ = &r.summary;
    let _ = writeln!(
        s,
        "{} fills in {} txs, {} markets, liquidators: {}",
        s_.stats.n,
        s_.txs,
        s_.markets,
        s_.liquidators.join(", ")
    );
    let _ = writeln!(
        s,
        "{:10} {:>4} {:>4} {:>8} {:>8} {:>9} {:>12} {:>12}",
        "market", "tier", "n", "med bps", "p90 bps", "worst bps", "USD vs mark", "notional USD"
    );
    let row = |s: &mut String, name: &str, tier: &str, st: &score::Stats| {
        let _ = writeln!(
            s,
            "{:10} {:>4} {:>4} {:>8.1} {:>8.1} {:>9.1} {:>12.2} {:>12.2}",
            name, tier, st.n, st.median_bps, st.p90_bps, st.worst_bps, st.loss_usd, st.notional_usd
        );
    };
    for m in &r.markets {
        row(&mut s, &m.symbol, &format!("{:?}", m.tier), &m.stats);
    }
    row(&mut s, "ALL", "", &s_.stats);
    let _ = writeln!(s, "fills better than mark: {}", s_.stats.better_than_mark);
    let _ = writeln!(
        s,
        "\n{:10} {:>4} {:>8} {:>10} {:>11} {:>12} {:>14} {:>6} {:>12} {:>15}",
        "market",
        "n",
        "outside",
        "worst bps",
        "USD beyond",
        "USD vs mark",
        "med width bps",
        "basis",
        "outside adj",
        "USD beyond adj"
    );
    for m in &r.markets {
        if let Some(b) = &m.stats.band {
            let _ = writeln!(
                s,
                "{:10} {:>4} {:>8} {:>10.1} {:>11.2} {:>12.2} {:>14.1} {:>6} {:>12} {:>15.2}",
                m.symbol,
                b.judged,
                b.outside,
                b.worst_beyond_bps,
                b.beyond_usd,
                b.loss_usd,
                b.median_width_bps,
                b.basis_known,
                b.outside_adj,
                b.beyond_adj_usd
            );
        }
    }
    s
}
