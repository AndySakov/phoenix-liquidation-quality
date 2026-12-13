# Progress

Build queue for the plan in `docs/plan.md`. Each item is one PR reviewed by the watchdog (see `PROCESS.md`).

| # | Item | State |
|---|---|---|
| 1 | Rust workspace and CI (fmt, clippy -D warnings, test; no network in tests) | done (#1) |
| 2 | Liquidation scanner ported from phoenix-spike: library, `plq` CLI, cached tx fixtures, tests | done (#2) |
| 3 | CoinGecko reference prices per the plan's tiers, cached to disk, tests on recorded fixtures | done (#4) |
| 4 | Scoring: bps vs mark and vs reference, per market and over time; reproduce the plan's numbers | done (#5) |
| 5 | Static dashboard: one generated HTML page | done (#8) |
| 6 | README for judges, docs/submission.md | in review |

## Blocked

- The hackathon key is an Analyst (Pro API) key. `COINGECKO_PRO_API_KEY` now routes every request to `pro-api.coingecko.com` with the `x-cg-pro-api-key` header, and `REFETCH_ONCHAIN=1` replaces the cached GeckoTerminal candles. `./scripts/refresh.sh` ran with the key on 2026-12-12: every pool and candle the build uses now comes from the Pro API. 16 unused candle files from GeckoTerminal remain, for three pools no longer selected.

- Trader lookup on the page: paste a Phoenix trader account (or open `#trader=` / `?trader=`) to see its liquidations, each fill vs mark and the tier A verdict. Trader accounts only: they are PDAs of the owner wallet and the committed keeper transactions never name the owner. 1,710 accounts in the window (24 Nov to 12 Dec); the page grows from 1,705,452 to 1,936,388 bytes with it.

## Notes
- Scoring (`plq report`) reproduces plan section 1 on the sample exactly: 249 fills, median 3.0, p90 24.8, worst 160.7 bps, $278.25 worse than mark on $351,730, 55 better than mark, and every per-market row checked (ANT, BTC). The tier A band table differs from plan section 2 by one SOL fill (47 judged, 17 outside, $33.31 beyond band, not 46/16/$33.25) because of the minute :00 fix in #4. The plan's band table sums "USD lost vs mark" over judged fills only; `BandStats.loss_usd` does the same.
- Basis adjustment: Phoenix's mark / oracle spot at the fill shifts the pool range before measuring "beyond band"; only fills where Phoenix emitted a summary get it (22 of 58 judged sample fills), the rest use the raw figure. On the sample |basis| <= 12 bps (−12.0 to +4.8, mostly negative), small next to SOL's ~68 bps median 1-minute range.
- Reference tiers as built (`reference.rs`): A = Solana-native token (CoinGecko `asset_platform_id` is `solana`, or SOL itself): 1-minute candle of its highest 24h-volume Solana pool. B = other crypto: CoinGecko hourly price, context only. C = `rwa_id` markets: Phoenix oracle only. D = unmapped (FX). The plan's tier A- (BTC/ETH through cbBTC and Wormhole-ETH pools) is folded into B, as the plan itself concluded the wrapper pools are too thin to trust.
- On the sample, 58 tier A fills get a candle (SOL 47, ANSEM 6, BP 2, JUP 1, JTO 1, MET 1); the remaining MET fill falls in a minute with no pool trades. The plan (and the spike) had 57: `before_timestamp` is inclusive, so asking for the hour ending at the next full hour missed the candle of a fill in minute :00 (SOL `4EpsqxRYer3N...`). Candles are now fetched for the hour ending at or after the fill's minute.
- A 404 from CoinGecko is cached as `null` so offline runs reproduce it; a pool not yet indexed stays missing until its cache file is deleted.
- Without `COINGECKO_API_KEY`, onchain data comes from GeckoTerminal's keyless API. Cache files don't record which source served them; the plan assumes both serve the same pool data (unverified).
- `plq liqs data/sample_sigs.txt --offline` reproduces the spike's `liqs_sample.jsonl` on every field for all 249 fills (33 markets). `data/tx/` holds the 250 sample transactions plus the ANSEM crash transaction from the go/no-go doc (`4fSCnq...`), which the same keeper (`BP7sV1...`) liquidated.
- Phoenix's own spot price at the fill (`MarketSummary.spot_price`) exists for only 122 of the 249 sample fills: Phoenix emits a `MarketSummary` in about half the liquidation transactions. The basis adjustment (plan section 2) can only use it where present. `PricesUpdated.new_exchange_spot_price` might cover more; unverified (it is `None` in the BTC fixture).
- The spike printed only the post-fill book, not spot, despite plan section 1 step 3.
- Tests never touch the network. RPC and CoinGecko calls happen only in CLI commands and read from or write to the on-disk cache.
- `data/keeper_sigs.txt` lists the keeper's 3,373 successful transactions from 2026-11-24 01:08 to 2026-12-12 09:12 UTC (`scripts/refresh.sh` from 24 Nov); all are cached in `data/tx/` and their CoinGecko references in `data/cg/`, so the full pipeline runs offline. Older keeper history was not fetched.
- Phoenix per-thousand markets (`kPEPE`, `kSHIB`, `kBONK`) match CoinGecko tickers case-insensitively; their reference prices are scaled by `tokens_per_unit` (1000 unless the coin id already starts with `1000`).
- Full keeper window (`full_keeper_window_totals`): 3,360 fills, median 4.0 bps, p90 34.9, worst 1,447.1 bps (ANSEM, 2026-11-24 09:06), $13,205.41 worse than mark on $10.64M notional, 715 better than mark. Tier A: 834 judged, 242 outside the basis-adjusted band, $921.79 beyond it. 2026-12-04 alone: 838 fills, $3.56M notional.
- `scripts/build.sh` rebuilds `data/report.json`, `data/markets.json` and `site/index.html` offline from the committed caches; the output is byte-identical across runs. The page features the ANSEM liquidation from the go/no-go doc (`4fSCnq...`), drawn on its pool's minute candles from 30 minutes before to 30 minutes after.
- Reference guard: `attach` sets `ref_off_mark` on a fill whose reference (pool typical price or hourly price) is more than 20% from Phoenix mark, and `plq refs` prints a warning per market. No fill in the full window is flagged (pinned in `full_keeper_window_resolves_offline_from_the_committed_cache`).
- Live page: `.github/workflows/pages.yml` refreshes to now and deploys `site/` to Cloudflare Pages (`phoenix-liquidation-quality`) daily, on demand and on pushes to `main`; it commits nothing back, and keeps responses `main` hasn't committed in the Actions cache. Secrets: `CLOUDFLARE_API_TOKEN` (required to deploy), `COINGECKO_PRO_API_KEY`, optional `SOLANA_RPC_URL`. The page header shows "Data through", the signature listing time from `data/keeper_sigs_listed_at.txt`, else the last fill.
- `CARGO_TARGET_DIR` shared between two worktrees of this repo serves one worktree's `plq` binary to the other: cargo treats both as the same unit, and whichever built last looks fresh. Build `scripts/build.sh` with a target dir per worktree.

## Where the builder stopped (2026-12-05 07:00 EAT)

- #8 (dashboard) merged, including the fix that escapes report strings written as HTML (from the commit security review; checked in headless Chrome with an XSS payload, no automated test since the crate has no JS engine).
- The docs PR (README for judges, `docs/submission.md`) is in review.
- 2026-12-06: the watchdog's changes on the docs PR are addressed (raw beyond-band figures stated next to the adjusted ones, the `cargo test` claim narrowed to what is pinned). The reference guard and the per-thousand candle test are in their own PRs.
- Still unchecked: the page in light mode, at narrow widths and with hover. Do it before recording the demo; shots 2 to 5 rely on hover.

## Follow-ups

- kBONK maps to CoinGecko `1000bonk`, which is not Solana-native, so it stays tier B although BONK has Solana pools. The per-thousand candle scaling it would use is tested with a synthetic `kANSEM` market (`a_per_thousand_pool_market_scales_the_minute_candle_by_1000`).
