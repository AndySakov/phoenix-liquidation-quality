# Progress

Build queue for the plan in `docs/plan.md`. Each item is one PR reviewed by the watchdog (see `PROCESS.md`).

| # | Item | State |
|---|---|---|
| 1 | Rust workspace and CI (fmt, clippy -D warnings, test; no network in tests) | done (#1) |
| 2 | Liquidation scanner ported from phoenix-spike: library, `plq` CLI, cached tx fixtures, tests | done (#2) |
| 3 | CoinGecko reference prices per the plan's tiers, cached to disk, tests on recorded fixtures | in review |
| 4 | Scoring: bps vs mark and vs reference, per market and over time; reproduce the plan's numbers | todo |
| 5 | Static dashboard: one generated HTML page | todo |
| 6 | README for judges, docs/submission.md | todo |

## Blocked

- BLOCKED: `COINGECKO_API_KEY` is not set in the builder's environment. Minute-level `/onchain` pool OHLCV needs a CoinGecko Demo key (plan, risk 1). Until Temi provides one, the build uses keyless endpoints and the cached GeckoTerminal candles from the spike.

## Notes

- Reference tiers as built (`reference.rs`): A = Solana-native token (CoinGecko `asset_platform_id` is `solana`, or SOL itself): 1-minute candle of its highest 24h-volume Solana pool. B = other crypto: CoinGecko hourly price, context only. C = `rwa_id` markets: Phoenix oracle only. D = unmapped (FX). The plan's tier A- (BTC/ETH through cbBTC and Wormhole-ETH pools) is folded into B, as the plan itself concluded the wrapper pools are too thin to trust.
- On the sample, 57 tier A fills get a candle (SOL 46, ANSEM 6, BP 2, JUP 1, JTO 1, MET 1), the same 57 as the plan. 2 more tier A fills fall in minutes with no pool trades.
- Without `COINGECKO_API_KEY`, onchain data comes from GeckoTerminal's keyless API. Cache files don't record which source served them; the plan assumes both serve the same pool data (unverified).

- `plq liqs data/sample_sigs.txt --offline` reproduces the spike's `liqs_sample.jsonl` on every field for all 249 fills (33 markets). `data/tx/` holds the 250 sample transactions plus the ANSEM crash transaction from the go/no-go doc (`4fSCnq...`), which the same keeper (`BP7sV1...`) liquidated.
- Phoenix's own spot price at the fill (`MarketSummary.spot_price`) exists for only 122 of the 249 sample fills: Phoenix emits a `MarketSummary` in about half the liquidation transactions. The basis adjustment (plan section 2) can only use it where present. `PricesUpdated.new_exchange_spot_price` might cover more; unverified (it is `None` in the BTC fixture).
- The spike printed only the post-fill book, not spot, despite plan section 1 step 3.

- Tests never touch the network. RPC and CoinGecko calls happen only in CLI commands and read from or write to the on-disk cache.
