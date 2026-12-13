# Submission: Phoenix liquidation quality

CoinGecko x Superteam Long Tail hackathon, Analytics, Data & Media track. Submissions close 15 Dec 2026, 23:59 UTC, on Superteam Earn.

## One line

For every Phoenix perps liquidation, how much worse than a fair price the forced fill executed, and why: a thin book, or a mark that lagged spot.

## Pitch script (about 2 minutes)

1. **Problem (15 s).** When you're liquidated on Phoenix, a keeper closes your position into the book and you take whatever price it gets. Phoenix records that fill against its own mark. Phoenix's own records can't say if the mark was right.
2. **Data (20 s).** We decoded every liquidation from Phoenix's keeper over about 18 days: 3,360 fills, $10.6M notional, 90 markets, straight from Solana transactions. Then we used CoinGecko to give each market an independent price: CoinGecko's Phoenix listing maps every market to a coin, and CoinGecko's onchain data gives that coin's Solana pool, minute by minute.
3. **Headline (20 s).** Most liquidations are clean: median 4 bps from mark, p90 35. 60% of the window's notional came on two days, 3 and 4 December, as BTC fell a third from its high.
4. **The story (40 s).** 24 November, 09:04 UTC. An ANSEM position is liquidated 13.5% under Phoenix mark. Against mark alone, that looks like a thin book eating a trader. Against CoinGecko's minute candle for ANSEM's main pool, the fill sits inside the range: it was at spot. Phoenix's mark sat 14% above the pool's price for that minute, lagging a falling market. Four liquidations in three minutes, same pattern. The biggest hit in dollars had the same shape: on 4 December at 22:47 UTC a $289K SOL liquidation filled $3,188 under mark, a quarter of the window's total, and still sat inside the minute's range on SOL's main pool. That distinction, book versus mark, is what an independent CoinGecko price makes possible.
5. **Who it's for (15 s).** Venue risk teams: which books can't absorb forced flow, and when mark lags. Market makers: where liquidation flow fills far from spot. Traders: the expected haircut per market before choosing leverage.
6. **Close (10 s).** One static page, rebuilt from committed data with one command, every number tested. Data by CoinGecko API.

## Demo shot list (3 minutes max)

| # | Shot | Duration | What to say |
|---|---|---|---|
| 1 | `site/index.html`, top of page: title and headline tiles | 15 s | 3,360 fills, median 4.0 bps, worst 1,447 bps, $13,205 worse than mark |
| 2 | ANSEM drilldown chart; hover the fill dot, then the fill-minute candle | 40 s | Fill 13.5% under mark, inside the pool's minute range; mark and oracle lines far above |
| 3 | Fill-vs-mark histogram; hover the 2…10 bps column | 15 s | Most fills within a few bps |
| 4 | Daily notional and USD-worse-than-mark charts; hover 4 Dec, then 3 Dec | 20 s | 838 fills and $3.56M on 4 Dec, 569 and $2.79M on 3 Dec |
| 5 | CoinGecko hourly SOL/BTC overlay; move the crosshair to 4 to 5 Dec | 15 s | The fall that drove it |
| 6 | Worst fills table; click a Solscan link | 20 s | Every number traces to a transaction. The table ranks by bps, so the $3,188 SOL fill (110 bps) is not in it: say it from the daily chart |
| 7 | Per-market table; sort by "Beyond band" | 20 s | SOL and BP are where fills left the spot range |
| 8 | Coverage-by-tier table and Method section | 20 s | What can and can't be judged; limits stated |
| 9 | Terminal: `./scripts/build.sh && cargo test` | 15 s | Offline rebuild from committed data |

## Checklist before submitting

- [x] Host the page for judges: https://phoenix-liquidation-quality.pages.dev/ (Cloudflare Pages direct upload, 12 Dec, data 24 Nov to 4 Dec). Re-upload after a refresh.
- [ ] Temi: re-upload `site/index.html` to Cloudflare Pages. The live page still shows 24 Nov to 4 Dec; the repo now holds 24 Nov to 12 Dec.
- [ ] Make the repo public before submitting.
- [ ] Record the demo video from the shot list.
- [ ] Paste the one line and the pitch into the Superteam Earn form.
