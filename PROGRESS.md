# Progress

Build queue for the plan in `docs/plan.md`. Each item is one PR reviewed by the watchdog (see `PROCESS.md`).

| # | Item | State |
|---|---|---|
| 1 | Rust workspace and CI (fmt, clippy -D warnings, test; no network in tests) | in review |
| 2 | Liquidation scanner ported from phoenix-spike: library, `plq` CLI, cached tx fixtures, tests | todo |
| 3 | CoinGecko reference prices per the plan's tiers, cached to disk, tests on recorded fixtures | todo |
| 4 | Scoring: bps vs mark and vs reference, per market and over time; reproduce the plan's numbers | todo |
| 5 | Static dashboard: one generated HTML page | todo |
| 6 | README for judges, docs/submission.md | todo |

## Blocked

- BLOCKED: `COINGECKO_API_KEY` is not set in the builder's environment. Minute-level `/onchain` pool OHLCV needs a CoinGecko Demo key (plan, risk 1). Until Temi provides one, the build uses keyless endpoints and the cached GeckoTerminal candles from the spike.

## Notes

- Tests never touch the network. RPC and CoinGecko calls happen only in CLI commands and read from or write to the on-disk cache.
