# hmux Live Plan Usage Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Keep the title-bar usage rings fresh while idle by polling Claude Code's own `get_usage` control request, with hmux never touching Anthropic tokens.

**Architecture:** A new `hmux-core` module `usage_probe` owns everything experimental (spawn `claude -p` stream-json, send `initialize` + `get_usage`, parse the untyped reply into `Usage`). A pure `usage_policy` module decides when a poll is due and computes backoff. A `src-tauri` poller thread ties them together and feeds results through the existing `CoreState::apply_usage` / `usage-changed` path. The UI gets a freshness footer, a ↻ Refresh button and two settings.

**Tech Stack:** Rust (hmux-core, Tauri 2.12 `src-tauri`), Angular 22 zoneless + Vitest, `serde_json` (already a dependency), `claude` CLI on the login PATH.

**Spec:** `docs/superpowers/specs/2026-11-29-hmux-live-usage-design.md`

## Global Constraints

- hmux never reads the Keychain, `Claude Code-credentials`, claude.ai cookies, or any Anthropic token; it never calls `/api/oauth/usage` itself.
- The poll never sends a user message (no model turn, no quota cost).
- Probe command: `claude -p --input-format stream-json --output-format stream-json --verbose --strict-mcp-config --settings '{"disableAllHooks":true}'`, cwd = hmux data dir, env = user's login PATH (`hmux_core::paths::login_path()`), every `HMUX_*` var stripped.
- Probe timeout 15 s, then close stdin and kill.
- Control requests, one JSON per line: `{"type":"control_request","request_id":"init1","request":{"subtype":"initialize"}}` then `{"type":"control_request","request_id":"u1","request":{"subtype":"get_usage","skip_behaviors":true}}`. Success reply: `{"type":"control_response","response":{"subtype":"success","request_id":"u1","response":{…}}}`.
- Reply fields: `rate_limits_available`, `subscription_type`, `rate_limits.five_hour|seven_day.{utilization, resets_at (ISO8601)}`, optional `model_scoped[]`, `extra_usage`. Convert to `Usage` (pct, epoch secs).
- Priority of sources: statusLine push > local reset clock > `get_usage` poll (only when stale) > Claude Desktop file.
- Poll cadence: foreground (app active or usage card open) every 60 s; background every 5 min; setting "Check usage every 1 / 2 / 5 min" (default 1) drives the foreground interval. Skip a poll if a statusLine push arrived within the interval; poll right after a window resets; manual ↻ Refresh minimum 30 s apart.
- One poll in flight. On 429 / error / `rate_limits: null` / missing method: exponential backoff 2 min → 2 h cap, honour `retry-after`; UI shows "next check in 4m".
- Settings: "Check usage in the background" toggle, default on (prod + dev).
- Footer text: "Updated 3m ago · via statusline | Claude Code | desktop app".
- Desktop file: `~/Library/Application Support/Claude/plan-usage-history.json`, `samples[].u.{fh,sd,so,sn}`, `t` ms, v1/v2 shapes; used only when < 30 min old and same `org`; percentages only, keep last known reset times.
- Commit messages end with a blank line and `Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>`. Tests never touch the real `claude`, real Keychain, or the real `~/.claude/settings.json`.

## Review Focus

1. **User is logged out or on an API key** (`rate_limits_available:false`, `rate_limits:null`): no rings change, no error toast, backoff applies. Test: Task 2 `parse_unavailable_is_none`, Task 3 `null_reply_backs_off`.
2. **`claude` missing from PATH / spawn fails / hangs**: poll ends in ≤ 15 s, process killed, backoff, app unaffected. Test: Task 3 `hung_claude_is_killed_at_timeout`, `missing_claude_is_an_error`.
3. **A poll result older than a statusLine push that landed mid-poll** must not overwrite it. Test: Task 5 `poll_result_never_beats_newer_push`.
4. **Garbage / future-shaped reply** (extra keys, non-string `resets_at`, utilization as string or > 100) must not panic. Test: Task 2 `parse_garbage_never_panics`.
5. **Window just reset** (`resets_at` passed): a poll fires immediately, not after the full interval. Test: Task 4 `due_right_after_reset`.

---

### Task 1: Spike the real `get_usage` framing

**Files:**
- Create: `docs/usage-probe-spike.md`
- Create: `crates/hmux-core/tests/fixtures/usage_reply_full.json` (the real `response` object, tokens/emails scrubbed)

**Interfaces:**
- Produces: the confirmed framing and a real reply fixture that Task 2's parser tests use. If the real shape differs from the spec, Task 2 and 3 follow `docs/usage-probe-spike.md`.

- [ ] **Step 1:** In hmux Dev's data dir, run the probe command from Global Constraints once by hand, piping the two control requests (one `printf` per line, then close stdin after reading the `u1` reply). One real call only.
- [ ] **Step 2:** Record in `docs/usage-probe-spike.md`: whether `initialize` is required, the exact reply JSON (scrubbed), wall time, and the behaviour with `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1` (expect null). If logged-out behaviour is not testable safely, say so.
- [ ] **Step 3:** Save the scrubbed reply object as the fixture. **Commit** `docs: usage probe spike`.

### Task 2: `usage_probe` parser + `Usage.source`

**Files:**
- Create: `crates/hmux-core/src/usage_probe.rs`
- Modify: `crates/hmux-core/src/lib.rs` (declare `pub mod usage_probe;`)
- Modify: `crates/hmux-core/src/usage.rs` (add `UsageSource`)
- Test: inline `#[cfg(test)]` in `usage_probe.rs`, fixtures in `crates/hmux-core/tests/fixtures/`

**Interfaces:**
- Produces in `usage.rs`: `pub enum UsageSource { Statusline, ClaudeCode, Desktop }` (serde `snake_case`, `Default = Statusline`, `Copy`); new field `pub source: UsageSource` on `Usage` with `#[serde(default)]` so existing `usage.json` still loads. Existing `Usage { … }` literals in `hooks_runtime.rs` tests and `usage.rs` get `source: UsageSource::Statusline` (or `..` via a `Usage::statusline(...)` helper — implementer's choice, keep tests compiling).
- Produces in `usage_probe.rs`: `pub fn parse_reply(response: &serde_json::Value, observed_ms: u64) -> ProbeOutcome`, and `pub enum ProbeOutcome { Usage(Usage), Unavailable, RateLimited { retry_after_secs: Option<u64> } }`. `Usage` produced has `source: ClaudeCode`. Also `pub struct ModelScoped { pub name: String, pub pct: f64, pub resets_at: Option<u64> }` and `pub fn parse_model_scoped(response: &Value) -> Vec<ModelScoped>` (parsed, not yet shown in UI).

- [ ] **Step 1: Write failing tests** in `usage_probe.rs`: `parse_full_reply` (fixture from Task 1 → both windows, `pct` clamped 0–100, `resets_at` converted from ISO8601 to epoch secs, `source == ClaudeCode`), `parse_one_window_null` (seven_day null → `five_hour` Some, `seven_day` None), `parse_model_scoped_rows`, `parse_unavailable_is_none` (`rate_limits_available:false` and `rate_limits:null` → `Unavailable`), `parse_rate_limited_reads_retry_after`, `parse_garbage_never_panics` (strings, arrays, `utilization:"73"`, `utilization:250`, bad `resets_at` → no panic; numeric string accepted, 250 clamped, bad `resets_at` → `None`).
- [ ] **Step 2:** Run `cargo test -p hmux-core usage_probe` → FAIL (module missing).
- [ ] **Step 3:** Implement `parse_reply` / `parse_model_scoped`; reuse the numeric tolerance of `usage::number`/`window` (make them `pub(crate)`). Parse ISO8601 with a small hand-rolled parser or `time`/`chrono` if already in the lockfile (check `Cargo.lock`; do not add a heavy dependency). All reply knowledge lives only in this file.
- [ ] **Step 4:** Run `cargo test -p hmux-core` → PASS (including existing usage tests with the new field).
- [ ] **Step 5: Commit** `feat(usage): parse Claude Code get_usage replies`.

### Task 3: Probe process runner

**Files:**
- Modify: `crates/hmux-core/src/usage_probe.rs`
- Create: `crates/hmux-core/tests/usage_probe_runner.rs` (uses fake `claude` shell scripts in a tempdir)

**Interfaces:**
- Consumes: `parse_reply`, `ProbeOutcome` (Task 2); `paths::login_path()`.
- Produces: `pub struct ProbeConfig { pub claude_bin: PathBuf, pub path_env: String, pub cwd: PathBuf, pub timeout: Duration }` with `ProbeConfig::new(cwd: &Path) -> ProbeConfig` (bin `"claude"`, PATH from `login_path()`, 15 s); `pub fn run_probe(cfg: &ProbeConfig, now_ms: impl Fn() -> u64) -> anyhow::Result<ProbeOutcome>`.

- [ ] **Step 1: Write failing tests** in `usage_probe_runner.rs` with a fake `claude` script: `probe_sends_initialize_then_get_usage_and_never_a_user_message` (script logs stdin to a file; assert exactly the two control requests, no `"type":"user"`), `probe_returns_parsed_usage` (script echoes a success `control_response` for `u1`), `null_reply_backs_off` (reply `rate_limits:null` → `ProbeOutcome::Unavailable`), `hung_claude_is_killed_at_timeout` (script `sleep 60`; with `timeout = 1 s` returns `Err` in < 3 s and the child pid is gone), `missing_claude_is_an_error`, `hmux_env_is_stripped` (script writes `env` to a file; assert no `HMUX_*`, `PATH` equals `path_env`), `argv_matches_recipe` (assert the exact flags from Global Constraints).
- [ ] **Step 2:** Run `cargo test -p hmux-core --test usage_probe_runner` → FAIL.
- [ ] **Step 3:** Implement `run_probe`: spawn with piped stdio, write the two lines, read stdout lines on a reader thread over an `mpsc` channel until a `control_response` with `request_id == "u1"` or timeout; on exit always drop stdin, `kill()` and `wait()` the child. A `subtype:"error"` response containing "429"/rate-limit text → `RateLimited`.
- [ ] **Step 4:** Run the same tests → PASS. Run `cargo test -p hmux-core` → PASS.
- [ ] **Step 5: Commit** `feat(usage): run the get_usage probe against claude`.

### Task 4: Poll policy (pure)

**Files:**
- Create: `crates/hmux-core/src/usage_policy.rs`
- Modify: `crates/hmux-core/src/lib.rs` (declare module)

**Interfaces:**
- Produces:
  - `pub struct PollInputs { pub now_ms: u64, pub last_push_ms: Option<u64>, pub last_poll_ms: Option<u64>, pub foreground: bool, pub interval_min: u8, pub background_enabled: bool, pub backoff_until_ms: Option<u64>, pub window_reset: bool, pub in_flight: bool }`
  - `pub fn poll_interval_ms(foreground: bool, interval_min: u8) -> u64` (foreground = `interval_min`·60 000, background = 300 000)
  - `pub fn is_due(i: &PollInputs) -> bool`
  - `pub fn manual_refresh_allowed(now_ms: u64, last_poll_ms: Option<u64>) -> bool` (30 s floor)
  - `pub fn backoff_delay_secs(consecutive_failures: u32, retry_after_secs: Option<u64>) -> u64` (120·2^(n-1), cap 7200; `retry_after` wins when larger, still capped)
  - `pub fn next_check_ms(i: &PollInputs) -> u64` (for the "next check in 4m" UI)

- [ ] **Step 1: Write failing tests**: `foreground_due_after_interval`, `background_due_after_five_min`, `background_disabled_never_due_in_background` (foreground still polls), `skipped_when_push_within_interval`, `due_right_after_reset` (window_reset true → due even inside interval, unless in backoff/in-flight), `never_due_while_in_flight`, `never_due_during_backoff`, `manual_refresh_floor_30s`, `backoff_doubles_to_cap` (1→120, 2→240, … capped 7200), `retry_after_honoured_and_capped`.
- [ ] **Step 2:** Run `cargo test -p hmux-core usage_policy` → FAIL.
- [ ] **Step 3:** Implement the functions above to satisfy the Global Constraints cadence.
- [ ] **Step 4:** Run `cargo test -p hmux-core` → PASS.
- [ ] **Step 5: Commit** `feat(usage): poll policy and backoff`.

### Task 5: Settings + poller thread in the app

**Files:**
- Modify: `crates/hmux-core/src/settings.rs` (fields + validation + tests)
- Create: `src-tauri/src/usage_poller.rs`
- Modify: `src-tauri/src/lib.rs` (start poller in `startup`; register commands), `src-tauri/src/commands.rs` (`UsageDto.source`, `refresh_usage`, `set_usage_card_open`, `get_usage_status`), `src-tauri/src/app_state.rs` (poll state), `src-tauri/src/hooks_runtime.rs` (EventSink `usage_status`)

**Interfaces:**
- Consumes: `run_probe`/`ProbeConfig`/`ProbeOutcome` (Task 3), policy fns (Task 4), `CoreState::apply_usage`.
- Produces:
  - `Settings.usage_background: bool` (default `true`, camelCase `usageBackground`) and `Settings.usage_poll_mins: u8` (default 1; valid 1, 2, 5; `validate` rejects others; `load` resets an invalid value alone to default).
  - `UsageDto.source: String` (`"statusline" | "claude_code" | "desktop"`).
  - `pub struct UsageStatusDto { pub next_check_ms: Option<u64>, pub backing_off: bool }` (camelCase); event `usage-status`; command `get_usage_status() -> UsageStatusDto`.
  - Commands `refresh_usage() -> Result<(), String>` (honours the 30 s floor; error text "next check in Ns") and `set_usage_card_open(open: bool)`.
  - `usage_poller::start(app: AppHandle)`: background thread loop (tick every 5 s) building `PollInputs` from `CoreState` (app_active, card open, last push = newest `observed_ms` with `source == Statusline`, settings, window_reset from `resets_at < now`); runs `run_probe` off the UI thread; on `Usage` → `apply_usage` + emit `usage-changed`; on `Unavailable`/`RateLimited`/`Err` → increment failures, set `backoff_until`; success resets failures. Result `observed_ms` is stamped at **probe start**, so a push that lands mid-poll wins.
  - Poll skipped entirely when `usage_background` is false **and** not foreground.

- [ ] **Step 1: Write failing tests**: settings (`usage_poll_mins_rejects_other_than_1_2_5`, `usage_settings_default_and_load_fallback`, `usage_background_defaults_on`); poller via an injectable `probe: impl Fn() -> Result<ProbeOutcome>` and a fake clock in `usage_poller` unit tests: `poll_result_never_beats_newer_push`, `success_emits_usage_changed_with_claude_code_source`, `failure_sets_backoff_and_status`, `manual_refresh_inside_floor_is_rejected`, `background_toggle_off_stops_background_polls`, `old_usage_json_without_source_loads_as_statusline`.
- [ ] **Step 2:** Run `cargo test -p hmux-core settings && cargo test -p hmux usage_poller` → FAIL.
- [ ] **Step 3:** Implement settings fields (mirror `hmux_statusline` handling in `Settings`/`UsageDto`), then the poller as a pure `step(&mut PollerState, now_ms, probe) -> Vec<PollerEffect>` function plus a thin thread that executes effects; this keeps tests off real threads and the real `claude`.
- [ ] **Step 4:** Run `cargo test --workspace` → PASS.
- [ ] **Step 5: Commit** `feat(usage): background poller applying get_usage results`.

### Task 6: UI — freshness footer, ↻ Refresh, settings

**Files:**
- Modify: `ui/src/app/api.service.ts` (`UsageDto.source`, `UsageStatusDto`, `refreshUsage()`, `setUsageCardOpen(open)`, `getUsageStatus()`, `onUsageStatus(cb)`; `SettingsDto.usageBackground`, `usagePollMins`)
- Modify: `ui/src/app/mock-api.ts` (same methods; `mockUsage` sets `source`)
- Modify: `ui/src/app/usage.ts` (`freshnessFooter(u, status, nowMs)`), `ui/src/app/usage-meter.component.ts`, `ui/src/app/settings.ts` (defaults), `ui/src/app/settings-panel.component.ts`
- Test: `ui/src/app/usage.spec.ts`, `usage-meter.component.spec.ts`, `settings-panel.component.spec.ts`, `api.service.spec.ts`

**Interfaces:**
- Consumes: Task 5 commands/events (`refresh_usage`, `set_usage_card_open`, `get_usage_status`, `usage-status`, `usageBackground`, `usagePollMins`).
- Produces: `freshnessFooter(u: UsageDto, status: UsageStatusDto | null, nowMs: number): string` → e.g. `Updated 3m ago · via Claude Code · next check in 2m` (source labels: `statusline`, `Claude Code`, `desktop app`; when `status.backingOff` append `· next check in 4m`; omit when unknown). It replaces `staleFooter` text when data is fresh; `staleFooter` still wins when > 6 h old.

- [ ] **Step 1: Write failing tests**: `usage.spec.ts` `freshnessFooter` for each source label, "just now" (< 1 min), backoff text; `usage-meter.component.spec.ts` `refresh_button_calls_refreshUsage`, `refresh_shows_next_check_when_rejected`, `opening_card_calls_setUsageCardOpen_true_and_closing_false`; `settings-panel.component.spec.ts` `background_toggle_patches_usageBackground`, `interval_select_offers_1_2_5`; `api.service.spec.ts` command names (`refresh_usage`, `set_usage_card_open`, `get_usage_status`).
- [ ] **Step 2:** Run `npm --prefix ui test` → FAIL.
- [ ] **Step 3:** Implement: ↻ button in the card header (disabled and labelled "next check in Ns" inside the 30 s floor), footer via `freshnessFooter`, settings rows "Check usage in the background" (toggle) and "Check usage every" (1 / 2 / 5 min select) under Settings → Claude Code, defaults in `DEFAULT_SETTINGS`.
- [ ] **Step 4:** Run `npm --prefix ui test` → PASS; `npm --prefix ui run build` succeeds.
- [ ] **Step 5: Commit** `feat(usage): freshness footer, refresh button and poll settings`.

### Task 7: Claude Desktop file source (optional, last)

**Files:**
- Create: `crates/hmux-core/src/usage_desktop.rs`
- Modify: `crates/hmux-core/src/lib.rs`, `src-tauri/src/usage_poller.rs`
- Test: inline + fixtures `crates/hmux-core/tests/fixtures/plan_usage_history_v1.json`, `_v2.json`

**Interfaces:**
- Produces: `pub fn read_desktop_usage(path: &Path, now_ms: u64, prev: Option<&Usage>, known_org: Option<&str>) -> Option<Usage>` with `source: Desktop`; percentages from `u.fh` (5 h) / `u.sd` (7 d), reset times carried from `prev`.

- [ ] **Step 1: Write failing tests**: `reads_v1_and_v2_shapes`, `ignores_file_older_than_30_min`, `ignores_other_org`, `keeps_last_known_reset_times`, `garbage_or_missing_file_is_none`.
- [ ] **Step 2:** Run `cargo test -p hmux-core usage_desktop` → FAIL.
- [ ] **Step 3:** Implement the reader; in the poller's `step`, try it before spawning the probe when a poll is due and use its result if `Some` (cheaper than a spawn).
- [ ] **Step 4:** Run `cargo test --workspace` → PASS.
- [ ] **Step 5: Commit** `feat(usage): read Claude Desktop usage file as a free source`.

### Task 8: Verify in the real app

- [ ] **Step 1:** `cargo test --workspace`, `npm --prefix ui test`, and `SKIP_REAL_CLAUDE=1 scripts/e2e-phase1.sh` all pass.
- [ ] **Step 2:** Launch hmux Dev with no Claude session running. Within ~60 s the rings update (events.log shows one probe per minute foreground); background the app and confirm a 5-minute cadence; flip the background toggle off and confirm polling stops when unfocused.
- [ ] **Step 3:** Run `claude` with the `claude` binary renamed away from PATH (or `claude_bin` set to a bad path via env in Dev) and confirm backoff text "next check in 2m" and no UI errors.
- [ ] **Step 4:** Append results to `docs/usage-probe-spike.md`. **Commit** `docs: live usage verification`.
