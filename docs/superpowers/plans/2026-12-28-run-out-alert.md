# Run-out Alert Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Notify the owner when the session or weekly limit is forecast to run out before its reset.

**Architecture:** `hmux-core::usage_alert` gains the once-per-window marks and text. `hooks_runtime::handle_usage` reads the existing verdicts through `CoreState::usage_history_view` and delivers as the 90% alert does.

**Tech Stack:** Rust.

**Spec:** `docs/superpowers/specs/2026-12-28-run-out-alert-design.md`

## Global Constraints
- Titles exactly `Claude session running out` / `Claude week running out`; body `Runs out ~14:15, resets 15:30`, weekday (`Mon `) before a time 24 h or more away.
- Any run-out triggers. Once per window, kept across restarts in `usage-alerts.json`.
- Banner and sound settings apply; nothing when `usage_meter` is off. No new settings or UI. 90% alert and forecast unchanged.

## Review Focus
- Forecast wobbles out and back in: no second alert (Task 1).
- Reset time jitters by seconds: same window, no second alert (Task 1).
- Old `usage-alerts.json` without the new fields: loads, 90% marks kept (Task 1).
- Usage pushes every few seconds: history is read at most once a minute (Task 2).
- Window already at 100%: only the 90% alert (Task 2, verdict is `Reached`, not `HitsLimit`).

---

### Task 1: Marks and text in core

**Files:** Modify `crates/hmux-core/src/usage_alert.rs` (code and tests)

**Interfaces produced:**
- `Alerted` gains `#[serde(default)] five_hour_out: Option<Mark>`, `seven_day_out: Option<Mark>`
- `pub struct RunOut { pub window: WindowKind, pub at: u64, pub resets_at: u64 }` (unix secs)
- `pub fn due_run_out(state: &mut Alerted, out: &RunOut, now_secs: u64) -> bool`: false if `resets_at <= now_secs`, or a mark exists with `now_secs < mark.resets_at` and `out.resets_at <= mark.resets_at + SAME_WINDOW_SECS`; else sets the mark and returns true.
- `pub fn run_out_text(out: &RunOut, now_secs: u64, local: impl Fn(u64) -> LocalTime) -> (String, String)`: run-out time as `ui/src/app/usage.ts` rounds it: under 30 min away exact with no `~`; else nearest quarter hour (of unix time), one step back if that is `>= resets_at`, prefixed `~`. Factor the existing day-prefix formatting out of `text` and use it for both times.

- [ ] **Step 1: Write failing tests**

```rust
#[test]
fn run_out_alerts_once_per_window() {
    let mut s = Alerted::default();
    let o = |resets_at| RunOut { window: WindowKind::Session, at: NOW + 1800, resets_at };
    assert!(due_run_out(&mut s, &o(NOW + 3600), NOW));
    assert!(!due_run_out(&mut s, &o(NOW + 3600), NOW + 60));
    assert!(!due_run_out(&mut s, &o(NOW + 3605), NOW + 60), "jitter");
    assert!(due_run_out(&mut s, &o(NOW + 3600 + 18_000), NOW + 3700));
    let week = RunOut { window: WindowKind::Week, ..o(NOW + 3600 + 18_000) };
    assert!(due_run_out(&mut s, &week, NOW + 3700), "windows are independent");
}

#[test]
fn a_reset_window_has_no_run_out() {
    let out = RunOut { window: WindowKind::Session, at: NOW, resets_at: NOW };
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
    let o = |window, at, resets_at| RunOut { window, at, resets_at };
    let body = |out: RunOut| run_out_text(&out, now, utc).1;
    let s = WindowKind::Session;
    assert_eq!(run_out_text(&o(s, t(14, 11), t(15, 30)), now, utc).0, "Claude session running out");
    assert_eq!(body(o(s, t(14, 11), t(15, 30))), "Runs out ~14:15, resets 15:30");
    assert_eq!(body(o(s, t(12, 20), t(15, 30))), "Runs out 12:20, resets 15:30");
    assert_eq!(body(o(s, t(14, 11), t(14, 14))), "Runs out ~14:00, resets 14:14");
    let w = o(WindowKind::Week, t(48 + 9, 0), t(72 + 9, 0));
    assert_eq!(run_out_text(&w, now, utc).0, "Claude week running out");
    // Day 100 is a Saturday.
    assert_eq!(body(w), "Runs out ~Mon 09:00, resets Tue 09:00");
}
```

- [ ] **Step 2:** `cargo test -p hmux-core usage_alert` — FAIL (`RunOut` not found). Add `serde_json` to dev-dependencies only if the crate lacks it.
- [ ] **Step 3:** Implement per the signatures above.
- [ ] **Step 4:** Same command — PASS.
- [ ] **Step 5:** `git commit -m "feat(usage): marks and wording for run-out alerts"`

### Task 2: Raise the alert

**Files:** Modify `crates/hmux-runtime/src/hooks_runtime.rs` (code and tests), `crates/hmux-runtime/src/app_state.rs` (one field)

**Interfaces:**
- Consumes: Task 1; `CoreState::usage_history_view(&[], now_ms)` with `.session_verdict` / `.verdict`, `VerdictDto::HitsLimit { at_ms, resets_at_ms }`.
- Produces: `CoreState.run_out_checked_ms: AtomicU64` (starts 0); `fn alert_run_out(state, sink)`, called from `handle_usage` after `alert_red_usage`.

Behaviour of `alert_run_out`: return if `usage_meter` is off or less than 60_000 ms since `run_out_checked_ms`; store now; read the view; under `usage_alert_lock` load, `due_run_out` for Session then Week, save if changed. Deliver each through one helper `deliver_usage_alert(state, title, body, sink)` extracted from `alert_red_usage` (banner, sound gate, log line, center entry).

- [ ] **Step 1: Write failing tests** beside `red_usage_notifies_once_even_after_restart`

```rust
/// Weekly readings an hour apart, two days into the week, ending at `pct`.
fn burn_week(f: &Fixture, sink: &mut UsageSink, pct: f64) {
    f.state.start_usage_history();
    let now = now_ms();
    for k in (0..6u64).rev() {
        f.state.run_out_checked_ms.store(0, Ordering::Relaxed);
        handle_usage(&f.state, Usage {
            five_hour: None,
            seven_day: Some(hmux_core::usage::UsageWindow {
                pct: pct - k as f64,
                resets_at: Some(now / 1000 + 5 * 86_400),
            }),
            observed_ms: now - k * 3_600_000,
            source: Default::default(),
        }, sink);
    }
}

#[test]
fn a_forecast_run_out_notifies_once() {
    let f = fixture();
    let mut sink = UsageSink::default();
    burn_week(&f, &mut sink, 60.0);
    let banners = f.banners.lock().unwrap();
    assert_eq!(banners.len(), 1);
    assert_eq!(banners[0].title, "Claude week running out");
    assert!(banners[0].body.starts_with("Runs out ~"));
    assert_eq!(sink.1.len(), 1);
}

#[test]
fn a_pace_that_lasts_is_quiet() {
    let f = fixture();
    burn_week(&f, &mut UsageSink::default(), 10.0);
    assert!(f.banners.lock().unwrap().is_empty());
}

#[test]
fn run_out_is_checked_once_a_minute() {
    let f = fixture();
    let mut sink = UsageSink::default();
    f.state.run_out_checked_ms.store(now_ms(), Ordering::Relaxed);
    let at = f.state.run_out_checked_ms.load(Ordering::Relaxed);
    handle_usage(&f.state, usage(1, 10.0), &mut sink);
    assert_eq!(f.state.run_out_checked_ms.load(Ordering::Relaxed), at);
}
```

- [ ] **Step 2:** `cargo test -p hmux-runtime run_out` — FAIL (no field `run_out_checked_ms`).
- [ ] **Step 3:** Implement. If `a_forecast_run_out_notifies_once` sees too few stored samples, check `MIN_SAMPLES` / `MIN_ELAPSED_MS` and the recorder's accept rule and adjust the test's readings, not the product constants.
- [ ] **Step 4:** `cargo test -p hmux-core -p hmux-runtime` — PASS.
- [ ] **Step 5:** `git commit -m "feat(usage): notify when a limit is forecast to run out early"`
