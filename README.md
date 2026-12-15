# Phoenix liquidation quality

For every liquidation on Phoenix perps, how much worse than a fair price the forced fill executed, and why: a thin book, or a mark that lagged spot.

Entry for the CoinGecko x Superteam Long Tail hackathon, Analytics, Data & Media track.

**Live: https://phoenix-liquidation-quality.pages.dev/** (Cloudflare Pages). The same page is `site/index.html` in this repo: one static file with the data inlined, so it also opens straight from disk with no server and no network.

![Headline numbers](docs/screenshots/1-headline.png)

![The ANSEM liquidation on its Solana pool's CoinGecko minute candles](docs/screenshots/2-ansem-drilldown.png)

<p><img src="docs/screenshots/3-daily-notional.png" width="49%" alt="Notional liquidated per day"> <img src="docs/screenshots/4-per-market.png" width="49%" alt="Per-market table"></p>

## The problem

When a position on Phoenix is liquidated, the keeper sends an immediate-or-cancel order into the book. The trader eats whatever price that order gets. Phoenix records the fill against its own mark price, so "how bad was it" is answerable on chain. "Was the book thin, or was the mark wrong?" is not: that needs a price from outside Phoenix. CoinGecko supplies it.

## What we found (24 Nov to 12 Dec 2026)

- **3,360 liquidation fills, $10.64M notional, 90 markets, one keeper wallet.**
- **Most fills are clean.** Median 4.0 bps worse than Phoenix mark, p90 34.9 bps. In total $13,205 worse than mark; 715 fills were better than mark.
- **3 and 4 December carried 60% of the notional.** 4 December was the biggest day: 838 fills and $3.56M notional. 3 December had 569 fills and $2.79M. On CoinGecko's hourly price BTC fell a third from its 27 Nov high to its 5 Dec low ($61.7K to $41.3K), and SOL 27% from its 1 Dec high to the same 5 Dec low ($74 to $54).
- **The biggest hit in USD was a SOL crash, and the fills were at spot.** On 4 Dec between 22:40 and 23:13 UTC the keeper liquidated 432 fills in 45 markets: $2.0M notional and $4,759 worse than mark, 36% of the window's total. SOL alone was 162 fills, $908K and $4,588. The largest single fill sold $288,700 of SOL at 57.10 against a mark of 57.74: 110 bps, $3,188 worse than mark, 24% of the window's total. That minute SOL's main Solana pool traded from 55.35 to 58.29 on CoinGecko's onchain data, a 5.2% range, and the fill sat inside it. Phoenix's mark sat 1.6% above the pool's typical price. Of the 162 SOL fills in the crash, 11 filled outside their minute's range after the basis shift, $143 beyond it in total.
- **The worst fills in bps are still ANSEM, and mark alone gets them wrong.** On 24 Nov between 09:03 and 09:06 UTC, four ANSEM liquidations filled 1,159 to 1,447 bps under Phoenix mark. Every one sat inside the 1-minute range of ANSEM's main Solana pool on CoinGecko's onchain data. The fills were at spot; Phoenix's mark sat 13 to 18% above the pool's typical price for those minutes: it lagged a falling market, and so did Phoenix's oracle.
- **Against an independent spot price**, 834 fills (tier A, Solana-native tokens) can be judged at 1-minute resolution. 251 filled outside the pool's range for their minute, $866 beyond it in total. With the range shifted by Phoenix's basis where Phoenix emitted its oracle spot, 242 fills and $922; the page shows this adjusted figure. SOL is most of it (214 fills, $692), then BP ($161).

## How CoinGecko API is used

CoinGecko is the outside price that lets a forced fill be judged at all. Without it, Phoenix's records can only say how far a fill was from Phoenix's own mark.

- **Market mapping.** `/derivatives/exchanges/phoenix` lists every Phoenix market with its CoinGecko coin or RWA, which decides each market's reference tier.
- **Which pool is spot.** `/coins/{id}` gives a coin's Solana mint; CoinGecko's onchain token pools endpoint picks that token's highest-volume Solana pool.
- **The minute range.** Onchain pool OHLCV at 1-minute resolution gives the range each tier A fill is judged against (834 fills). This is what shows the ANSEM fills were at spot and Phoenix's mark was not.
- **Context.** `/coins/{id}/market_chart/range` hourly prices draw the BTC and SOL falls behind 3 and 4 December, and give tier B markets a coarse reference.
- **Guard.** A reference more than 20% from Phoenix mark is flagged, so a wrong mapping can't pass as a finding.

Every chart and table that shows CoinGecko data carries "Data by CoinGecko API".

## How Solana is used

The liquidations are read straight from Solana mainnet. `plq sigs` lists the Phoenix liquidation keeper's transactions with `getSignaturesForAddress`, and `plq liqs` fetches each with `getTransaction` and decodes Phoenix's self-CPI events (`LiquidationWithFee`, `MarketSummary`): the fill, the side, Phoenix's mark and oracle spot, and the trader account liquidated. The reference prices are Solana DEX pools. On the page, "Look up a trader" takes a Phoenix trader account and shows each of its liquidations against mark and, where a Solana pool covers the market, against CoinGecko spot; every fill links to its transaction on Solscan. Nothing is signed or sent.

## Method

1. **Liquidations.** `plq sigs` lists the keeper's transactions (`getSignaturesForAddress` on `BP7sV1VFnbPMPyJX1tZNbXHbZkyLNFEaBWJhyMvkbxKz`). `plq liqs` fetches each one (`getTransaction`, cached in `data/tx/`) and decodes Phoenix's self-CPI events with `phoenix-rise-events`: the `LiquidationWithFee` quantities, the market header, the side of the forced order, the book it left and Phoenix's mark and oracle spot where emitted.
2. **Fill vs mark.** Mark notional = mark price × base lots filled. Loss vs mark = mark notional − filled notional for a sell (closing a long), the reverse for a buy, with filled notional taken from the event's `filled_notional`. bps = loss ÷ mark notional.
3. **Reference price, by tier.** CoinGecko's Phoenix exchange listing (`/derivatives/exchanges/phoenix`) maps each Phoenix market to a CoinGecko coin or RWA.
   - **A, Solana-native tokens** (SOL, ANSEM, JUP, MET, BP, PUMP, ...): the 1-minute candle of the token's highest-volume Solana pool from CoinGecko's onchain data. Only the part of a fill beyond the minute's range counts against it: a sell below the low, a buy above the high. Where Phoenix emitted its oracle spot, the range is first shifted by Phoenix's basis (mark ÷ spot).
   - **B, other crypto** (BTC, ETH, ZEC, ...): CoinGecko's hourly price, shown for context. Too coarse to judge a fill.
   - **C, stocks, ETFs, commodities** (ANT, NVDA, GOLD, ...): no CoinGecko minute data; only Phoenix's own oracle.
   - **D, FX and unmapped.**
4. **Report and page.** `plq report` aggregates per market and per day; `plq site` writes the page.

## Data sources

| Source | Used for | Access |
|---|---|---|
| Solana mainnet, public RPC | keeper signatures, raw transactions | read-only; nothing is signed or sent |
| CoinGecko `/derivatives/exchanges/phoenix` | market universe, coin and RWA mapping | keyless API (cached 5 Dec) |
| CoinGecko `/coins/{id}`, `/coins/{id}/market_chart/range` | Solana mint per coin, hourly prices | keyless API for what was cached by 5 Dec, Pro API for the rest |
| CoinGecko onchain: token pools, pool 1-minute OHLCV | tier A reference | CoinGecko Pro API under `/onchain` (every pool and candle the build uses was fetched there on 12 Dec); the code falls back to the Demo API when `COINGECKO_API_KEY` is set, else GeckoTerminal's keyless API |

Data by [CoinGecko API](https://www.coingecko.com/en/api).

## Reproduce

No key is needed to rebuild: every input is committed. To fetch from the network, copy `.env.example` to `.env`, fill in what you have and load it (`set -a; . ./.env; set +a`).

Everything the page is built from is committed: `data/keeper_sigs.txt`, the raw transactions in `data/tx/` and the CoinGecko responses in `data/cg/`.

```sh
./scripts/build.sh        # offline: rebuilds data/report.json and site/index.html
open site/index.html
cargo test                # offline; asserts the headline totals, tier counts and beyond-band figures
```

The other figures (the 3 and 4 December days, the 4 December SOL crash, the ANSEM fills, tier shares) are read from `data/report.json`, which `build.sh` regenerates; the BTC and SOL falls are from the cached CoinGecko hourly prices.

To refresh from the network instead, `FETCH=1 ./scripts/build.sh` fetches any cache miss. Set `COINGECKO_PRO_API_KEY` to a paid CoinGecko key (such as the hackathon's Analyst plan) to use the Pro API, or `COINGECKO_API_KEY` to a Demo key; the key is read from the environment only and sent only as a request header. `REFETCH_ONCHAIN=1 ./scripts/build.sh` fetches the token pools and minute candles again through that API, replacing the cached responses. The page names the CoinGecko API tier of the key set at build time, so an offline rebuild without a key labels it "keyless" although the committed candles came from the Pro API.

To extend the window to now, `./scripts/refresh.sh` lists the keeper's signatures from 24 Nov 2026 to the newest (`SINCE` sets another start, in unix seconds), fetches what isn't cached and rebuilds; with `COINGECKO_PRO_API_KEY` set it also refetches the onchain data. It needs network access to Solana mainnet RPC (`RPC` sets another endpoint).

Requires a stable Rust toolchain (the crate declares 1.89 as its minimum; built and tested on 1.98).

## Limits

- **One keeper.** Every fill in the window names the same liquidator wallet. Other liquidators were not searched for, so "all liquidations" means all of this keeper's.
- **About 18 days.** The window is every keeper transaction from 24 Nov 01:08 to 12 Dec 09:12 UTC (3,373 signatures, 3,360 fills; 13 transactions held no liquidation). Older history was not fetched.
- **1-minute resolution.** A minute's range is wide for liquid markets (SOL median about 71 bps), so only tail events can be judged against spot. Inside the range, a fill can't be told from a fair one. In a crash the range widens further: SOL's pool moved 5.2% in the minute of the 4 Dec 22:47 fill, so "inside the range" there rules out a fill far from spot, not a fill somewhat worse than it.
- **Coverage is uneven.** 25% of fills are tier A. BTC and ETH get only hourly context; stocks and FX get no CoinGecko reference.
- **Basis.** Phoenix's oracle spot is present for about half the fills (54%) and lags in crashes (ANSEM: oracle 0.02688 against a pool trading 0.0214 to 0.0228), so the findings above give the raw figure first and the adjusted one after it.
- **Reference pool choice.** The highest-volume pool when the data was cached (12 Dec), not at each fill.
- **Mixed API tiers.** The onchain pools and candles came from the CoinGecko Pro API. The market listing and the hourly prices and coin lookups cached by 5 Dec came from the keyless CoinGecko API, the rest from the Pro API; cache files don't record which. The listing is from 5 Dec, so a market Phoenix listed after that may be missing its CoinGecko mapping.
- **"Worse than mark" is not a loss to anyone by itself.** Mark is Phoenix's own price. This is analytics on public data, not a judgment of Phoenix.

## Layout

```
crates/plq/src/   decode (tx → liquidations), rpc, coingecko, reference (tiers), score, report, site
crates/plq/assets/index.html   page template
data/             keeper_sigs.txt, tx/ (raw transactions), cg/ (CoinGecko responses), report.json, markets.json
site/index.html   the generated page
docs/             plan.md (the plan this was built from), submission.md, screenshots/
```
