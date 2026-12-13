#![allow(clippy::unwrap_used)]

use std::{collections::BTreeMap, fs, path::PathBuf};

use plq::{
    coingecko::{Access, Client},
    decode::{Liquidation, Side, liquidations},
    reference::{Candle, Fill, FillRef, Tier, attach},
    report,
    rpc::TxCache,
    score::{by_day, median, percentile, score, score_all},
};

const ANSEM: &str =
    "4fSCnqEgifEnmJy53deGxSrAqWHtBjZvSU1KDmQodLzeghsJGYw2SNJkdaUB14qWD4fQdFxCGrfEBGZY6fY1pPPu";

fn data() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data")
}

fn liqs(sigs: &[&str]) -> Vec<Liquidation> {
    let cache = TxCache::new(data().join("tx"));
    sigs.iter()
        .flat_map(|s| liquidations(s, &cache.get(s).unwrap().unwrap()).unwrap())
        .collect()
}

fn sample() -> Vec<Liquidation> {
    let sigs = fs::read_to_string(data().join("sample_sigs.txt")).unwrap();
    liqs(&sigs.lines().collect::<Vec<_>>())
}

fn offline() -> Client {
    Client::new(Access::Keyless, data().join("cg"), true)
}

fn r(x: f64, dp: i32) -> f64 {
    let m = 10f64.powi(dp);
    (x * m).round() / m
}

#[test]
fn ansem_crash_fill_was_inside_the_pool_minute_while_mark_lagged() {
    let (_, fills) = attach(&mut offline(), liqs(&[ANSEM])).unwrap();
    let s = score(&fills[0]).unwrap();
    assert_eq!(s.tier, Tier::A);
    assert_eq!(s.side, Side::Sell);
    assert_eq!(r(s.notional_usd, 2), 752.40);
    assert_eq!(r(s.fill_px, 6), 0.021697);
    assert_eq!(r(s.mark_px, 5), 0.02508);
    assert_eq!(r(s.bps, 0), 1349.0);
    assert_eq!(r(s.loss_usd, 2), 101.48);
    assert_eq!(s.phoenix_spot_px.map(|p| r(p, 5)), Some(0.02688));
    assert_eq!(s.limit_px.map(|p| r(p, 5)), Some(0.02132));
    assert_eq!(
        s.liquidated_trader,
        "8VSZQ8VWZDvWftqH5breZiSq99mmU3h3ofMcKjhXh3SH"
    );
    let b = s.band.unwrap();
    assert_eq!(r(b.low, 5), 0.02143);
    assert_eq!(r(b.high, 5), 0.02281);
    assert_eq!(b.beyond_bps, 0.0);
    assert_eq!(b.beyond_adj_bps, 0.0);
    assert_eq!(r(b.mark_gap_bps, 0), 1419.0);
    assert_eq!(b.basis_bps.map(|x| r(x, 1)), Some(-669.6));
}

#[test]
fn plan_sample_reproduces_the_fill_vs_mark_table() {
    let (markets, fills) = attach(&mut offline(), sample()).unwrap();
    let rep = report::build(&fills, markets).unwrap();
    let all = &rep.summary.stats;
    assert_eq!(all.n, 249);
    assert_eq!(r(all.median_bps, 1), 3.0);
    assert_eq!(r(all.p90_bps, 1), 24.8);
    assert_eq!(r(all.worst_bps, 1), 160.7);
    assert_eq!(r(all.loss_usd, 2), 278.25);
    assert_eq!(r(all.notional_usd, 0), 351730.0);
    assert_eq!(all.better_than_mark, 55);
    assert_eq!(rep.summary.markets, 33);

    assert_eq!(rep.markets[0].symbol, "ANT");
    let ant = &rep.markets[0].stats;
    assert_eq!(
        (
            ant.n,
            r(ant.median_bps, 1),
            r(ant.p90_bps, 1),
            r(ant.worst_bps, 1),
            r(ant.loss_usd, 2),
            r(ant.notional_usd, 0)
        ),
        (20, 8.5, 33.1, 160.7, 93.96, 22961.0)
    );
    let btc = rep.markets.iter().find(|m| m.symbol == "BTC").unwrap();
    assert_eq!(
        (
            btc.stats.n,
            r(btc.stats.median_bps, 1),
            r(btc.stats.loss_usd, 2)
        ),
        (122, 2.1, 82.03)
    );
}

#[test]
fn plan_sample_tier_a_band_table_with_the_minute_zero_fix() {
    let (markets, fills) = attach(&mut offline(), sample()).unwrap();
    let rep = report::build(&fills, markets).unwrap();
    let band = |sym: &str| {
        rep.markets
            .iter()
            .find(|m| m.symbol == sym)
            .unwrap()
            .stats
            .band
            .clone()
            .unwrap()
    };
    let sol = band("SOL");
    assert_eq!(
        (
            sol.judged,
            sol.outside,
            r(sol.worst_beyond_bps, 1),
            r(sol.beyond_usd, 2),
            r(sol.loss_usd, 2),
            r(sol.median_width_bps, 1)
        ),
        (47, 17, 48.1, 33.31, 31.57, 67.6)
    );
    assert_eq!((sol.basis_known, sol.outside_adj), (14, 17));
    let met = band("MET");
    assert_eq!(
        (
            met.judged,
            met.outside,
            r(met.worst_beyond_bps, 1),
            r(met.loss_usd, 2)
        ),
        (1, 1, 43.6, 0.05)
    );
    let ansem = band("ANSEM");
    assert_eq!(
        (ansem.judged, ansem.outside, r(ansem.median_width_bps, 1)),
        (6, 0, 571.1)
    );
}

#[test]
fn a_buy_above_the_minute_high_counts_beyond_the_band() {
    let (_, mut fills) = attach(&mut offline(), liqs(&[ANSEM])).unwrap();
    let mut f: Fill = fills.remove(0);
    f.liq.side = Side::Buy;
    f.liq.summary = None;
    // Filled at 0.021697482, so a minute with high 0.0210 leaves it 332.1 bps above.
    f.reference = FillRef::PoolMinute {
        pool: "p".into(),
        candle: Some(Candle {
            t: 0,
            open: 0.0205,
            high: 0.0210,
            low: 0.0200,
            close: 0.0205,
            volume: 1.0,
        }),
    };
    let s = score(&f).unwrap();
    let b = s.band.unwrap();
    assert_eq!(r(b.beyond_bps, 1), 332.1);
    assert_eq!(b.basis_bps, None);
    assert_eq!(b.beyond_adj_bps, b.beyond_bps);
    // Buy: paying above mark would be a loss; this fill was 1349 bps under mark.
    assert_eq!(r(s.bps, 0), -1349.0);
}

#[test]
fn repeated_rows_and_empty_fills_are_not_scored_but_a_second_step_is() {
    let (_, fills) = attach(&mut offline(), liqs(&[ANSEM])).unwrap();
    let mut empty = fills[0].clone();
    empty.liq.sig = "other".into();
    empty.liq.base_lots_filled = 0;
    let mut second_step = fills[0].clone();
    second_step.liq.base_lots_filled = 1000;
    second_step.liq.filled_notional = 21_700_000;
    let input = vec![fills[0].clone(), fills[0].clone(), empty, second_step];
    let scored = score_all(&input);
    assert_eq!(scored.len(), 2);
    assert_eq!(r(scored[1].notional_usd, 2), 25.08);
}

#[test]
fn median_and_percentile_follow_the_prototype() {
    assert_eq!(median(&[3.0, 1.0, 2.0]), Some(2.0));
    assert_eq!(median(&[4.0, 1.0, 2.0, 3.0]), Some(2.5));
    assert_eq!(median(&[]), None);
    let xs: Vec<f64> = (1..=10).map(f64::from).collect();
    assert_eq!(percentile(&xs, 0.9), Some(10.0));
    assert_eq!(percentile(&xs, 0.5), Some(6.0));
    assert_eq!(percentile(&[], 0.9), None);
}

#[test]
fn fills_bucket_into_utc_days() {
    let (markets, fills) = attach(&mut offline(), sample()).unwrap();
    let rep = report::build(&fills, markets).unwrap();
    let days = by_day(&rep.fills);
    assert_eq!(days.len(), 11);
    assert_eq!(days[0].day, 1795478400);
    assert_eq!(days[0].n, 20);
    assert_eq!(r(days[0].loss_usd, 2), 24.16);
    assert_eq!(days.iter().map(|d| d.n).sum::<usize>(), 249);
}

#[test]
fn full_keeper_window_totals() {
    let sigs = fs::read_to_string(data().join("keeper_sigs.txt")).unwrap();
    let (markets, fills) = attach(&mut offline(), liqs(&sigs.lines().collect::<Vec<_>>())).unwrap();
    let rep = report::build(&fills, markets).unwrap();
    let all = &rep.summary.stats;
    assert_eq!(
        (
            all.n,
            r(all.median_bps, 1),
            r(all.p90_bps, 1),
            r(all.worst_bps, 1),
            r(all.loss_usd, 2),
            r(all.notional_usd, 0),
            all.better_than_mark,
            rep.summary.markets,
        ),
        (3360, 4.0, 34.9, 1447.1, 13205.41, 10640788.0, 715, 90)
    );
    let band = all.band.as_ref().unwrap();
    assert_eq!(
        (
            band.judged,
            band.outside,
            r(band.beyond_usd, 2),
            band.basis_known,
            band.outside_adj,
            r(band.beyond_adj_usd, 2),
        ),
        (834, 251, 866.43, 454, 242, 921.79)
    );
    let worst_day = rep
        .days
        .iter()
        .max_by(|a, b| a.notional_usd.total_cmp(&b.notional_usd))
        .unwrap();
    assert_eq!(
        (
            worst_day.day,
            worst_day.n,
            r(worst_day.notional_usd, 0),
            r(worst_day.loss_usd, 2)
        ),
        (1796342400, 838, 3564092.0, 6231.60)
    );
    let mut per_trader: BTreeMap<&str, usize> = BTreeMap::new();
    for f in &rep.fills {
        *per_trader.entry(&f.liquidated_trader).or_default() += 1;
    }
    let most = per_trader.iter().max_by_key(|(_, n)| **n).unwrap();
    assert_eq!(
        (per_trader.len(), most),
        (1710, (&"ERMhMhhxN327dGnXyHjriJxtigx3n6oL6Z5tjDfus2iD", &45))
    );
}
