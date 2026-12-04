//! Weeks, burn per local day and the weekly projection, from stored samples.
//! Pure: the UI passes local-midnight boundaries, so there is no timezone
//! logic here.

use hmux_core::usage::SAME_WINDOW_SECS;
use serde::Serialize;

use super::recorder::Sample;

const DAY_MS: u64 = 86_400_000;
const WEEK_MS: u64 = 7 * DAY_MS;
/// Projection needs this much of the week elapsed ...
const MIN_ELAPSED_MS: u64 = 6 * 3_600_000;
/// ... and this many samples.
const MIN_SAMPLES: usize = 3;

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PointDto {
    pub t_ms: u64,
    pub pct: f64,
}

/// One local day inside a week (clipped to the week). `burn: None` = no data.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DayBurnDto {
    pub start_ms: i64,
    pub end_ms: i64,
    pub burn: Option<f64>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WeekDto {
    pub start_ms: u64,
    pub end_ms: u64,
    pub points: Vec<PointDto>,
    pub days: Vec<DayBurnDto>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum VerdictDto {
    NotEnoughData,
    #[serde(rename_all = "camelCase")]
    OnPace {
        projected_pct: f64,
        resets_at_ms: u64,
    },
    #[serde(rename_all = "camelCase")]
    HitsLimit {
        at_ms: u64,
        resets_at_ms: u64,
    },
    #[serde(rename_all = "camelCase")]
    Reached {
        resets_at_ms: u64,
    },
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UsageHistoryDto {
    pub now_ms: u64,
    pub recording: bool,
    pub recording_since_ms: Option<u64>,
    pub this_week: Option<WeekDto>,
    pub last_week: Option<WeekDto>,
    pub verdict: VerdictDto,
    pub five_hour_pct: Option<f64>,
}

impl UsageHistoryDto {
    /// Nothing recorded (history off, or no samples).
    pub fn empty(now_ms: u64, recording: bool) -> UsageHistoryDto {
        UsageHistoryDto {
            now_ms,
            recording,
            recording_since_ms: None,
            this_week: None,
            last_week: None,
            verdict: VerdictDto::NotEnoughData,
            five_hour_pct: None,
        }
    }
}

struct Week {
    reset_s: u64,
    start_ms: u64,
    end_ms: u64,
    /// (t_ms, pct), in sample order.
    pts: Vec<(u64, f64)>,
}

/// Group the seven-day readings into weeks by (first seen) reset time.
fn group_weeks(samples: &[Sample]) -> Vec<Week> {
    let mut weeks: Vec<Week> = Vec::new();
    let mut known: Option<u64> = None; // last known reset (seconds)
    for s in samples {
        let Some(pct) = s.seven_day_pct else { continue };
        let reset = match s.seven_day_resets_at {
            Some(r) => Some(r),
            // No reset time: the last known week, only while it has not passed.
            None => known.filter(|r| r * 1000 > s.t_ms),
        };
        let Some(reset) = reset else { continue };
        if s.seven_day_resets_at.is_some() {
            known = Some(reset);
        }
        match weeks
            .iter_mut()
            .find(|w| w.reset_s.abs_diff(reset) <= SAME_WINDOW_SECS)
        {
            Some(w) => w.pts.push((s.t_ms, pct)),
            None => weeks.push(Week {
                reset_s: reset,
                start_ms: (reset * 1000).saturating_sub(WEEK_MS),
                end_ms: reset * 1000,
                pts: vec![(s.t_ms, pct)],
            }),
        }
    }
    weeks.sort_by_key(|w| w.reset_s);
    // An early reset: the previous week ends where the new one starts.
    for i in 1..weeks.len() {
        let start = weeks[i].start_ms;
        if weeks[i - 1].end_ms > start {
            weeks[i - 1].end_ms = start;
        }
    }
    weeks
}

fn week_dto(w: &Week, first_ever_ms: Option<u64>, bounds: &[i64]) -> WeekDto {
    let points: Vec<PointDto> = w
        .pts
        .iter()
        .map(|&(t_ms, pct)| PointDto { t_ms, pct })
        .collect();
    // Day buckets: consecutive local-midnight boundaries clipped to the week.
    let (ws, we) = (w.start_ms as i64, w.end_ms as i64);
    let mut days: Vec<DayBurnDto> = Vec::new();
    let mut edges: Vec<i64> = vec![ws];
    edges.extend(bounds.iter().copied().filter(|&b| b > ws && b < we));
    edges.push(we);
    for pair in edges.windows(2) {
        if pair[1] > pair[0] {
            days.push(DayBurnDto {
                start_ms: pair[0],
                end_ms: pair[1],
                burn: None,
            });
        }
    }
    let (first_t, last_t) = (w.pts[0].0 as i64, w.pts[w.pts.len() - 1].0 as i64);
    let first_ever = first_ever_ms == Some(w.pts[0].0);
    // Covered span: from week start (usage while closed counts) unless this
    // is the first sample ever (earlier days are unknown).
    let span_start = if first_ever { first_t } else { ws };
    let mut sums = vec![0.0f64; days.len()];
    let mut prev = if first_ever { w.pts[0].1 } else { 0.0 };
    for &(t, pct) in &w.pts {
        let inc = (pct - prev).max(0.0);
        prev = pct;
        if inc > 0.0 && !days.is_empty() {
            let t = t as i64;
            let i = days
                .iter()
                .position(|d| t >= d.start_ms && t < d.end_ms)
                .unwrap_or(days.len() - 1);
            sums[i] += inc;
        }
    }
    for (d, sum) in days.iter_mut().zip(sums) {
        if d.start_ms <= last_t && d.end_ms > span_start {
            d.burn = Some((sum * 10.0).round() / 10.0);
        }
    }
    WeekDto {
        start_ms: w.start_ms,
        end_ms: w.end_ms,
        points,
        days,
    }
}

fn verdict(w: &Week) -> VerdictDto {
    let Some(&(latest_t, pct)) = w.pts.last() else {
        return VerdictDto::NotEnoughData;
    };
    let elapsed = latest_t.saturating_sub(w.start_ms);
    if w.pts.len() < MIN_SAMPLES || elapsed < MIN_ELAPSED_MS {
        return VerdictDto::NotEnoughData;
    }
    if pct >= 100.0 {
        return VerdictDto::Reached {
            resets_at_ms: w.end_ms,
        };
    }
    let rate = pct / elapsed as f64; // percent per ms, average over the week so far
    let remaining = w.end_ms.saturating_sub(latest_t) as f64;
    let projected = pct + rate * remaining;
    if projected >= 100.0 {
        let at = latest_t + ((100.0 - pct) / rate) as u64;
        VerdictDto::HitsLimit {
            at_ms: at,
            resets_at_ms: w.end_ms,
        }
    } else {
        VerdictDto::OnPace {
            projected_pct: (projected * 10.0).round() / 10.0,
            resets_at_ms: w.end_ms,
        }
    }
}

/// Build the view model. `samples` oldest first; `day_bounds_ms` ascending
/// local midnights; `first_ever_ms` the first stored sample's time.
pub fn build(
    samples: &[Sample],
    first_ever_ms: Option<u64>,
    day_bounds_ms: &[i64],
    now_ms: u64,
) -> UsageHistoryDto {
    let weeks = group_weeks(samples);
    let this_i = weeks
        .iter()
        .position(|w| w.start_ms <= now_ms && now_ms < w.end_ms);
    let last_i = match this_i {
        Some(i) => i.checked_sub(1),
        None => weeks
            .iter()
            .rposition(|w| w.end_ms <= now_ms)
            .filter(|&i| weeks[i].end_ms + WEEK_MS > now_ms),
    };
    let dto = |i: usize| week_dto(&weeks[i], first_ever_ms, day_bounds_ms);
    let five_hour_pct = samples
        .iter()
        .rev()
        .find(|s| s.five_hour_pct.is_some())
        .and_then(|s| match (s.five_hour_pct, s.five_hour_resets_at) {
            (Some(p), Some(r)) if r * 1000 > now_ms => Some(p),
            _ => None,
        });
    UsageHistoryDto {
        now_ms,
        recording: true,
        recording_since_ms: first_ever_ms,
        this_week: this_i.map(dto),
        last_week: last_i.map(dto),
        verdict: this_i.map_or(VerdictDto::NotEnoughData, |i| verdict(&weeks[i])),
        five_hour_pct,
    }
}

#[cfg(test)]
mod tests {
    use hmux_core::usage::UsageSource;

    use super::*;

    const MID: u64 = 1_800_000_000_000 / DAY_MS * DAY_MS; // a "local midnight"
    const H: u64 = 3_600_000;
    const RESET: u64 = (MID + 7 * DAY_MS) / 1000; // week = [MID, MID + 7 d)

    fn s(t_ms: u64, pct: f64, reset_s: Option<u64>) -> Sample {
        Sample {
            t_ms,
            five_hour_pct: None,
            seven_day_pct: Some(pct),
            five_hour_resets_at: None,
            seven_day_resets_at: reset_s,
            source: UsageSource::Statusline,
        }
    }

    fn bounds() -> Vec<i64> {
        (0..=16)
            .map(|i| (MID + i * DAY_MS) as i64 - 2 * DAY_MS as i64)
            .collect()
    }

    fn burns(w: &WeekDto) -> Vec<Option<f64>> {
        w.days.iter().map(|d| d.burn).collect()
    }

    #[test]
    fn groups_samples_into_weeks_by_reset_within_tolerance() {
        let a = [
            s(MID + H, 1.0, Some(RESET)),
            s(MID + 2 * H, 2.0, Some(RESET + 59)),
        ];
        let d = build(&a, None, &bounds(), MID + 3 * H);
        assert_eq!(d.this_week.as_ref().unwrap().points.len(), 2);
        assert!(d.last_week.is_none());
        let b = [
            s(MID + H, 1.0, Some(RESET)),
            s(MID + 8 * DAY_MS, 2.0, Some(RESET + 7 * 86_400)),
        ];
        let d = build(&b, None, &bounds(), MID + 8 * DAY_MS + H);
        assert_eq!(d.this_week.unwrap().points.len(), 1);
        assert_eq!(d.last_week.unwrap().points.len(), 1);
    }

    #[test]
    fn null_reset_sample_joins_last_known_unexpired_week() {
        let a = [s(MID + H, 1.0, Some(RESET)), s(MID + 2 * H, 2.0, None)];
        let d = build(&a, None, &bounds(), MID + 3 * H);
        assert_eq!(d.this_week.unwrap().points.len(), 2);
        // After the known week passed, a null-reset sample is dropped.
        let b = [s(MID + H, 1.0, Some(RESET)), s(MID + 8 * DAY_MS, 2.0, None)];
        let d = build(&b, None, &bounds(), MID + 8 * DAY_MS + H);
        assert!(d.this_week.is_none());
    }

    #[test]
    fn early_reset_clips_previous_week() {
        // New window starts a day before the old one would have ended.
        let new_reset = RESET + 6 * 86_400;
        let a = [
            s(MID + H, 50.0, Some(RESET)),
            s(MID + 6 * DAY_MS + H, 3.0, Some(new_reset)),
        ];
        let d = build(&a, None, &bounds(), MID + 6 * DAY_MS + 2 * H);
        let (this, last) = (d.this_week.unwrap(), d.last_week.unwrap());
        assert_eq!(last.end_ms, this.start_ms);
        assert_eq!(this.start_ms, new_reset * 1000 - WEEK_MS);
    }

    #[test]
    fn this_week_contains_now_last_week_is_the_one_before() {
        let a = [
            s(MID + H, 1.0, Some(RESET)),
            s(MID + 8 * DAY_MS, 2.0, Some(RESET + 7 * 86_400)),
        ];
        let d = build(&a, None, &bounds(), MID + 3 * DAY_MS);
        assert!(d.this_week.as_ref().is_some_and(|w| w.points[0].pct == 1.0));
        assert!(d.last_week.is_none());
        let d = build(&a, None, &bounds(), MID + 9 * DAY_MS);
        assert_eq!(d.this_week.unwrap().points[0].pct, 2.0);
        assert_eq!(d.last_week.unwrap().points[0].pct, 1.0);
    }

    #[test]
    fn burn_sums_positive_increases_per_day() {
        // Week 0 starts at MID, which is day index 2 in bounds().
        let a = [
            s(MID + 10 * H, 0.0, Some(RESET)),
            s(MID + 12 * H, 10.0, Some(RESET)),
            s(MID + DAY_MS + 12 * H, 25.0, Some(RESET)),
        ];
        let d = build(&a, Some(MID), &bounds(), MID + DAY_MS + 13 * H);
        let b = burns(&d.this_week.unwrap());
        assert_eq!(&b[..2], &[Some(10.0), Some(15.0)]);
    }

    #[test]
    fn increase_across_midnight_goes_to_later_day() {
        let a = [
            s(MID + 23 * H, 10.0, Some(RESET)),
            s(MID + 26 * H, 20.0, Some(RESET)), // 02:00 next day
        ];
        let d = build(&a, Some(MID + 23 * H), &bounds(), MID + 27 * H);
        let b = burns(&d.this_week.unwrap());
        assert_eq!(b[0], Some(0.0));
        assert_eq!(b[1], Some(10.0));
    }

    #[test]
    fn reset_between_samples_starts_a_new_week_from_zero() {
        let old = RESET - 7 * 86_400;
        let a = [
            s(MID - 2 * DAY_MS, 90.0, Some(old)),
            s(MID + 3 * H, 8.0, Some(RESET)), // hmux was closed across the reset
        ];
        let d = build(&a, Some(MID - 2 * DAY_MS), &bounds(), MID + 4 * H);
        let this = d.this_week.unwrap();
        assert_eq!(this.days[0].burn, Some(8.0));
        let last = d.last_week.unwrap();
        assert!(last.days.iter().all(|x| x.burn.is_none_or(|b| b >= 0.0)));
    }

    #[test]
    fn first_ever_sample_has_no_burn_before_it() {
        let a = [
            s(MID + 2 * DAY_MS + 10 * H, 40.0, Some(RESET)),
            s(MID + 2 * DAY_MS + 12 * H, 45.0, Some(RESET)),
        ];
        let d = build(
            &a,
            Some(MID + 2 * DAY_MS + 10 * H),
            &bounds(),
            MID + 2 * DAY_MS + 13 * H,
        );
        let b = burns(&d.this_week.unwrap());
        assert_eq!(
            &b[..3],
            &[None, None, Some(5.0)],
            "own pct is the base; earlier days are no data"
        );
    }

    #[test]
    fn day_with_no_samples_and_no_spanning_gap_is_no_data() {
        let a = [
            s(MID + 2 * H, 5.0, Some(RESET)),
            s(MID + 4 * H, 9.0, Some(RESET)),
        ];
        let d = build(&a, Some(MID + 2 * H), &bounds(), MID + 3 * DAY_MS);
        let b = burns(&d.this_week.unwrap());
        assert_eq!(b[0], Some(4.0));
        assert_eq!(b[1], None);
        assert_eq!(b[6], None);
    }

    #[test]
    fn day_spanned_by_a_gap_is_zero_not_no_data() {
        let a = [
            s(MID + 2 * H, 5.0, Some(RESET)),
            s(MID + 2 * DAY_MS + 2 * H, 5.0, Some(RESET)), // nothing used for two days
        ];
        let d = build(&a, Some(MID + 2 * H), &bounds(), MID + 2 * DAY_MS + 3 * H);
        let b = burns(&d.this_week.unwrap());
        assert_eq!(&b[..3], &[Some(0.0), Some(0.0), Some(0.0)]);
        assert_eq!(b[3], None);
    }

    #[test]
    fn dst_days_follow_the_passed_boundaries() {
        // Local days of 23 h and 25 h.
        let day0 = MID as i64;
        let bounds = vec![
            day0,
            day0 + 23 * H as i64,
            day0 + 48 * H as i64,
            day0 + 72 * H as i64,
        ];
        let a = [
            s(MID + 22 * H, 0.0, Some(RESET)),
            s(MID + 22 * H + 30 * 60_000, 4.0, Some(RESET)), // 22:30, day 1 (23 h)
            s(MID + 23 * H + 30 * 60_000, 6.0, Some(RESET)), // 23:30 civil = inside day 2 (25 h)
            s(MID + 47 * H, 9.0, Some(RESET)),               // still day 2
            s(MID + 49 * H, 10.0, Some(RESET)),              // day 3
        ];
        let d = build(&a, Some(MID + 22 * H), &bounds, MID + 50 * H);
        let b = burns(&d.this_week.unwrap());
        assert_eq!(&b[..3], &[Some(4.0), Some(5.0), Some(1.0)]);
    }

    fn week_of(pcts: &[(u64, f64)], now: u64) -> UsageHistoryDto {
        let v: Vec<Sample> = pcts.iter().map(|&(t, p)| s(t, p, Some(RESET))).collect();
        build(&v, Some(MID), &bounds(), now)
    }

    #[test]
    fn on_pace_projects_at_average_rate() {
        // 30% after 3.5 days → 60% at the reset.
        let t = MID + 3 * DAY_MS + 12 * H;
        let d = week_of(&[(MID + H, 1.0), (MID + DAY_MS, 10.0), (t, 30.0)], t);
        assert_eq!(
            d.verdict,
            VerdictDto::OnPace {
                projected_pct: 60.0,
                resets_at_ms: RESET * 1000
            }
        );
    }

    #[test]
    fn hits_limit_reports_time_before_reset() {
        // 70% after 3.5 days → 140%: hits 100% at 5 days.
        let t = MID + 3 * DAY_MS + 12 * H;
        let d = week_of(&[(MID + H, 1.0), (MID + DAY_MS, 30.0), (t, 70.0)], t);
        let VerdictDto::HitsLimit {
            at_ms,
            resets_at_ms,
        } = d.verdict
        else {
            panic!("{:?}", d.verdict)
        };
        assert_eq!(resets_at_ms, RESET * 1000);
        let expect = t + (30.0 / 70.0 * (3.5 * DAY_MS as f64)) as u64;
        assert!(at_ms.abs_diff(expect) < 1000, "{at_ms} vs {expect}");
    }

    #[test]
    fn reached_at_100() {
        let t = MID + 3 * DAY_MS;
        let d = week_of(&[(MID + H, 1.0), (MID + DAY_MS, 50.0), (t, 100.0)], t);
        assert_eq!(
            d.verdict,
            VerdictDto::Reached {
                resets_at_ms: RESET * 1000
            }
        );
    }

    #[test]
    fn not_enough_data_under_six_hours() {
        let t = MID + 5 * H;
        let d = week_of(&[(MID + H, 1.0), (MID + 2 * H, 2.0), (t, 3.0)], t);
        assert_eq!(d.verdict, VerdictDto::NotEnoughData);
    }

    #[test]
    fn not_enough_data_under_three_samples() {
        let t = MID + 2 * DAY_MS;
        let d = week_of(&[(MID + DAY_MS, 10.0), (t, 20.0)], t);
        assert_eq!(d.verdict, VerdictDto::NotEnoughData);
    }

    #[test]
    fn projection_uses_latest_sample_time_not_now() {
        let t = MID + 3 * DAY_MS + 12 * H;
        let d = week_of(
            &[(MID + H, 1.0), (MID + DAY_MS, 10.0), (t, 30.0)],
            MID + 6 * DAY_MS,
        );
        assert_eq!(
            d.verdict,
            VerdictDto::OnPace {
                projected_pct: 60.0,
                resets_at_ms: RESET * 1000
            }
        );
    }

    #[test]
    fn five_hour_pct_is_the_latest_unexpired_value() {
        let mut a = s(MID + H, 10.0, Some(RESET));
        a.five_hour_pct = Some(90.0);
        a.five_hour_resets_at = Some((MID + 3 * H) / 1000);
        let d = build(&[a.clone()], None, &bounds(), MID + 2 * H);
        assert_eq!(d.five_hour_pct, Some(90.0));
        let d = build(&[a], None, &bounds(), MID + 4 * H);
        assert_eq!(d.five_hour_pct, None, "expired window");
    }
}
