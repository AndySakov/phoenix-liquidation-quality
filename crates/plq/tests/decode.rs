#![allow(clippy::unwrap_used)]

use std::{collections::BTreeSet, fs, path::PathBuf};

use plq::{
    decode::{BookAfter, Liquidation, Side, Summary, liquidations},
    rpc::TxCache,
    tx::RawTx,
};

const ANSEM: &str =
    "4fSCnqEgifEnmJy53deGxSrAqWHtBjZvSU1KDmQodLzeghsJGYw2SNJkdaUB14qWD4fQdFxCGrfEBGZY6fY1pPPu";
const BTC: &str =
    "27b8GPwjEp9CKGUwsUgGWV4FgTSFfJHipkjh4QGqxjyrcMm8yjyH3hVcM2JLiEyXQgrQWaMRmY5EEtW6HkhnvLed";
const NO_LIQ: &str =
    "2KKdQpFcdKpqPGWMXxTgXp1MHRRCFZhMAD7oBSXA5f5sZjbRbqNGfH3LdczPSrr4nugjJ7HgRPXNjuxNVaq8LGrb";

fn data() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data")
}

fn cached(sig: &str) -> RawTx {
    TxCache::new(data().join("tx")).get(sig).unwrap().unwrap()
}

fn one(sig: &str) -> Liquidation {
    let mut rows = liquidations(sig, &cached(sig)).unwrap();
    assert_eq!(rows.len(), 1);
    rows.remove(0)
}

#[test]
fn ansem_crash_liquidation_decodes_to_the_go_no_go_values() {
    let l = one(ANSEM);
    assert_eq!(l.slot, 473287563);
    assert_eq!(l.block_time, 1795511081);
    assert_eq!(l.market.symbol, "ANSEM");
    assert_eq!(l.market.asset_id, 55);
    assert_eq!(l.market.tick_size, 10);
    assert_eq!(l.market.base_lot_decimals, 0);
    assert_eq!(l.market.quote_lot_decimals, 6);
    assert_eq!(l.side, Side::Sell);
    assert_eq!(l.limit_ticks, Some(2132));
    assert_eq!(
        l.liquidated_trader,
        "8VSZQ8VWZDvWftqH5breZiSq99mmU3h3ofMcKjhXh3SH"
    );
    assert_eq!(l.liquidator, "BP7sV1VFnbPMPyJX1tZNbXHbZkyLNFEaBWJhyMvkbxKz");
    assert_eq!(l.mark_ticks, 2508);
    assert_eq!(l.liquidation_size, 30000);
    assert_eq!(l.base_lots_filled, 30000);
    assert_eq!(l.quote_lots_filled, 650719418);
    assert_eq!(l.filled_notional, 650924460);
    assert!(l.position_closed);
    assert_eq!(l.liquidation_fee_bps, 0);
    assert_eq!(
        l.book_after,
        Some(BookAfter {
            best_bid_ticks: Some(2167),
            best_ask_ticks: Some(2195)
        })
    );
    assert_eq!(
        l.summary,
        Some(Summary {
            mark_ticks: 2508,
            spot_ticks: 2688
        })
    );
}

#[test]
fn btc_liquidation_carries_the_book_it_left() {
    let l = one(BTC);
    assert_eq!(l.market.symbol, "BTC");
    assert_eq!(l.market.tick_size, 100);
    assert_eq!(l.market.base_lot_decimals, 4);
    assert_eq!(l.side, Side::Sell);
    assert_eq!(l.mark_ticks, 60595);
    assert_eq!(l.base_lots_filled, 163);
    assert_eq!(l.filled_notional, 987470300);
    assert_eq!(
        l.book_after,
        Some(BookAfter {
            best_bid_ticks: Some(60581),
            best_ask_ticks: Some(60595)
        })
    );
    assert_eq!(
        l.summary,
        Some(Summary {
            mark_ticks: 60595,
            spot_ticks: 60616
        })
    );
}

#[test]
fn transaction_without_a_liquidation_yields_none() {
    assert_eq!(liquidations(NO_LIQ, &cached(NO_LIQ)).unwrap(), vec![]);
}

#[test]
fn failed_transaction_yields_none() {
    let path = data().join("tx").join(format!("{ANSEM}.json"));
    let mut v: serde_json::Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    v["meta"]["err"] = serde_json::json!({"InstructionError": [1, "Custom"]});
    let tx: RawTx = serde_json::from_value(v).unwrap();
    assert_eq!(liquidations(ANSEM, &tx).unwrap(), vec![]);
}

#[test]
fn liquidation_round_trips_through_json() {
    let l = one(ANSEM);
    let back: Liquidation = serde_json::from_str(&serde_json::to_string(&l).unwrap()).unwrap();
    assert_eq!(back, l);
}

#[test]
fn plan_sample_decodes_to_249_fills_in_33_markets() {
    let sigs = fs::read_to_string(data().join("sample_sigs.txt")).unwrap();
    let rows: Vec<Liquidation> = sigs
        .lines()
        .flat_map(|s| liquidations(s, &cached(s)).unwrap())
        .collect();
    assert_eq!(rows.len(), 249);
    let markets: BTreeSet<&str> = rows.iter().map(|r| r.market.symbol.as_str()).collect();
    assert_eq!(markets.len(), 33);
    assert_eq!(rows.iter().filter(|r| r.summary.is_some()).count(), 122);
    let filled: u64 = rows.iter().map(|r| r.filled_notional).sum();
    assert_eq!(filled, 351_672_830_359);
    let mark: u64 = rows
        .iter()
        .map(|r| r.mark_ticks * u64::from(r.market.tick_size) * r.base_lots_filled)
        .sum();
    assert_eq!(mark, 351_730_209_237);
}

#[test]
fn full_keeper_window_decodes_to_3360_fills_from_one_liquidator() {
    let sigs = fs::read_to_string(data().join("keeper_sigs.txt")).unwrap();
    let mut without = 0;
    let mut rows = Vec::new();
    for s in sigs.lines() {
        let found = liquidations(s, &cached(s)).unwrap();
        if found.is_empty() {
            without += 1;
        }
        rows.extend(found);
    }
    assert_eq!(sigs.lines().count(), 3373);
    assert_eq!(without, 13);
    assert_eq!(rows.len(), 3360);
    let markets: BTreeSet<&str> = rows.iter().map(|r| r.market.symbol.as_str()).collect();
    assert_eq!(markets.len(), 90);
    let liquidators: BTreeSet<&str> = rows.iter().map(|r| r.liquidator.as_str()).collect();
    assert_eq!(
        liquidators,
        BTreeSet::from(["BP7sV1VFnbPMPyJX1tZNbXHbZkyLNFEaBWJhyMvkbxKz"])
    );
    assert_eq!(rows.iter().filter(|r| r.summary.is_some()).count(), 1802);
    assert_eq!(rows.iter().map(|r| r.block_time).min(), Some(1795482493));
    assert_eq!(rows.iter().map(|r| r.block_time).max(), Some(1797066779));
}
