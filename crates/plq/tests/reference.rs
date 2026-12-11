#![allow(clippy::unwrap_used)]

use std::{collections::BTreeMap, fs, path::PathBuf};

use plq::{
    coingecko::{Access, Client, Endpoint, MarketChart, PhoenixTickers, TokenSide},
    decode::liquidations,
    reference::{
        Candle, FillRef, MarketRef, PricePoint, Tier, WSOL_MINT, attach, hour_ending_at_or_after,
        nearest_point, pool_minute, ref_off_mark, resolve_market, tokens_per_unit,
    },
    rpc::TxCache,
    score::ticks_to_px,
};

fn data() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data")
}

fn offline() -> Client {
    Client::new(Access::Keyless, data().join("cg"), true)
}

fn tickers(c: &mut Client) -> PhoenixTickers {
    c.get(&Endpoint::PhoenixTickers).unwrap().unwrap()
}

fn demo() -> Access {
    Access::demo("test-key-value-1234")
}

#[test]
fn onchain_requests_go_to_geckoterminal_without_a_key_and_to_coingecko_with_one() {
    let ep = Endpoint::PoolMinutes {
        network: "solana".into(),
        pool: "Czfq3xZZDmsdGdUyrNLtRhGc47cXcZtLG4crryfu44zE".into(),
        before: 1795492800,
        token: TokenSide::Base,
    };
    let path = "/networks/solana/pools/Czfq3xZZDmsdGdUyrNLtRhGc47cXcZtLG4crryfu44zE/ohlcv/minute?aggregate=1&before_timestamp=1795492800&limit=60&currency=usd&token=base";
    assert_eq!(
        ep.url(&Access::Keyless),
        format!("https://api.geckoterminal.com/api/v2{path}")
    );
    assert_eq!(
        ep.url(&demo()),
        format!("https://api.coingecko.com/api/v3/onchain{path}")
    );
    assert_eq!(
        Endpoint::PhoenixTickers.url(&Access::Keyless),
        "https://api.coingecko.com/api/v3/derivatives/exchanges/phoenix?include_tickers=all"
    );
}

#[test]
fn a_pro_key_sends_every_request_to_the_pro_api() {
    let pro = Access::pro("test-key-value-1234");
    let ep = Endpoint::PoolMinutes {
        network: "solana".into(),
        pool: "Czfq3xZZDmsdGdUyrNLtRhGc47cXcZtLG4crryfu44zE".into(),
        before: 1795492800,
        token: TokenSide::Base,
    };
    let path = "/networks/solana/pools/Czfq3xZZDmsdGdUyrNLtRhGc47cXcZtLG4crryfu44zE/ohlcv/minute?aggregate=1&before_timestamp=1795492800&limit=60&currency=usd&token=base";
    assert_eq!(
        ep.url(&pro),
        format!("https://pro-api.coingecko.com/api/v3/onchain{path}")
    );
    assert_eq!(
        Endpoint::PhoenixTickers.url(&pro),
        "https://pro-api.coingecko.com/api/v3/derivatives/exchanges/phoenix?include_tickers=all"
    );
    assert!(!ep.url(&pro).contains("test-key-value-1234"));
    assert_eq!(format!("{pro:?}"), "Pro(ApiKey(<redacted>))");
}

#[test]
fn refetch_is_ignored_offline_so_the_committed_cache_still_rebuilds() {
    let mut c = Client::new(Access::pro("test-key-value-1234"), data().join("cg"), true)
        .refetch_onchain(true);
    let ep = Endpoint::PoolMinutes {
        network: "solana".into(),
        pool: "Czfq3xZZDmsdGdUyrNLtRhGc47cXcZtLG4crryfu44zE".into(),
        before: 1795492800,
        token: TokenSide::Base,
    };
    let _: Option<serde_json::Value> = c.get(&ep).unwrap();
}

#[test]
fn api_key_never_appears_in_urls_cache_names_or_debug_output() {
    let access = demo();
    let eps = [
        Endpoint::PhoenixTickers,
        Endpoint::Coin {
            id: "solana".into(),
        },
        Endpoint::CoinChartRange {
            id: "bitcoin".into(),
            from: 1,
            to: 2,
        },
        Endpoint::TokenPools {
            network: "solana".into(),
            mint: WSOL_MINT.into(),
        },
        Endpoint::PoolMinutes {
            network: "solana".into(),
            pool: "Czfq3xZZDmsdGdUyrNLtRhGc47cXcZtLG4crryfu44zE".into(),
            before: 1795492800,
            token: TokenSide::Base,
        },
    ];
    for ep in &eps {
        assert!(!ep.url(&access).contains("test-key-value-1234"));
        assert!(!ep.cache_name().contains("test-key-value-1234"));
    }
    assert_eq!(format!("{access:?}"), "Demo(ApiKey(<redacted>))");
}

#[test]
fn cache_names_match_the_recorded_prototype_files() {
    let ep = Endpoint::PoolMinutes {
        network: "solana".into(),
        pool: "Czfq3xZZDmsdGdUyrNLtRhGc47cXcZtLG4crryfu44zE".into(),
        before: 1795492800,
        token: TokenSide::Base,
    };
    assert_eq!(
        ep.cache_name(),
        "ohlcv_Czfq3xZZDmsdGdUyrNLtRhGc47cXcZtLG4crryfu44zE_1795492800_base.json"
    );
    assert_eq!(
        Endpoint::Coin {
            id: "the-black-bull".into()
        }
        .cache_name(),
        "coin_the-black-bull.json"
    );
    assert_eq!(
        Endpoint::TokenPools {
            network: "solana".into(),
            mint: WSOL_MINT.into()
        }
        .cache_name(),
        "pools_So11111111111111111111111111111111111111112.json"
    );
}

#[test]
fn markets_resolve_to_the_plan_tiers() {
    let mut c = offline();
    let t = tickers(&mut c);
    assert_eq!(t.tickers.len(), 116);
    let r = |c: &mut Client, s: &str| resolve_market(c, &t, s).unwrap();
    assert_eq!(
        r(&mut c, "ANSEM"),
        MarketRef::SolanaPool {
            coin_id: "the-black-bull".into(),
            mint: "9cRCn9rGT8V2imeM2BaKs13yhMEais3ruM3rPvTGpump".into(),
            pool: "FnzKY6x7entQ1eR3D225dQyT7ybfka4PskBMQhb8L3CC".into(),
            token: TokenSide::Base,
        }
    );
    assert_eq!(
        r(&mut c, "SOL"),
        MarketRef::SolanaPool {
            coin_id: "solana".into(),
            mint: WSOL_MINT.into(),
            pool: "Czfq3xZZDmsdGdUyrNLtRhGc47cXcZtLG4crryfu44zE".into(),
            token: TokenSide::Base,
        }
    );
    assert_eq!(
        r(&mut c, "BTC"),
        MarketRef::CoinHourly {
            coin_id: "bitcoin".into()
        }
    );
    assert_eq!(
        r(&mut c, "HYPE"),
        MarketRef::CoinHourly {
            coin_id: "hyperliquid".into()
        }
    );
    assert_eq!(
        r(&mut c, "ANT"),
        MarketRef::Rwa {
            rwa_id: "anthropic".into()
        }
    );
    assert_eq!(r(&mut c, "EURUSD"), MarketRef::Unmapped);
    assert_eq!(r(&mut c, "NOT-A-MARKET"), MarketRef::Unmapped);
}

#[test]
fn sol_fill_gets_its_pool_minute_candle() {
    let candle = pool_minute(
        &mut offline(),
        "Czfq3xZZDmsdGdUyrNLtRhGc47cXcZtLG4crryfu44zE",
        TokenSide::Base,
        1795489527,
    )
    .unwrap()
    .unwrap();
    assert_eq!(candle.t, 1795489500);
    assert_eq!(candle.low, 70.359829608126);
    assert_eq!(candle.high, 71.1250198774427);
    assert_eq!(candle.close, 70.69185236505749);
}

#[test]
fn a_fill_in_minute_zero_gets_its_candle() {
    assert_eq!(hour_ending_at_or_after(1796252400), 1796252400);
    assert_eq!(hour_ending_at_or_after(1796252460), 1796256000);
    let candle = pool_minute(
        &mut offline(),
        "Czfq3xZZDmsdGdUyrNLtRhGc47cXcZtLG4crryfu44zE",
        TokenSide::Base,
        1796252416,
    )
    .unwrap()
    .unwrap();
    assert_eq!(candle.t, 1796252400);
    assert_eq!(candle.low, 71.30162860840186);
    assert_eq!(candle.high, 71.4487358358274);
}

#[test]
fn nearest_hourly_point_is_taken_within_ninety_minutes_only() {
    let chart = MarketChart {
        prices: vec![[3_600_000.0, 10.0], [7_200_000.0, 11.0]],
    };
    assert_eq!(
        nearest_point(&chart, 5_000),
        Some(PricePoint {
            t: 3600,
            price_usd: 10.0
        })
    );
    assert_eq!(
        nearest_point(&chart, 5_500),
        Some(PricePoint {
            t: 7200,
            price_usd: 11.0
        })
    );
    assert_eq!(nearest_point(&chart, 7200 + 5401), None);
}

#[test]
fn offline_cache_miss_is_an_error_naming_the_file() {
    let err = offline()
        .get::<serde_json::Value>(&Endpoint::Coin {
            id: "no-such-coin".into(),
        })
        .unwrap_err();
    assert_eq!(
        err.to_string(),
        "coin_no-such-coin.json is not cached and offline mode is set"
    );
}

#[test]
fn plan_sample_gets_58_tier_a_candles() {
    let sigs = fs::read_to_string(data().join("sample_sigs.txt")).unwrap();
    let cache = TxCache::new(data().join("tx"));
    let liqs = sigs
        .lines()
        .flat_map(|s| liquidations(s, &cache.get(s).unwrap().unwrap()).unwrap())
        .collect();
    let (markets, fills) = attach(&mut offline(), liqs).unwrap();
    assert_eq!(markets.len(), 33);

    let mut by_tier: BTreeMap<(Tier, bool), usize> = BTreeMap::new();
    for f in &fills {
        let has_data = match &f.reference {
            FillRef::PoolMinute { candle, .. } => candle.is_some(),
            FillRef::CoinHourly { point, .. } => point.is_some(),
            FillRef::PhoenixOracle { .. } | FillRef::Unmapped => false,
        };
        *by_tier.entry((f.tier, has_data)).or_default() += 1;
    }
    assert_eq!(
        by_tier,
        BTreeMap::from([
            ((Tier::A, false), 1),
            ((Tier::A, true), 58),
            ((Tier::B, true), 142),
            ((Tier::C, false), 46),
            ((Tier::D, false), 2),
        ])
    );

    let btc = fills
        .iter()
        .find(|f| f.liq.sig.starts_with("27b8GPwjEp9C"))
        .unwrap();
    assert_eq!(
        btc.reference,
        FillRef::CoinHourly {
            coin_id: "bitcoin".into(),
            point: Some(PricePoint {
                t: 1795485600,
                price_usd: 61032.67411272092
            })
        }
    );
    let sol = fills
        .iter()
        .find(|f| f.liq.sig.starts_with("TsXgCEYjiXiS"))
        .unwrap();
    assert!(matches!(
        sol.reference,
        FillRef::PoolMinute {
            candle: Some(Candle { t: 1795489500, .. }),
            ..
        }
    ));
}

#[test]
fn identifiers_that_could_escape_the_cache_dir_are_refused() {
    let cases = [
        (
            Endpoint::Coin {
                id: "../../etc/passwd".into(),
            },
            "refusing coin id \"../../etc/passwd\"",
        ),
        (
            Endpoint::TokenPools {
                network: "solana".into(),
                mint: "a/b".into(),
            },
            "refusing mint \"a/b\"",
        ),
        (
            Endpoint::PoolMinutes {
                network: "..".into(),
                pool: "Czfq3xZZDmsdGdUyrNLtRhGc47cXcZtLG4crryfu44zE".into(),
                before: 0,
                token: TokenSide::Base,
            },
            "refusing network \"..\"",
        ),
    ];
    let mut c = offline();
    for (ep, msg) in cases {
        let err = c.get::<serde_json::Value>(&ep).unwrap_err().to_string();
        assert_eq!(
            err,
            format!("{msg}: only ASCII letters, digits, '-' and '_' are allowed")
        );
    }
}

const KPEPE: &str =
    "4n79qbiptdGoficuELQoFN3pyVcCQBk7FeXfeR1FAd8dfDJai9SBuXH1uREUF6ZcqU5m89tKDmTZXM3m7MGfQ8HP";
const ANSEM: &str =
    "4fSCnqEgifEnmJy53deGxSrAqWHtBjZvSU1KDmQodLzeghsJGYw2SNJkdaUB14qWD4fQdFxCGrfEBGZY6fY1pPPu";
const KBONK: &str =
    "4TDpRU4htc4teBuJfZvR3eJn9c8Uq4g3m4UHxrfHrZeQrxGqU2aasBNRjYqDZDvshFrAdHPpUiTQ8vNJj3YxD6mj";

#[test]
fn per_thousand_markets_match_their_coingecko_ticker_and_scale_its_price() {
    let cache = TxCache::new(data().join("tx"));
    let liqs = [KPEPE, KBONK]
        .iter()
        .flat_map(|s| liquidations(s, &cache.get(s).unwrap().unwrap()).unwrap())
        .collect();
    let (markets, fills) = attach(&mut offline(), liqs).unwrap();
    let units: Vec<(&str, u32)> = markets
        .iter()
        .map(|m| (m.symbol.as_str(), m.tokens_per_unit))
        .collect();
    assert_eq!(units, vec![("kBONK", 1), ("kPEPE", 1000)]);
    // Phoenix kPEPE mark was 0.003736 per thousand PEPE; CoinGecko's pepe was 3.67e-6 per token.
    assert_eq!(
        fills[0].reference,
        FillRef::CoinHourly {
            coin_id: "pepe".into(),
            point: Some(PricePoint {
                t: 1796094000,
                price_usd: 0.0036704252142417144
            })
        }
    );
    // kBONK maps to CoinGecko's 1000bonk, already priced per thousand.
    assert_eq!(
        fills[1].reference,
        FillRef::CoinHourly {
            coin_id: "1000bonk".into(),
            point: Some(PricePoint {
                t: 1795845600,
                price_usd: 0.002099109558401125
            })
        }
    );
}

#[test]
fn only_lowercase_k_markets_on_per_token_coins_are_scaled() {
    assert_eq!(tokens_per_unit("kPEPE", Some("pepe")), 1000);
    assert_eq!(tokens_per_unit("kSHIB", Some("shiba-inu")), 1000);
    assert_eq!(tokens_per_unit("kBONK", Some("1000bonk")), 1);
    assert_eq!(tokens_per_unit("KLAC", None), 1);
    assert_eq!(tokens_per_unit("kPEPE", None), 1);
    assert_eq!(tokens_per_unit("k", Some("x")), 1);
    assert_eq!(tokens_per_unit("SOL", Some("solana")), 1);
}

#[test]
fn full_keeper_window_resolves_offline_from_the_committed_cache() {
    let sigs = fs::read_to_string(data().join("keeper_sigs.txt")).unwrap();
    let cache = TxCache::new(data().join("tx"));
    let liqs = sigs
        .lines()
        .flat_map(|s| liquidations(s, &cache.get(s).unwrap().unwrap()).unwrap())
        .collect();
    let (markets, fills) = attach(&mut offline(), liqs).unwrap();
    assert_eq!(markets.len(), 69);
    let mut by_tier: BTreeMap<(Tier, bool), usize> = BTreeMap::new();
    for f in &fills {
        let has_data = match &f.reference {
            FillRef::PoolMinute { candle, .. } => candle.is_some(),
            FillRef::CoinHourly { point, .. } => point.is_some(),
            FillRef::PhoenixOracle { .. } | FillRef::Unmapped => false,
        };
        *by_tier.entry((f.tier, has_data)).or_default() += 1;
    }
    assert_eq!(
        by_tier,
        BTreeMap::from([
            ((Tier::A, false), 6),
            ((Tier::A, true), 404),
            ((Tier::B, true), 1039),
            ((Tier::C, false), 316),
            ((Tier::D, false), 17),
        ])
    );
    assert_eq!(fills.iter().filter(|f| f.ref_off_mark).count(), 0);
}

#[test]
fn a_reference_more_than_a_fifth_from_mark_is_flagged() {
    let cache = TxCache::new(data().join("tx"));
    let attached = |sigs: &[&str]| {
        let liqs = sigs
            .iter()
            .flat_map(|s| liquidations(s, &cache.get(s).unwrap().unwrap()).unwrap())
            .collect();
        attach(&mut offline(), liqs).unwrap().1
    };
    let fills = [attached(&[KPEPE, KBONK]), attached(&[ANSEM])].concat();
    let flags: Vec<(&str, bool)> = fills
        .iter()
        .map(|f| (f.liq.market.symbol.as_str(), f.ref_off_mark))
        .collect();
    assert_eq!(
        flags,
        vec![("kPEPE", false), ("kBONK", false), ("ANSEM", false)]
    );

    // kPEPE priced per token, as with tokens_per_unit 1: 1000x under mark.
    let pepe = &fills[0];
    let per_token = FillRef::CoinHourly {
        coin_id: "pepe".into(),
        point: Some(PricePoint {
            t: 1796094000,
            price_usd: 0.0036704252142417144 / 1000.0,
        }),
    };
    assert!(ref_off_mark(&pepe.liq, &per_token));

    // In the ANSEM crash the pool sat 12% under mark: not flagged. The cut is at 20%.
    let ansem = &fills[2];
    let FillRef::PoolMinute {
        candle: Some(c), ..
    } = &ansem.reference
    else {
        panic!("ANSEM has a pool candle");
    };
    let mark = ticks_to_px(ansem.liq.mark_ticks, &ansem.liq);
    assert_eq!((mark, c.typical()), (0.02508, 0.021963639087663172));
    let at = |ratio: f64| FillRef::PoolMinute {
        pool: "p".into(),
        candle: Some(Candle {
            t: c.t,
            open: mark * ratio,
            high: mark * ratio,
            low: mark * ratio,
            close: mark * ratio,
            volume: 0.0,
        }),
    };
    let cut: Vec<bool> = [0.79, 0.81, 1.19, 1.21]
        .iter()
        .map(|r| ref_off_mark(&ansem.liq, &at(*r)))
        .collect();
    assert_eq!(cut, vec![true, false, false, true]);
}

#[test]
fn a_per_thousand_pool_market_scales_the_minute_candle_by_1000() {
    // A copy of the cache whose Phoenix listing also has ANSEM per thousand, as `KANSEM`.
    let cg = std::env::temp_dir().join(format!("plq-per-thousand-{}", std::process::id()));
    fs::create_dir_all(&cg).unwrap();
    for e in fs::read_dir(data().join("cg")).unwrap() {
        let e = e.unwrap();
        fs::copy(e.path(), cg.join(e.file_name())).unwrap();
    }
    let listing = cg.join(Endpoint::PhoenixTickers.cache_name());
    let mut tickers: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&listing).unwrap()).unwrap();
    let list = tickers["tickers"].as_array_mut().unwrap();
    let mut kansem = list
        .iter()
        .find(|t| t["symbol"] == "ANSEM")
        .unwrap()
        .clone();
    kansem["symbol"] = "KANSEM".into();
    list.push(kansem);
    fs::write(&listing, tickers.to_string()).unwrap();

    let cache = TxCache::new(data().join("tx"));
    let ansem = liquidations(ANSEM, &cache.get(ANSEM).unwrap().unwrap()).unwrap();
    let mut kansem = ansem.clone();
    for l in &mut kansem {
        l.market.symbol = "kANSEM".into();
    }
    let liqs = [ansem, kansem].concat();
    let (markets, fills) = attach(&mut Client::new(Access::Keyless, &cg, true), liqs).unwrap();
    fs::remove_dir_all(&cg).unwrap();

    let units: Vec<(&str, Tier, u32)> = markets
        .iter()
        .map(|m| (m.symbol.as_str(), m.tier, m.tokens_per_unit))
        .collect();
    assert_eq!(
        units,
        vec![("ANSEM", Tier::A, 1), ("kANSEM", Tier::A, 1000)]
    );
    let candles: Vec<&Candle> = fills
        .iter()
        .map(|f| match &f.reference {
            FillRef::PoolMinute {
                candle: Some(c), ..
            } => c,
            r => panic!("{r:?}"),
        })
        .collect();
    assert_eq!(
        candles,
        vec![
            &Candle {
                t: 1795511040,
                open: 0.022699894414947512,
                high: 0.022813292475672382,
                low: 0.021427516030900588,
                close: 0.02165010875641655,
                volume: 54932.0465913735
            },
            // Prices per thousand tokens; volume is in USD and stays.
            &Candle {
                t: 1795511040,
                open: 22.69989441494751,
                high: 22.813292475672384,
                low: 21.427516030900588,
                close: 21.65010875641655,
                volume: 54932.0465913735
            },
        ]
    );
}
