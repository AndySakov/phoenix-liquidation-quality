//! The monitor's history in one SQLite file: every read for 24 hours, flag events for 7 days.

use std::{collections::HashMap, path::Path};

use anyhow::{Context, Result};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};

use super::divergence::EventKind;

pub const READS_KEPT_S: i64 = 24 * 3600;
pub const EVENTS_KEPT_S: i64 = 7 * 24 * 3600;

/// One market at one read.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Read {
    pub t: i64,
    pub market: String,
    pub mark: f64,
    pub spot: Option<f64>,
    pub reference: Option<f64>,
    pub div_bps: Option<f64>,
    pub range_low: Option<f64>,
    pub range_high: Option<f64>,
    pub beyond_bps: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub t: i64,
    pub market: String,
    pub kind: EventKind,
    /// Divergence at the read that caused the event.
    pub div_bps: Option<f64>,
    pub threshold_bps: f64,
    pub consecutive: u32,
}

pub struct Store {
    db: Connection,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        let db = Connection::open(path).with_context(|| format!("open {}", path.display()))?;
        Self::init(db)
    }

    pub fn in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(db: Connection) -> Result<Self> {
        db.execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE IF NOT EXISTS reads (
               t INTEGER NOT NULL, market TEXT NOT NULL, mark REAL NOT NULL, spot REAL,
               reference REAL, div_bps REAL, range_low REAL, range_high REAL, beyond_bps REAL,
               PRIMARY KEY (market, t)) WITHOUT ROWID;
             CREATE INDEX IF NOT EXISTS reads_t ON reads (t);
             CREATE TABLE IF NOT EXISTS events (
               t INTEGER NOT NULL, market TEXT NOT NULL, kind TEXT NOT NULL, div_bps REAL,
               threshold_bps REAL NOT NULL, consecutive INTEGER NOT NULL,
               PRIMARY KEY (market, t, kind));",
        )?;
        Ok(Self { db })
    }

    /// Insert or replace each read: writing the same read twice keeps one row.
    pub fn put_reads(&mut self, reads: &[Read]) -> Result<()> {
        let tx = self.db.transaction()?;
        {
            let mut st = tx.prepare_cached(
                "INSERT OR REPLACE INTO reads
                 (t, market, mark, spot, reference, div_bps, range_low, range_high, beyond_bps)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            )?;
            for r in reads {
                st.execute(params![
                    r.t,
                    r.market,
                    r.mark,
                    r.spot,
                    r.reference,
                    r.div_bps,
                    r.range_low,
                    r.range_high,
                    r.beyond_bps
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn put_event(&mut self, e: &Event) -> Result<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO events (t, market, kind, div_bps, threshold_bps, consecutive)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                e.t,
                e.market,
                kind_str(e.kind),
                e.div_bps,
                e.threshold_bps,
                e.consecutive
            ],
        )?;
        Ok(())
    }

    pub fn prune(&mut self, now: i64) -> Result<()> {
        self.db
            .execute("DELETE FROM reads WHERE t < ?1", [now - READS_KEPT_S])?;
        self.db
            .execute("DELETE FROM events WHERE t < ?1", [now - EVENTS_KEPT_S])?;
        Ok(())
    }

    /// `market`'s reads since `since`, oldest first.
    pub fn history(&self, market: &str, since: i64) -> Result<Vec<Read>> {
        let mut st = self.db.prepare_cached(
            "SELECT t, market, mark, spot, reference, div_bps, range_low, range_high, beyond_bps
             FROM reads WHERE market = ?1 AND t >= ?2 ORDER BY t",
        )?;
        let rows = st.query_map(params![market, since], |r| {
            Ok(Read {
                t: r.get(0)?,
                market: r.get(1)?,
                mark: r.get(2)?,
                spot: r.get(3)?,
                reference: r.get(4)?,
                div_bps: r.get(5)?,
                range_low: r.get(6)?,
                range_high: r.get(7)?,
                beyond_bps: r.get(8)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Events since `since`, newest first, for one market or all.
    pub fn events(&self, since: i64, market: Option<&str>) -> Result<Vec<Event>> {
        let mut st = self.db.prepare_cached(
            "SELECT t, market, kind, div_bps, threshold_bps, consecutive FROM events
             WHERE t >= ?1 AND (?2 IS NULL OR market = ?2) ORDER BY t DESC, market",
        )?;
        let rows = st.query_map(params![since, market], |r| {
            let kind: String = r.get(2)?;
            Ok(Event {
                t: r.get(0)?,
                market: r.get(1)?,
                kind: if kind == "start" {
                    EventKind::Start
                } else {
                    EventKind::End
                },
                div_bps: r.get(3)?,
                threshold_bps: r.get(4)?,
                consecutive: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Markets whose latest event is a start, with its time: flags open when the monitor
    /// stopped, so a restart keeps them.
    pub fn open_flags(&self) -> Result<HashMap<String, i64>> {
        let mut st = self.db.prepare(
            "SELECT market, t, kind FROM events e WHERE t = (
               SELECT MAX(t) FROM events WHERE market = e.market)",
        )?;
        let rows = st.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        let mut out = HashMap::new();
        for row in rows {
            let (m, t, kind) = row?;
            if kind == "start" {
                out.insert(m, t);
            } else {
                out.remove(&m);
            }
        }
        Ok(out)
    }

    /// Per market, the widest divergence in each `bucket_s` window since `since`, oldest
    /// first: enough for a sparkline without sending every read.
    pub fn sparks(&self, since: i64, bucket_s: i64) -> Result<HashMap<String, Vec<(i64, f64)>>> {
        let mut st = self.db.prepare_cached(
            "SELECT market, t / ?2 AS b, MIN(div_bps), MAX(div_bps) FROM reads
             WHERE t >= ?1 AND div_bps IS NOT NULL GROUP BY market, b ORDER BY market, b",
        )?;
        let rows = st.query_map(params![since, bucket_s], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, f64>(2)?,
                r.get::<_, f64>(3)?,
            ))
        })?;
        let mut out: HashMap<String, Vec<(i64, f64)>> = HashMap::new();
        for row in rows {
            let (m, b, lo, hi) = row?;
            let v = if hi.abs() >= lo.abs() { hi } else { lo };
            out.entry(m).or_default().push((b * bucket_s, v));
        }
        Ok(out)
    }
}

fn kind_str(k: EventKind) -> &'static str {
    match k {
        EventKind::Start => "start",
        EventKind::End => "end",
    }
}
