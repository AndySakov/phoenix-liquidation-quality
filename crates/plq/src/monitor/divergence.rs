//! Mark against reference, and the rule that turns a run of divergent reads into a flag.

use serde::{Deserialize, Serialize};

/// `mark` against `reference` in basis points, signed: positive when the mark sits above.
/// `None` unless both are positive and finite.
pub fn divergence_bps(mark: f64, reference: f64) -> Option<f64> {
    (mark.is_finite() && reference.is_finite() && mark > 0.0 && reference > 0.0)
        .then(|| (mark / reference - 1.0) * 10_000.0)
}

/// How far `mark` sits outside the minute's `[low, high]`, in basis points of the edge it
/// passed: positive above the high, negative below the low, zero inside.
pub fn beyond_range_bps(mark: f64, low: f64, high: f64) -> Option<f64> {
    if !(low > 0.0 && high >= low && mark > 0.0) {
        return None;
    }
    Some(if mark > high {
        (mark / high - 1.0) * 10_000.0
    } else if mark < low {
        (mark / low - 1.0) * 10_000.0
    } else {
        0.0
    })
}

/// A market is flagged once `consecutive` reads in a row diverge by at least `threshold_bps`
/// either way, and cleared once `consecutive` reads in a row are back under it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FlagRule {
    pub threshold_bps: f64,
    pub consecutive: u32,
}

/// The defaults come from the committed fills (24 Nov to 12 Dec): over 834 tier A fills,
/// Phoenix mark sat a median 22 bps from its pool's typical minute price, p99 261 bps, and
/// SOL never more than 274 bps, through the 4 Dec crash included. Only ANSEM on 24 Nov
/// passed 500 bps: 1,343 to 1,797 bps in the four fills between 09:03 and 09:06 UTC.
/// Three reads (about 90 s at the default interval) keep one bad print from flagging.
impl Default for FlagRule {
    fn default() -> Self {
        Self {
            threshold_bps: 500.0,
            consecutive: 3,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EventKind {
    Start,
    End,
}

/// Per-market progress through [`FlagRule`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct FlagState {
    pub flagged: bool,
    /// Unix seconds of the read that started the current flag.
    pub since: Option<i64>,
    /// Reads in a row at or past the threshold.
    pub over: u32,
    /// Reads in a row under it.
    pub under: u32,
}

impl FlagState {
    pub fn flagged_since(t: i64) -> Self {
        Self {
            flagged: true,
            since: Some(t),
            over: 0,
            under: 0,
        }
    }

    /// Feed one read. `None` (no reference this read) leaves the runs as they are: a gap in
    /// CoinGecko's data neither starts nor ends a flag. Returns the event the read caused.
    pub fn observe(&mut self, rule: &FlagRule, t: i64, div_bps: Option<f64>) -> Option<EventKind> {
        let d = div_bps?;
        if d.abs() >= rule.threshold_bps {
            self.over = self.over.saturating_add(1);
            self.under = 0;
            if !self.flagged && self.over >= rule.consecutive {
                self.flagged = true;
                self.since = Some(t);
                return Some(EventKind::Start);
            }
        } else {
            self.under = self.under.saturating_add(1);
            self.over = 0;
            if self.flagged && self.under >= rule.consecutive {
                self.flagged = false;
                self.since = None;
                return Some(EventKind::End);
            }
        }
        None
    }
}
