//! Decides which usage readings become `usage_samples` rows. Pure: no I/O.

use hmux_core::usage::{Usage, UsageSource, SAME_WINDOW_SECS};

/// One heartbeat sample per this long while hmux runs, so "open and idle"
/// differs from "closed".
pub const HEARTBEAT_MS: u64 = 600_000;

/// One stored row.
#[derive(Debug, Clone, PartialEq)]
pub struct Sample {
    pub t_ms: u64,
    pub five_hour_pct: Option<f64>,
    pub seven_day_pct: Option<f64>,
    pub five_hour_resets_at: Option<u64>,
    pub seven_day_resets_at: Option<u64>,
    pub source: UsageSource,
}

pub struct Recorder {
    last: Option<Sample>,
    /// Highest seven-day reset time seen (a lagging old week is below it).
    high_water: Option<u64>,
}

fn round1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

fn same_reset(a: Option<u64>, b: Option<u64>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => a.abs_diff(b) <= SAME_WINDOW_SECS,
        _ => false,
    }
}

impl Recorder {
    pub fn new(last: Option<Sample>) -> Recorder {
        let high_water = last.as_ref().and_then(|s| s.seven_day_resets_at);
        Recorder { last, high_water }
    }

    /// The sample to store for reading `u` taken at `t_ms`, if any.
    pub fn consider(&mut self, u: &Usage, t_ms: u64) -> Option<Sample> {
        if self.last.as_ref().is_some_and(|l| t_ms < l.t_ms) {
            return None;
        }
        let now_s = t_ms / 1000;
        // A reading from an older week (lagging statusline) must not be recorded.
        let raw_seven_reset = u.seven_day.as_ref().and_then(|w| w.resets_at);
        if let (Some(r), Some(hw)) = (raw_seven_reset, self.high_water) {
            if r + SAME_WINDOW_SECS < hw {
                return None;
            }
        }
        // An expired window (merge can carry one over) holds no reading.
        let five = u.five_hour.as_ref().map(|w| match w.resets_at {
            Some(r) if r <= now_s => (0.0, None),
            r => (w.pct, r),
        });
        let seven = u.seven_day.as_ref().and_then(|w| match w.resets_at {
            Some(r) if r <= now_s => None,
            r => Some((w.pct, r)),
        });
        let sample = Sample {
            t_ms,
            five_hour_pct: five.map(|f| round1(f.0)),
            five_hour_resets_at: five.and_then(|f| f.1),
            seven_day_pct: seven.map(|s| round1(s.0)),
            seven_day_resets_at: seven.and_then(|s| s.1),
            source: u.source,
        };
        let due = match &self.last {
            None => true,
            Some(l) => {
                l.five_hour_pct != sample.five_hour_pct
                    || l.seven_day_pct != sample.seven_day_pct
                    || !same_reset(l.five_hour_resets_at, sample.five_hour_resets_at)
                    || !same_reset(l.seven_day_resets_at, sample.seven_day_resets_at)
                    || t_ms - l.t_ms >= HEARTBEAT_MS
            }
        };
        if !due {
            return None;
        }
        if let Some(r) = sample.seven_day_resets_at {
            self.high_water = Some(self.high_water.map_or(r, |h| h.max(r)));
        }
        self.last = Some(sample.clone());
        Some(sample)
    }
}

#[cfg(test)]
mod tests {
    use hmux_core::usage::UsageWindow;

    use super::*;

    const T0: u64 = 1_000_000_000_000;
    const FAR: u64 = 4_000_000_000;

    fn win(w: Option<(f64, Option<u64>)>) -> Option<UsageWindow> {
        w.map(|(pct, resets_at)| UsageWindow {
            poll_only: false,
            pct,
            resets_at,
        })
    }

    fn usage(five: Option<(f64, Option<u64>)>, seven: Option<(f64, Option<u64>)>) -> Usage {
        Usage {
            five_hour: win(five),
            seven_day: win(seven),
            observed_ms: T0,
            source: UsageSource::Statusline,
            no_session: false,
        }
    }

    fn simple(pct: f64) -> Usage {
        usage(Some((10.0, Some(FAR))), Some((pct, Some(FAR))))
    }

    #[test]
    fn first_reading_is_recorded() {
        let mut r = Recorder::new(None);
        let s = r.consider(&simple(62.0), T0).unwrap();
        assert_eq!(s.seven_day_pct, Some(62.0));
        assert_eq!(s.five_hour_pct, Some(10.0));
        assert_eq!(s.t_ms, T0);
    }

    #[test]
    fn unchanged_reading_inside_heartbeat_is_skipped() {
        let mut r = Recorder::new(None);
        r.consider(&simple(62.0), T0).unwrap();
        assert!(r.consider(&simple(62.0), T0 + 60_000).is_none());
    }

    #[test]
    fn unchanged_reading_after_heartbeat_is_recorded() {
        let mut r = Recorder::new(None);
        r.consider(&simple(62.0), T0).unwrap();
        assert!(r.consider(&simple(62.0), T0 + HEARTBEAT_MS).is_some());
    }

    #[test]
    fn pct_change_of_a_tenth_is_recorded_but_noise_below_is_not() {
        let mut r = Recorder::new(None);
        r.consider(&simple(62.0), T0).unwrap();
        assert!(r.consider(&simple(62.04), T0 + 1000).is_none());
        assert!(r.consider(&simple(62.1), T0 + 2000).is_some());
    }

    #[test]
    fn reset_time_change_beyond_tolerance_is_recorded() {
        let mut r = Recorder::new(None);
        r.consider(&usage(None, Some((50.0, Some(FAR)))), T0)
            .unwrap();
        assert!(r
            .consider(&usage(None, Some((50.0, Some(FAR + 59)))), T0 + 1000)
            .is_none());
        assert!(r
            .consider(&usage(None, Some((50.0, Some(FAR + 61)))), T0 + 2000)
            .is_some());
    }

    #[test]
    fn expired_window_is_stored_without_pct() {
        let past = T0 / 1000 - 10;
        let mut r = Recorder::new(None);
        let s = r
            .consider(
                &usage(Some((40.0, Some(past))), Some((80.0, Some(past)))),
                T0,
            )
            .unwrap();
        assert_eq!(s.seven_day_pct, None);
        assert_eq!(s.seven_day_resets_at, None);
        assert_eq!(s.five_hour_pct, Some(0.0));
        assert_eq!(s.five_hour_resets_at, None);
    }

    #[test]
    fn lagging_old_window_is_not_recorded() {
        let week = 7 * 86_400;
        let mut r = Recorder::new(None);
        r.consider(&usage(None, Some((5.0, Some(FAR)))), T0)
            .unwrap();
        // The old week's statusline arrives late: high pct, old reset.
        assert!(r
            .consider(&usage(None, Some((95.0, Some(FAR - week)))), T0 + 1000)
            .is_none());
        // The real week still records normally.
        let s = r
            .consider(&usage(None, Some((6.0, Some(FAR)))), T0 + 2000)
            .unwrap();
        assert_eq!(s.seven_day_pct, Some(6.0));
    }

    #[test]
    fn older_than_last_sample_is_ignored() {
        let mut r = Recorder::new(None);
        r.consider(&simple(62.0), T0).unwrap();
        assert!(r.consider(&simple(70.0), T0 - 1).is_none());
    }
}
