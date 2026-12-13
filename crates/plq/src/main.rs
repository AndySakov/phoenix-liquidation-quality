use std::{
    collections::BTreeMap,
    fs,
    io::{self, BufWriter, Write},
    path::PathBuf,
    thread::sleep,
    time::Duration,
};

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use plq::{
    coingecko::{self, Access},
    decode::{self, Liquidation},
    monitor::{self, divergence::FlagRule},
    reference::{self, Fill, MarketEntry},
    report::{self, Report},
    rpc::{Rpc, TxCache},
    site,
};

/// Phoenix liquidation quality. All network access is read-only; set `RPC` to use an
/// endpoint other than public mainnet.
#[derive(Parser)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Print every Phoenix event in one transaction.
    Decode {
        sig: String,
        #[arg(long, default_value = "data/tx")]
        cache: PathBuf,
    },
    /// Print successful signatures for an address, newest first, one per line.
    Sigs {
        address: String,
        /// Pages of up to 1,000 signatures each.
        #[arg(long, default_value_t = 1)]
        pages: usize,
        /// Start below this signature.
        #[arg(long)]
        before: Option<String>,
        /// Stop at the first signature older than this unix time (seconds).
        #[arg(long)]
        since: Option<i64>,
    },
    /// Decode the liquidations in each listed transaction as JSON lines on stdout.
    Liqs {
        /// File with one signature per line.
        sigs: PathBuf,
        #[arg(long, default_value = "data/tx")]
        cache: PathBuf,
        /// Fail on a cache miss instead of fetching.
        #[arg(long)]
        offline: bool,
    },
    /// Attach a CoinGecko reference to each liquidation; fills as JSON lines on stdout.
    Refs {
        /// `plq liqs` output.
        liqs: PathBuf,
        #[arg(long, default_value = "data/cg")]
        cache: PathBuf,
        /// Where to write the market-to-reference mapping.
        #[arg(long, default_value = "data/markets.json")]
        markets_out: PathBuf,
        /// Fail on a cache miss instead of fetching.
        #[arg(long)]
        offline: bool,
        /// Fetch token pools and pool candles again, replacing cached ones.
        #[arg(long)]
        refetch_onchain: bool,
    },
    /// Build the static dashboard from a report.
    Site {
        #[arg(long, default_value = "data/report.json")]
        report: PathBuf,
        #[arg(long, default_value = "data/cg")]
        cache: PathBuf,
        /// Tier A fill to draw on its pool's minute chart; repeatable, first is the lead story.
        #[arg(long)]
        feature: Vec<String>,
        #[arg(long, default_value = "site/index.html")]
        out: PathBuf,
        /// Fail on a cache miss instead of fetching.
        #[arg(long)]
        offline: bool,
        /// Fetch token pools and pool candles again, replacing cached ones.
        #[arg(long)]
        refetch_onchain: bool,
    },
    /// Watch every Phoenix market's mark against CoinGecko and serve it over HTTP.
    Monitor {
        #[arg(long, env = "PLQ_LISTEN", default_value = "127.0.0.1:8080")]
        listen: std::net::SocketAddr,
        /// SQLite file for 24 h of reads and the flag events.
        #[arg(long, env = "PLQ_DB", default_value = "monitor.sqlite")]
        db: PathBuf,
        #[arg(long, env = "PLQ_MARKETS", default_value = "data/markets.json")]
        markets: PathBuf,
        /// Seconds between reads.
        #[arg(long, env = "PLQ_INTERVAL", default_value_t = 30)]
        interval: u64,
        /// Divergence from the reference, either way, that counts toward a flag.
        #[arg(long, env = "PLQ_THRESHOLD_BPS", default_value_t = FlagRule::default().threshold_bps)]
        threshold_bps: f64,
        /// Reads in a row past the threshold to start a flag, and under it to end one.
        #[arg(long, env = "PLQ_CONSECUTIVE", default_value_t = FlagRule::default().consecutive)]
        consecutive: u32,
    },
    /// Score fills against mark and reference; write the report and print the tables.
    Report {
        /// `plq refs` output.
        fills: PathBuf,
        #[arg(long, default_value = "data/markets.json")]
        markets: PathBuf,
        #[arg(long, default_value = "data/report.json")]
        out: PathBuf,
    },
}

fn main() -> Result<()> {
    match Cli::parse().cmd {
        Cmd::Decode { sig, cache } => {
            let tx = TxCache::new(cache).get_or_fetch(&Rpc::from_env(), &sig)?;
            println!("slot {} block_time {:?}", tx.slot, tx.block_time);
            for ev in decode::events(&tx)? {
                println!("{ev:?}");
            }
        }
        Cmd::Sigs {
            address,
            pages,
            before,
            since,
        } => {
            let rpc = Rpc::from_env();
            let mut out = BufWriter::new(io::stdout().lock());
            let mut before = before;
            'pages: for _ in 0..pages {
                let page = rpc.signatures(&address, before.as_deref())?;
                let Some(last) = page.last() else { break };
                before = Some(last.signature.clone());
                for s in &page {
                    if let (Some(since), Some(t)) = (since, s.block_time)
                        && t < since
                    {
                        break 'pages;
                    }
                    if s.err.is_none() {
                        writeln!(out, "{}", s.signature)?;
                    }
                }
                out.flush()?;
            }
            out.flush()?;
        }
        Cmd::Liqs {
            sigs,
            cache,
            offline,
        } => {
            let list =
                fs::read_to_string(&sigs).with_context(|| format!("read {}", sigs.display()))?;
            let cache = TxCache::new(cache);
            let rpc = Rpc::from_env();
            let mut out = BufWriter::new(io::stdout().lock());
            let mut failed = 0usize;
            for sig in list.lines().map(str::trim).filter(|l| !l.is_empty()) {
                let tx = match cache.get(sig)? {
                    Some(tx) => tx,
                    None if offline => bail!("{sig} is not cached and --offline is set"),
                    None => {
                        let tx = cache.get_or_fetch(&rpc, sig)?;
                        sleep(Duration::from_millis(400));
                        tx
                    }
                };
                match decode::liquidations(sig, &tx) {
                    Ok(rows) if rows.is_empty() => eprintln!("{sig}: no liquidation"),
                    Ok(rows) => {
                        for r in rows {
                            serde_json::to_writer(&mut out, &r)?;
                            writeln!(out)?;
                        }
                    }
                    Err(e) => {
                        failed += 1;
                        eprintln!("{e:#}");
                    }
                }
            }
            out.flush()?;
            if failed > 0 {
                bail!("{failed} transactions failed to decode");
            }
        }
        Cmd::Refs {
            liqs,
            cache,
            markets_out,
            offline,
            refetch_onchain,
        } => {
            let access = Access::from_env();
            if matches!(access, Access::Keyless) {
                eprintln!(
                    "{} and {} are unset: using the {}",
                    coingecko::PRO_KEY_ENV,
                    coingecko::KEY_ENV,
                    access.label()
                );
            }
            let rows: Vec<Liquidation> = read_jsonl(&liqs)?;
            let mut client =
                coingecko::Client::new(access, cache, offline).refetch_onchain(refetch_onchain);
            let (markets, fills) = reference::attach(&mut client, rows)?;
            let mut off_mark: BTreeMap<&str, usize> = BTreeMap::new();
            for f in fills.iter().filter(|f| f.ref_off_mark) {
                *off_mark.entry(&f.liq.market.symbol).or_default() += 1;
            }
            for (symbol, n) in off_mark {
                eprintln!(
                    "warning: {n} {symbol} fills have a reference more than {:.0}% from Phoenix mark",
                    reference::MAX_REF_MARK_GAP * 100.0
                );
            }
            fs::write(&markets_out, serde_json::to_string_pretty(&markets)? + "\n")?;
            let mut out = BufWriter::new(io::stdout().lock());
            for f in &fills {
                serde_json::to_writer(&mut out, f)?;
                writeln!(out)?;
            }
            out.flush()?;
        }
        Cmd::Monitor {
            listen,
            db,
            markets,
            interval,
            threshold_bps,
            consecutive,
        } => {
            if threshold_bps.is_nan() || threshold_bps <= 0.0 || consecutive == 0 || interval == 0 {
                bail!("--threshold-bps, --consecutive and --interval must be positive");
            }
            monitor::run(monitor::Config {
                listen,
                db,
                markets,
                interval: Duration::from_secs(interval),
                rule: FlagRule {
                    threshold_bps,
                    consecutive,
                },
            })?;
        }
        Cmd::Report {
            fills,
            markets,
            out,
        } => {
            let fills: Vec<Fill> = read_jsonl(&fills)?;
            let markets: Vec<MarketEntry> = serde_json::from_str(
                &fs::read_to_string(&markets)
                    .with_context(|| format!("read {}", markets.display()))?,
            )?;
            let r = report::build(&fills, markets)?;
            fs::write(&out, serde_json::to_string(&r)?)?;
            print!("{}", report::table(&r));
        }
        Cmd::Site {
            report,
            cache,
            feature,
            out,
            offline,
            refetch_onchain,
        } => {
            let r: Report = serde_json::from_str(
                &fs::read_to_string(&report)
                    .with_context(|| format!("read {}", report.display()))?,
            )?;
            let mut client = coingecko::Client::new(Access::from_env(), cache, offline)
                .refetch_onchain(refetch_onchain);
            let drilldowns = feature
                .iter()
                .map(|sig| site::drilldown(&mut client, &r, sig))
                .collect::<Result<Vec<_>>>()?;
            let page = site::Page {
                report: &r,
                overlay: site::overlay(&mut client, &r)?,
                drilldowns,
                coingecko_source: client.access().label(),
            };
            if let Some(dir) = out.parent() {
                fs::create_dir_all(dir)?;
            }
            fs::write(&out, site::render(&page)?)?;
            eprintln!("wrote {}", out.display());
        }
    }
    Ok(())
}

fn read_jsonl<T: serde::de::DeserializeOwned>(path: &std::path::Path) -> Result<Vec<T>> {
    let text = fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .enumerate()
        .map(|(i, l)| {
            serde_json::from_str(l).with_context(|| format!("{}:{}", path.display(), i + 1))
        })
        .collect()
}
