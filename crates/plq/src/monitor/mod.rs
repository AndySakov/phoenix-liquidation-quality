//! `plq monitor`: Phoenix's mark for every market against CoinGecko, read every ~30 s, with a
//! flag when a market's mark stays far from the reference.

pub mod chain;
pub mod divergence;
pub mod refs;
pub mod server;
pub mod store;

use std::{
    collections::HashMap,
    net::SocketAddr,
    path::PathBuf,
    sync::{Arc, Mutex, RwLock},
    thread::sleep,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result};
use serde::Serialize;
use tokio::sync::broadcast;

use crate::{
    coingecko::{Access, TokenSide},
    reference::{MarketEntry, Tier},
    rpc::Rpc,
};
use chain::ChainMark;
use divergence::{FlagRule, FlagState, beyond_range_bps, divergence_bps};
use refs::{LiveRef, Minute, Prices, Watch};
use store::{Event, Read, Store};

pub const ATTRIBUTION: &str = "Data by CoinGecko API";
/// Solana's target slot time, for a mark's age.
const SLOT_S: f64 = 0.4;
/// Sparkline resolution: 96 points over 24 hours.
const SPARK_BUCKET_S: i64 = 15 * 60;

/// One market's current state, as `/api/markets` serves it.
#[derive(Debug, Clone, Serialize)]
pub struct MarketRow {
    pub symbol: String,
    pub tier: Option<Tier>,
    pub reference_kind: &'static str,
    /// Pool address (tier A) or CoinGecko coin id (tier B).
    pub reference_id: Option<String>,
    /// Why the market has no reference.
    pub no_reference: Option<&'static str>,
    pub mark: f64,
    pub mark_slot: u64,
    /// Approximate seconds since Phoenix set the mark.
    pub mark_age_s: Option<f64>,
    /// Phoenix's oracle spot.
    pub spot: Option<f64>,
    /// Mark against Phoenix's own oracle spot.
    pub basis_bps: Option<f64>,
    pub reference: Option<f64>,
    /// Mark against the CoinGecko reference.
    pub div_bps: Option<f64>,
    /// Tier A: the pool's last minute.
    pub range: Option<Minute>,
    /// Tier A: mark outside that minute's range; 0 inside it.
    pub beyond_range_bps: Option<f64>,
    pub flagged: bool,
    pub flagged_since: Option<i64>,
    /// Reads in a row at or past the threshold.
    pub over: u32,
    /// `[unix_seconds, div_bps]`, widest per 15 minutes over 24 hours.
    pub spark: Vec<(i64, f64)>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Snapshot {
    pub updated_at: i64,
    pub read_slot: u64,
    pub interval_s: u64,
    pub rule: FlagRule,
    pub coingecko_api: &'static str,
    pub attribution: &'static str,
    /// The last CoinGecko error this read, if any: references missing this read are gaps,
    /// not zeros.
    pub coingecko_error: Option<String>,
    pub markets: Vec<MarketRow>,
}

/// What one read produced.
#[derive(Debug, Default)]
pub struct Step {
    pub reads: Vec<Read>,
    pub events: Vec<Event>,
    pub rows: Vec<MarketRow>,
}

/// The flag rule's state for every market, and how each is watched.
pub struct Monitor {
    rule: FlagRule,
    markets: Vec<MarketEntry>,
    watches: HashMap<String, Watch>,
    states: HashMap<String, FlagState>,
}

impl Monitor {
    /// `open_flags`: flags still open from a previous run, by market, with their start.
    pub fn new(
        rule: FlagRule,
        markets: Vec<MarketEntry>,
        open_flags: HashMap<String, i64>,
    ) -> Self {
        Self {
            rule,
            markets,
            watches: HashMap::new(),
            states: open_flags
                .into_iter()
                .map(|(m, t)| (m, FlagState::flagged_since(t)))
                .collect(),
        }
    }

    pub fn rule(&self) -> FlagRule {
        self.rule
    }

    pub fn watch(&mut self, symbol: &str) -> &Watch {
        self.watches
            .entry(symbol.to_string())
            .or_insert_with(|| refs::watch(symbol, &self.markets))
    }

    /// Tier A pools and tier B coins to price for `marks`.
    pub fn wanted(&mut self, marks: &[ChainMark]) -> (Vec<(String, TokenSide)>, Vec<String>) {
        let mut pools = Vec::new();
        let mut coins = Vec::new();
        for m in marks {
            match &self.watch(&m.symbol).reference {
                LiveRef::Pool { pool, token }
                    if refs::safe_id(pool) && !pools.iter().any(|(p, _)| p == pool) =>
                {
                    pools.push((pool.clone(), *token));
                }
                LiveRef::Coin { coin_id } if refs::safe_id(coin_id) && !coins.contains(coin_id) => {
                    coins.push(coin_id.clone());
                }
                _ => {}
            }
        }
        (pools, coins)
    }

    /// Tier A pools whose market diverges by at least `min_bps`, widest first, at most
    /// `budget`: the ones worth a minute candle this read.
    pub fn minute_candidates(
        &mut self,
        marks: &[ChainMark],
        prices: &Prices,
        budget: usize,
        min_bps: f64,
    ) -> Vec<(String, TokenSide)> {
        let mut c: Vec<(f64, String, TokenSide)> = Vec::new();
        for m in marks {
            let w = self.watch(&m.symbol).clone();
            let LiveRef::Pool { pool, token } = &w.reference else {
                continue;
            };
            let Some(d) = prices.reference(&w).and_then(|r| divergence_bps(m.mark, r)) else {
                continue;
            };
            if d.abs() >= min_bps && refs::safe_id(pool) && c.iter().all(|x| &x.1 != pool) {
                c.push((d.abs(), pool.clone(), *token));
            }
        }
        c.sort_by(|a, b| b.0.total_cmp(&a.0));
        c.into_iter().take(budget).map(|(_, p, t)| (p, t)).collect()
    }

    /// Score one read of every market at unix time `t`.
    pub fn step(&mut self, t: i64, read_slot: u64, marks: &[ChainMark], prices: &Prices) -> Step {
        let rule = self.rule;
        let mut out = Step::default();
        for m in marks {
            let w = self.watch(&m.symbol).clone();
            let reference = prices.reference(&w);
            let div = reference.and_then(|r| divergence_bps(m.mark, r));
            let range = prices.minute(&w);
            let beyond = range.and_then(|r| beyond_range_bps(m.mark, r.low, r.high));
            let state = self.states.entry(m.symbol.clone()).or_default();
            if let Some(kind) = state.observe(&rule, t, div) {
                out.events.push(Event {
                    t,
                    market: m.symbol.clone(),
                    kind,
                    div_bps: div,
                    threshold_bps: rule.threshold_bps,
                    consecutive: rule.consecutive,
                });
            }
            out.reads.push(Read {
                t,
                market: m.symbol.clone(),
                mark: m.mark,
                spot: m.spot,
                reference,
                div_bps: div,
                range_low: range.map(|r| r.low),
                range_high: range.map(|r| r.high),
                beyond_bps: beyond,
            });
            let (reference_kind, reference_id, no_reference) = match &w.reference {
                LiveRef::Pool { pool, .. } => ("pool", Some(pool.clone()), None),
                LiveRef::Coin { coin_id } => ("coin", Some(coin_id.clone()), None),
                LiveRef::None { why } => ("none", None, Some(*why)),
            };
            out.rows.push(MarketRow {
                symbol: m.symbol.clone(),
                tier: w.tier,
                reference_kind,
                reference_id,
                no_reference,
                mark: m.mark,
                mark_slot: m.mark_slot,
                mark_age_s: (read_slot >= m.mark_slot && m.mark_slot > 0)
                    .then(|| (read_slot - m.mark_slot) as f64 * SLOT_S),
                spot: m.spot,
                basis_bps: m.spot.and_then(|s| divergence_bps(m.mark, s)),
                reference,
                div_bps: div,
                range,
                beyond_range_bps: beyond,
                flagged: state.flagged,
                flagged_since: state.since,
                over: state.over,
                spark: Vec::new(),
            });
        }
        sort_rows(&mut out.rows);
        out
    }
}

/// Flagged first, then widest divergence, then markets without one, by symbol.
pub fn sort_rows(rows: &mut [MarketRow]) {
    rows.sort_by(|a, b| {
        b.flagged
            .cmp(&a.flagged)
            .then_with(|| {
                let (x, y) = (a.div_bps.map(f64::abs), b.div_bps.map(f64::abs));
                match (x, y) {
                    (Some(x), Some(y)) => y.total_cmp(&x),
                    (Some(_), None) => std::cmp::Ordering::Less,
                    (None, Some(_)) => std::cmp::Ordering::Greater,
                    (None, None) => std::cmp::Ordering::Equal,
                }
            })
            .then_with(|| a.symbol.cmp(&b.symbol))
    });
}

pub struct Config {
    pub listen: SocketAddr,
    pub db: PathBuf,
    pub markets: PathBuf,
    pub interval: Duration,
    pub rule: FlagRule,
}

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Read chain and CoinGecko every `interval` on a thread, serve the API on `listen`.
pub fn run(cfg: Config) -> Result<()> {
    let markets: Vec<MarketEntry> = serde_json::from_str(
        &std::fs::read_to_string(&cfg.markets)
            .with_context(|| format!("read {}", cfg.markets.display()))?,
    )?;
    let store = Store::open(&cfg.db)?;
    let monitor = Monitor::new(cfg.rule, markets, store.open_flags()?);
    let access = Access::from_env();
    eprintln!(
        "plq monitor: {} markets in {}, CoinGecko via the {}, threshold {} bps for {} reads, every {}s",
        monitor.markets.len(),
        cfg.markets.display(),
        access.label(),
        cfg.rule.threshold_bps,
        cfg.rule.consecutive,
        cfg.interval.as_secs()
    );
    let state = server::AppState {
        snapshot: Arc::new(RwLock::new(None)),
        store: Arc::new(Mutex::new(store)),
        stream: broadcast::channel(64).0,
    };
    let poller = Poller {
        monitor,
        rpc: Rpc::from_env(),
        live: refs::Live::new(access)?,
        state: state.clone(),
        interval: cfg.interval,
    };
    std::thread::Builder::new()
        .name("poller".into())
        .spawn(move || poller.run())?;
    tokio::runtime::Runtime::new()?.block_on(server::serve(cfg.listen, state))
}

struct Poller {
    monitor: Monitor,
    rpc: Rpc,
    live: refs::Live,
    state: server::AppState,
    interval: Duration,
}

impl Poller {
    fn run(mut self) {
        loop {
            let started = Instant::now();
            if let Err(e) = self.cycle() {
                eprintln!("read failed: {e:#}");
            }
            if let Some(rest) = self.interval.checked_sub(started.elapsed()) {
                sleep(rest);
            }
        }
    }

    fn cycle(&mut self) -> Result<()> {
        let started = Instant::now();
        let (slot, marks) = chain::fetch(&self.rpc)?;
        let t = now();
        let (pools, coins) = self.monitor.wanted(&marks);
        let mut prices = Prices::default();
        let mut cg_error = None;
        let mut note = |e: anyhow::Error| cg_error = Some(format!("{e:#}"));
        match self.live.pool_prices(&pools) {
            Ok(p) => prices.pools = p,
            Err(e) => note(e),
        }
        match self.live.coin_prices(&coins) {
            Ok(p) => prices.coins = p,
            Err(e) => note(e),
        }
        let (budget, min_bps) = self.live.minute_budget();
        for (pool, token) in self
            .monitor
            .minute_candidates(&marks, &prices, budget, min_bps)
        {
            match self.live.last_minute(&pool, token, t) {
                Ok(Some(m)) => {
                    prices.minutes.insert(pool, m);
                }
                Ok(None) => {}
                Err(e) => {
                    note(e);
                    break;
                }
            }
        }
        let step = self.monitor.step(t, slot, &marks, &prices);
        let mut rows = step.rows;
        {
            let mut store = self
                .state
                .store
                .lock()
                .map_err(|_| anyhow::anyhow!("store lock poisoned"))?;
            store.put_reads(&step.reads)?;
            for e in &step.events {
                store.put_event(e)?;
            }
            store.prune(t)?;
            let mut sparks = store.sparks(t - store::READS_KEPT_S, SPARK_BUCKET_S)?;
            for r in &mut rows {
                r.spark = sparks.remove(&r.symbol).unwrap_or_default();
            }
        }
        let flagged = rows.iter().filter(|r| r.flagged).count();
        let referenced = rows.iter().filter(|r| r.div_bps.is_some()).count();
        let snapshot = Snapshot {
            updated_at: t,
            read_slot: slot,
            interval_s: self.interval.as_secs(),
            rule: self.monitor.rule(),
            coingecko_api: self.live.access().label(),
            attribution: ATTRIBUTION,
            coingecko_error: cg_error.clone(),
            markets: rows,
        };
        self.state.publish(&snapshot, &step.events)?;
        for e in &step.events {
            eprintln!(
                "flag {:?} {} at {} ({:.0} bps)",
                e.kind,
                e.market,
                e.t,
                e.div_bps.unwrap_or(f64::NAN)
            );
        }
        eprintln!(
            "read slot {slot}: {} markets, {referenced} with a reference, {} minute ranges, {flagged} flagged, {:.1}s{}",
            snapshot.markets.len(),
            prices.minutes.len(),
            started.elapsed().as_secs_f64(),
            cg_error
                .map(|e| format!(", CoinGecko: {e}"))
                .unwrap_or_default()
        );
        Ok(())
    }
}
