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

const MIN_MS: u64 = 60_000;
const SESSION_MS: u64 = 5 * 3_600_000;
/// The session is used in bursts: its pace is that of this long, not of the whole window.
const SESSION_PACE_MS: u64 = 60 * MIN_MS;
/// Its projection needs readings over at least this long ...
const SESSION_MIN_SPAN_MS: u64 = 15 * MIN_MS;
/// ... (this long before it says "runs out": a short burst stretches too far) ...
const SESSION_RUN_OUT_SPAN_MS: u64 = 30 * MIN_MS;
/// ... the latest no older than this (hmux stores one every 10 min while it runs) ...
const SESSION_FRESH_MS: u64 = 15 * MIN_MS;
/// ... and running out closer to the reset than this is as good as lasting.
const SESSION_SLACK_MS: u64 = 5 * MIN_MS;
/// For this long into the window, past windows say more than the current pace ...
const SESSION_USUAL_MS: u64 = 2 * 3_600_000;
/// ... once there are this many of them.
const SESSION_MIN_WINDOWS: usize = 10;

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
    /// Early in the 5-hour window: where past windows would take it.
    #[serde(rename_all = "camelCase")]
    Usual {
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
    /// The same for the 5-hour window, at the pace of the last hour.
    pub session_verdict: VerdictDto,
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
            session_verdict: VerdictDto::NotEnoughData,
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

/// The median of what earlier windows added from `elapsed_ms` in to their end.
/// Only windows that were used and seen in their last hour count.
fn usual_rest(samples: &[Sample], reset: u64, elapsed_ms: u64) -> Option<f64> {
    let mut windows: Vec<(u64, Vec<(u64, f64)>)> = Vec::new(); // (reset secs, readings)
    for s in samples {
        let (Some(r), Some(p)) = (s.five_hour_resets_at, s.five_hour_pct) else {
            continue;
        };
        if r + SAME_WINDOW_SECS >= reset {
            continue;
        }
        match windows
            .iter_mut()
            .rev()
            .find(|w| w.0.abs_diff(r) <= SAME_WINDOW_SECS)
        {
            Some(w) => w.1.push((s.t_ms, p)),
            None => windows.push((r, vec![(s.t_ms, p)])),
        }
    }
    let mut rests: Vec<f64> = windows
        .into_iter()
        .filter_map(|(r, readings)| {
            let end = r * 1000;
            let start = end.saturating_sub(SESSION_MS);
            let max = readings.iter().map(|p| p.1).fold(0.0, f64::max);
            let seen_out = readings.last()?.0 + 3_600_000 >= end;
            if max <= 0.0 || !seen_out {
                return None;
            }
            let mut pts = vec![(start, 0.0)];
            pts.extend(readings.into_iter().filter(|p| p.0 > start));
            Some((max - pct_at(&pts, start + elapsed_ms)).max(0.0))
        })
        .collect();
    if rests.len() < SESSION_MIN_WINDOWS {
        return None;
    }
    rests.sort_by(f64::total_cmp);
    let mid = rests.len() / 2;
    Some(match rests.len() % 2 {
        0 => (rests[mid - 1] + rests[mid]) / 2.0,
        _ => rests[mid],
    })
}

/// Where the current 5-hour window ends up: early on as past windows did,
/// later if the last hour's pace holds.
fn session_verdict(samples: &[Sample], now_ms: u64) -> VerdictDto {
    let Some((last, pct, reset)) = samples.iter().rev().find_map(|s| {
        let pct = s.five_hour_pct?;
        Some((s, pct, s.five_hour_resets_at))
    }) else {
        return VerdictDto::NotEnoughData;
    };
    // No reset time: no window is open.
    let Some(reset) = reset.filter(|r| r * 1000 > now_ms) else {
        return VerdictDto::NotEnoughData;
    };
    let end = reset * 1000;
    if pct >= 100.0 {
        return VerdictDto::Reached { resets_at_ms: end };
    }
    if now_ms.saturating_sub(last.t_ms) > SESSION_FRESH_MS {
        return VerdictDto::NotEnoughData;
    }
    let start = end.saturating_sub(SESSION_MS);
    let elapsed = now_ms.saturating_sub(start);
    if elapsed < SESSION_USUAL_MS {
        if let Some(rest) = usual_rest(samples, reset, elapsed) {
            return VerdictDto::Usual {
                projected_pct: ((pct + rest).min(100.0) * 10.0).round() / 10.0,
                resets_at_ms: end,
            };
        }
    }
    // This window's curve: 0 where it opened, and the last reading holds until now.
    let mut pts = vec![(start, 0.0)];
    pts.extend(samples.iter().filter_map(|s| {
        let same = s.five_hour_resets_at?.abs_diff(reset) <= SAME_WINDOW_SECS;
        (same && s.t_ms > start && s.t_ms < now_ms).then_some((s.t_ms, s.five_hour_pct?))
    }));
    pts.push((now_ms, pct));
    let from = now_ms.saturating_sub(SESSION_PACE_MS).max(start);
    let span = now_ms.saturating_sub(from);
    if span < SESSION_MIN_SPAN_MS {
        return VerdictDto::NotEnoughData;
    }
    let rate = ((pct - pct_at(&pts, from)) / span as f64).max(0.0); // percent per ms
    let projected = pct + rate * (end - now_ms) as f64;
    if projected >= 100.0 {
        let at = now_ms + ((100.0 - pct) / rate) as u64;
        if at + SESSION_SLACK_MS < end {
            if span < SESSION_RUN_OUT_SPAN_MS {
                return VerdictDto::NotEnoughData;
            }
            return VerdictDto::HitsLimit {
                at_ms: at,
                resets_at_ms: end,
            };
        }
    }
    VerdictDto::OnPace {
        projected_pct: (projected.min(100.0) * 10.0).round() / 10.0,
        resets_at_ms: end,
    }
}

/// The curve's height at `t`, straight between readings. `pts` oldest first, starting at or before `t`.
fn pct_at(pts: &[(u64, f64)], t: u64) -> f64 {
    let i = pts.partition_point(|p| p.0 <= t);
    let (t0, p0) = pts[i.saturating_sub(1)];
    match pts.get(i) {
        Some(&(t1, p1)) if t1 > t0 => p0 + (p1 - p0) * (t - t0) as f64 / (t1 - t0) as f64,
        _ => p0,
    }
}

impl UsageHistoryDto {
    /// The account has no 5-hour limit, but older samples still hold one.
    pub fn drop_session(&mut self) {
        self.session_verdict = VerdictDto::NotEnoughData;
        self.five_hour_pct = None;
    }

    /// Heartbeats store the last reading again as new, so the samples cannot
    /// show its age: `observed_ms` is when usage was last really read.
    pub fn drop_stale_session(&mut self, observed_ms: u64, now_ms: u64) {
        let old = now_ms.saturating_sub(observed_ms) > SESSION_FRESH_MS;
        if old && !matches!(self.session_verdict, VerdictDto::Reached { .. }) {
            self.session_verdict = VerdictDto::NotEnoughData;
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
        // The one before, unless hmux recorded nothing for a whole week or more.
        Some(i) => i
            .checked_sub(1)
            .filter(|&p| weeks[p].end_ms + WEEK_MS > weeks[i].start_ms),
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
        session_verdict: session_verdict(samples, now_ms),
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

    /// Session readings `(minutes into the window, percent)`, seen `now` minutes into it.
    fn session(readings: &[(u64, f64)], now: u64) -> VerdictDto {
        let v: Vec<Sample> = readings
            .iter()
            .map(|&(m, p)| Sample {
                five_hour_pct: Some(p),
                five_hour_resets_at: Some((MID + 5 * H) / 1000),
                ..s(MID + m * MIN_MS, 1.0, Some(RESET))
            })
            .collect();
        build(&v, Some(MID), &bounds(), MID + now * MIN_MS).session_verdict
    }

    fn session_on_pace(projected_pct: f64) -> VerdictDto {
        VerdictDto::OnPace {
            projected_pct,
            resets_at_ms: MID + 5 * H,
        }
    }

    #[test]
    fn session_projects_the_last_hour_not_the_whole_window() {
        // 60% in the first hour, then 5% an hour: two hours left add 10%.
        let v = session(&[(60, 60.0), (120, 65.0), (180, 70.0)], 180);
        assert_eq!(v, session_on_pace(80.0));
    }

    #[test]
    fn session_runs_out_before_the_reset() {
        // 40% in the last hour: the 40% left lasts one more.
        let v = session(&[(60, 10.0), (90, 20.0), (120, 40.0), (150, 60.0)], 150);
        assert_eq!(
            v,
            VerdictDto::HitsLimit {
                at_ms: MID + 210 * MIN_MS,
                resets_at_ms: MID + 5 * H
            }
        );
    }

    #[test]
    fn session_running_out_just_before_the_reset_is_lasting() {
        // 20% an hour with 57 minutes to go and 18% left: out 3 minutes early.
        let v = session(&[(183, 62.0), (243, 82.0)], 243);
        assert_eq!(v, session_on_pace(100.0));
    }

    #[test]
    fn session_idle_for_an_hour_stays_where_it_is() {
        let v = session(&[(60, 50.0), (120, 50.0), (180, 50.0)], 185);
        assert_eq!(v, session_on_pace(50.0));
    }

    #[test]
    fn session_early_in_the_window_counts_from_zero() {
        assert_eq!(session(&[(5, 4.0)], 10), VerdictDto::NotEnoughData);
        // 5% in 20 minutes: 280 more add 70%.
        assert_eq!(session(&[(10, 2.0), (20, 5.0)], 20), session_on_pace(75.0));
    }

    #[test]
    fn session_does_not_say_runs_out_on_under_half_an_hour() {
        // 7% in 16 minutes would be out well before the reset.
        assert_eq!(session(&[(16, 7.0)], 16), VerdictDto::NotEnoughData);
        assert!(matches!(
            session(&[(30, 14.0)], 30),
            VerdictDto::HitsLimit { .. }
        ));
    }

    #[test]
    fn session_without_a_fresh_reading_or_an_open_window_has_no_forecast() {
        assert_eq!(session(&[], 60), VerdictDto::NotEnoughData);
        let r = [(60, 10.0), (120, 40.0)];
        assert_eq!(session(&r, 136), VerdictDto::NotEnoughData, "old reading");
        assert_eq!(session(&r, 300), VerdictDto::NotEnoughData, "expired");
    }

    #[test]
    fn session_ignores_the_window_before() {
        let mut old = s(MID - 10 * MIN_MS, 1.0, Some(RESET));
        old.five_hour_pct = Some(95.0);
        old.five_hour_resets_at = Some(MID / 1000);
        let mut new = s(MID + 30 * MIN_MS, 1.0, Some(RESET));
        new.five_hour_pct = Some(5.0);
        new.five_hour_resets_at = Some((MID + 5 * H) / 1000);
        let d = build(&[old, new], None, &bounds(), MID + 30 * MIN_MS);
        assert_eq!(d.session_verdict, session_on_pace(50.0));
    }

    #[test]
    fn session_reached_at_100() {
        assert_eq!(
            session(&[(60, 50.0), (120, 100.0)], 200),
            VerdictDto::Reached {
                resets_at_ms: MID + 5 * H
            }
        );
    }

    /// `n` finished windows before MID: 10% at minute 60, `end` % at minute 290.
    fn past(n: u64, end: f64) -> Vec<Sample> {
        (1..=n)
            .rev()
            .flat_map(|i| {
                let open = MID - i * 6 * H;
                [(60, 10.0), (290, end)].map(|(m, p)| Sample {
                    five_hour_pct: Some(p),
                    five_hour_resets_at: Some((open + 5 * H) / 1000),
                    ..s(open + m * MIN_MS, 1.0, Some(RESET))
                })
            })
            .collect()
    }

    /// The current window at `pct`, seen `now` minutes in, after `history`.
    fn after(mut history: Vec<Sample>, now: u64, pct: f64) -> VerdictDto {
        history.push(Sample {
            five_hour_pct: Some(pct),
            five_hour_resets_at: Some((MID + 5 * H) / 1000),
            ..s(MID + now * MIN_MS, 1.0, Some(RESET))
        });
        build(&history, Some(MID), &bounds(), MID + now * MIN_MS).session_verdict
    }

    fn usual(projected_pct: f64) -> VerdictDto {
        VerdictDto::Usual {
            projected_pct,
            resets_at_ms: MID + 5 * H,
        }
    }

    #[test]
    fn session_first_two_hours_add_the_usual_rest() {
        // Past windows added 30% after minute 60.
        assert_eq!(after(past(10, 40.0), 60, 25.0), usual(55.0));
        assert_eq!(after(past(10, 40.0), 60, 90.0), usual(100.0));
    }

    #[test]
    fn session_from_two_hours_uses_the_current_pace() {
        assert!(matches!(
            after(past(10, 40.0), 120, 80.0),
            VerdictDto::HitsLimit { .. }
        ));
    }

    #[test]
    fn session_needs_ten_past_windows() {
        assert!(matches!(
            after(past(9, 40.0), 60, 50.0),
            VerdictDto::HitsLimit { .. }
        ));
    }

    #[test]
    fn session_history_skips_idle_and_unfinished_windows() {
        // Nine good windows plus one idle one, then plus one last seen at minute 60.
        let mut idle = past(10, 40.0);
        idle[0].five_hour_pct = Some(0.0);
        idle[1].five_hour_pct = Some(0.0);
        assert!(!matches!(after(idle, 60, 25.0), VerdictDto::Usual { .. }));
        let mut unfinished = past(10, 40.0);
        unfinished.remove(1);
        assert!(!matches!(
            after(unfinished, 60, 25.0),
            VerdictDto::Usual { .. }
        ));
        // Reset times a few seconds apart are one window.
        let mut jitter = past(10, 40.0);
        jitter[1].five_hour_resets_at = jitter[1].five_hour_resets_at.map(|r| r + 5);
        assert_eq!(after(jitter, 60, 25.0), usual(55.0));
    }

    #[test]
    fn last_week_is_not_one_from_weeks_ago() {
        let old = s(MID - 4 * WEEK_MS, 40.0, Some(RESET - 4 * WEEK_MS / 1000));
        let now = s(MID + H, 1.0, Some(RESET));
        let d = build(&[old, now], None, &bounds(), MID + 2 * H);
        assert!(d.this_week.is_some());
        assert_eq!(d.last_week, None);
    }

    #[test]
    fn session_forecast_goes_when_the_live_reading_is_old() {
        // A heartbeat stored a moment ago repeats a reading made long before.
        let mut d = build(
            &past(10, 40.0)
                .into_iter()
                .chain([Sample {
                    five_hour_pct: Some(20.0),
                    five_hour_resets_at: Some((MID + 5 * H) / 1000),
                    ..s(MID + 100 * MIN_MS, 1.0, Some(RESET))
                }])
                .collect::<Vec<_>>(),
            Some(MID),
            &bounds(),
            MID + 100 * MIN_MS,
        );
        let fresh = d.session_verdict.clone();
        d.drop_stale_session(MID + 90 * MIN_MS, MID + 100 * MIN_MS);
        assert_eq!(d.session_verdict, fresh);
        d.drop_stale_session(MID + 30 * MIN_MS, MID + 100 * MIN_MS);
        assert_eq!(d.session_verdict, VerdictDto::NotEnoughData);
    }
}
