# Usage Red Alert Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Notify the owner once when a Claude usage window turns red.

**Architecture:** Pure decision and text logic in `hmux-core`; `handle_usage` in `hmux-runtime` calls it, persists what was alerted, and raises a banner and a notification center entry.

**Tech Stack:** Rust (workspace crates, `libc` for local time).

**Spec:** `docs/superpowers/specs/2026-12-23-usage-red-alert-design.md`

## Global Constraints
- Red is a rounded percent >= 90 (`CRIT_PCT` in `ui/src/app/usage.ts`).
- Title `Claude usage 92%`; body `Session resets 21:50` / `Week resets Mon 09:00`; no reset time: `Session` / `Week`.
- No new settings, no UI changes.

## Review Focus
- Reset time jitters a few seconds between sources: no second alert (Task 1).
- Reading whose window already reset (old 95% after reset time): no alert (Task 1).
- Alert state file corrupt or missing: alerting still works, no crash (Task 2).
- Restart with the window still red: no repeat (Task 2).
- Clicking the banner (no agent): window comes forward, focused tab unchanged (Task 2).

---

### Task 1: Alert decision and text

**Files:**
- Create: `crates/hmux-core/src/usage_alert.rs` (with its tests)
- Modify: `crates/hmux-core/src/lib.rs` (`pub mod usage_alert;`)

**Interfaces:**
- Consumes: `usage::{Usage, UsageWindow, SAME_WINDOW_SECS}`
- Produces:
  - `pub const RED_PCT: f64 = 90.0;`
  - `pub enum WindowKind { Session, Week }`
  - `pub struct RedAlert { pub window: WindowKind, pub pct: u8, pub resets_at: Option<u64> }`
  - `pub struct Mark { pub resets_at: Option<u64> }`
  - `#[derive(Default, Serialize, Deserialize)] pub struct Alerted { pub five_hour: Option<Mark>, pub seven_day: Option<Mark> }` (also `Clone, PartialEq`)
  - `pub fn due(state: &mut Alerted, usage: &Usage, now_secs: u64) -> Vec<RedAlert>` (Session first)
  - `pub struct LocalTime { pub weekday: u8 /* 0 = Sunday */, pub hour: u8, pub minute: u8 }`
  - `pub fn text(a: &RedAlert, now_secs: u64, local: impl Fn(u64) -> LocalTime) -> (String, String)`

Rules for `due`, per window:
- A mark with a reset time is cleared when `now_secs >= resets_at`, or the reading's reset time is more than `SAME_WINDOW_SECS` later.
- A mark without one is cleared when the reading is below red; a reading that brings a reset time gives it to the mark.
- Alert when red, unmarked, and the reading's reset time (if any) is after `now_secs`; then mark.
- A window absent from the reading leaves its mark alone.

`text`: `HH:mm` when the reset is under 24 h away, else `Ddd HH:mm`.

- [ ] **Step 1: Write failing tests** (`NOW = 1_000_000`; `u(five, week)` builds a `Usage` from `(pct, Option<resets_at>)`)

```rust
#[test]
fn red_alerts_once_per_window() {
    let mut s = Alerted::default();
    let r = Some(NOW + 3600);
    assert!(due(&mut s, &u(Some((89.4, r)), None), NOW).is_empty());
    let a = due(&mut s, &u(Some((89.5, r)), None), NOW);
    assert_eq!(a, vec![RedAlert { window: WindowKind::Session, pct: 90, resets_at: r }]);
    assert!(due(&mut s, &u(Some((95.0, r)), None), NOW).is_empty());
    assert!(due(&mut s, &u(Some((50.0, r)), None), NOW).is_empty());
    assert!(due(&mut s, &u(Some((95.0, Some(NOW + 3605))), None), NOW).is_empty(), "jitter");
    let next = Some(NOW + 3600 + 18_000);
    assert_eq!(due(&mut s, &u(Some((91.0, next)), None), NOW + 3700).len(), 1);
}

#[test]
fn windows_are_independent() {
    let mut s = Alerted::default();
    let a = due(&mut s, &u(Some((92.0, Some(NOW + 60))), Some((93.0, Some(NOW + 900)))), NOW);
    assert_eq!(a.iter().map(|x| x.window).collect::<Vec<_>>(), [WindowKind::Session, WindowKind::Week]);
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
    let at = |_| LocalTime { weekday: 1, hour: 9, minute: 0 };
    let a = |window, resets_at| RedAlert { window, pct: 92, resets_at };
    assert_eq!(text(&a(WindowKind::Session, Some(NOW + 60)), NOW, at),
        ("Claude usage 92%".into(), "Session resets 09:00".into()));
    assert_eq!(text(&a(WindowKind::Week, Some(NOW + 90_000)), NOW, at).1, "Week resets Mon 09:00");
    assert_eq!(text(&a(WindowKind::Week, None), NOW, at).1, "Week");
}
```

- [ ] **Step 2:** `cargo test -p hmux-core usage_alert` — fails to compile.
- [ ] **Step 3:** Implement to the interfaces and rules above.
- [ ] **Step 4:** Same command — 5 tests pass.
- [ ] **Step 5:** Commit `feat(core): decide when plan usage turns red`.

### Task 2: Deliver the alert

**Files:**
- Modify: `crates/hmux-runtime/src/hooks_runtime.rs` (`handle_usage`, tests)
- Modify: `crates/hmux-runtime/src/app_state.rs` (new field `pub usage_alert_lock: Mutex<()>`)
- Modify: `src-tauri/src/lib.rs` (`on_banner_click`)

**Interfaces:**
- Consumes: Task 1 `due`, `text`, `Alerted`, `LocalTime`.
- Produces: `fn alert_red_usage(state: &CoreState, usage: &Usage, sink: &mut impl EventSink)`, called by `handle_usage` with the stored (merged) usage after `usage_changed`.

Behaviour of `alert_red_usage`:
- `usage_meter` setting off: return.
- Under `usage_alert_lock`: load `Alerted` from `state.paths.data_dir.join("usage-alerts.json")` (missing or unreadable = default), run `due`, save with `hmux_core::atomic::write` when changed; log a failed save.
- Local time comes from `libc::localtime_r`.
- Per alert: `banners` on → `state.notifier.notify(Banner { agent_id: String::new(), ticket: None, .. })`, `sound = settings.sound && state.sound_gate.allow(..)`. Regardless: `sink.agent_toast(AgentToastEvent { agent_id: None, kind: "needs-you".into(), sound: false, toast: false, ticket: None, .. })`. Log one `eventlog` line.

`on_banner_click`: no ticket and empty `agent_id` → show, unminimize and focus the main window only; do not call `focus_agent`.

- [ ] **Step 1: Write failing tests** in `hooks_runtime.rs` tests. Give `UsageSink` a second field collecting `agent_toast` events (keep `.0`); `red(ms, pct)` is `usage(ms, pct)` with `resets_at: Some(4_000_000_000)`.

```rust
#[test]
fn red_usage_notifies_once_even_after_restart() {
    let f = fixture();
    let mut sink = UsageSink::default();
    handle_usage(&f.state, red(1, 92.0), &mut sink);
    handle_usage(&f.state, red(2, 93.0), &mut sink);
    assert_eq!(f.banners.lock().unwrap().len(), 1);
    assert_eq!(f.banners.lock().unwrap()[0].title, "Claude usage 92%");
    assert_eq!(f.banners.lock().unwrap()[0].agent_id, "");
    assert_eq!(sink.1.len(), 1);
    assert!(!sink.1[0].toast && sink.1[0].agent_id.is_none());

    // Restart: same data dir, fresh state.
    let paths = f.state.paths.clone();
    let fake = FakeNotifier::default();
    let banners = fake.0.clone();
    let state = CoreState::new(Store::load(&paths.store).unwrap(), paths, Box::new(fake));
    handle_usage(&state, red(3, 94.0), &mut sink);
    assert!(banners.lock().unwrap().is_empty());
}

#[test]
fn red_usage_with_banners_off_only_records() {
    let f = fixture();
    f.state.settings.lock().unwrap().banners = false;
    let mut sink = UsageSink::default();
    handle_usage(&f.state, red(1, 92.0), &mut sink);
    assert!(f.banners.lock().unwrap().is_empty());
    assert_eq!(sink.1.len(), 1);
}

#[test]
fn corrupt_alert_state_still_alerts() {
    let f = fixture();
    std::fs::write(f.state.paths.data_dir.join("usage-alerts.json"), "{nope").unwrap();
    handle_usage(&f.state, red(1, 92.0), &mut UsageSink::default());
    assert_eq!(f.banners.lock().unwrap().len(), 1);
}
```

- [ ] **Step 2:** `cargo test -p hmux-runtime red_usage corrupt_alert` (run each filter) — fails.
- [ ] **Step 3:** Implement the behaviour above.
- [ ] **Step 4:** `cargo test --workspace` — all pass.
- [ ] **Step 5:** Commit `feat(runtime): notify when plan usage turns red`.
