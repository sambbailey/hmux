# hmux QA Driver Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** In the `hmux QA` build only, a script can run JavaScript in the window, click, read text, send keys, read app state and do app-level actions (add project, new/restart agent, select agent, quit) over the app's request socket, via `hmux qa …`.

**Architecture:** A cfg(feature = "qa") module `qa_driver.rs` answers `qa.*` requests before the normal `term.*` dispatch. UI work goes through one static JS helper (`src-tauri/assets/qa-driver.js`, tested in the UI suite) evaluated in the main webview; its result returns through a QA-only Tauri command `qa_result` into a pending-result map the request thread waits on. A `Ui` trait lets the ops be tested without a Tauri window.

**Tech Stack:** Rust (src-tauri, hmux-hook CLI), plain JS asset, Angular/vitest (jsdom) for the JS helper tests.

**Spec:** `docs/superpowers/specs/2026-11-30-hmux-qa-driver-design.md`

## Global Constraints

- Everything driver-related is compiled only with feature `qa` (module, command registration, dispatch). Prod and dev builds contain none of it; a request with a `qa.*` op there is answered like any unknown agent.
- Same 0600 request socket and wire format as `hmux term` (`Request`/`Response`, protocol v1). `qa.*` ops need no real agent id; clients send `agent_id: "qa"`.
- `qa.eval` times out after 10 s with error code `timeout`; page-side exceptions come back as code `js_error` with the message.
- Errors: `bad_args`, `not_found` (selector or id matched nothing), `js_error`, `timeout`, `unsupported` (no main window).
- CLI exit codes as `hmux term`: 0 ok, 1 error, 2 app unreachable/no reply, 3 not found. Plain output is the value (strings raw, others JSON); `--json` always JSON.
- Socket default for `hmux qa`: `--socket PATH`, else `HMUX_QA_SOCKET`, else `HMUX_SOCKET`, else `<platform data dir>/hmux-qa/hmux.sock`.
- Never run this against, or launch, prod or dev apps; build/launch the QA app (`scripts/build-qa.sh`) only after asking the owner.
- `cargo test -p hmux --features qa` is part of `npm test` (already added).

## Review Focus

- `qa.eval` of code that throws, never resolves, or returns a non-JSON value (function, circular object, `undefined`) → `js_error` / `timeout` / `null`, never a hang or a panic.
- Two concurrent `qa.eval` requests → each gets its own result (ids never cross).
- A result arriving after its request timed out → dropped without error.
- `qa.click`/`qa.key` with an invalid CSS selector → `bad_args`, not `js_error` with a stack.
- `qa.quit` replies before the app exits.
- A prod/dev build answers `qa.eval` with an error and never evaluates anything.

---

## File Structure

- `src-tauri/assets/qa-driver.js` — `window.__hmuxQa = { click, text, key }` (new). Test: `ui/src/qa-driver.spec.ts`.
- `src-tauri/src/qa_driver.rs` — results map, `Ui` trait, op handlers (new, `#[cfg(feature = "qa")]`).
- `src-tauri/src/commands.rs` — factor `restart_agent_for`; `qa_result` command (cfg qa). `src-tauri/src/lib.rs`, `hooks_runtime.rs` — wiring.
- `crates/hmux-hook/src/bin/hmux.rs` — `hmux qa …`; tests `crates/hmux-hook/tests/hmux_cli.rs`.
- `docs/dev-vs-prod.md`, `scripts/qa-smoke.sh`.

### Task 1: The JS helper

**Files:** Create `src-tauri/assets/qa-driver.js`, `ui/src/qa-driver.spec.ts`.

**Interfaces — Produces:** the file is a script that, when evaluated, sets `window.__hmuxQa` with:
- `click(selector: string, index = 0): { clicked: true } | { error: 'not_found' | 'bad_selector' }` — `querySelectorAll`, `.click()` on the `index`th match (dispatches pointer + click events via `.click()`).
- `text(selector: string): { error: 'bad_selector' } | Array<{ text: string; title: string | null; ariaLabel: string | null; ariaSelected: string | null; ariaExpanded: string | null; className: string; disabled: boolean }>` (`text` = trimmed `textContent`).
- `key(opts: { key: string; ctrl?: boolean; alt?: boolean; shift?: boolean; meta?: boolean; selector?: string }): { dispatched: true } | { error: 'not_found' | 'bad_selector' }` — dispatches `keydown` then `keyup` (bubbling, cancelable) on `selector`'s first match, else `document.activeElement ?? document.body`.

- [ ] **Step 1: Failing tests** (`qa-driver.spec.ts`; load the file with `fs.readFileSync(path.resolve(__dirname, '../../src-tauri/assets/qa-driver.js'))` and evaluate with `new Function` against the jsdom window; build DOM with `document.body.innerHTML`): `click_clicks_the_indexed_match`, `click_not_found_and_bad_selector_are_errors_not_throws` (selector `'##'`), `text_returns_text_and_the_aria_attributes_in_order`, `text_reports_disabled_buttons`, `key_dispatches_keydown_then_keyup_with_modifiers_on_the_target`, `key_defaults_to_the_focused_element`, `key_not_found_selector`.
- [ ] **Step 2:** `cd ui && npx ng test --watch=false --include='**/qa-driver.spec.ts'` — FAIL (file missing).
- [ ] **Step 3:** Implement the file (plain ES2020, no dependencies, idempotent re-evaluation).
- [ ] **Step 4:** same command — PASS.
- [ ] **Step 5: Commit** `feat(qa): webview driver helper`.

### Task 2: Results map and eval wrapper

**Files:** Create `src-tauri/src/qa_driver.rs` (`#[cfg(feature = "qa")]`, `mod` line in `lib.rs`); tests in the file.

**Interfaces — Produces:**
- `pub struct QaResults` — `new() -> QaResults`; `begin(&self, id: u64) -> Pending`; `deliver(&self, id: u64, ok: bool, value: serde_json::Value) -> bool` (false if nobody waits).
- `pub struct Pending` — `wait(self, timeout: Duration) -> Result<serde_json::Value, EvalError>`; `pub enum EvalError { Js(String), Timeout }`. Dropping or timing out removes the entry.
- `pub fn eval_script(id: u64, js: &str) -> String` — a self-contained script: evaluates `js` as an expression (`(0, eval)`), awaits a promise result, and reports with `window.__TAURI_INTERNALS__.invoke('qa_result', { id, ok, value })`; exceptions report `ok: false, value: String(message)`; non-serialisable values report `null`. The helper source is prepended once per call (`include_str!("../assets/qa-driver.js")`) so `__hmuxQa` exists.

- [ ] **Step 1: Failing tests:** `deliver_wakes_the_waiter`, `deliver_with_nobody_waiting_is_false`, `wait_times_out_and_forgets_the_id`, `late_result_after_timeout_is_dropped`, `ok_false_becomes_js_error`, `two_ids_do_not_cross` (two threads), `eval_script_names_the_id_and_command` (contains `"qa_result"`, the id, and the helper marker).
- [ ] **Step 2:** `cargo test -p hmux --features qa qa_driver` — FAIL.
- [ ] **Step 3:** Implement (`Mutex<HashMap<u64, Sender>>`).
- [ ] **Step 4:** PASS.
- [ ] **Step 5: Commit** `feat(qa): pending-result map and eval wrapper`.

### Task 3: Op handlers

**Files:** Modify `src-tauri/src/qa_driver.rs`, `src-tauri/src/commands.rs` (factor `pub fn restart_agent_for(state: &AppState, agent_id: &str, sink: &mut impl EventSink) -> anyhow::Result<()>` out of the `restart_agent` command, behaviour unchanged).

**Interfaces — Produces:**
- `pub trait Ui { fn eval(&self, script: String) -> Result<(), String>; fn focus_agent(&self, agent_id: &str); fn quit_soon(&self); }`
- `pub fn handle(ui: &dyn Ui, state: &AppState, results: &QaResults, req: Request, sink: &mut impl EventSink) -> Option<Response>` — `None` when `req.op` does not start with `qa.` (caller falls through to `term_ops::handle`). Ops (`args` → `data`):
  - `qa.eval {js}` → the value. `qa.click {selector, index?}` → `{clicked:true}`; `qa.text {selector}` → array; `qa.key {key, ctrl?, alt?, shift?, meta?, selector?}` → `{dispatched:true}`; the last three build `window.__hmuxQa.<fn>(…)` with JSON-encoded args and run it through the same wait; a helper `{error}` result maps to `bad_args` (`bad_selector`) or `not_found`.
  - `qa.state {}` → `StateDto` JSON (as `get_state`). `qa.add_project {path, name?}` → `WorkspaceDto` (`AppState::create_workspace`). `qa.new_agent {workspace_id, kind: "claude"|"shell", name?}` → `AgentDto` (`spawn_agent_kind`). `qa.restart_agent {agent_id}` → `{}` (`restart_agent_for`). `qa.select_agent {agent_id}` → `{}` (`Ui::focus_agent`; `not_found` for an unknown id). `qa.quit {}` → `{}` then `Ui::quit_soon`.
- Request ids for eval come from an `AtomicU64` in `QaResults` (`next_id()`).

- [ ] **Step 1: Failing tests** (fake `Ui` recording scripts and auto-delivering a canned result through `results` on a thread; `fx()` fixture as in `term_ops.rs` tests): `non_qa_op_falls_through_as_none`, `eval_returns_the_delivered_value`, `eval_js_error_code`, `eval_times_out_with_timeout_code` (use a short timeout constant override via `handle_with_timeout`), `click_builds_a_helper_call_with_json_args`, `click_helper_not_found_maps_to_not_found`, `click_bad_selector_maps_to_bad_args`, `text_returns_rows`, `key_passes_modifiers`, `state_lists_workspaces`, `add_project_creates_and_selects`, `add_project_missing_dir_is_bad_args`, `new_agent_shell_creates_a_tab`, `new_agent_unknown_workspace_is_not_found`, `restart_agent_unknown_is_not_found`, `select_agent_calls_focus`, `quit_replies_then_quits_soon`, `no_main_window_is_unsupported` (fake `Ui::eval` returns `Err`).
- [ ] **Step 2:** `cargo test -p hmux --features qa qa_driver` — FAIL.
- [ ] **Step 3:** Implement; shorten the eval timeout in tests only through the `handle_with_timeout` parameter (`handle` passes 10 s).
- [ ] **Step 4:** PASS; also `cargo test -p hmux` (prod) and `--features dev` still pass (module absent).
- [ ] **Step 5: Commit** `feat(qa): qa.* ops`.

### Task 4: Wire into the app

**Files:** Modify `src-tauri/src/lib.rs` (register `commands::qa_result` under cfg qa; manage `QaResults`), `src-tauri/src/hooks_runtime.rs` (`start`: under cfg qa, try `qa_driver::handle` first), `src-tauri/src/commands.rs` (`#[cfg(feature="qa")] #[tauri::command] pub fn qa_result(results: State<'_, QaResults>, id: u64, ok: bool, value: serde_json::Value)`).

**Interfaces:** `struct AppUi(AppHandle)` implementing `Ui`: `eval` → `app.get_webview_window("main").ok_or("no main window")?.eval(script)`; `focus_agent` → `app.emit("focus-agent", AgentIdEvent{…})`; `quit_soon` → spawn a thread, sleep 300 ms, `app.exit(0)`.

- [ ] **Step 1: Failing test** (runs in prod/dev default test config): `qa_ops_are_refused_without_the_qa_feature` — `term_ops::handle` for `{agent_id:"qa", op:"qa.eval"}` returns `ok == false` with code `unknown_agent`, and a `#[cfg(not(feature = "qa"))]` compile-time check that `crate::qa_driver` does not exist is not needed (cfg removes the module).
- [ ] **Step 2:** `cargo test -p hmux qa_ops_are_refused` — PASS already for the refusal (it documents the guarantee); confirm `cargo build -p hmux --features qa` fails to compile until wiring is added only if you add the dispatch first (write the wiring last).
- [ ] **Step 3:** Implement the wiring; `cargo build -p hmux --features qa` and `cargo build -p hmux` and `--features dev` all succeed.
- [ ] **Step 4:** `cargo test --workspace` + `cargo test -p hmux --features qa` — PASS.
- [ ] **Step 5: Commit** `feat(qa): serve qa ops in the QA app`.

### Task 5: `hmux qa` CLI

**Files:** Modify `crates/hmux-hook/src/bin/hmux.rs`; tests `crates/hmux-hook/tests/hmux_cli.rs`.

**Interfaces — Produces:** `hmux qa <sub> [--socket PATH] [--json] …`:
`eval <js>`, `click <selector> [--index N]`, `text <selector>`, `key <key> [--ctrl] [--alt] [--shift] [--meta] [--selector S]`, `state`, `add-project <path> [--name N]`, `new-agent <workspace_id> [--kind claude|shell] [--name N]`, `restart-agent <id>`, `select-agent <id>`, `quit`. Ops map to `qa.*` with the args above; `agent_id` is `"qa"`; no `HMUX_AGENT_ID` needed. Request deadline 15 s (eval's server timeout is 10 s).

- [ ] **Step 1: Failing tests** (fake server as in existing tests): `qa_eval_sends_js_and_prints_a_string_raw`, `qa_eval_json_prints_json`, `qa_click_sends_selector_and_index`, `qa_key_sends_modifiers`, `qa_text_prints_json_rows`, `qa_add_project_sends_path_and_name`, `qa_new_agent_defaults_to_claude`, `qa_works_without_agent_env_and_uses_socket_flag`, `qa_socket_resolution_order` (flag over `HMUX_QA_SOCKET` over `HMUX_SOCKET`), `qa_not_found_exits_3`, `qa_dead_socket_exits_2`, `qa_usage_errors_exit_1`.
- [ ] **Step 2:** `cargo test -p hmux-hook --test hmux_cli qa_` — FAIL.
- [ ] **Step 3:** Implement parsing/rendering (strings raw in plain mode, other values as JSON).
- [ ] **Step 4:** PASS.
- [ ] **Step 5: Commit** `feat(cli): hmux qa`.

### Task 6: Docs, smoke script, manual check (ask before launching)

**Files:** Modify `docs/dev-vs-prod.md`; create `scripts/qa-smoke.sh`.

- [ ] **Step 1:** Add a "QA driver" section (ops table, socket default, safety note, example session).
- [ ] **Step 2:** `scripts/qa-smoke.sh` (bash, `set -euo pipefail`): requires a running hmux QA; `hmux qa state`; `add-project` of a temp dir; `text '.chrome'`; `click '.settings'`; checks the settings panel text; closes it; prints PASS/FAIL per step; never touches prod/dev (refuses if the socket path is not under `hmux-qa`).
- [ ] **Step 3:** Ask the owner, then `scripts/build-qa.sh --open` and run the smoke script; record results in `docs/phase4-notes.md`.
- [ ] **Step 4: Commit** `docs: QA driver guide and smoke script`.

---

## Self-review

Spec coverage: eval/click/text/key (T1–T3), state and app ops (T3), result path via `qa_result` (T2, T4), CLI (T5), cfg isolation (T4 + Global Constraints), screenshots left to the shell, docs and smoke (T6). Types: `QaResults`/`Pending`/`EvalError`/`eval_script` (T2) used in T3; `Ui`/`handle` (T3) used in T4; helper function names and result shapes (T1) used by T3's JSON mapping.
