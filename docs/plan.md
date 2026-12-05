# Phoenix liquidation quality: hackathon plan

Scoped 2026-12-04/05 for the CoinGecko x Superteam "Long Tail" hackathon, Analytics, Data & Media track, due **15 Dec 23:59 UTC**. Read-only throughout: public Solana RPC, Phoenix's public API, CoinGecko's keyless API and GeckoTerminal's keyless API. No wallets, keys, transactions or funds. Builds on [phoenix-go-no-go.md](phoenix-go-no-go.md). Code and cached data are in the scratch crate `~/Code/rust/phoenix-spike`, not in this repo.

## Summary

- **Feasible, and CoinGecko can be the core.** CoinGecko lists Phoenix as a derivatives exchange (`id: phoenix`, 116 perp tickers). Each ticker maps to a CoinGecko `coin_id` (56) or `rwa_id` (57). That mapping joins every Phoenix market to a CoinGecko asset, and from there to a Solana spot pool.
- **Most forced fills are clean.** Across 249 liquidations sampled evenly from the keeper's 1,786 transactions (24 Nov to 4 Dec), the median fill was 3.0 bps worse than mark and p90 24.8 bps. The total was $278 worse than mark on $351.7k notional. The story is in the tail: ANT (an Anthropic pre-IPO market) up to 161 bps, MON 87 bps, ANSEM 123 bps, and the ANSEM crash fill 13.5% under mark from the go/no-go doc.
- **Mark alone gives the wrong answer.** On 24 Nov at 09:04 UTC an ANSEM liquidation filled 13.5% under Phoenix mark (0.021697 vs 0.02508). In that same minute, the 1-minute candle of ANSEM's main Solana pool, as CoinGecko's onchain data reports it, ranged 0.02143 to 0.02281. The fill was at spot; Phoenix's mark lagged a falling market. Comparing fills with an independent CoinGecko spot price is what separates "the book was thin" from "the mark was stale". That comparison is the product.
- **Blocker for minute data: a free CoinGecko Demo key.** Keyless CoinGecko returns hourly coin prices only, and `/onchain` refuses keyless calls (HTTP 401). The Demo plan has pool OHLCV at 1-minute resolution with 6 months of history. I didn't sign up. **Temi needs to create a Demo key** and set `COINGECKO_API_KEY`.

## 1. Fill-vs-mark slippage (measured)

### Method

1. `getSignaturesForAddress` on keeper `BP7sV1VFnbPMPyJX1tZNbXHbZkyLNFEaBWJhyMvkbxKz`, two pages: 1,786 successful transactions from 2026-11-24 02:22 to 2026-12-04 20:36 UTC. The keeper has older history than this; I stopped at two pages.
2. I sampled 250 signatures at an even spacing in time.
3. New subcommand `events liqs <file>` in the spike crate. It fetches each transaction (`maxSupportedTransactionVersion: 1`), caches the raw JSON in `data/tx/<sig>.json`, decodes the Phoenix self-CPI events, and prints one JSON line per `LiquidationWithFee`. Each line has the market header (tick size, lot decimals), the side from the IOC order packet, and the post-fill book and spot price. 249 of the 250 transactions held a liquidation; the other held none.
4. `scripts/slippage.py`: mark notional = `mark_ticks × tick_size × base_lots_filled` quote lots (1e-6 USDC). Loss vs mark = mark notional minus `filled_notional` for a sell (closing a long), and the reverse for a buy. `filled_notional` is matched quote before the taker fee. The liquidation fee was 0 bps on all 249.

Checks: the ANSEM transaction from the go/no-go doc reproduces 752.40 USDC mark notional and a 0.021697 fill. A BTC row gives mark 60,595 USD and fill 60,581, consistent with 24 Nov prices.

### Results (249 fills, 33 markets)

| Market | n | Median bps | p90 bps | Worst bps | USD lost vs mark | Notional USD |
|---|---:|---:|---:|---:|---:|---:|
| ANT | 20 | 8.5 | 33.1 | 160.7 | 93.96 | 22,961 |
| BTC | 122 | 2.1 | 20.1 | 71.1 | 82.03 | 204,598 |
| SOL | 47 | 1.6 | 9.6 | 49.9 | 31.57 | 70,169 |
| MON | 1 | 86.7 | 86.7 | 86.7 | 14.56 | 1,680 |
| SPCX | 3 | 7.2 | 8.4 | 8.4 | 10.72 | 14,874 |
| JUP | 1 | 28.7 | 28.7 | 28.7 | 7.82 | 2,728 |
| ETH | 6 | 3.4 | 16.3 | 16.3 | 6.53 | 5,527 |
| MEGA | 1 | 36.4 | 36.4 | 36.4 | 5.69 | 1,563 |
| NVDA | 10 | 8.1 | 24.9 | 24.9 | 4.96 | 3,990 |
| XRP | 1 | 15.8 | 15.8 | 15.8 | 4.17 | 2,637 |
| GOLD | 3 | 2.7 | 3.7 | 3.7 | 3.35 | 9,122 |
| ANSEM | 6 | -52.3 | 123.4 | 123.4 | 1.65 | 547 |
| 21 other markets | 28 | | | | 11.22 | 11,333 |
| **All** | **249** | **3.0** | **24.8** | **160.7** | **278.25** | **351,730** |

55 of 249 fills were better than mark. Worst fill: ANT buy, 161 bps over mark, $81.24 on $5,055, tx `2qSttLRaG71tKBHJCT11NieoG46PkTipnWLjx51hYVXAAjShS289MpdhyC7mCUKK6YzpxDzzvBMLneJN59bkRobp`. Scaled from the 14% sample to all 1,786 transactions, that's about $2.5M notional and $2k worse than mark over 10.5 days **(verify: run the full set)**. Small numbers in total. The product has to be a monitor that finds the tail and explains it, not a "traders lost millions" headline.

## 2. CoinGecko as the core

### What CoinGecko has for Phoenix (checked live, keyless, 2026-12-04)

- `/derivatives/exchanges/list` includes `{"id":"phoenix","name":"Phoenix"}`. `/search?query=phoenix` returns it with `market_type: futures`.
- `/derivatives/exchanges/phoenix?include_tickers=all`: 116 perpetual tickers, open interest 1,005.78 BTC, 24h volume 1,719.32 BTC. Each ticker has `last`, `index`, `index_basis_percentage`, `funding_rate`, `open_interest_usd`, `converted_volume`, `coin_id`, `rwa_id`. `bid_ask_spread` was 0.0 on every ticker, so it's unusable.
- Mapping: 56 crypto tickers have a `coin_id`. ANSEM maps to `the-black-bull`, whose `platforms.solana` mint is `9cRCn9rGT8V2imeM2BaKs13yhMEais3ruM3rPvTGpump`. 57 stock, ETF and commodity tickers have an `rwa_id` (`nvidia`, `gold`, `spacex`, `anthropic`, ...). GBPUSD, EURUSD and USDJPY have neither.
- `/derivatives?coin_ids=solana,the-black-bull` returns the same underlying across venues: SOL on Binance, Bybit, Hyperliquid and Phoenix; ANSEM on BingX, MEXC and OrangeX. Each has funding, basis and OI. **Catch:** `price` is rounded for low-priced assets (ANSEM shows `0.02`), so use `index`.

### Granularity, from docs.coingecko.com

| Data | Demo / keyless | Source |
|---|---|---|
| `/coins/{id}/market_chart` and `/range` | Auto granularity: 5-minutely for a 1-day window, hourly for 2-90 days. Demo `interval` allows only `hourly` and `daily`. Demo history: 365 days. **Keyless returned hourly even for a 1-day window** (24 points, tested). | [demo market_chart](https://docs.coingecko.com/demo/reference/coins-id-market-chart), [range](https://docs.coingecko.com/reference/coins-id-market-chart-range) |
| 1-minute coin prices | **Enterprise only** (beta, from 1 Jun 2026, past 1 day). Not on Demo. | same pages |
| `/coins/{id}/ohlc/range` | Analyst plan and up | [ohlc-range](https://docs.coingecko.com/reference/coins-id-ohlc-range) |
| `/onchain/networks/{net}/pools/{pool}/ohlcv/{timeframe}` | **On Demo.** Timeframes: `minute` (aggregate 1/5/15), `second` (1/15/30), `hour`, `day`. Max 1,000 rows per call; page with `before_timestamp`. Demo history: 6 months. **Keyless: HTTP 401.** | [pool OHLCV](https://docs.coingecko.com/reference/pool-ohlcv-contract-address), [Demo endpoint list](https://docs.coingecko.com/demo/reference/endpoint-overview.md) |
| `/onchain/.../pools/{pool}/trades` | On Demo | Demo endpoint list |
| `/rwas/list`, `/rwas/{id}`, `/rwas/markets` | On Demo. Keyless `/rwas/nvidia` answered but listed no tokens **(verify with a key)**. | [RWA overview](https://docs.coingecko.com/demo/reference/rwa-overview.md) |
| `/rwas/{id}/market_chart`, `/rwas/{id}/tickers` | **Not on Demo** (missing from the Demo endpoint list) | Demo endpoint list |
| Rate limits | Demo: 100 calls/min, 10,000 calls/month, base `https://api.coingecko.com/api/v3/`, header `x-cg-demo-api-key`. Keyless: shared per-IP limit. | [errors and rate limits](https://docs.coingecko.com/docs/errors-and-rate-limits), [pricing](https://www.coingecko.com/en/api/pricing) |
| Attribution | Demo requires attribution. Commercial plans must show "Data provided by CoinGecko" linking to coingecko.com/en/api. The hackathon asks for "Data by CoinGecko API". | [pricing](https://www.coingecko.com/en/api/pricing), brand guide not read |

### Which Phoenix assets get a minute-level CoinGecko reference

To stand in for CoinGecko `/onchain` without a key, I used GeckoTerminal's keyless public API, which serves the same pool data. Each pool is the token's highest 24h-volume Solana pool. A key is still needed for the real build, and second-level candles returned 401 even there.

| Tier | Markets | Reference | Sample coverage |
|---|---|---|---|
| A: Solana-native tokens | SOL, ANSEM, JUP, JTO, MET, BP, PUMP, FARTCOIN, ORE, ORCA, RAY, KBONK, ... | 1-minute candle of the top Solana pool via `/onchain` | 57 of 249 fills |
| A-: majors via Solana wrappers | BTC (`coinbase-wrapped-btc`, mint `cbbtcf3aa214zXHbiAZQwf4122FBYbraNdFqgw4iMij`), ETH (`ethereum-wormhole`, `7vfCXTUXx5WJV5JADk17DUJ4ksgau7utNKj4b963voxs`) | Same pools, but too thin to trust (see below) | 126 more fills, context only |
| B: other crypto | HYPE, ZEC, NEAR, MON, MEGA, XRP, BNB, DOGE, ... | Pools on their home networks via `/onchain` **(verify per asset)**, otherwise hourly `market_chart` | |
| C: stocks, ETFs, commodities | NVDA, SPCX, ANT, GOLD, TSLA, QQQ, ... | No minute CoinGecko data on Demo. Use tokenized-stock pools on Solana if `/rwas/{id}` lists tokens **(verify)**, otherwise only the `rwa_id` and current price as context. Judge fills against Phoenix's own on-chain oracle (`MarketSummary.spot_price`), labelled as Phoenix's. | |
| D: FX | EURUSD, GBPUSD, USDJPY | None | |

### Fill vs CoinGecko spot (tier A, 57 fills)

A 1-minute candle is coarse. Liquidations cluster in volatile minutes: SOL's reference minute had a median range of 69 bps against a median fill-vs-mark of 1.6 bps. So the defensible metric is the **shortfall beyond the band**: how far a sell filled below the minute's low, or a buy above its high. Anything inside the band can't be told apart from a fair fill at this resolution.

| Market | n | Fills outside the spot band | Worst bps beyond | USD beyond band | USD lost vs mark | Median 1m range bps |
|---|---:|---:|---:|---:|---:|---:|
| SOL | 46 | 16 | 48.1 | 33.25 | 31.56 | 68.9 |
| ANSEM | 6 | 0 | 0 | 0 | 1.65 | 571.1 |
| BP | 2 | 0 | 0 | 0 | -0.01 | 143.1 |
| JUP | 1 | 0 | 0 | 0 | 7.82 | 74.0 |
| JTO | 1 | 1 | 1.2 | 0.15 | 2.89 | 12.0 |
| MET | 1 | 1 | 43.6 | 0.07 | 0.05 | 2.2 |

Majors through Solana wrappers (tier A-), on the highest-volume cbBTC and Wormhole-ETH pools:

| Market | n | Fills outside the spot band | Worst bps beyond | USD beyond band | USD lost vs mark | Median 1m range bps |
|---|---:|---:|---:|---:|---:|---:|
| BTC | 120 | 44 | 90.4 | 259.12 | 82.73 | 60.5 |
| ETH | 6 | 3 | 9.7 | 1.19 | 6.53 | 107.6 |

**The wrapper references don't work.** BTC fills sat a median 2.1 bps from mark, yet came out $259 "beyond" a band 60 bps wide. A 60 bps minute range for BTC means the cbBTC pool is thin and noisy, not that the fills were bad. For BTC and ETH, use CoinGecko's aggregated price instead (`/coins/bitcoin/market_chart`, 5-minutely only for the last day on Demo), or drop the minute-level judgement for majors and show their vs-mark numbers only. Tier A- is downgraded to "context only" until a better reference is shown to work. With all tiers joined, 183 of 249 fills got a band; only the 57 tier A fills are trustworthy.

Caveat: Phoenix SOL mark sat a median 10 bps **below** the Solana pool's typical price, and 40 of the 46 SOL fills were sells. Part of the "beyond band" figure is perp-spot basis, not execution. The build has to subtract basis: Phoenix's own `spot_price` at the fill, or CoinGecko's `index_basis_percentage` from snapshots taken during the hackathon. CoinGecko has no historical derivatives endpoint **(verify)**, so basis history exists only from the day we start polling.

### How CoinGecko drives the product

1. **Market universe and mapping.** `/derivatives/exchanges/phoenix?include_tickers=all` defines which markets exist and gives each one's `coin_id`/`rwa_id`. `/coins/{id}` gives the Solana mint. `/onchain/networks/solana/tokens/{mint}/pools` gives the reference pool. Without CoinGecko there is no fair price to judge against.
2. **Independent fair price per fill.** `/onchain/.../ohlcv/minute` (and `second` if Demo serves it, **verify**) gives the band each fill is judged against. This splits each fill's loss vs mark into "book cost" (fill vs spot) and "mark lag" (mark vs spot).
3. **Cross-venue context.** `/derivatives?coin_ids=...` puts the same asset's funding, basis and OI on Binance, Bybit and Hyperliquid next to Phoenix. Polled every 10 minutes from day 1, it becomes a basis history.
4. **Market context over time.** Hourly `/coins/{id}/market_chart/range` under the daily liquidation chart shows which crashes drove which liquidation waves.

Budget: about 10 markets × 11 days × 24h ÷ 16h per 1,000-row call ≈ 170 OHLCV calls, plus about 1,600 snapshot polls over 11 days. That's under 2,000 of the 10,000 monthly Demo calls.

## 3. Product

**One line:** For every Phoenix liquidation, how much worse than a fair price did the forced fill execute, and why: a thin book, or a mark that lagged spot.

### Who it's for

- **Venues (Phoenix's risk and market teams):** which markets' books can't absorb forced flow, when mark lags spot during crashes, and whether the liquidation IOC's price band (`price_in_ticks` on the order packet) is set right.
- **Backstop liquidity providers and market makers:** where liquidation flow fills far from spot, which is an edge on offer.
- **Traders:** the expected haircut if liquidated in market X, compared across markets, before choosing leverage.

### Screens (one static page)

1. **Headline tiles:** liquidations counted, notional, median and p90 vs mark, USD beyond the CoinGecko band, share of fills judged.
2. **Per-market table:** the section 1 table plus the CoinGecko columns, sortable. Each market links to its CoinGecko page. Footer: "Data by CoinGecko API".
3. **Over time:** daily liquidation notional and USD lost, over CoinGecko hourly price for SOL and BTC.
4. **Drilldown:** one liquidation on a 1-minute chart showing mark, fill, and the CoinGecko pool candle, with a Solscan link. Lead with ANSEM, 24 Nov 09:04: "13.5% under mark, at spot."
5. **Cross-venue panel:** for the selected underlying, current funding, basis and OI on Phoenix and other venues, from `/derivatives`.
6. **Methodology:** formulas, coverage tiers, what isn't judged (FX, stocks at 1 minute), and data sources with attribution.

"Data by CoinGecko API", linked to coingecko.com/en/api, goes on every panel that shows CoinGecko data (2 through 5) and in the page footer.

### Pipeline

```
keeper sigs ──getSignaturesForAddress──▶ sigs.txt
sigs ──getTransaction v1 (cached data/tx)──▶ events liqs ──▶ liqs.jsonl          [Rust, exists]
CG /derivatives/exchanges/phoenix ──▶ symbol → coin_id/rwa_id ──▶ /coins/{id} → Solana mint
   ──▶ /onchain tokens/{mint}/pools → reference pool                              [cached data/cg]
liqs × pool ──/onchain pools/{p}/ohlcv/minute (1000 rows/call)──▶ band per fill
CG /derivatives?coin_ids=... every 10 min ──▶ snapshots.jsonl (basis, funding, OI)
all ──▶ report (stats + JSON) ──▶ site/index.html (static, charts from JSON)
```

Build choices: keep the decoder in Rust. Port the two Python scripts to a Rust `report` binary or a small TypeScript script, whichever is faster; recommendation: TypeScript, since the page is TypeScript too. Commit cached data, so `README` runs offline with no key: `cargo run --release --bin events -- liqs data/sigs.txt > data/liqs.jsonl`, then `npm run report && npm run build`. With `COINGECKO_API_KEY` set, the same commands refresh the data. Tests assert literal values from the ANSEM transaction (752.40 mark notional, 0.021697 fill, 1,349 bps) and from one SOL fill and its band.

## 4. Schedule (9 to 15 Dec, about 34 hours)

Assumes about 5 focused hours a day; times are UTC. Before 9 Dec: Temi creates the CoinGecko Demo key.

| Day | Hours | Work | Done when |
|---|---|---|---|
| Tue 9 Dec | 09-10 | New repo `phoenix-liquidation-quality` (not omnimarket). Move the spike's decoder in. README skeleton with framing and attribution. | `cargo run` decodes the ANSEM tx |
| | 10-12 | Full ingest: page the keeper's whole history, decode everything (≈1 tx/2.5 s on public RPC, so ≈1.5 h for 2k txs, in the background). Start the 10-minute `/derivatives` snapshot poller. | `liqs.jsonl` covers the full window; snapshots accumulating |
| | 12-14 | Port slippage stats to TypeScript. Literal-value tests from the ANSEM and BTC rows. | Section 1 table reproduces from the full set |
| Wed 10 Dec | 09-11 | CoinGecko mapping: tickers → coin/rwa → mint → pool, cached. Coverage report per tier. With the key, test `second` OHLCV and `/rwas/{id}` tokens. | Mapping file; both (verify)s settled |
| | 11-14 | Band join with the Demo key: minute candles (second where available). Beyond-band metric. Basis adjustment from Phoenix `spot_price`. | Section 2 table for all tier A/A- markets, basis-adjusted |
| Thu 11 Dec | 09-11 | Check for other liquidators: sample program txs around three crash minutes for `LiquidationWithFee` with another `liquidator`. | Coverage claim stated with evidence |
| | 11-14 | Static page: tiles, market table, attribution component. | Page renders from `report.json` |
| Fri 12 Dec | 09-12 | Time-series chart with CoinGecko hourly overlay. Drilldown chart (mark, fill, pool candle). | ANSEM drilldown reads correctly |
| | 12-14 | Cross-venue panel from the snapshots. | Panel shows Phoenix vs 3+ venues for SOL and BTC |
| Sat 13 Dec | 09-12 | Methodology section. Numbers audit: recompute 10 fills by hand from raw transactions and CoinGecko candles. | 10/10 match |
| | 12-14 | README run-through on a clean clone, offline and with a key. | Fresh clone builds and opens the page |
| Sun 14 Dec | 09-12 | Refresh data to 14 Dec. Write-up: findings, the ANSEM story, limits. Demo video (3 min). | Submission draft |
| Mon 15 Dec | 09-12 | Buffer. Submit by 18:00 UTC, 6 hours before the deadline. | Submitted |

Cut order if behind: second-level candles, then the cross-venue panel, then the time-series overlay. The per-market table, ANSEM drilldown and attribution are the minimum.

## 5. Risks

1. **No Demo key, no minute data.** Keyless gives hourly coin prices, and `/onchain` returns 401. Hourly is too coarse to judge any fill. Mitigation: get the key before 9 Dec. This is the one action needed from Temi.
2. **The reference is coarse for liquid markets.** One-minute bands (median 69 bps for SOL) are wider than typical slippage (median 1.6 bps), so at 1 minute only tail events can be judged. Second-level candles would fix that **(verify on Demo)**. State the resolution next to every number.
3. **Basis contaminates "beyond band".** Perp mark sits about 10 bps from spot for SOL. Without a basis adjustment, normal basis would be reported as execution loss.
4. **Coverage is uneven.** Stocks, ETFs, commodities and FX get no minute CoinGecko reference on Demo. In this sample that is ANT (the largest USD loser), NVDA, SPCX and GOLD. Saying so plainly is better than a weaker reference.
5. **One keeper assumed.** All 249 sampled liquidations came from one keeper wallet, but other liquidators may exist. Check before claiming "all liquidations".
6. **Public RPC limits.** Long-term storage errors (-32019) and 429s showed up today; retries absorbed them. Cache everything and ship the cache so judges never hit RPC.
7. **Small totals.** About $2k worse than mark over 10 days. Lead with the method and the tail (ANT 161 bps, ANSEM 13.5% at a stale mark), not a dollar total.
8. **CoinGecko price rounding.** `/derivatives` rounds `price` for sub-cent assets. Use `index`, or the exchange endpoint's `converted_last`.
9. **Framing.** Present it as analytics on public data, not a judgment of Phoenix. "Worse than mark" isn't a loss in itself, because mark is the venue's own price. Say exactly what each number compares.

## Not verified

- The full 1,786 transactions (and older history) weren't decoded, only the 250-tx sample. The totals above are from the sample.
- Second-level `/onchain` OHLCV and `/rwas/{id}` token lists on the Demo plan.
- Whether CoinGecko has any historical derivatives (funding, basis) endpoint. None is in the Demo endpoint list.
- Whether GeckoTerminal's keyless data matches CoinGecko `/onchain` exactly. Same owner and same pool addresses, but I didn't compare responses.
- CoinGecko brand attribution guide (brand.coingecko.com) wasn't read; the wording above is from the pricing page and the hackathon rules.
- Hackathon rules beyond those in the brief.

## Repro

```
cd ~/Code/rust/phoenix-spike
cargo build --release
./target/release/events liqs data/sample_sigs.txt > data/liqs_sample.jsonl   # cached in data/tx/
python3 scripts/slippage.py data/liqs_sample.jsonl data/fills_sample.json
python3 scripts/fair.py data/fills_sample.json data/fair_sample.json           # cached in data/cg/
```

`data/keeper_sigs_page{1,2}.json` hold the signature pages; `data/cg/derivatives_exchange_phoenix.json` is the CoinGecko Phoenix ticker snapshot from 2026-12-04.
