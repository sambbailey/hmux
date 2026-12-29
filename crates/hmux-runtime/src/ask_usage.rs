//! Whether an agent's account has room for a question from another agent
//! (`ask_agent`). Pure but for [`check`], which reads what hmux already knows.

use crate::agent_limits::LimitWindowDto;
use crate::app_state::CoreState;

/// From this share of a window on, no agent spends more of it by itself.
const STOP_PCT: f64 = 90.0;
/// A reading without a reset time says nothing after this long.
const FRESH_MS: u64 = 30 * 60_000;

/// What the asking agent is told about the other one's usage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AskUsage {
    Ok(String),
    Unknown,
    Stop(String),
}

/// The room `acp_agent`'s account has, from the last readings.
pub fn check(core: &CoreState, acp_agent: &str, now_ms: u64) -> AskUsage {
    if acp_agent == "claude" {
        if let Some(at) = core.limited_until(now_ms) {
            let left = span(at.saturating_sub(now_ms / 1000));
            return AskUsage::Stop(format!("Claude is at its usage limit; it resets in {left}"));
        }
        let Some(u) = core.usage() else {
            return AskUsage::Unknown;
        };
        let windows: Vec<_> = [(300, u.five_hour), (10_080, u.seven_day)]
            .into_iter()
            .filter_map(|(minutes, w)| {
                w.map(|w| LimitWindowDto {
                    minutes: Some(minutes),
                    pct: w.pct,
                    resets_at: w.resets_at,
                })
            })
            .collect();
        return judge("Claude", &windows, u.observed_ms, now_ms);
    }
    let label = match acp_agent {
        "codex" => "Codex",
        "grok" => "Grok Build",
        other => other,
    };
    core.agent_limits
        .current()
        .iter()
        .find(|l| l.agent == acp_agent)
        .map_or(AskUsage::Unknown, |l| {
            judge(label, &l.windows, l.observed_ms, now_ms)
        })
}

fn judge(label: &str, windows: &[LimitWindowDto], observed_ms: u64, now_ms: u64) -> AskUsage {
    let age = now_ms.saturating_sub(observed_ms);
    // Within one window usage only grows, so an old reading still holds until the reset.
    let live: Vec<_> = windows
        .iter()
        .filter(|w| match w.resets_at {
            Some(at) => at > now_ms / 1000,
            None => age <= FRESH_MS,
        })
        .collect();
    if live.is_empty() {
        return AskUsage::Unknown;
    }
    if let Some(w) = live
        .iter()
        .filter(|w| w.pct >= STOP_PCT)
        .max_by_key(|w| w.resets_at)
    {
        let mut why = format!(
            "{label} has used {:.0}% of its {} limit",
            w.pct,
            window_name(w.minutes)
        );
        if let Some(at) = w.resets_at {
            why.push_str(&format!("; it resets in {}", span(at - now_ms / 1000)));
        }
        return AskUsage::Stop(why);
    }
    // Rounded down: 89.9% must not read as the 90% that stops.
    let used: Vec<_> = live
        .iter()
        .map(|w| format!("{} {}% used", window_name(w.minutes), w.pct.floor()))
        .collect();
    AskUsage::Ok(format!(
        "{label}: {} (read {} ago)",
        used.join(", "),
        span(age / 1000)
    ))
}

fn window_name(minutes: Option<u64>) -> String {
    match minutes {
        Some(300) => "session".into(),
        Some(10_080) => "week".into(),
        Some(m) if m >= 1440 => format!("{} day", m / 1440),
        Some(m) => format!("{} h", m.div_ceil(60)),
        None => "usage".into(),
    }
}

/// `2 h 10 min`, `3 days 4 h`, `5 min`.
fn span(secs: u64) -> String {
    let min = secs / 60;
    match (min / 1440, min / 60 % 24, min % 60) {
        (0, 0, m) => format!("{m} min"),
        (0, h, 0) => format!("{h} h"),
        (0, h, m) => format!("{h} h {m} min"),
        (1, h, _) => format!("1 day {h} h"),
        (d, h, _) => format!("{d} days {h} h"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_800_000_000_000;
    const MIN: u64 = 60_000;

    fn w(minutes: u64, pct: f64, resets_in_min: Option<i64>) -> LimitWindowDto {
        LimitWindowDto {
            minutes: Some(minutes),
            pct,
            resets_at: resets_in_min.map(|m| (NOW as i64 / 1000 + m * 60) as u64),
        }
    }
    fn at(windows: &[LimitWindowDto], age_min: u64) -> AskUsage {
        judge("Codex", windows, NOW - age_min * MIN, NOW)
    }

    #[test]
    fn below_ninety_is_ok() {
        assert_eq!(
            at(&[w(300, 41.0, Some(60)), w(10_080, 63.4, Some(600))], 2),
            AskUsage::Ok("Codex: session 41% used, week 63% used (read 2 min ago)".into())
        );
        assert!(matches!(at(&[w(300, 89.9, Some(60))], 0), AskUsage::Ok(_)));
    }

    #[test]
    fn ninety_stops_and_says_when_it_resets() {
        assert_eq!(
            at(&[w(300, 41.0, Some(60)), w(10_080, 90.0, Some(130))], 0),
            AskUsage::Stop("Codex has used 90% of its week limit; it resets in 2 h 10 min".into())
        );
    }

    #[test]
    fn a_window_that_has_reset_is_ignored() {
        assert_eq!(at(&[w(300, 95.0, Some(-1))], 5), AskUsage::Unknown);
    }

    #[test]
    fn a_reading_without_a_reset_time_counts_for_half_an_hour() {
        assert!(matches!(at(&[w(300, 95.0, None)], 29), AskUsage::Stop(_)));
        assert_eq!(at(&[w(300, 95.0, None)], 31), AskUsage::Unknown);
    }

    #[test]
    fn no_windows_is_unknown() {
        assert_eq!(at(&[], 0), AskUsage::Unknown);
    }
}
