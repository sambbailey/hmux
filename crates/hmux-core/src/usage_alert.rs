//! When to tell the owner plan usage turned red, and what to say: once per
//! window. Pure; the runtime saves [`Alerted`] and delivers.

use serde::{Deserialize, Serialize};

use crate::usage::{Usage, UsageWindow, SAME_WINDOW_SECS};

/// Rounded percent from which a window is red (the meter's `CRIT_PCT`).
pub const RED_PCT: f64 = 90.0;

const DAY_SECS: u64 = 24 * 60 * 60;
const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowKind {
    Session,
    Week,
}

/// A window that just turned red.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RedAlert {
    pub window: WindowKind,
    pub pct: u8,
    /// Unix seconds.
    pub resets_at: Option<u64>,
}

/// An alert already raised for a window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mark {
    pub resets_at: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Alerted {
    #[serde(default)]
    pub five_hour: Option<Mark>,
    #[serde(default)]
    pub seven_day: Option<Mark>,
    /// Windows already told they will run out early.
    #[serde(default)]
    pub five_hour_out: Option<Mark>,
    #[serde(default)]
    pub seven_day_out: Option<Mark>,
}

/// A window forecast to run out before it resets. Times are unix seconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunOut {
    pub window: WindowKind,
    pub at: u64,
    pub resets_at: u64,
}

/// A run-out this close is told to the minute, else to the quarter hour
/// (as the meter shows it, `ui/src/app/usage.ts`).
const EXACT_WITHIN_SECS: u64 = 30 * 60;
const TIME_STEP_SECS: u64 = 15 * 60;

/// Whether `out` is new for its window, marking it if so.
pub fn due_run_out(state: &mut Alerted, out: &RunOut, now_secs: u64) -> bool {
    let mark = match out.window {
        WindowKind::Session => &mut state.five_hour_out,
        WindowKind::Week => &mut state.seven_day_out,
    };
    let told = mark
        .as_ref()
        .and_then(|m| m.resets_at)
        .is_some_and(|r| now_secs < r && out.resets_at <= r + SAME_WINDOW_SECS);
    if told || out.resets_at <= now_secs {
        return false;
    }
    *mark = Some(Mark {
        resets_at: Some(out.resets_at),
    });
    true
}

/// The alerts `usage` calls for (Session first), updating `state`.
pub fn due(state: &mut Alerted, usage: &Usage, now_secs: u64) -> Vec<RedAlert> {
    [
        (WindowKind::Session, &usage.five_hour, &mut state.five_hour),
        (WindowKind::Week, &usage.seven_day, &mut state.seven_day),
    ]
    .into_iter()
    .filter_map(|(kind, w, mark)| due_window(kind, w.as_ref()?, mark, now_secs))
    .collect()
}

fn due_window(
    window: WindowKind,
    w: &UsageWindow,
    mark: &mut Option<Mark>,
    now_secs: u64,
) -> Option<RedAlert> {
    let pct = w.pct.round();
    let red = pct >= RED_PCT;
    if let Some(m) = mark {
        let over = match m.resets_at {
            Some(r) => now_secs >= r || w.resets_at.is_some_and(|n| n > r + SAME_WINDOW_SECS),
            None => !red,
        };
        if over {
            *mark = None;
        } else if m.resets_at.is_none() {
            m.resets_at = w.resets_at;
        }
    }
    if !red || mark.is_some() || w.resets_at.is_some_and(|r| r <= now_secs) {
        return None;
    }
    *mark = Some(Mark {
        resets_at: w.resets_at,
    });
    Some(RedAlert {
        window,
        pct: pct.min(100.0) as u8,
        resets_at: w.resets_at,
    })
}

/// A wall-clock time on this machine.
pub struct LocalTime {
    /// 0 = Sunday.
    pub weekday: u8,
    pub hour: u8,
    pub minute: u8,
}

/// `(title, body)`: "Claude usage 92%", "Session resets 21:50".
/// The app knows a remote's usage alert by its title (`USAGE_ALERT` in
/// `ui/src/app/transport-routing.ts`): change both.
pub fn text(a: &RedAlert, now_secs: u64, local: impl Fn(u64) -> LocalTime) -> (String, String) {
    let name = match a.window {
        WindowKind::Session => "Session",
        WindowKind::Week => "Week",
    };
    let body = match a.resets_at {
        None => name.to_string(),
        Some(r) => format!("{name} resets {}", when(r, now_secs, local)),
    };
    (format!("Claude usage {}%", a.pct), body)
}

/// `(title, body)`: "Claude session running out", "Runs out ~14:15, resets 15:30".
/// The app knows these titles too, see [`text`].
pub fn run_out_text(
    out: &RunOut,
    now_secs: u64,
    local: impl Fn(u64) -> LocalTime,
) -> (String, String) {
    let name = match out.window {
        WindowKind::Session => "session",
        WindowKind::Week => "week",
    };
    let (at, about) = if out.at.saturating_sub(now_secs) < EXACT_WITHIN_SECS {
        (out.at, "")
    } else {
        let near = (out.at + TIME_STEP_SECS / 2) / TIME_STEP_SECS * TIME_STEP_SECS;
        let before = if near < out.resets_at {
            near
        } else {
            near - TIME_STEP_SECS
        };
        (before, "~")
    };
    (
        format!("Claude {name} running out"),
        format!(
            "Runs out {about}{}, resets {}",
            when(at, now_secs, &local),
            when(out.resets_at, now_secs, &local)
        ),
    )
}

/// "21:50", with the weekday ("Mon 09:00") from a day away.
fn when(at: u64, now_secs: u64, local: impl Fn(u64) -> LocalTime) -> String {
    let t = local(at);
    let day = if at.saturating_sub(now_secs) < DAY_SECS {
        String::new()
    } else {
        format!("{} ", WEEKDAYS[usize::from(t.weekday % 7)])
    };
    format!("{day}{:02}:{:02}", t.hour, t.minute)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_000_000;

    fn u(five: Option<(f64, Option<u64>)>, week: Option<(f64, Option<u64>)>) -> Usage {
        let w = |(pct, resets_at)| UsageWindow {
            poll_only: false,
            pct,
            resets_at,
        };
        Usage {
            five_hour: five.map(w),
            seven_day: week.map(w),
            observed_ms: NOW * 1000,
            source: Default::default(),
            no_session: false,
        }
    }

    #[test]
    fn red_alerts_once_per_window() {
        let mut s = Alerted::default();
        let r = Some(NOW + 3600);
        assert!(due(&mut s, &u(Some((89.4, r)), None), NOW).is_empty());
        let a = due(&mut s, &u(Some((89.5, r)), None), NOW);
        assert_eq!(
            a,
            vec![RedAlert {
                window: WindowKind::Session,
                pct: 90,
                resets_at: r
            }]
        );
        assert!(due(&mut s, &u(Some((95.0, r)), None), NOW).is_empty());
        assert!(due(&mut s, &u(Some((50.0, r)), None), NOW).is_empty());
        assert!(
            due(&mut s, &u(Some((95.0, Some(NOW + 3605))), None), NOW).is_empty(),
            "jitter"
        );
        let next = Some(NOW + 3600 + 18_000);
        assert_eq!(
            due(&mut s, &u(Some((91.0, next)), None), NOW + 3700).len(),
            1
        );
    }

    #[test]
    fn windows_are_independent() {
        let mut s = Alerted::default();
        let a = due(
            &mut s,
            &u(Some((92.0, Some(NOW + 60))), Some((93.0, Some(NOW + 900)))),
            NOW,
        );
        assert_eq!(
            a.iter().map(|x| x.window).collect::<Vec<_>>(),
            [WindowKind::Session, WindowKind::Week]
        );
    }

    #[test]
    fn a_window_already_reset_does_not_alert() {
        let mut s = Alerted::default();
        assert!(due(&mut s, &u(Some((95.0, Some(NOW - 1))), None), NOW).is_empty());
    }

    #[test]
    fn without_a_reset_time_rearms_below_red() {
        let mut s = Alerted::default();
        assert_eq!(due(&mut s, &u(Some((95.0, None)), None), NOW).len(), 1);
        assert!(due(&mut s, &u(Some((95.0, None)), None), NOW).is_empty());
        assert!(due(&mut s, &u(Some((80.0, None)), None), NOW).is_empty());
        assert_eq!(due(&mut s, &u(Some((95.0, None)), None), NOW).len(), 1);
    }

    #[test]
    fn run_out_alerts_once_per_window() {
        let mut s = Alerted::default();
        let o = |resets_at| RunOut {
            window: WindowKind::Session,
            at: NOW + 1800,
            resets_at,
        };
        assert!(due_run_out(&mut s, &o(NOW + 3600), NOW));
        assert!(!due_run_out(&mut s, &o(NOW + 3600), NOW + 60));
        assert!(!due_run_out(&mut s, &o(NOW + 3605), NOW + 60), "jitter");
        assert!(due_run_out(&mut s, &o(NOW + 3600 + 18_000), NOW + 3700));
        let week = RunOut {
            window: WindowKind::Week,
            ..o(NOW + 3600 + 18_000)
        };
        assert!(
            due_run_out(&mut s, &week, NOW + 3700),
            "windows are independent"
        );
    }

    #[test]
    fn a_reset_window_has_no_run_out() {
        let out = RunOut {
            window: WindowKind::Session,
            at: NOW,
            resets_at: NOW,
        };
        assert!(!due_run_out(&mut Alerted::default(), &out, NOW));
    }

    #[test]
    fn old_alert_file_keeps_its_marks() {
        let s: Alerted = serde_json::from_str(r#"{"five_hour":{"resets_at":5}}"#).unwrap();
        assert_eq!(s.five_hour, Some(Mark { resets_at: Some(5) }));
        assert_eq!(s.five_hour_out, None);
    }

    #[test]
    fn run_out_wording_and_rounding() {
        // UTC clock, so the figures can be read off the unix time.
        let utc = |t: u64| LocalTime {
            weekday: ((t / DAY_SECS + 4) % 7) as u8,
            hour: (t / 3600 % 24) as u8,
            minute: (t / 60 % 60) as u8,
        };
        let now = 100 * DAY_SECS + 12 * 3600;
        let t = |h: u64, m: u64| 100 * DAY_SECS + h * 3600 + m * 60;
        let o = |window, at, resets_at| RunOut {
            window,
            at,
            resets_at,
        };
        let body = |out: RunOut| run_out_text(&out, now, utc).1;
        let s = WindowKind::Session;
        assert_eq!(
            run_out_text(&o(s, t(14, 11), t(15, 30)), now, utc).0,
            "Claude session running out"
        );
        assert_eq!(
            body(o(s, t(14, 11), t(15, 30))),
            "Runs out ~14:15, resets 15:30"
        );
        assert_eq!(
            body(o(s, t(12, 20), t(15, 30))),
            "Runs out 12:20, resets 15:30"
        );
        assert_eq!(
            body(o(s, t(14, 11), t(14, 14))),
            "Runs out ~14:00, resets 14:14"
        );
        let w = o(WindowKind::Week, t(48 + 9, 0), t(72 + 9, 0));
        assert_eq!(run_out_text(&w, now, utc).0, "Claude week running out");
        // Day 100 is a Saturday.
        assert_eq!(body(w), "Runs out ~Mon 09:00, resets Tue 09:00");
    }

    #[test]
    fn alert_text() {
        let at = |_| LocalTime {
            weekday: 1,
            hour: 9,
            minute: 0,
        };
        let a = |window, resets_at| RedAlert {
            window,
            pct: 92,
            resets_at,
        };
        assert_eq!(
            text(&a(WindowKind::Session, Some(NOW + 60)), NOW, at),
            ("Claude usage 92%".into(), "Session resets 09:00".into())
        );
        assert_eq!(
            text(&a(WindowKind::Week, Some(NOW + 90_000)), NOW, at).1,
            "Week resets Mon 09:00"
        );
        assert_eq!(text(&a(WindowKind::Week, None), NOW, at).1, "Week");
    }
}
