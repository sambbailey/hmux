# hmux CLI + Two-Way Socket (Track Plan 1) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** An agent inside hmux can run `hmux term new/ls/read/send/close` to manage terminal tabs in its own project, over a new request/reply socket protocol.

**Architecture:** The existing one-way hook socket gains a third wire message, `Request`, answered with a `Response` on the same connection. A new `hmux` binary (second `[[bin]]` in the `hmux-hook` crate) is the client. The app dispatches `term.*` ops in a new `src-tauri/src/term_ops.rs`, resolving `agent_id` → workspace. `hmux`'s directory is prepended to every session's `PATH`.

**Tech Stack:** Rust (hmux-core, hmux-hook, src-tauri), tmux on private sockets for tests, Angular UI (tooltip only).

**Spec:** `docs/superpowers/specs/2026-11-29-hmux-agents-track.md` (foundation items 1, 2, 4), `docs/superpowers/specs/2026-11-29-hmux-cli-terminals-design.md` (commands, safety, exit codes).

**Out of scope (later plans):** the teams spike and `docs/agent-teams-spike.md`; pane-level model (`parent_id`/`pane_id`, foundation item 3); tray component; All-together layout; `.hmux.json` saved setups. This plan keeps `Request` carrying optional `pane`/`session_id` so the teams plan needs no wire change.

## Global Constraints

- Socket stays user-only, mode `0600` (`HookServer::bind` already does this); requests carry `agent_id`; unknown ids are rejected.
- Wire framing: one JSON line per request, one JSON line per response. Request `{"v":1,"id":<u64>,"agent_id":"…","op":"term.new","args":{…}}`; response `{"id":<u64>,"ok":true,"data":…}` or `{"id":…,"ok":false,"error":{"code":"…","message":"…"}}`.
- Existing hook and usage lines keep working unchanged (old hooks, spooled lines).
- Exit codes: `0` ok, `2` not in hmux / app down, `3` not found. Default output plain text, `--json` for agents.
- `hmux term close` only closes terminals (Shell kind) that were created via the CLI; never Claude agents, never other projects (no `--project` in this plan).
- New tabs do not steal focus; "created by `<agent name>`" shows in the tab tooltip.
- Build/test in hmux Dev only (`--features dev`); never run `scripts/e2e-phase1.sh` or launch the app without asking (see memory: it quits prod hmux).
- Env lookups go through `hmux_core::env::var` (legacy `MAVVY_`/`AGMEN_` fallbacks).

## Review Focus

- Request line sent by an old/new client with extra unknown fields → ignored, still answered.
- Client connects but app never replies (hung handler) → `hmux` gives up at its deadline with exit 2, not a hang.
- `term read` on a name that matches two tabs → error listing ids (exit 3 only for zero matches; ambiguity is `ambiguous`, exit 1).
- `term new` with a `cmd` containing quotes/`;`/newlines → runs verbatim, no injection into hmux's own wrapper.
- `term send` text with a leading `-` or tmux key names (`Enter`, `C-c`) → typed literally, not interpreted.
- A tab closed in the UI between `ls` and `read` → `not_found`, not a panic.

---

## File Structure

- `crates/hmux-core/src/ipc.rs` — add `Request`, `Response`, `WireMessage::Request`, `request()` client, server `on_request` callback.
- `crates/hmux-core/src/tmux.rs` — add `capture_pane`, `send_literal`, `send_enter`.
- `crates/hmux-core/src/store.rs` — `Agent.created_by`, `Store::find_agents_by_name`.
- `crates/hmux-hook/src/bin/hmux.rs` + `crates/hmux-hook/src/cli.rs` — the `hmux` client.
- `src-tauri/src/term_ops.rs` — op handlers (new file).
- `src-tauri/src/hooks_runtime.rs` — wire `on_request`.
- `src-tauri/src/app_state.rs` — PATH prepend in `agent_env`.
- `scripts/copy-hook.sh`, `src-tauri/tauri.conf.json`, `src-tauri/build.rs` — bundle `hmux` sidecar.
- `src-tauri/src/commands.rs` + `ui/src/app/*` — `createdBy` in DTO, tooltip.
- `src-tauri/src/hooks_setup.rs`-style new module `claude_skill_setup.rs` + Settings toggle — opt-in skill.

---

### Task 1: Request/Response wire types and client

**Files:**
- Modify: `crates/hmux-core/src/ipc.rs`
- Test: same file, `mod tests`

**Interfaces:**
- Produces:
  - `pub const PROTOCOL_VERSION: u32 = 1;`
  - `pub struct Request { pub v: u32, pub id: u64, pub agent_id: String, pub op: String, #[serde(default)] pub args: serde_json::Value, #[serde(default)] pub pane: Option<String>, #[serde(default)] pub session_id: Option<String> }`
  - `pub struct Response { pub id: u64, pub ok: bool, #[serde(default)] pub data: Option<serde_json::Value>, #[serde(default)] pub error: Option<ErrorBody> }` with `Response::ok(id, data)` and `Response::err(id, code, message)`.
  - `pub struct ErrorBody { pub code: String, pub message: String }`
  - `WireMessage::Request(Request)`, ordered **before** `Usage` (Usage matches any object).
  - `pub fn request(socket: &Path, req: &Request, timeout: Duration) -> std::io::Result<Response>`

- [ ] **Step 1: Write failing tests** in `ipc.rs` tests: `request_round_trips_through_wire_message` (a `Request` JSON parses as `WireMessage::Request`, a hook line still parses as `Hook`, `{}` still parses as `Usage`); `request_ignores_unknown_fields`; `response_err_shape` (`ok:false`, `error.code`).
- [ ] **Step 2: Run** `cargo test -p hmux-core ipc::tests::request` — expect FAIL (types missing).
- [ ] **Step 3: Implement** the types above in `ipc.rs`. `request()` connects, writes one line, `shutdown(Write)`, sets read timeout to `timeout`, reads one line, parses `Response`; timeout → `io::ErrorKind::TimedOut`.
- [ ] **Step 4: Run** the same command — expect PASS; run `cargo test -p hmux-core ipc` — all existing ipc tests still PASS.
- [ ] **Step 5: Commit** `feat(ipc): request/response wire types and client`.

### Task 2: Server dispatches requests and replies

**Files:**
- Modify: `crates/hmux-core/src/ipc.rs` (`HookServer::spawn_with` → add `spawn_full`, `handle_conn`, `deliver_line`)
- Test: `ipc.rs` tests

**Interfaces:**
- Consumes: Task 1 types.
- Produces: `HookServer::spawn_full(self, on_hook, on_usage, on_request: impl Fn(Request) -> Response + Send + Sync + 'static) -> JoinHandle<()>`. `spawn` and `spawn_with` keep their signatures (delegating, with an `on_request` returning `Response::err(id, "unsupported", …)`).

Behavior: a `Request` line is never run on the accept thread — it gets its own thread (handlers call tmux), the response line is written to the same stream (write timeout 2 s), then the connection closes. `req.v != PROTOCOL_VERSION` → `err(id,"version",…)` without calling `on_request`.

- [ ] **Step 1: Write failing tests:** `request_gets_reply` (bind in tempdir, `spawn_full` with a handler echoing `args`; `request()` returns `ok` with the same data); `slow_request_does_not_block_hooks` (handler sleeps 500 ms; a hook sent meanwhile is delivered < 100 ms); `wrong_version_rejected` (`v:99` → `error.code == "version"`, handler not called); `hung_handler_times_out_client` (handler sleeps 3 s; `request(.., 300ms)` → `TimedOut`).
- [ ] **Step 2: Run** `cargo test -p hmux-core ipc::tests` — new tests FAIL.
- [ ] **Step 3: Implement** `spawn_full`; in `deliver_line`, `WireMessage::Request` is handed to a per-request thread together with a `try_clone()` of the stream.
- [ ] **Step 4: Run** `cargo test -p hmux-core ipc` — PASS.
- [ ] **Step 5: Commit** `feat(ipc): server replies to requests off the accept thread`.

### Task 3: tmux capture and send primitives

**Files:**
- Modify: `crates/hmux-core/src/tmux.rs`
- Test: `crates/hmux-core/tests/tmux_it.rs` (private tmux socket, existing `setup()`/`spec()` helpers)

**Interfaces:**
- Produces on `Tmux`:
  - `pub fn capture_pane(&self, session: &str, tail: usize) -> anyhow::Result<String>` — last `tail` lines (`capture-pane -p -J -t =session -S -<tail>`), trailing blank lines trimmed.
  - `pub fn send_literal(&self, session: &str, text: &str) -> anyhow::Result<()>` — `send-keys -t =session -l -- <text>` (`-l` literal, `--` guards leading `-`).
  - `pub fn send_enter(&self, session: &str) -> anyhow::Result<()>`.

- [ ] **Step 1: Write failing tests:** `capture_returns_recent_output` (session runs `sh -c 'echo hello; sleep 30'`, poll ≤ 3 s until `capture_pane(.., 50)` contains `hello`); `send_literal_is_not_key_names` (session runs `cat`; `send_literal("Enter")` then `send_enter`; capture shows the word `Enter` once, not an empty line only); `send_leading_dash` (`-n` typed literally); `capture_unknown_session_errors`.
- [ ] **Step 2: Run** `cargo test -p hmux-core --test tmux_it capture send` — FAIL.
- [ ] **Step 3: Implement** the three methods via `self.run(&[...])`; non-zero exit → `bail!` with stderr.
- [ ] **Step 4: Run** — PASS.
- [ ] **Step 5: Commit** `feat(tmux): capture_pane and literal send-keys`.

### Task 4: Store — `created_by` and name lookup

**Files:**
- Modify: `crates/hmux-core/src/store.rs`
- Test: same file

**Interfaces:**
- Produces: `Agent.created_by: Option<String>` (`#[serde(default, skip_serializing_if = "Option::is_none")]`, display name of the creating agent); `Store::find_in_workspace(&self, ws: &WorkspaceId, key: &str) -> Vec<&Agent>` — matches id exactly, else name exactly; returns every name match.

- [ ] **Step 1: Write failing tests:** `old_store_without_created_by_loads`; `find_in_workspace_by_id_beats_name`; `find_in_workspace_ignores_other_workspaces`; `find_in_workspace_returns_all_duplicate_names`.
- [ ] **Step 2: Run** `cargo test -p hmux-core store` — FAIL.
- [ ] **Step 3: Implement**; `add_agent` initialises `created_by: None`.
- [ ] **Step 4: Run** — PASS (all store tests).
- [ ] **Step 5: Commit** `feat(store): agent created_by and in-workspace lookup`.

### Task 5: App-side `term.*` handlers

**Files:**
- Create: `src-tauri/src/term_ops.rs`
- Modify: `src-tauri/src/lib.rs` (`mod term_ops;`), `src-tauri/src/app_state.rs` (build the login-shell command helper)
- Test: `term_ops.rs` `mod tests` using the `fx()` pattern from `app_state.rs` tests (private tmux socket, tempdir store)

**Interfaces:**
- Consumes: `Request`/`Response` (Task 1), `Tmux` methods (Task 3), `Store::find_in_workspace` (Task 4), `CoreState::spawn_agent_kind`.
- Produces: `pub fn handle(state: &AppState, req: Request, sink: &mut impl EventSink) -> Response`. Ops and `args`/`data` shapes:
  - `term.new` `{name, cwd?: string, cmd?: [string]}` → `{id, name}`. `cwd` must be inside the project path (canonicalised) else `bad_args`. With `cmd`, command is `[$SHELL, "-l", "-c", "<argv shell-quoted joined>; exec \"$SHELL\" -l"]`; sets `created_by` to the caller's name; calls `sink.workspaces_changed()`; does not change selection.
  - `term.ls` `{}` → `[{id, name, kind: "claude"|"shell", status}]` for the caller's workspace.
  - `term.read` `{target, tail?: 200}` → `{text}`. Any kind readable.
  - `term.send` `{target, text, enter?: bool}` → `{}`. Any kind, same workspace only.
  - `term.close` `{target}` → `{}`; only Shell agents with `created_by.is_some()`, else `forbidden`.
  - Error codes: `unknown_agent`, `bad_args`, `not_found`, `ambiguous` (message lists ids), `forbidden`, `unknown_op`, `tmux`.

- [ ] **Step 1: Write failing tests:** `unknown_agent_rejected`; `new_creates_shell_tab_with_created_by_and_runs_cmd` (cmd `["sh","-c","echo hi"]`, read back contains `hi`); `new_cmd_with_quotes_and_semicolon_runs_verbatim` (cmd `["echo","a;b 'c'"]` prints `a;b 'c'`); `new_cwd_outside_project_rejected`; `new_does_not_change_selection`; `ls_only_lists_callers_workspace`; `read_ambiguous_name_lists_ids`; `read_other_workspace_is_not_found`; `send_enter_flag`; `close_refuses_claude_agent_and_uncreated_shell`; `close_removes_session_and_agent`; `read_after_tab_gone_is_not_found`.
- [ ] **Step 2: Run** `cargo test -p hmux --features dev term_ops` (use the actual package name from `src-tauri/Cargo.toml`) — FAIL.
- [ ] **Step 3: Implement** `handle` as a `match req.op.as_str()` over private per-op functions; resolve caller via `store.agent(&AgentId(req.agent_id))`. Closing reuses the existing remove-agent path used by the `delete_agent` command (check `commands.rs`) so events fire.
- [ ] **Step 4: Run** — PASS.
- [ ] **Step 5: Commit** `feat(term): term.* request handlers`.

### Task 6: Wire handlers into the running app

**Files:**
- Modify: `src-tauri/src/hooks_runtime.rs` (`start`, ~line 331)
- Test: `hooks_runtime.rs` tests (fixture already builds a `CoreState`)

**Interfaces:** Consumes Tasks 2 and 5. `start` switches `server.spawn_with(..)` to `spawn_full(.., move |req| term_ops::handle(&app.state::<AppState>(), req, &mut AppSink(app.clone())))`.

- [ ] **Step 1: Write failing test:** `request_over_socket_creates_terminal` — bind a real `HookServer` with the fixture's handler wiring factored into a `fn request_handler(core, sink_factory)` so it is testable without a Tauri `AppHandle`; `ipc::request` a `term.ls` and assert the caller's agent appears.
- [ ] **Step 2: Run** `cargo test -p hmux --features dev request_over_socket` — FAIL.
- [ ] **Step 3: Implement** the factored handler and the `start` change.
- [ ] **Step 4: Run** — PASS, plus `cargo test -p hmux --features dev hooks_runtime` unchanged-green.
- [ ] **Step 5: Commit** `feat(app): serve term requests on the hook socket`.

### Task 7: `hmux` client binary

**Files:**
- Create: `crates/hmux-hook/src/bin/hmux.rs`, `crates/hmux-hook/src/cli.rs` (arg parsing + rendering, `pub` via a small `lib`-less `#[path]` include, or move to `hmux-core::cli` if cleaner)
- Modify: `crates/hmux-hook/Cargo.toml` (`[[bin]] name = "hmux"`)
- Test: `crates/hmux-hook/tests/hmux_cli.rs` (spawns the built binary against a fake `HookServer` in a tempdir, as `usage_cli.rs` does)

**Interfaces:**
- Consumes: `ipc::request`, `Request`, `env::var("AGENT_ID" | "SOCKET")`, `TMUX_PANE`.
- Produces: CLI surface `hmux term new <name> [--cwd DIR] [-- cmd…]`, `ls [--json]`, `read <target> [--tail N]`, `send <target> <text> [--enter]`, `close <target>`; request deadline 5 s; request id from `now_ms()`.
  - Exit `2` with stderr `hmux: not running inside hmux (HMUX_AGENT_ID unset)` when env missing; exit `2` when the socket is unreachable or the reply times out; exit `3` on `not_found`; exit `1` other errors (message to stderr).
  - Plain output: `new` prints the id; `ls` prints `id<TAB>name<TAB>kind<TAB>status`; `read` prints text verbatim.

- [ ] **Step 1: Write failing tests** (fake server returns canned `Response`s): `new_prints_id_and_sends_cmd_after_double_dash`; `ls_json_is_the_data_array`; `no_env_exits_2`; `dead_socket_exits_2`; `not_found_exits_3`; `send_text_starting_with_dash_after_target`; `hung_server_exits_2_within_6s`.
- [ ] **Step 2: Run** `cargo test -p hmux-hook --test hmux_cli` — FAIL.
- [ ] **Step 3: Implement** hand-rolled arg parsing (no new dependency); include `pane` from `TMUX_PANE` in every request.
- [ ] **Step 4: Run** — PASS.
- [ ] **Step 5: Commit** `feat(cli): hmux term client`.

### Task 8: Ship `hmux` and put it on PATH

**Files:**
- Modify: `scripts/copy-hook.sh` (also build and copy `hmux` → `src-tauri/binaries/hmux-<triple>`), `src-tauri/tauri.conf.json` (`externalBin` add `"binaries/hmux"`), `src-tauri/build.rs` (stub for both), `src-tauri/src/app_state.rs` (`agent_env`)
- Test: `src-tauri/src/lib.rs` `flavor_tests` / `app_state.rs` tests

**Interfaces:** Produces `pub fn session_path(login: &str, exe_dir: Option<&Path>) -> String` — `exe_dir` prepended to `login` (no duplicate if already first); `agent_env` uses `session_path(&login_path(), std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)).as_deref())`.

- [ ] **Step 1: Write failing tests:** `session_path_prepends_exe_dir`; `session_path_no_duplicate`; `session_path_without_exe_dir_is_login_path`; extend `agents_carry_this_flavours_app_id` to assert the env `PATH` starts with the exe dir.
- [ ] **Step 2: Run** `cargo test -p hmux --features dev session_path` — FAIL.
- [ ] **Step 3: Implement** `session_path` and the script/config changes. In dev, `copy-hook.sh` builds both bins into `target/debug`, which is `current_exe`'s dir under `cargo tauri dev`.
- [ ] **Step 4: Run** the tests — PASS; run `scripts/copy-hook.sh` and confirm `src-tauri/binaries/hmux-<triple>` exists.
- [ ] **Step 5: Commit** `feat(bundle): ship hmux sidecar and add its dir to session PATH`.

### Task 9: Tooltip "created by"

**Files:**
- Modify: `src-tauri/src/commands.rs` (`AgentDto.created_by: Option<String>`, camelCase, skip if none), `ui/src/app/api.service.ts` + `mock-api.ts` (type), tab template in `ui/src/app/app.component.ts`
- Test: `commands.rs` DTO test; `ui/src/app/app.component.spec.ts`

- [ ] **Step 1: Write failing tests:** `agent_dto_includes_created_by`; UI spec `tab_title_mentions_creator` — a tab whose agent has `createdBy: "agent 1"` has a `title` containing `created by agent 1`; a tab without it has no such text.
- [ ] **Step 2: Run** `cargo test -p hmux --features dev agent_dto` and `cd ui && npm test -- --include app.component.spec.ts` — FAIL.
- [ ] **Step 3: Implement** the DTO field and tooltip binding.
- [ ] **Step 4: Run** both — PASS.
- [ ] **Step 5: Commit** `feat(ui): show which agent created a terminal tab`.

### Task 10: Opt-in Claude skill

**Files:**
- Create: `src-tauri/src/claude_skill_setup.rs` (modelled on `statusline_setup.rs`: install/uninstall/status, prod-only unless the settings-path override is set), `crates/hmux-core/assets/hmux-terminals-skill.md`
- Modify: `crates/hmux-core/src/settings.rs` (`hmux_skill: bool`, default false), `commands.rs` (toggle command), `ui/src/app/settings-panel.component.ts` (toggle), `lib.rs`
- Test: `claude_skill_setup.rs` tests with a tempdir as Claude config dir; `settings.rs`; `settings-panel.component.spec.ts`

**Interfaces:** Produces `pub fn install(dir: &Path) -> anyhow::Result<()>` / `uninstall(dir)` / `is_installed(dir) -> bool`, writing `<dir>/skills/hmux-terminals/SKILL.md` whose frontmatter `description` says to use it when asked to open/read/drive terminals, body documents the five commands and exit codes.

- [ ] **Step 1: Write failing tests:** `install_writes_skill_and_is_idempotent`; `uninstall_removes_only_our_dir`; `dev_flavor_never_touches_real_claude_dir`; `settings_default_off`; UI `skill_toggle_calls_api`.
- [ ] **Step 2: Run** the three suites — FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** — PASS.
- [ ] **Step 5: Commit** `feat(settings): opt-in Claude skill for hmux term`.

### Task 11: End-to-end proof in hmux Dev (manual, ask first)

- [ ] **Step 1:** Ask the owner before launching hmux Dev (it must not touch prod hmux).
- [ ] **Step 2:** `scripts/build-dev.sh`; start hmux Dev; in a Claude tab run `hmux term new dev -- sleep 300`, `hmux term ls`, `hmux term send dev "echo hi" --enter`, `hmux term read dev --tail 5`, `hmux term close dev`.
- [ ] **Step 3:** Expect: tab appears without focus change, tooltip says created by the Claude tab, read shows `hi`, close removes the tab. Record results in `docs/phase4-notes.md`.
- [ ] **Step 4: Commit** `docs: hmux term manual QA notes`.

---

## Self-review

- **Spec coverage:** foundation 1 → T1–T2, 2 → T5/T7 (agent_id + `TMUX_PANE`/`session_id` fields carried), 4 → T8; track step 3 (`term` commands) → T3–T7, T9; step 5 (skill) → T10. Foundation 3, tray, teams, spike, `.hmux.json`, All-together → deliberately later plans.
- **Type consistency:** `Request`/`Response`/`ErrorBody` (T1) used unchanged in T2, T5–T7; `Tmux::{capture_pane,send_literal,send_enter}` (T3) used in T5; `Agent.created_by`/`find_in_workspace` (T4) used in T5, T9.
- **Open choice flagged:** `hmux` as a second `[[bin]]` rather than argv[0] multi-call on `hmux-hook` — avoids hook-path risk (hooks must stay fast and silent).
