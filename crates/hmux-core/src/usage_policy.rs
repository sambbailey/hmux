//! When to poll `get_usage` (pure; no clock, no I/O). The poller in
//! `src-tauri` feeds it the current state.

/// Foreground-minimum between manual refreshes.
pub const MANUAL_FLOOR_MS: u64 = 30_000;
/// Background poll interval.
pub const BACKGROUND_MS: u64 = 5 * 60_000;
/// Longest gap between polls, however steadily statusLine pushes arrive:
/// a push is stamped on arrival but may carry a stale cached snapshot.
pub const MAX_POLL_GAP_MS: u64 = 5 * 60_000;
/// First backoff step and the cap, in seconds.
pub const BACKOFF_FIRST_SECS: u64 = 120;
pub const BACKOFF_CAP_SECS: u64 = 2 * 3600;

/// Everything [`is_due`] needs, in epoch ms.
#[derive(Debug, Clone, Default)]
pub struct PollInputs {
    pub now_ms: u64,
    /// When the newest statusLine push arrived.
    pub last_push_ms: Option<u64>,
    /// When the last poll started.
    pub last_poll_ms: Option<u64>,
    /// App window active, or the usage card open.
    pub foreground: bool,
    /// Foreground interval setting: 1, 2 or 5.
    pub interval_min: u8,
    /// "Check usage in the background".
    pub background_enabled: bool,
    pub backoff_until_ms: Option<u64>,
    /// A known window's `resets_at` has passed.
    pub window_reset: bool,
    pub in_flight: bool,
}

/// Foreground: `interval_min` minutes. Background: 5 minutes.
pub fn poll_interval_ms(foreground: bool, interval_min: u8) -> u64 {
    if foreground {
        u64::from(interval_min) * 60_000
    } else {
        BACKGROUND_MS
    }
}

/// Whether to start a poll now.
pub fn is_due(i: &PollInputs) -> bool {
    if i.in_flight || i.backoff_until_ms.is_some_and(|b| b > i.now_ms) {
        return false;
    }
    if !i.foreground && !i.background_enabled {
        return false;
    }
    if i.window_reset {
        return true;
    }
    if i.last_poll_ms.is_none_or(|t| i.now_ms.saturating_sub(t) >= MAX_POLL_GAP_MS) {
        return true;
    }
    let interval = poll_interval_ms(i.foreground, i.interval_min);
    let recent = |t: Option<u64>| t.is_some_and(|t| i.now_ms.saturating_sub(t) < interval);
    !recent(i.last_push_ms) && !recent(i.last_poll_ms)
}

/// Manual ↻ Refresh needs 30 s since the last poll.
pub fn manual_refresh_allowed(now_ms: u64, last_poll_ms: Option<u64>) -> bool {
    last_poll_ms.is_none_or(|t| now_ms.saturating_sub(t) >= MANUAL_FLOOR_MS)
}

/// Backoff after `consecutive_failures` (≥ 1): 120 s doubling, capped at 2 h;
/// a larger `retry-after` wins (still capped).
pub fn backoff_delay_secs(consecutive_failures: u32, retry_after_secs: Option<u64>) -> u64 {
    let step = consecutive_failures.saturating_sub(1).min(16);
    let base = BACKOFF_FIRST_SECS << step;
    base.max(retry_after_secs.unwrap_or(0)).min(BACKOFF_CAP_SECS)
}

/// Epoch ms of the next poll if nothing changes (for "next check in 4m").
pub fn next_check_ms(i: &PollInputs) -> u64 {
    let interval = poll_interval_ms(i.foreground, i.interval_min);
    let gate = [i.last_poll_ms, i.last_push_ms]
        .into_iter()
        .flatten()
        .map(|t| t + interval)
        .max();
    // Pushes never hold polling off for more than MAX_POLL_GAP_MS.
    let gate = match (gate, i.last_poll_ms) {
        (Some(g), Some(p)) => Some(g.min(p + MAX_POLL_GAP_MS)),
        (g, _) => g,
    };
    [gate, i.backoff_until_ms].into_iter().flatten().max().unwrap_or(i.now_ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: u64 = 60_000;

    fn base() -> PollInputs {
        PollInputs {
            now_ms: 10 * MIN,
            last_push_ms: None,
            last_poll_ms: Some(8 * MIN),
            foreground: true,
            interval_min: 1,
            background_enabled: true,
            backoff_until_ms: None,
            window_reset: false,
            in_flight: false,
        }
    }

    #[test]
    fn intervals() {
        assert_eq!(poll_interval_ms(true, 1), MIN);
        assert_eq!(poll_interval_ms(true, 2), 2 * MIN);
        assert_eq!(poll_interval_ms(true, 5), 5 * MIN);
        assert_eq!(poll_interval_ms(false, 1), 5 * MIN);
    }

    #[test]
    fn foreground_due_after_interval() {
        let mut i = base();
        i.last_poll_ms = Some(10 * MIN - 59_999);
        assert!(!is_due(&i));
        i.last_poll_ms = Some(9 * MIN);
        assert!(is_due(&i));
        i.last_poll_ms = None;
        assert!(is_due(&i), "never polled");
    }

    #[test]
    fn background_due_after_five_min() {
        let mut i = base();
        i.foreground = false;
        i.last_poll_ms = Some(10 * MIN - 4 * MIN);
        assert!(!is_due(&i));
        i.last_poll_ms = Some(5 * MIN);
        assert!(is_due(&i));
    }

    #[test]
    fn background_disabled_never_due_in_background() {
        let mut i = base();
        i.foreground = false;
        i.background_enabled = false;
        i.last_poll_ms = None;
        i.window_reset = true;
        assert!(!is_due(&i));
        i.foreground = true;
        assert!(is_due(&i), "foreground still polls");
    }

    #[test]
    fn skipped_when_push_within_interval() {
        let mut i = base();
        i.last_push_ms = Some(10 * MIN - 30_000);
        assert!(!is_due(&i));
        i.last_push_ms = Some(10 * MIN - MIN);
        assert!(is_due(&i), "push exactly one interval ago is stale");
    }

    #[test]
    fn due_right_after_reset() {
        let mut i = base();
        i.last_poll_ms = Some(10 * MIN - 5_000);
        i.window_reset = true;
        assert!(is_due(&i));
        i.in_flight = true;
        assert!(!is_due(&i));
        i.in_flight = false;
        i.backoff_until_ms = Some(11 * MIN);
        assert!(!is_due(&i));
    }

    #[test]
    fn never_due_while_in_flight_or_backing_off() {
        let mut i = base();
        i.in_flight = true;
        assert!(!is_due(&i));
        i.in_flight = false;
        i.backoff_until_ms = Some(10 * MIN + 1);
        assert!(!is_due(&i));
        i.backoff_until_ms = Some(10 * MIN);
        assert!(is_due(&i), "backoff over at the boundary");
    }

    #[test]
    fn manual_refresh_floor_30s() {
        assert!(!manual_refresh_allowed(100_000, Some(100_000 - 29_999)));
        assert!(manual_refresh_allowed(100_000, Some(100_000 - 30_000)));
        assert!(manual_refresh_allowed(100_000, None));
    }

    #[test]
    fn backoff_doubles_to_cap() {
        let got: Vec<u64> = [1, 2, 3, 4, 5, 6, 7, 40, u32::MAX]
            .iter()
            .map(|n| backoff_delay_secs(*n, None))
            .collect();
        assert_eq!(got, vec![120, 240, 480, 960, 1920, 3840, 7200, 7200, 7200]);
    }

    #[test]
    fn retry_after_honoured_and_capped() {
        assert_eq!(backoff_delay_secs(1, Some(600)), 600);
        assert_eq!(backoff_delay_secs(3, Some(60)), 480, "smaller retry-after loses");
        assert_eq!(backoff_delay_secs(1, Some(99_999)), 7200);
    }

    #[test]
    fn next_check_is_the_latest_gate() {
        let mut i = base(); // last poll 8 min, interval 1 min
        assert_eq!(next_check_ms(&i), 9 * MIN);
        i.last_push_ms = Some(9 * MIN + 30_000);
        assert_eq!(next_check_ms(&i), 10 * MIN + 30_000);
        i.backoff_until_ms = Some(20 * MIN);
        assert_eq!(next_check_ms(&i), 20 * MIN);
        i.backoff_until_ms = None;
        i.last_push_ms = None;
        i.last_poll_ms = None;
        assert_eq!(next_check_ms(&i), i.now_ms, "never polled → now");
    }

    #[test]
    fn steady_pushes_cannot_suppress_polling_forever() {
        // A statusLine push is stamped when it arrives, but it can carry a
        // stale cached snapshot; sessions push every few seconds, so polling
        // must still happen once the last poll is MAX_POLL_GAP_MS old.
        let mut i = base();
        i.last_push_ms = Some(10 * MIN - 5_000);
        i.last_poll_ms = Some(10 * MIN - MAX_POLL_GAP_MS + 1);
        assert!(!is_due(&i));
        i.last_poll_ms = Some(10 * MIN - MAX_POLL_GAP_MS);
        assert!(is_due(&i));
        i.foreground = false;
        assert!(is_due(&i), "in the background too");
        i.last_poll_ms = None;
        assert!(is_due(&i), "never polled, however fresh the pushes");
    }

    #[test]
    fn next_check_is_capped_by_the_poll_gap() {
        let mut i = base();
        i.last_poll_ms = Some(9 * MIN);
        i.last_push_ms = Some(10 * MIN - 1_000); // would gate until 11 min
        assert_eq!(next_check_ms(&i), 11 * MIN - 1_000);
        i.last_poll_ms = Some(10 * MIN - MAX_POLL_GAP_MS - 1);
        i.backoff_until_ms = None;
        assert_eq!(next_check_ms(&i), 10 * MIN - 1, "already overdue");
        i.backoff_until_ms = Some(20 * MIN);
        assert_eq!(next_check_ms(&i), 20 * MIN, "backoff still wins");
    }
}
