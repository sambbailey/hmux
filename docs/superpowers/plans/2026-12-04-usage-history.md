# Usage History and Graph Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Record plan usage over time in `hmux.db` and show a clean History overlay: weekly curve with projection to reset, this week vs last week, and burn per local day.

**Architecture:** A new `src-tauri/src/usage_history/` module with a pure `recorder` (what to store), a `db` (own SQLite connection, own table), a writer thread, and a pure `analysis` (weeks, burn, verdict). `CoreState::apply_usage` hands accepted readings to it after releasing the usage lock. One Tauri command returns weeks, per-day burn and a verdict; the UI draws them in an inline-SVG overlay opened from the usage card and the command palette.

**Tech Stack:** Rust (`rusqlite` already in the workspace, Tauri 2), Angular standalone components with signals, vitest via `@angular/build:unit-test`.

**Spec:** `docs/superpowers/specs/2026-12-04-usage-history-design.md`

## Global Constraints

- Table `usage_samples` in `<data_dir>/hmux.db`, created by `CREATE TABLE IF NOT EXISTS` in the usage module's own open. Do **not** touch the ticket board's `MIGRATIONS` / `schema_version` or share its `Db`.
- Columns: `id INTEGER PRIMARY KEY`, `t_ms INTEGER NOT NULL` (indexed, not unique), `five_hour_pct REAL NULL`, `seven_day_pct REAL NULL`, `five_hour_resets_at INTEGER NULL`, `seven_day_resets_at INTEGER NULL`, `source TEXT NOT NULL`.
- `t_ms` is the reading's `observed_ms`, never the write time (heartbeat samples use the heartbeat's `now`).
- Heartbeat 10 min (`HEARTBEAT_MS = 600_000`), retention 90 days (`RETENTION_MS = 90 * 86_400_000`), same-window tolerance 60 s (`hmux_core::usage::SAME_WINDOW_SECS`), pct rounded to 0.1 before comparing, projection needs ≥ 6 h elapsed and ≥ 3 samples.
- Records only while `settings.usage_meter` is on. A db failure is logged with `eventlog::log` and never affects `apply_usage` or the usage lock.
- Never write to the db while holding `CoreState.usage`.
- hmux never reads tokens; only percentages and reset times are stored.
- UI: theme tokens only (no hex/rgba literals in the new component), honour `--text-scale` and reduced motion, no chart library. Existing usage colours in `usage-meter.component.ts` stay as they are.
- Launching the app can quit a running prod hmux: ask the owner before any `npm run dev`, `dev:app`, `qa:app` or e2e script.
- Run the full suite (`npm test` at repo root) once at the end, before pushing.

## Review Focus

- **Lagging statusline from last week arrives after the reset** (high pct, old `resets_at`) → not recorded; no false spike then dip. (Task 1 `lagging_old_window_is_not_recorded`.)
- **hmux closed across a reset, first reading after it** → a new week; burn counts from base 0, no negative burn. (Task 3 `reset_between_samples_starts_a_new_week_from_zero`.)
- **DST day (23 h / 25 h) and an increase across local midnight** → buckets follow the passed boundaries; the increase lands on the later sample's day. (Task 3.)
- **Two samples with the same `t_ms`, or a replayed older reading** → both rows kept / older one ignored, no crash. (Task 2.)
- **`hmux.db` unwritable or corrupt** → usage meter and `usage.json` keep working; history view says it is not recording. (Task 2 `broken_db_does_not_affect_apply_usage`, Task 4.)

---

## File Structure

| File | Responsibility |
|---|---|
| `src-tauri/src/usage_history/recorder.rs` (create) | `Sample`, `Recorder::consider`: expiry, lagging-window rejection, change/heartbeat rule |
| `src-tauri/src/usage_history/db.rs` (create) | `HistoryDb`: open, table, insert, last, first, range, prune |
| `src-tauri/src/usage_history/mod.rs` (create) | `UsageHistory`: writer thread, `start`, `record`, `read` |
| `src-tauri/src/usage_history/analysis.rs` (create) | `build(samples, …) -> UsageHistoryDto`: weeks, burn per day, verdict |
| `src-tauri/src/app_state.rs` (modify) | `history: OnceLock<UsageHistory>`, `start_usage_history`, hook in `apply_usage`, `usage_heartbeat` |
| `src-tauri/src/usage_poller.rs`, `src-tauri/src/lib.rs`, `src-tauri/src/commands.rs` (modify) | Heartbeat call, startup, `get_usage_history` command and registration |
| `ui/src/app/api.service.ts`, `mock-api.ts` (modify) | `UsageHistoryDto`, `getUsageHistory(dayBoundsMs)`, mock scenarios |
| `ui/src/app/usage-history.ts` (create) | Pure UI model: day bounds, verdict copy, chart geometry |
| `ui/src/app/usage-history.component.ts` (create) | The overlay view (SVG chart, burn bars, summary, data table) |
| `ui/src/app/usage-meter.component.ts`, `app.component.ts`, `palette.ts` (modify) | Entry points, overlay wiring |

---

### Task 1: Recorder (what gets stored)

**Files:**
- Create: `src-tauri/src/usage_history/recorder.rs`, `src-tauri/src/usage_history/mod.rs` (declares `pub mod recorder;` for now)
- Modify: `src-tauri/src/lib.rs` (`pub mod usage_history;`)

**Interfaces:**
- Produces:
  - `pub const HEARTBEAT_MS: u64 = 600_000;`
  - `pub struct Sample { pub t_ms: u64, pub five_hour_pct: Option<f64>, pub seven_day_pct: Option<f64>, pub five_hour_resets_at: Option<u64>, pub seven_day_resets_at: Option<u64>, pub source: UsageSource }` (derive `Debug, Clone, PartialEq`)
  - `pub struct Recorder` with `pub fn new(last: Option<Sample>) -> Recorder` and `pub fn consider(&mut self, u: &Usage, t_ms: u64) -> Option<Sample>`

- [ ] **Step 1: Write failing tests** (a `usage(five: Option<(f64, Option<u64>)>, seven: …)` helper builds a `Usage`; `T0 = 1_000_000_000_000` ms):
  - `first_reading_is_recorded`: `consider` on an empty recorder returns `Some` with the same pcts.
  - `unchanged_reading_inside_heartbeat_is_skipped`: same reading 1 min later → `None`.
  - `unchanged_reading_after_heartbeat_is_recorded`: same reading `HEARTBEAT_MS` later → `Some` (the heartbeat).
  - `pct_change_of_a_tenth_is_recorded_but_noise_below_is_not`: 62.04 vs 62.0 → `None`; 62.1 → `Some`.
  - `reset_time_change_beyond_tolerance_is_recorded`: `resets_at` differs by 61 s → `Some`; by 59 s → `None`.
  - `expired_window_is_stored_without_pct`: seven_day `resets_at` ≤ `t_ms/1000` → sample has `seven_day_pct == None` and `seven_day_resets_at == None`; expired five_hour → `Some(0.0)`, reset `None`.
  - `lagging_old_window_is_not_recorded` (Review Focus): after recording a reading with seven_day reset `R`, a reading with reset `R - 7*86400` and higher pct → `None`, and a later reading with reset `R` still records normally.
  - `older_than_last_sample_is_ignored`: `t_ms` earlier than the last sample's → `None`.
- [ ] **Step 2: Run** `cargo test -p hmux usage_history::recorder` — Expected: FAIL (module missing).
- [ ] **Step 3: Implement** `Recorder`. Order inside `consider`: reject if `t_ms < last.t_ms`; normalise expired windows (above); reject if the seven-day reset is more than `SAME_WINDOW_SECS` earlier than the highest seven-day reset seen so far, else raise that high-water mark; round pcts to 0.1; compare with `last` (pct equal, resets within tolerance); record when different or `t_ms - last.t_ms >= HEARTBEAT_MS`; on record, update `last`.
- [ ] **Step 4: Run** the same command — Expected: PASS.
- [ ] **Step 5: Commit** `feat(usage-history): recorder decides which readings to store`.

### Task 2: Database, writer thread and `apply_usage` hook

**Files:**
- Create: `src-tauri/src/usage_history/db.rs`
- Modify: `src-tauri/src/usage_history/mod.rs`, `src-tauri/src/app_state.rs` (struct ~L81, `apply_usage` ~L141), `src-tauri/src/usage_poller.rs` (`start`, ~L199), `src-tauri/src/lib.rs` (after the `CoreState` is built, before `usage_poller::start`)

**Interfaces:**
- Consumes: `Sample`, `Recorder` (Task 1).
- Produces:
  - `HistoryDb::open(path: &Path) -> anyhow::Result<HistoryDb>` (WAL, `busy_timeout` 5 s, creates table and `t_ms` index), `insert(&self, &Sample) -> anyhow::Result<()>`, `last(&self) -> anyhow::Result<Option<Sample>>`, `first_t_ms(&self) -> anyhow::Result<Option<u64>>`, `range(&self, from_ms: u64, to_ms: u64) -> anyhow::Result<Vec<Sample>>` (ordered by `t_ms, id`), `prune(&self, before_ms: u64) -> anyhow::Result<usize>`; `pub const RETENTION_MS`.
  - `UsageHistory::start(path: &Path) -> anyhow::Result<UsageHistory>`, `record(&self, u: &Usage, t_ms: u64)` (runs the recorder under its own mutex, sends accepted samples over an `mpsc` channel to a writer thread that owns a `HistoryDb` and prunes at start and once a day), `read(&self, from_ms: u64, to_ms: u64) -> anyhow::Result<(Vec<Sample>, Option<u64>)>` (samples plus first-ever `t_ms`, via a fresh read connection).
  - `CoreState`: `pub history: OnceLock<UsageHistory>`, `pub fn start_usage_history(&self)` (opens `paths.data_dir/hmux.db`, logs on failure, then records the loaded `usage` at its `observed_ms`), `pub fn usage_heartbeat(&self, now_ms: u64)`.

- [ ] **Step 1: Write failing tests:**
  - db: `insert_then_range_orders_by_time`, `same_t_ms_keeps_both_rows`, `prune_removes_only_older_rows`, `open_twice_is_fine` (second open on the same file).
  - history: `record_then_read_round_trips` (writer thread drains: call a test-only `flush()` that blocks until the channel is empty).
  - app_state: `apply_usage_records_a_sample` (meter on), `meter_off_records_nothing`, `broken_db_does_not_affect_apply_usage` (data dir path is a file → `start_usage_history` logs and `apply_usage` still returns `true` and saves `usage.json`), `startup_records_usage_json_newer_than_last_row` (uses `observed_ms` as `t_ms`), `heartbeat_records_when_idle` (call `usage_heartbeat` 10 min after the last sample).
- [ ] **Step 2: Run** `cargo test -p hmux usage_history app_state` — Expected: FAIL.
- [ ] **Step 3: Implement** the db and `UsageHistory`. In `apply_usage`, finish the existing lock scope first, clone the merged `Usage`, drop the guard, then `if settings().usage_meter { if let Some(h) = self.history.get() { h.record(&u, u.observed_ms) } }`. `usage_heartbeat` does the same with `t_ms = now_ms` using the current usage. In `usage_poller::start`'s loop, call `core.usage_heartbeat(now_ms())` once a minute (a counter, not every second); the poller already has the `CoreState` (`Poller::new(core)`; expose what you need).
- [ ] **Step 4: Run** the same command — Expected: PASS.
- [ ] **Step 5: Commit** `feat(usage-history): store usage samples in hmux.db`.

### Task 3: Analysis (weeks, burn per day, verdict)

**Files:**
- Create: `src-tauri/src/usage_history/analysis.rs`
- Modify: `src-tauri/src/usage_history/mod.rs`

**Interfaces:**
- Consumes: `Sample` (Task 1).
- Produces (all `#[derive(Debug, Clone, Serialize, PartialEq)]`, `#[serde(rename_all = "camelCase")]`):
  - `PointDto { t_ms: u64, pct: f64 }`
  - `DayBurnDto { start_ms: i64, end_ms: i64, burn: Option<f64> }` (`None` = no data)
  - `WeekDto { start_ms: u64, end_ms: u64, points: Vec<PointDto>, days: Vec<DayBurnDto> }`
  - `VerdictDto` enum, `#[serde(tag = "kind", rename_all = "camelCase")]`: `NotEnoughData`, `OnPace { projected_pct: f64, resets_at_ms: u64 }`, `HitsLimit { at_ms: u64, resets_at_ms: u64 }`, `Reached { resets_at_ms: u64 }`
  - `UsageHistoryDto { now_ms: u64, recording: bool, recording_since_ms: Option<u64>, this_week: Option<WeekDto>, last_week: Option<WeekDto>, verdict: VerdictDto, five_hour_pct: Option<f64> }`
  - `pub fn build(samples: &[Sample], first_ever_ms: Option<u64>, day_bounds_ms: &[i64], now_ms: u64) -> UsageHistoryDto`

- [ ] **Step 1: Write failing tests** (build samples with helpers; weeks are 7 days; assertions on `build`'s output):
  - `groups_samples_into_weeks_by_reset_within_tolerance`: resets 59 s apart → one week; a week later → two.
  - `null_reset_sample_joins_last_known_unexpired_week`.
  - `early_reset_clips_previous_week`: new window starts before the old `end_ms` → old week's `end_ms` equals the new `start_ms`.
  - `this_week_contains_now_last_week_is_the_one_before`.
  - `burn_sums_positive_increases_per_day`: 0→10 on Mon, 10→25 on Tue → days `[10, 15]`.
  - `increase_across_midnight_goes_to_later_day`: samples at 23:00 (10%) and 02:00 next day (20%) → +10 on the next day, 0 on the first.
  - `reset_between_samples_starts_a_new_week_from_zero` (Review Focus): week 2's first sample at 8% counts +8 on its day; nothing negative.
  - `first_ever_sample_has_no_burn_before_it`: its own pct is the base; earlier days are `None`.
  - `day_with_no_samples_and_no_spanning_gap_is_no_data`, `day_spanned_by_a_gap_is_zero_not_no_data`.
  - `dst_days_follow_the_passed_boundaries`: bounds 23 h and 25 h apart → burn bucketed correctly.
  - verdict: `on_pace_projects_at_average_rate` (e.g. 30% after 3.5 days → 60% at reset), `hits_limit_reports_time_before_reset`, `reached_at_100`, `not_enough_data_under_six_hours`, `not_enough_data_under_three_samples`, `projection_uses_latest_sample_time_not_now` (now far past the last sample).
  - `five_hour_pct_is_the_latest_unexpired_value`.
- [ ] **Step 2: Run** `cargo test -p hmux usage_history::analysis` — Expected: FAIL.
- [ ] **Step 3: Implement** `build`. Week start = `reset − 7 d`. Day buckets come from consecutive `day_bounds_ms` clipped to the week; an increase belongs to the later sample's bucket; base at week start is 0 unless the week's first sample is the first-ever sample. A day is `Some` when it overlaps `[first sample of week, last sample of week]`, else `None`. Verdict: `elapsed = latest.t − week start`; `rate = pct / elapsed`; `projected = pct + rate × (end − latest.t)`; `≥ 100` → `HitsLimit` with `at = latest.t + (100 − pct)/rate`.
- [ ] **Step 4: Run** the same command — Expected: PASS.
- [ ] **Step 5: Commit** `feat(usage-history): weeks, daily burn and projection`.

### Task 4: Tauri command and UI API

**Files:**
- Modify: `src-tauri/src/commands.rs` (near `get_usage` ~L726), `src-tauri/src/lib.rs` (handler list ~L481), `ui/src/app/api.service.ts` (~L368, ~L752), `ui/src/app/mock-api.ts` (~L277, ~L924), `ui/src/app/api.service.spec.ts`

**Interfaces:**
- Consumes: `analysis::build`, `UsageHistory::read`, `CoreState::history`.
- Produces: Rust `#[tauri::command] pub fn get_usage_history(state: State<'_, AppState>, day_bounds_ms: Vec<i64>) -> UsageHistoryDto` (reads the last 15 days; `recording: false` and empty weeks when `history` is `None` or the meter is off). TS `UsageHistoryDto` mirroring Task 3's camelCase shape (`verdict` as a discriminated union on `kind`) and `HmuxApi.getUsageHistory(dayBoundsMs: number[]): Promise<UsageHistoryDto>`. `MockHmuxApi.getUsageHistory` returns a fixture per existing `MockUsage` kind (`normal` on pace, `hot` hits the limit, `stale`/`none` empty and `recording: false`).

- [ ] **Step 1: Write failing tests:** Rust `get_usage_history_is_empty_when_history_never_started`; TS `api.service.spec.ts`: `usage history: get_usage_history` expects `invoke` called with `['get_usage_history', { dayBoundsMs: [...] }]`.
- [ ] **Step 2: Run** `cargo test -p hmux get_usage_history` and `npm --prefix ui test -- --watch=false` — Expected: FAIL.
- [ ] **Step 3: Implement** command, registration, TS types, API method, mock fixtures.
- [ ] **Step 4: Run** both — Expected: PASS.
- [ ] **Step 5: Commit** `feat(usage-history): get_usage_history command and UI api`.

### Task 5: UI model (pure functions)

**Files:**
- Create: `ui/src/app/usage-history.ts`, `ui/src/app/usage-history.spec.ts`

**Interfaces:**
- Consumes: `UsageHistoryDto`, `WeekDto`, `VerdictDto` (Task 4); `usageLevel`, `WARN_PCT`, `CRIT_PCT` from `usage.ts`.
- Produces:
  - `localDayBounds(nowMs: number, daysBack = 15, daysForward = 8): number[]` — ascending local midnights via `Date` (DST-correct).
  - `verdictText(v: VerdictDto, pct: number | null, nowMs: number): { text: string; level: UsageLevel }`.
  - `chartModel(d: UsageHistoryDto, w: number, h: number): { thisPath: string; lastPath: string; projectionPath: string; xTicks: {x:number;label:string}[]; yTicks: {y:number;label:string}[]; todayX: number | null }` — x is time since week start (last week aligned by offset from its own start); y is 0–100%.
  - `dayLabels(week: WeekDto): { label: string; burn: number | null; partial: string | null; max: boolean }[]` ("Fri from 09:00", "Thu until 09:00" for partial ends; `max` marks the biggest day).
  - `summaryText(d: UsageHistoryDto, nowMs: number): string` — the screen-reader sentence.

- [ ] **Step 1: Write failing tests:** `localDayBounds` across a DST change (set `TZ=Europe/London` in the spec run via `process.env.TZ` before the Date use, or compute with a fake `Date`) gives a 23 h gap; `verdictText` for each `VerdictDto` kind (`'On pace for 91% at reset (Thu 09:00)'`, `'On pace to hit the limit Wed 14:00, 19 h before reset'`, `'Limit reached, resets Thu 09:00'`, `'Not enough data yet'`) with levels ok/crit/crit/ok; `chartModel` puts last week's point at the same x as this week's at equal offset; `dayLabels` marks partial ends and exactly one `max`; `no data` day yields `burn: null`.
- [ ] **Step 2: Run** `npm --prefix ui test -- --watch=false` — Expected: FAIL.
- [ ] **Step 3: Implement** the functions. Copy in `verdictText` always says "weekly" where it names the limit.
- [ ] **Step 4: Run** — Expected: PASS.
- [ ] **Step 5: Commit** `feat(usage-history): UI model for the history view`.

### Task 6: History overlay component

**Files:**
- Create: `ui/src/app/usage-history.component.ts`, `ui/src/app/usage-history.component.spec.ts`

**Interfaces:**
- Consumes: Task 5 functions, `HmuxApi.getUsageHistory`, `HmuxApi.onUsageChanged`.
- Produces: `<hmx-usage-history (close)="…" />` (selector `hmx-usage-history`, OnPush, output `close: void`). Modelled on `hmx-settings-panel` (same header/close styling, Escape closes via the app's handler in Task 7).

- [ ] **Step 1: Write failing tests** (component with the mock api):
  - `shows the verdict and the weekly percent` for the `normal` fixture.
  - `hot fixture shows the limit-hit verdict with crit level`.
  - `young history shows the recording message, no chart frame`: `recording: true` with < 3 samples → text `Recording started <day>; the graph fills in as you use Claude` and no `<svg>`.
  - `not recording shows why`: `recording: false` → `History is off (usage meter is off or the history database could not be opened)`.
  - `chart svg has role img and a summary`, and a visually hidden `<table>` lists per-day burn.
  - `no data day renders differently from a zero day` (distinct class/label `no data`).
  - `5-hour window at crit adds a one-line note under the verdict` (`five_hour_pct >= CRIT_PCT`, copy `5-hour window is at N%`), absent below it.
  - `reloads on usage-changed while open`.
- [ ] **Step 2: Run** `npm --prefix ui test -- --watch=false` — Expected: FAIL.
- [ ] **Step 3: Implement** the layout from the spec sketch: header (title, This week/Last week legend, close), verdict line, SVG line chart (this week solid, last week faint, projection dashed, 100% gridline, today marker), burn bars with day labels. Colours only from tokens (`--text`, `--text-2`, `--text-3`, `--hairline`, `--border`, `--st-needs-you`, `--danger`, `--accent`); lines also differ by dash/weight (not colour alone); transitions disabled under `prefers-reduced-motion`. Keep component styles lean (budget): move shared rules to `styles.css` if the build warns.
- [ ] **Step 4: Run** — Expected: PASS.
- [ ] **Step 5: Commit** `feat(usage-history): history overlay view`.

### Task 7: Entry points and overlay wiring

**Files:**
- Modify: `ui/src/app/usage-meter.component.ts` (footer ~L76-92), `ui/src/app/app.component.ts` (signals ~L700, template ~L436, Escape ~L1640, overlay sync ~L835/L853, `paletteItems` ~L746), the matching `*.spec.ts` files, and `ui/src/app/palette.ts` if the entry needs a group.

**Interfaces:**
- Consumes: `<hmx-usage-history>` (Task 6).
- Produces: `UsageMeterComponent` output `history: void`, emitted by a `History` link in the popover footer (closes the popover); `AppComponent.usageHistoryOpen = signal(false)`.

- [ ] **Step 1: Write failing tests:**
  - meter: `footer has a History link that emits history and closes the popover`.
  - app: `History link opens the overlay` and `Escape closes it` (before the Settings/Board Escape rules); `opening it sets overlay open for view state` (same mechanism Settings uses; the pane underneath is `inert`); `command palette has a "Usage history" entry that opens it`; `entry points are absent when the usage meter is off`.
- [ ] **Step 2: Run** `npm --prefix ui test -- --watch=false` — Expected: FAIL.
- [ ] **Step 3: Implement** by mirroring how `settingsOpen` is handled in each of those places (inert on `[data-under]`, `overlay_open` sync, Escape handler, close on focus change). Focus returns to the usage pill on close.
- [ ] **Step 4: Run** — Expected: PASS.
- [ ] **Step 5: Commit** `feat(usage-history): open history from the usage card and palette`.

### Task 8: Full suite and visual QA

- [ ] **Step 1: Run** `npm test` at the repo root — Expected: all green. Fix anything failing; do not skip tests.
- [ ] **Step 2: Ask the owner** before launching any app build; with approval, check the overlay with the mock scenarios (`normal`, `hot`, `stale`, `none`) in Dark, and in Light and Nord once T-29 is merged. Confirm: chart readable, burn bars aligned, empty states, keyboard (Tab order, Escape), no layout break at larger `--text-scale`.
- [ ] **Step 3: Commit** any fixes: `fix(usage-history): <what>`.
