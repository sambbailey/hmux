# Mac Sleep Prevention Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Keep the Mac from idle-sleeping while a local agent works.

**Architecture:** `hmux-runtime` decides (pure functions over a snapshot of each agent's work). The desktop app runs a 5-second loop that starts or ends one `NSProcessInfo` activity when the answer changes. The daemon never starts the loop.

**Tech Stack:** Rust, `objc2-foundation` 0.3 (already a dependency of `src-tauri`).

**Spec:** `docs/superpowers/specs/2026-12-27-mac-sleep-prevention-design.md`

## Global Constraints

- Usage-limit waits keep the Mac awake only if the reset is at most 5 hours away.
- A background command counts for 2 hours from its start.
- Release 60 seconds after the last work ends. Check every 5 seconds.
- Setting `keepAwake` in `settings.json`, default on, not in the Settings window. Read at startup, so editing the file needs a restart of hmux.
- Activity option `IdleSystemSleepDisabled` only (the screen may turn off); reason `hmux: agents working`.
- No new dependencies, no UI changes, nothing in `hmux-daemon`.
- Work in `.worktrees/mac-sleep-prevention`, branch `feat/mac-sleep-prevention`.

## Review Focus

- A Stopped agent with leftover subagents, teammates or limit wait: doesn't keep the Mac awake (Task 1).
- A limit wait whose reset has already passed while the agent is Running: awake (Task 1).
- Saving Settings from the window with `keepAwake: false` in the file: stays off (Task 1).
- System clock moves backwards during the release delay: no panic, still releases later (Task 1).
- The loop never holds two state locks at once: `limit_poll` takes the tabs lock, then `limit_waits` (Task 1, by review).

---

### Task 1: Setting and decision

**Files:**
- Create: `crates/hmux-runtime/src/keep_awake.rs` (with its tests)
- Modify: `crates/hmux-runtime/src/lib.rs` (`pub mod keep_awake;`)
- Modify: `crates/hmux-core/src/settings.rs` (field beside `native_terminal`, default, tests)
- Modify: `SettingsDto` in `ui/src/app` and `settings-panel.component.spec.ts`

**Interfaces:**
- Consumes: `subagents_runtime::has_running(core, id, now_ms)`, `teams_runtime::has_running(core, id)`, `CoreState.limit_waits` (Unix **seconds**), `AcpRuntime::bg_tasks(id) -> Vec<BgTask>` (`state`, `started_ms`), `AppState.acp` (may be unset)
- Produces:
  - `Settings.keep_awake: bool`
  - `pub struct Work { pub status: Status, pub limited_until: Option<u64>, pub helpers: bool, pub bg_started_ms: Vec<u64> }` (`helpers`: a subagent or teammate is running; `bg_started_ms`: running background commands only)
  - `pub fn is_working(w: &Work, now_ms: u64) -> bool`
  - `pub fn any_working(state: &AppState, now_ms: u64) -> bool`: false when the setting is off
  - `#[derive(Default)] pub struct Gate { .. }` with `pub fn update(&mut self, working: bool, now_ms: u64) -> bool`: whether to hold the activity now
  - `pub const TICK: Duration` (5 s)

- [ ] **Step 1: Write the failing setting test**, modelled on the `native_terminal` test in `settings.rs`:

```rust
#[test]
fn keep_awake_is_on_unless_the_file_turns_it_off() {
    let s: Settings = serde_json::from_str("{}").unwrap();
    assert!(s.keep_awake);
    assert!(!serde_json::to_string(&s).unwrap().contains("keepAwake"));
    let off: Settings = serde_json::from_str(r#"{"keepAwake": false}"#).unwrap();
    assert!(!off.keep_awake);
    assert!(serde_json::to_string(&off).unwrap().contains(r#""keepAwake":false"#));
}
```

- [ ] **Step 2: Write the failing decision tests** in `keep_awake.rs`:

```rust
const NOW: u64 = 1_800_000_000_000;
const H: u64 = 3_600_000;

fn work(status: Status) -> Work {
    Work { status, limited_until: None, helpers: false, bg_started_ms: vec![] }
}
fn limited(ms_away: i64) -> Work {
    let at = (NOW as i64 + ms_away) as u64 / 1000;
    Work { limited_until: Some(at), ..work(Status::Running) }
}

#[test]
fn only_running_counts_by_itself() {
    assert!(is_working(&work(Status::Running), NOW));
    for s in [Status::Idle, Status::Done, Status::NeedsYou, Status::Stopped] {
        assert!(!is_working(&work(s), NOW), "{s:?}");
    }
}

#[test]
fn a_limit_wait_counts_up_to_five_hours() {
    assert!(is_working(&limited(5 * H as i64), NOW));
    assert!(!is_working(&limited(5 * H as i64 + 1000), NOW));
    assert!(is_working(&limited(-1000), NOW), "reset passed");
}

#[test]
fn helpers_and_recent_background_commands_count_under_an_idle_lead() {
    assert!(is_working(&Work { helpers: true, ..work(Status::Idle) }, NOW));
    let bg = |age: u64| Work { bg_started_ms: vec![NOW - age], ..work(Status::Idle) };
    assert!(is_working(&bg(2 * H - 1), NOW));
    assert!(!is_working(&bg(2 * H), NOW));
}

#[test]
fn a_stopped_agent_never_counts() {
    let w = Work { helpers: true, bg_started_ms: vec![NOW], limited_until: Some(NOW / 1000 + 60), ..work(Status::Stopped) };
    assert!(!is_working(&w, NOW));
}

#[test]
fn the_gate_releases_a_minute_after_work_ends() {
    let mut g = Gate::default();
    assert!(!g.update(false, NOW));
    assert!(g.update(true, NOW));
    assert!(g.update(false, NOW + 59_999));
    assert!(g.update(true, NOW + 59_999)); // work resumed: the minute starts again
    assert!(g.update(false, NOW + 119_998));
    assert!(!g.update(false, NOW + 119_999));
    assert!(!g.update(false, NOW + 120_500));
}

#[test]
fn the_gate_survives_a_clock_that_moves_back() {
    let mut g = Gate::default();
    g.update(true, NOW);
    assert!(g.update(false, NOW - H));
    assert!(!g.update(false, NOW + 60_000));
}
```

Also add `any_working_reads_the_agents_and_the_setting`, using the crate's existing `AppState` test fixture: one agent Running gives `true`; the same with `settings.keep_awake = false` gives `false`; the agent Idle gives `false`.

- [ ] **Step 3: Run and see them fail**

Run: `cargo test -p hmux-core keep_awake; cargo test -p hmux-runtime keep_awake`
Expected: compile errors (`keep_awake`, `Work` not found).

- [ ] **Step 4: Add the setting.** Same serde attribute as `native_terminal` (`skip_serializing_if = "is_true"`), so the UI's save sends an "off" back unchanged. Doc comment: what it does, and that it isn't in the Settings window.

- [ ] **Step 5: Pin the save path.** The UI already sends every key it received back (`{ ...this.local(), ...change }`), so no code change is needed. Add a test in `ui/src/app/settings-panel.component.spec.ts`: with `keepAwake: false` in the loaded settings, changing another setting calls `updateSettings` with `keepAwake: false`. Add `keepAwake?: boolean` to `SettingsDto`.

- [ ] **Step 6: Implement `keep_awake.rs`.** `any_working` copies agent ids and statuses out of the store lock first, then reads each other source with that lock released. The gate measures the minute from the last `update(true, ..)`.

- [ ] **Step 7: Run the tests**

Run: `cargo test -p hmux-core keep_awake && cargo test -p hmux-runtime keep_awake && npm --prefix ui test -- --watch=false`
Expected: PASS.

- [ ] **Step 8: Commit** `feat(runtime): decide when agents need the Mac awake`

### Task 2: Hold the activity in the desktop app

**Files:**
- Create: `src-tauri/src/keep_awake.rs`
- Modify: `src-tauri/src/lib.rs` (module; start it in `startup` after `boot::start_session_watch`)
- Modify: `docs/remote-daemon.md` (one line: lid closed needs a server; lid open is covered by the app)

**Interfaces:**
- Consumes: `hmux_runtime::keep_awake::{any_working, Gate, TICK}`
- Produces:
  - `pub trait Hold { fn start(&mut self); fn end(&mut self); }`
  - `pub fn apply(hold: &mut impl Hold, held: &mut bool, want: bool) -> bool`: calls `start` or `end` only on a change; returns whether it changed
  - `pub fn start(app: AppHandle)`: does nothing off macOS

- [ ] **Step 1: Write the failing test**

```rust
#[derive(Default)]
struct Fake(Vec<&'static str>);
impl Hold for Fake {
    fn start(&mut self) { self.0.push("start"); }
    fn end(&mut self) { self.0.push("end"); }
}

#[test]
fn starts_and_ends_once_per_change() {
    let (mut f, mut held) = (Fake::default(), false);
    let changed: Vec<bool> = [false, true, true, false, false]
        .into_iter()
        .map(|want| apply(&mut f, &mut held, want))
        .collect();
    assert_eq!(changed, [false, true, false, true, false]);
    assert_eq!(f.0, ["start", "end"]);
}
```

- [ ] **Step 2: Run and see it fail**

Run: `cargo test -p hmux keep_awake`
Expected: compile error (`Hold` not found).

- [ ] **Step 3: Implement.** The macOS `Hold` keeps the token from `NSProcessInfo::processInfo().beginActivityWithOptions_reason(..)` and passes it to `endActivity`. The token isn't `Send`, so create and use the `Hold` inside the loop's own thread (`hmux-keep-awake`), with an autorelease pool per tick. On each change log `keep awake: on` or `keep awake: off`. Gate the macOS parts with `cfg` so Linux clippy has no dead-code warnings.

- [ ] **Step 4: Run tests and lint**

Run: `cargo test -p hmux keep_awake && cargo clippy --workspace --all-targets -- -D warnings`
Expected: PASS, no warnings.

- [ ] **Step 5: Commit** `feat(app): keep the Mac awake while agents work`

- [ ] **Step 6: Check on a real Mac. Ask the owner before building or launching hmux QA** (`scripts/build-qa.sh --open`). Don't spend Claude quota: put a QA agent into Running through the hook simulation in `docs/qa/AGENT.md` or a stub agent command.

Find hmux QA's pid, then run `pmset -g assertions | grep "pid <pid>("`:

| State | Expected |
|---|---|
| Agent running | a `PreventUserIdleSystemSleep` line named `hmux: agents working` |
| Over 65 s after it goes idle | no line |
| Running, then quit hmux QA | no line |
| Running, then `kill -9` on that QA pid | no line |
| `"keepAwake": false`, relaunch, agent running | no line |

Record the output in the final report. Restore the QA settings and remove the test agent.

- [ ] **Step 7: Run the full suite once, before any push**

Run: `npm test`
Expected: PASS.
