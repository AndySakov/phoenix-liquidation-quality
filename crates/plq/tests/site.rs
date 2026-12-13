#![allow(clippy::unwrap_used)]

use std::{fs, path::PathBuf};

use plq::{
    coingecko::{Access, Client},
    decode::liquidations,
    reference::attach,
    report::{self, Report},
    rpc::TxCache,
    site::{Page, data_through, drilldown, overlay, render},
};

const ANSEM: &str =
    "4fSCnqEgifEnmJy53deGxSrAqWHtBjZvSU1KDmQodLzeghsJGYw2SNJkdaUB14qWD4fQdFxCGrfEBGZY6fY1pPPu";

fn data() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data")
}

fn offline() -> Client {
    Client::new(Access::Keyless, data().join("cg"), true)
}

fn report_for(sigs: &[&str]) -> Report {
    let cache = TxCache::new(data().join("tx"));
    let liqs = sigs
        .iter()
        .flat_map(|s| liquidations(s, &cache.get(s).unwrap().unwrap()).unwrap())
        .collect();
    let (markets, fills) = attach(&mut offline(), liqs).unwrap();
    report::build(&fills, markets).unwrap()
}

fn sample_report() -> Report {
    let sigs = fs::read_to_string(data().join("sample_sigs.txt")).unwrap();
    report_for(&sigs.lines().collect::<Vec<_>>())
}

#[test]
fn ansem_drilldown_holds_the_hour_around_the_fill() {
    let r = report_for(&[ANSEM]);
    let d = drilldown(&mut offline(), &r, ANSEM).unwrap();
    assert_eq!(d.pool, "FnzKY6x7entQ1eR3D225dQyT7ybfka4PskBMQhb8L3CC");
    assert_eq!(d.candles.len(), 48);
    assert_eq!(d.candles.first().unwrap().t, 1795509360);
    assert_eq!(d.candles.last().unwrap().t, 1795512840);
    assert!(d.candles.windows(2).all(|w| w[0].t < w[1].t));
    let fill_minute = d.candles.iter().find(|c| c.t == 1795511040).unwrap();
    assert_eq!(fill_minute.low, 0.021427516030900588);
}

#[test]
fn drilldown_refuses_a_fill_without_a_pool() {
    let r = sample_report();
    let btc =
        "27b8GPwjEp9CKGUwsUgGWV4FgTSFfJHipkjh4QGqxjyrcMm8yjyH3hVcM2JLiEyXQgrQWaMRmY5EEtW6HkhnvLed";
    assert_eq!(
        drilldown(&mut offline(), &r, btc).unwrap_err().to_string(),
        format!("{btc} is not a tier A fill")
    );
    assert_eq!(
        drilldown(&mut offline(), &r, "nope")
            .unwrap_err()
            .to_string(),
        "nope is not in the report"
    );
}

#[test]
fn overlay_has_hourly_sol_and_btc_over_the_window() {
    let o = overlay(&mut offline(), &sample_report()).unwrap();
    let names: Vec<(&str, usize)> = o
        .iter()
        .map(|s| (s.label.as_str(), s.points.len()))
        .collect();
    assert_eq!(names, vec![("SOL", 265), ("BTC", 265)]);
    assert_eq!(o[0].points[0], (1795478400, 71.99434285082933));
}

#[test]
fn page_inlines_the_data_and_cannot_be_broken_out_of() {
    let mut r = report_for(&[ANSEM]);
    r.fills[0].symbol = "</script><script>alert(1)</script>".into();
    let html = render(&Page {
        report: &r,
        overlay: vec![],
        drilldowns: vec![],
        coingecko_source: "test",
        data_through: 1795600000,
    })
    .unwrap();
    assert!(!html.contains("__PLQ_DATA__"));
    assert!(!html.contains("alert(1)</script>"));
    let start = html
        .find(r#"<script id="data" type="application/json">"#)
        .unwrap();
    let body = &html[start..];
    let json = &body[body.find('>').unwrap() + 1..body.find("</script>").unwrap()];
    let v: serde_json::Value = serde_json::from_str(json).unwrap();
    assert_eq!(
        v["report"]["fills"][0]["symbol"],
        "</script><script>alert(1)</script>"
    );
    assert_eq!(v["report"]["summary"]["n"], 1);
    assert_eq!(v["data_through"], 1795600000);
}

#[test]
fn data_through_is_the_listing_time_else_the_last_fill() {
    let r = report_for(&[ANSEM]);
    assert_eq!(r.summary.last_t, 1795511081);
    assert_eq!(data_through(&r, None).unwrap(), 1795511081);
    assert_eq!(data_through(&r, Some(1795600000)).unwrap(), 1795600000);
    assert_eq!(
        data_through(&r, Some(1795511080)).unwrap_err().to_string(),
        "signatures listed at 1795511080, before the last fill at 1795511081: rerun the refresh"
    );
}

#[test]
fn page_carries_each_fills_trader_and_the_lookup_keeps_the_attribution() {
    let r = report_for(&[ANSEM]);
    let html = render(&Page {
        report: &r,
        overlay: vec![],
        drilldowns: vec![],
        coingecko_source: "test",
        data_through: 1795600000,
    })
    .unwrap();
    assert!(html.contains(r#""liquidated_trader":"8VSZQ8VWZDvWftqH5breZiSq99mmU3h3ofMcKjhXh3SH""#));
    let card = &html[html
        .find(r#"<section class="card" id="lookup-card">"#)
        .unwrap()..];
    let card = &card[..card.find("</section>").unwrap()];
    assert!(card.contains(r#"<input id="lookup-input""#));
    assert!(card.contains(">Data by CoinGecko API</a>"));
}
