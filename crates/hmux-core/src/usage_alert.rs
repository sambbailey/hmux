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
pub fn text(a: &RedAlert, now_secs: u64, local: impl Fn(u64) -> LocalTime) -> (String, String) {
    let name = match a.window {
        WindowKind::Session => "Session",
        WindowKind::Week => "Week",
    };
    let body = match a.resets_at {
        None => name.to_string(),
        Some(r) => {
            let t = local(r);
            let day = if r.saturating_sub(now_secs) < DAY_SECS {
                String::new()
            } else {
                format!("{} ", WEEKDAYS[usize::from(t.weekday % 7)])
            };
            format!("{name} resets {day}{:02}:{:02}", t.hour, t.minute)
        }
    };
    (format!("Claude usage {}%", a.pct), body)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_000_000;

    fn u(five: Option<(f64, Option<u64>)>, week: Option<(f64, Option<u64>)>) -> Usage {
        let w = |(pct, resets_at)| UsageWindow { pct, resets_at };
        Usage {
            five_hour: five.map(w),
            seven_day: week.map(w),
            observed_ms: NOW * 1000,
            source: Default::default(),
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
