//! Cadence learning.
//!
//! For each (user, person) we track inter-contact gaps and compute a
//! learned median as the "healthy cadence". The gap classifier decides
//! whether the current gap warrants a nudge. See ADR 0013.
//!
//! Invariants:
//!
//!   * Cadence is **not** user-settable; it's always learned.
//!   * Minimum healthy cadence is 7 days to avoid nagging intense
//!     relationships that happened to go quiet for a week.
//!   * Window is the last [`WINDOW_INTERACTIONS`] = 12 gaps — stable
//!     enough for a median, short enough to track rhythm changes.
//!   * The `gap_ratio > 1.5` threshold in [`GapClass::classify`] is the
//!     pinned "healthy-cadence growth" factor from ADR 0013.

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Number of trailing inter-contact gaps used for cadence estimation.
pub const WINDOW_INTERACTIONS: usize = 12;

/// Minimum healthy cadence in days. Clamps the median up so a one-week
/// quiet patch isn't treated as a cadence violation.
pub const MIN_CADENCE_DAYS: f32 = 7.0;

/// Threshold: when `current_gap / median_gap > 1.5`, the scheduler treats
/// it as "past healthy". Pinned by ADR 0013.
pub const GAP_RATIO_THRESHOLD: f32 = 1.5;

/// Errors that can come from cadence estimation. Used mainly by the
/// scheduler so it can distinguish "no data" from "bad data".
#[derive(Debug, Error, PartialEq, Eq)]
pub enum CadenceError {
    #[error("cadence: no interactions recorded")]
    NoData,
    #[error("cadence: at least one gap present but all zero — suspect clock")]
    DegenerateGaps,
}

/// Learned cadence snapshot for one (user, person) pair.
///
/// `median_gap_days` is the estimator; `last_gap_days` is the current
/// gap since the most recent interaction. The scheduler uses both.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Cadence {
    pub median_gap_days: f32,
    pub last_gap_days: f32,
    pub samples: usize,
}

impl Cadence {
    /// Learn cadence from a chronological list of contact timestamps
    /// (unix seconds). Uses the trailing [`WINDOW_INTERACTIONS`] gaps.
    ///
    /// `now_unix` is the observation time — supplied rather than read
    /// from `SystemTime::now` so tests are deterministic.
    pub fn from_contacts_unix(contacts: &[i64], now_unix: i64) -> Result<Self, CadenceError> {
        if contacts.is_empty() {
            return Err(CadenceError::NoData);
        }
        let gaps = gaps_days(contacts);
        if gaps.iter().all(|g| *g == 0.0) && !gaps.is_empty() {
            return Err(CadenceError::DegenerateGaps);
        }
        let window = &gaps[gaps.len().saturating_sub(WINDOW_INTERACTIONS)..];
        let median = median(window).max(MIN_CADENCE_DAYS);
        let last_contact = *contacts.last().expect("checked non-empty above");
        let last_gap = ((now_unix - last_contact) as f32 / 86_400.0).max(0.0);
        Ok(Cadence {
            median_gap_days: median,
            last_gap_days: last_gap,
            samples: gaps.len(),
        })
    }

    /// `current_gap / median_gap`. Saturates at some large value to
    /// avoid infinities when `median == 0` (can't happen with the
    /// MIN_CADENCE_DAYS floor, but defensive).
    #[must_use]
    pub fn gap_ratio(&self) -> f32 {
        if self.median_gap_days <= 0.0 {
            return f32::INFINITY;
        }
        self.last_gap_days / self.median_gap_days
    }
}

/// Classification of the current gap. The scheduler uses this to decide
/// whether to emit a nudge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GapClass {
    /// Current gap is within or below healthy cadence — no nudge needed.
    Healthy,
    /// Current gap has grown past healthy — nudge-eligible.
    PastHealthy,
    /// Current gap is absurdly past — a weak nudge at most, since the
    /// relationship may genuinely have changed. Distinguishing lets the
    /// UI pick gentler copy for long quiet patches.
    LongQuiet,
}

impl GapClass {
    /// Classify under ADR 0013's threshold. `last_gap_days` is also
    /// required to enforce the 7-day floor: "ratio > 1.5" alone would
    /// nudge about any tightly-cadenced relationship that's ratio'd up
    /// after just a few days.
    #[must_use]
    pub fn classify(c: &Cadence) -> Self {
        if c.last_gap_days < MIN_CADENCE_DAYS {
            return Self::Healthy;
        }
        let r = c.gap_ratio();
        if r < GAP_RATIO_THRESHOLD {
            Self::Healthy
        } else if r < 4.0 {
            Self::PastHealthy
        } else {
            Self::LongQuiet
        }
    }
}

/// Gaps in days from a chronological contact-time list.
fn gaps_days(contacts: &[i64]) -> Vec<f32> {
    contacts
        .windows(2)
        .map(|w| (w[1] - w[0]) as f32 / 86_400.0)
        .collect()
}

fn median(xs: &[f32]) -> f32 {
    if xs.is_empty() {
        return 0.0;
    }
    let mut sorted = xs.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = sorted.len();
    if n % 2 == 1 {
        sorted[n / 2]
    } else {
        0.5 * (sorted[n / 2 - 1] + sorted[n / 2])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 86_400;

    #[test]
    fn empty_contacts_is_no_data() {
        let err = Cadence::from_contacts_unix(&[], 0).unwrap_err();
        assert_eq!(err, CadenceError::NoData);
    }

    #[test]
    fn median_of_regular_7_day_gaps() {
        let contacts: Vec<i64> = (0..5).map(|i| i * 7 * DAY).collect();
        let c = Cadence::from_contacts_unix(&contacts, 5 * 7 * DAY).unwrap();
        assert!((c.median_gap_days - 7.0).abs() < 1e-6);
        assert!((c.last_gap_days - 7.0).abs() < 1e-6);
        assert_eq!(c.samples, 4);
    }

    #[test]
    fn median_floor_clamps_tight_cadence_to_seven() {
        // Contacts every day — median = 1 day, but we clamp to 7.
        let contacts: Vec<i64> = (0..10).map(|i| i * DAY).collect();
        let c = Cadence::from_contacts_unix(&contacts, 10 * DAY).unwrap();
        assert!((c.median_gap_days - MIN_CADENCE_DAYS).abs() < 1e-6);
    }

    #[test]
    fn gap_ratio_passthrough() {
        let c = Cadence {
            median_gap_days: 7.0,
            last_gap_days: 21.0,
            samples: 5,
        };
        assert!((c.gap_ratio() - 3.0).abs() < 1e-6);
    }

    #[test]
    fn classify_healthy_below_threshold() {
        let c = Cadence {
            median_gap_days: 10.0,
            last_gap_days: 12.0,
            samples: 10,
        };
        assert_eq!(GapClass::classify(&c), GapClass::Healthy);
    }

    #[test]
    fn classify_healthy_when_below_min_cadence_floor() {
        // Gap ratio is huge (60x) but last_gap is only 6 days → still healthy.
        let c = Cadence {
            median_gap_days: 0.1,
            last_gap_days: 6.0,
            samples: 10,
        };
        assert_eq!(GapClass::classify(&c), GapClass::Healthy);
    }

    #[test]
    fn classify_past_healthy() {
        let c = Cadence {
            median_gap_days: 10.0,
            last_gap_days: 20.0, // ratio 2.0
            samples: 10,
        };
        assert_eq!(GapClass::classify(&c), GapClass::PastHealthy);
    }

    #[test]
    fn classify_long_quiet_at_4x() {
        let c = Cadence {
            median_gap_days: 7.0,
            last_gap_days: 30.0, // ratio ~4.3
            samples: 10,
        };
        assert_eq!(GapClass::classify(&c), GapClass::LongQuiet);
    }

    #[test]
    fn window_limits_samples() {
        // 20 contacts but window caps at WINDOW_INTERACTIONS.
        let contacts: Vec<i64> = (0..21).map(|i| i * 7 * DAY).collect();
        let c = Cadence::from_contacts_unix(&contacts, 21 * 7 * DAY).unwrap();
        // Samples reflect total gaps (20), but median is over the last
        // WINDOW_INTERACTIONS gaps only. With a constant 7-day cadence,
        // median is still 7.
        assert_eq!(c.samples, 20);
        assert!((c.median_gap_days - 7.0).abs() < 1e-6);
    }
}
