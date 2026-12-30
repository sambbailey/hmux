//! Claude plan usage (5-hour and weekly rate-limit windows), tapped from the
//! JSON Claude Code pipes to the user's statusLine command
//! (`hmux-hook usage`). Account-wide: not tied to any agent.

use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One rate-limit window.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageWindow {
    /// Percent of the window used, clamped to 0–100.
    pub pct: f64,
    /// Unix seconds when the window resets, if known.
    #[serde(default)]
    pub resets_at: Option<u64>,
    /// Usage was reset inside this window: until it ends only `get_usage`
    /// moves it, as idle sessions keep sending their reading from before.
    #[serde(default)]
    pub poll_only: bool,
}

/// Where an observation came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UsageSource {
    /// Pushed by Claude Code's statusLine (`hmux-hook usage`).
    #[default]
    Statusline,
    /// Polled from Claude Code's own `get_usage` control request.
    ClaudeCode,
    /// Sent along with Claude's replies in a Claude chat tab.
    ClaudeTab,
    /// Read from Claude Desktop's `plan-usage-history.json`.
    Desktop,
}

/// Latest observed usage.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Usage {
    #[serde(default)]
    pub five_hour: Option<UsageWindow>,
    #[serde(default)]
    pub seven_day: Option<UsageWindow>,
    /// Unix ms when the statusline payload was read.
    pub observed_ms: u64,
    /// Where this observation came from; old files lack it.
    #[serde(default)]
    pub source: UsageSource,
    /// The account has no 5-hour limit, as Claude Code's own `get_usage` last
    /// said.
    #[serde(default)]
    pub no_session: bool,
}

/// A reading older than this no longer says whether the limit is hit.
const LIMIT_FRESH_MS: u64 = 30 * 60 * 1000;

impl Usage {
    /// Unix seconds when the usage limit lifts, if it is hit at `now_ms`: the
    /// latest reset of the windows that are full. `None` for an old reading.
    pub fn limited_until(&self, now_ms: u64) -> Option<u64> {
        if now_ms.saturating_sub(self.observed_ms) > LIMIT_FRESH_MS {
            return None;
        }
        [&self.five_hour, &self.seven_day]
            .into_iter()
            .flatten()
            .filter(|w| w.pct >= 100.0)
            .filter_map(|w| w.resets_at)
            .filter(|&at| at > now_ms / 1000)
            .max()
    }

    /// Whether a window of `self` is one of `other`'s: the same kind, resetting at
    /// the same time. Two accounts' windows don't line up like that.
    pub fn shares_window(&self, other: &Usage) -> bool {
        let at = |w: &Option<UsageWindow>| w.as_ref().and_then(|w| w.resets_at);
        [
            (at(&self.five_hour), at(&other.five_hour)),
            (at(&self.seven_day), at(&other.seven_day)),
        ]
        .into_iter()
        .any(|pair| matches!(pair, (Some(a), Some(b)) if a.abs_diff(b) <= SAME_WINDOW_SECS))
    }

    /// True when `self` should replace `current` (strictly newer, or nothing yet).
    pub fn is_newer_than(&self, current: Option<&Usage>) -> bool {
        current.is_none_or(|c| self.observed_ms > c.observed_ms)
    }

    /// `self` with any window it lacks carried over from `prev`. Claude Code
    /// sometimes omits a window (e.g. the 5-hour one right after it resets);
    /// keeping the last one lets the UI show it as reset (0%) instead of the
    /// gauge vanishing.
    ///
    /// Within one window usage only grows, but sources disagree: a session's
    /// statusline snapshot can lag behind a fresher poll. So a window with
    /// the same reset time (± [`SAME_WINDOW_SECS`]) never goes down. Windows
    /// only move forward: a later reset time is a new window and is taken as
    /// is, an earlier one is a lagging reading and is dropped.
    ///
    /// Anthropic can also reset usage inside a window (e.g. on a plan change),
    /// keeping its reset time. Only a `get_usage` reading at least
    /// [`RESET_DROP_PTS`] lower says so; a smaller drop is lag. From then on
    /// other sources cannot move that window ([`UsageWindow::poll_only`]).
    ///
    /// The exception is an account with no 5-hour limit
    /// ([`Usage::no_session`]): only a `get_usage` reading says whether that
    /// holds, and while it does no 5-hour window is carried over or taken.
    pub fn merged_onto(mut self, prev: Option<&Usage>) -> Usage {
        let polled = self.source == UsageSource::ClaudeCode;
        if self.source != UsageSource::ClaudeCode {
            self.no_session = prev.is_some_and(|p| p.no_session);
        }
        if self.no_session {
            self.five_hour = None;
        }
        if let Some(p) = prev {
            if !self.no_session {
                self.five_hour = merge_window(
                    self.five_hour.take(),
                    p.five_hour.as_ref(),
                    self.observed_ms,
                    polled,
                );
            }
            self.seven_day = merge_window(
                self.seven_day.take(),
                p.seven_day.as_ref(),
                self.observed_ms,
                polled,
            );
        }
        self
    }
}

/// Reset times this close are the same window (sources round differently).
pub const SAME_WINDOW_SECS: u64 = 60;

/// A `get_usage` reading this many points lower in the same window is a reset
/// of the usage, not a slightly older reading.
const RESET_DROP_PTS: f64 = 5.0;

fn merge_window(
    new: Option<UsageWindow>,
    prev: Option<&UsageWindow>,
    now_ms: u64,
    polled: bool,
) -> Option<UsageWindow> {
    let (Some(mut n), Some(p)) = (new.clone(), prev) else {
        return new.or_else(|| prev.cloned());
    };
    // Reset inside the known window, which is still live: other sources may
    // hold a reading from before that.
    if p.poll_only && p.resets_at.is_some_and(|r| r * 1000 > now_ms) {
        let later =
            matches!((n.resets_at, p.resets_at), (Some(a), Some(b)) if a > b + SAME_WINDOW_SECS);
        if !polled && !later {
            return Some(p.clone());
        }
        n.poll_only = !later;
    }
    // No reset time while the known window is still live: a blank reading (`get_usage`
    // sometimes answers 0% with no reset time), not a new window.
    if n.resets_at.is_none() && n.pct < p.pct && p.resets_at.is_some_and(|r| r * 1000 > now_ms) {
        return Some(p.clone());
    }
    match (n.resets_at, p.resets_at) {
        // Earlier than the known window: a lagging reading of the window
        // before it (windows only move forward), never a new window.
        (Some(a), Some(b)) if a + SAME_WINDOW_SECS < b => return Some(p.clone()),
        // Same window, usage reset inside it.
        (Some(a), Some(b))
            if a <= b + SAME_WINDOW_SECS && polled && p.pct - n.pct >= RESET_DROP_PTS =>
        {
            n.poll_only = true;
        }
        // Same window: usage never goes down.
        (Some(a), Some(b)) if a <= b + SAME_WINDOW_SECS => n.pct = n.pct.max(p.pct),
        // Later, or no reset time to compare: taken as is.
        _ => {}
    }
    Some(n)
}

/// Extract usage from a statusline payload. Tolerant: every field is
/// optional, numbers may arrive as numeric strings, and anything unusable is
/// skipped. `None` when the input is not a JSON object or carries neither
/// window.
pub fn parse_statusline(input: &[u8], observed_ms: u64) -> Option<Usage> {
    let v: Value = serde_json::from_slice(input).ok()?;
    from_statusline_value(&v, observed_ms)
}

/// [`parse_statusline`] over an already-parsed payload.
pub fn from_statusline_value(v: &Value, observed_ms: u64) -> Option<Usage> {
    let limits = v.get("rate_limits")?;
    let five_hour = window(limits.get("five_hour"));
    let seven_day = window(limits.get("seven_day"));
    if five_hour.is_none() && seven_day.is_none() {
        return None;
    }
    Some(Usage {
        five_hour,
        seven_day,
        observed_ms,
        source: UsageSource::Statusline,
        no_session: false,
    })
}

fn window(v: Option<&Value>) -> Option<UsageWindow> {
    let v = v?;
    let pct = number(v.get("used_percentage")?)?;
    let resets_at = v.get("resets_at").and_then(number).and_then(|n| {
        if n <= 0.0 {
            return None;
        }
        // Tolerate milliseconds.
        let secs = if n > 1e12 { n / 1000.0 } else { n };
        Some(secs as u64)
    });
    Some(UsageWindow {
        poll_only: false,
        pct: pct.clamp(0.0, 100.0),
        resets_at,
    })
}

pub(crate) fn number(v: &Value) -> Option<f64> {
    let n = match v {
        Value::Number(n) => n.as_f64()?,
        Value::String(s) => s.trim().parse::<f64>().ok()?,
        _ => return None,
    };
    n.is_finite().then_some(n)
}

/// Load `path`; `None` when missing or unreadable.
pub fn load(path: &Path) -> Option<Usage> {
    let bytes = std::fs::read(path).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Write atomically, so concurrent writers and readers never see a partial file.
pub fn save(path: &Path, usage: &Usage) -> anyhow::Result<()> {
    crate::atomic::write(path, serde_json::to_vec(usage)?)
}

/// Save `usage` unless the file already holds an equal-or-newer observation.
/// Returns whether it was written.
pub fn save_if_newer(path: &Path, usage: &Usage) -> anyhow::Result<bool> {
    let prev = load(path);
    if !usage.is_newer_than(prev.as_ref()) {
        return Ok(false);
    }
    save(path, &usage.clone().merged_onto(prev.as_ref()))?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    fn w(pct: f64, resets_at: u64) -> Option<UsageWindow> {
        Some(UsageWindow {
            poll_only: false,
            pct,
            resets_at: Some(resets_at),
        })
    }

    fn at(observed_ms: u64, five: Option<UsageWindow>, week: Option<UsageWindow>) -> Usage {
        Usage {
            five_hour: five,
            seven_day: week,
            observed_ms,
            source: UsageSource::Statusline,
            no_session: false,
        }
    }

    /// Unix ms of the `limited_until` tests, and seconds after it.
    const NOW: u64 = 1_800_000_000_000;
    fn secs(after: u64) -> u64 {
        NOW / 1000 + after
    }

    #[test]
    fn full_window_limits_until_its_reset() {
        let full = at(NOW, w(100.0, secs(600)), w(40.0, secs(9_000)));
        assert_eq!(full.limited_until(NOW), Some(secs(600)));
        let week = at(NOW, w(5.0, secs(600)), w(100.0, secs(9_000)));
        assert_eq!(week.limited_until(NOW), Some(secs(9_000)));
        let nearly = at(NOW, w(99.9, secs(600)), None);
        assert_eq!(nearly.limited_until(NOW), None);
    }

    #[test]
    fn both_full_uses_later_reset() {
        let u = at(NOW, w(100.0, secs(600)), w(100.0, secs(9_000)));
        assert_eq!(u.limited_until(NOW), Some(secs(9_000)));
    }

    #[test]
    fn passed_or_unknown_reset_does_not_limit() {
        let passed = at(NOW, w(100.0, secs(0)), None);
        assert_eq!(passed.limited_until(NOW), None);
        let unknown = at(
            NOW,
            Some(UsageWindow {
                poll_only: false,
                pct: 100.0,
                resets_at: None,
            }),
            None,
        );
        assert_eq!(unknown.limited_until(NOW), None);
    }

    #[test]
    fn stale_reading_does_not_hold() {
        let seen = |min_ago: u64| at(NOW - min_ago * 60_000, w(100.0, secs(600)), None);
        assert_eq!(seen(31).limited_until(NOW), None);
        assert_eq!(seen(29).limited_until(NOW), Some(secs(600)));
    }

    #[test]
    fn stale_lower_pct_in_the_same_window_never_wins() {
        // A session's statusline snapshot lags (74%) behind the poll (76%), and
        // its reset time is rounded by a second.
        let prev = at(1, w(3.0, 1_796_043_600), w(76.0, 1_796_151_599));
        let next = at(2, w(2.0, 1_796_043_600), w(74.0, 1_796_151_600));
        let m = next.merged_onto(Some(&prev));
        assert_eq!(m.seven_day.unwrap().pct, 76.0);
        assert_eq!(m.five_hour.unwrap().pct, 3.0);
        assert_eq!(m.observed_ms, 2);
    }

    #[test]
    fn get_usage_reports_a_reset_inside_the_same_window() {
        // A plan change put the week back to 0% but kept its reset time.
        let week = 1_799_175_600;
        let prev = at(1, None, w(14.0, week));
        let read = |source, pct| {
            let next = Usage {
                source,
                ..at(2, None, w(pct, week))
            };
            next.merged_onto(Some(&prev)).seven_day.unwrap().pct
        };
        assert_eq!(read(UsageSource::ClaudeCode, 0.0), 0.0);
        // A small drop is a slightly older reading.
        assert_eq!(read(UsageSource::ClaudeCode, 13.0), 14.0);
        for other in [
            UsageSource::Statusline,
            UsageSource::ClaudeTab,
            UsageSource::Desktop,
        ] {
            assert_eq!(read(other, 0.0), 14.0);
        }
    }

    #[test]
    fn after_a_reset_inside_the_window_only_get_usage_moves_it() {
        let week = 1_799_175_600;
        let on = |prev: &Usage, source, pct, resets_at| {
            let next = Usage {
                source,
                ..at(prev.observed_ms + 1, None, w(pct, resets_at))
            };
            next.merged_onto(Some(prev))
        };
        let pct = |u: &Usage| u.seven_day.as_ref().unwrap().pct;
        let before = at(1, None, w(14.0, week));
        let reset = on(&before, UsageSource::ClaudeCode, 0.0, week);
        // An idle terminal and a chat tab still send what they knew before.
        let mut now = reset;
        for old in [UsageSource::Statusline, UsageSource::ClaudeTab] {
            now = on(&now, old, 12.0, week);
            assert_eq!(pct(&now), 0.0, "{old:?}");
        }
        // Survives a restart of hmux.
        now = serde_json::from_slice(&serde_json::to_vec(&now).unwrap()).unwrap();
        now = on(&now, UsageSource::ClaudeCode, 2.0, week);
        assert_eq!(pct(&now), 2.0);
        now = on(&now, UsageSource::Statusline, 12.0, week);
        assert_eq!(pct(&now), 2.0);
        // The next window takes every source again.
        let next_week = week + 7 * 86_400;
        now = on(&now, UsageSource::Statusline, 1.0, next_week);
        now = on(&now, UsageSource::ClaudeTab, 3.0, next_week);
        assert_eq!(pct(&now), 3.0);
    }

    #[test]
    fn a_window_with_no_reset_time_never_lowers_a_live_one() {
        // `get_usage` sometimes answers the 5 h window as 0% with no reset time.
        let reset = 1_796_306_400;
        let prev = at(1, w(9.0, reset), w(15.0, 1_796_756_400));
        let blank = Usage {
            five_hour: Some(UsageWindow {
                poll_only: false,
                pct: 0.0,
                resets_at: None,
            }),
            ..at(2_000, None, w(15.0, 1_796_756_399))
        };
        let m = blank.merged_onto(Some(&prev));
        assert_eq!(
            m.five_hour.unwrap(),
            UsageWindow {
                poll_only: false,
                pct: 9.0,
                resets_at: Some(reset)
            }
        );
        // Once that window's reset time has passed, a 0% with no reset time is real.
        let after = Usage {
            five_hour: Some(UsageWindow {
                poll_only: false,
                pct: 0.0,
                resets_at: None,
            }),
            ..at(reset * 1000 + 1, None, None)
        };
        assert_eq!(after.merged_onto(Some(&prev)).five_hour.unwrap().pct, 0.0);
    }

    #[test]
    fn a_reading_for_an_older_window_never_replaces_a_live_one() {
        // `get_usage` sometimes answers with the window that just ended (0%,
        // reset time already past) while the new window is live at 3%.
        let live_reset = 1_796_607_600;
        let old_reset = 1_796_589_599;
        let prev = at(1, w(3.0, live_reset), w(48.0, 1_796_756_400));
        let lagging = at(1_796_590_514_000, w(0.0, old_reset), w(48.0, 1_796_756_399));
        let m = lagging.merged_onto(Some(&prev));
        assert_eq!(
            m.five_hour.unwrap(),
            UsageWindow {
                poll_only: false,
                pct: 3.0,
                resets_at: Some(live_reset)
            }
        );
    }

    #[test]
    fn higher_pct_and_new_windows_are_taken() {
        let prev = at(1, w(3.0, 1_796_043_600), w(76.0, 1_796_151_599));
        let up = at(2, w(4.0, 1_796_043_600), w(77.0, 1_796_151_600)).merged_onto(Some(&prev));
        assert_eq!(
            (up.five_hour.unwrap().pct, up.seven_day.unwrap().pct),
            (4.0, 77.0)
        );
        // The 5 h window rolled over: a lower percentage is real.
        let rolled =
            at(3, w(1.0, 1_796_043_600 + 18_000), w(76.0, 1_796_151_599)).merged_onto(Some(&prev));
        assert_eq!(rolled.five_hour.unwrap().pct, 1.0);
    }

    /// A `get_usage` reading of an account with no 5-hour limit.
    fn week_only(observed_ms: u64) -> Usage {
        Usage {
            source: UsageSource::ClaudeCode,
            no_session: true,
            ..at(observed_ms, None, w(20.0, 9_000))
        }
    }

    #[test]
    fn a_poll_without_a_session_window_removes_it() {
        let prev = at(1, w(30.0, 5_000), w(19.0, 9_000));
        let m = week_only(2).merged_onto(Some(&prev));
        assert_eq!(m.five_hour, None);
        assert!(m.no_session);
    }

    #[test]
    fn other_sources_cannot_bring_the_session_back() {
        for source in [
            UsageSource::Statusline,
            UsageSource::ClaudeTab,
            UsageSource::Desktop,
        ] {
            let next = Usage {
                source,
                ..at(2, w(30.0, 5_000), w(21.0, 9_000))
            };
            let m = next.merged_onto(Some(&week_only(1)));
            assert_eq!(m.five_hour, None, "{source:?}");
            assert!(m.no_session, "{source:?}");
        }
    }

    #[test]
    fn a_poll_with_a_session_window_brings_it_back() {
        let idle = Some(UsageWindow {
            poll_only: false,
            pct: 0.0,
            resets_at: None,
        });
        let next = Usage {
            source: UsageSource::ClaudeCode,
            ..at(2, idle.clone(), w(20.0, 9_000))
        };
        let m = next.merged_onto(Some(&week_only(1)));
        assert_eq!(m.five_hour, idle);
        assert!(!m.no_session);
    }

    #[test]
    fn old_usage_json_without_source_loads_as_statusline() {
        let u: Usage = serde_json::from_str(
            r#"{"five_hour":{"pct":5.0,"resets_at":9},"seven_day":null,"observed_ms":3}"#,
        )
        .unwrap();
        assert_eq!(u.source, UsageSource::Statusline);
        assert!(!u.no_session);
        let json = serde_json::to_string(&Usage {
            source: UsageSource::ClaudeCode,
            ..u
        })
        .unwrap();
        assert!(json.contains(r#""source":"claude_code""#), "{json}");
    }

    #[test]
    fn missing_window_is_carried_over_from_previous() {
        let prev = Usage {
            five_hour: Some(UsageWindow {
                poll_only: false,
                pct: 26.0,
                resets_at: Some(100),
            }),
            seven_day: Some(UsageWindow {
                poll_only: false,
                pct: 70.0,
                resets_at: Some(200),
            }),
            observed_ms: 1,
            source: UsageSource::default(),
            no_session: false,
        };
        let next = Usage {
            five_hour: None,
            seven_day: Some(UsageWindow {
                poll_only: false,
                pct: 74.0,
                resets_at: Some(200),
            }),
            observed_ms: 2,
            source: UsageSource::default(),
            no_session: false,
        };
        let m = next.merged_onto(Some(&prev));
        assert_eq!(m.five_hour, prev.five_hour);
        assert_eq!(m.seven_day.unwrap().pct, 74.0);
        assert_eq!(m.observed_ms, 2);
    }

    use super::*;

    const FULL: &str = r#"{
        "session_id": "x", "model": {"id": "claude"},
        "rate_limits": {
            "five_hour": {"used_percentage": 26.4, "resets_at": 1764445800},
            "seven_day": {"used_percentage": 71, "resets_at": 1764576000}
        }
    }"#;

    #[test]
    fn parses_full_payload() {
        let u = parse_statusline(FULL.as_bytes(), 42).unwrap();
        assert_eq!(
            u,
            Usage {
                five_hour: Some(UsageWindow {
                    poll_only: false,
                    pct: 26.4,
                    resets_at: Some(1764445800)
                }),
                seven_day: Some(UsageWindow {
                    poll_only: false,
                    pct: 71.0,
                    resets_at: Some(1764576000)
                }),
                observed_ms: 42,
                source: UsageSource::default(),
                no_session: false,
            }
        );
    }

    #[test]
    fn missing_fields_are_optional() {
        let u =
            parse_statusline(br#"{"rate_limits":{"five_hour":{"used_percentage":5}}}"#, 1).unwrap();
        assert_eq!(
            u.five_hour,
            Some(UsageWindow {
                poll_only: false,
                pct: 5.0,
                resets_at: None
            })
        );
        assert_eq!(u.seven_day, None);

        let u = parse_statusline(
            br#"{"rate_limits":{"five_hour":{"resets_at":5},"seven_day":{"used_percentage":"12.5","resets_at":"1764576000"}}}"#,
            1,
        )
        .unwrap();
        assert_eq!(u.five_hour, None, "no pct → no window");
        assert_eq!(
            u.seven_day,
            Some(UsageWindow {
                poll_only: false,
                pct: 12.5,
                resets_at: Some(1764576000)
            })
        );
    }

    #[test]
    fn clamps_and_normalises() {
        let u = parse_statusline(
            br#"{"rate_limits":{"five_hour":{"used_percentage":140,"resets_at":1764445800123},"seven_day":{"used_percentage":-3,"resets_at":-1}}}"#,
            1,
        )
        .unwrap();
        assert_eq!(
            u.five_hour,
            Some(UsageWindow {
                poll_only: false,
                pct: 100.0,
                resets_at: Some(1764445800)
            })
        );
        assert_eq!(
            u.seven_day,
            Some(UsageWindow {
                poll_only: false,
                pct: 0.0,
                resets_at: None
            })
        );
    }

    #[test]
    fn garbage_is_none() {
        for bad in [
            &b""[..],
            b"not json",
            b"{",
            b"[1,2]",
            b"{}",
            br#"{"rate_limits":null}"#,
            br#"{"rate_limits":{"five_hour":{"used_percentage":"lots"}}}"#,
            br#"{"rate_limits":{"five_hour":{"used_percentage":true},"seven_day":[]}}"#,
        ] {
            assert_eq!(
                parse_statusline(bad, 1),
                None,
                "{:?}",
                String::from_utf8_lossy(bad)
            );
        }
    }

    #[test]
    fn save_load_roundtrip_leaves_no_temp() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("sub").join("usage.json");
        let u = parse_statusline(FULL.as_bytes(), 7).unwrap();
        save(&p, &u).unwrap();
        assert_eq!(load(&p), Some(u));
        let names: Vec<_> = std::fs::read_dir(p.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, vec![std::ffi::OsString::from("usage.json")]);
    }

    #[test]
    fn load_missing_or_corrupt_is_none() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("usage.json");
        assert_eq!(load(&p), None);
        std::fs::write(&p, b"{junk").unwrap();
        assert_eq!(load(&p), None);
    }

    #[test]
    fn save_if_newer_ignores_stale() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("usage.json");
        let new = parse_statusline(FULL.as_bytes(), 100).unwrap();
        assert!(save_if_newer(&p, &new).unwrap());
        let old = Usage {
            observed_ms: 50,
            ..new.clone()
        };
        assert!(!save_if_newer(&p, &old).unwrap());
        assert!(!save_if_newer(&p, &new).unwrap(), "equal is not newer");
        assert_eq!(load(&p), Some(new.clone()));
        let newer = Usage {
            observed_ms: 200,
            seven_day: None,
            ..new.clone()
        };
        assert!(save_if_newer(&p, &newer).unwrap());
        // The missing week window is carried over from the saved one.
        assert_eq!(
            load(&p),
            Some(Usage {
                observed_ms: 200,
                ..new
            })
        );
    }
}
