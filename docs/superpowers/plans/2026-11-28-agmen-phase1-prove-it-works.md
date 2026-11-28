# Agmen Phase 1 — Prove It Works — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** One workspace, Claude agents running in tmux and shown in an xterm.js pane; Claude Code hooks drive status; a real macOS banner fires and clicking it focuses the pane; quitting the app leaves agents running and reopening re-attaches; a hook relaunches the quit app.

**Architecture:** Cargo workspace. `agmen-core` (plain Rust library, no Tauri) holds tmux control, store, hook protocol, status state machine, IPC, spool, hook installer and PTY bridge — all unit/integration tested without a GUI. `agmen-hook` is a tiny CLI that Claude Code hooks call. `src-tauri` is the Tauri 2 app wiring core into commands/events, native notifications and tray. `ui` is a minimal zoneless Angular app with one xterm.js pane.

**Tech Stack:** Rust 1.96, Tauri 2.13 (stable 2.x — NOT 3.0 alpha), `portable-pty` 0.9, `objc2-user-notifications` 0.3 (macOS), `notify-rust` 4 (Linux), `serde`/`serde_json`, `dirs`, `anyhow`/`thiserror`, `tempfile` (tests). Angular 22 (standalone, zoneless, signals, Vitest), `@xterm/xterm` 6 + `@xterm/addon-fit` + `@xterm/addon-webgl`, `@tauri-apps/api` 2. tmux 3.5a (Homebrew). Claude Code 2.1.x.

**Spec:** `docs/superpowers/specs/2026-11-28-agmen-design.md` (Phase 1 = §8 step 1).

## Global Constraints

- **Function first, minimal styling** (owner's direction): default/plain UI, no theming, icons or polish.
- Bundle identifier: `com.agmen.app`. Product name: `Agmen`. Default git branch `master`.
- tmux always on dedicated socket: `tmux -L agmen -f <agmen.tmux.conf>`. Never touch the user's default tmux server.
- tmux session name per agent: `agm-<workspaceId>-<agentId>`. IDs: workspace `w` + 6 lowercase hex, agent `a` + 6 lowercase hex (e.g. `w3f9a01`, `a0b12cd`).
- Env vars injected into every agent session: `AGMEN_AGENT_ID`, `AGMEN_SOCKET`, `AGMEN_SPOOL`, `PATH` (user's login-shell PATH).
- `agmen-hook` must: no-op instantly (exit 0, no output) when `AGMEN_AGENT_ID` unset; **never write to stdout** (PermissionRequest parses stdout); always exit 0; finish < 1 s.
- Hooks installed into user-level `~/.claude/settings.json`, merged non-destructively, backup before change. Tests NEVER touch the real file — always a temp path.
- Data dir: `dirs::data_dir()/Agmen` (macOS `~/Library/Application Support/Agmen`), overridable by `AGMEN_DATA_DIR` (tests, QA). Files: `store.json`, `agmen.sock`, `spool.jsonl`, `agmen.tmux.conf`, `events.log`.
- No screen-scraping for status, not even as fallback.
- Tauri byte streaming uses `tauri::ipc::Channel<InvokeResponseBody>` with `InvokeResponseBody::Raw` (ArrayBuffer in JS) — never JSON number arrays.
- Angular: zoneless (`provideZonelessChangeDetection()`); terminal bytes never pass through Angular change detection.
- Phase 1 is macOS-verified; Linux code paths compile (`cfg(target_os = "linux")`) but are not polished.

## Review Focus

1. **App launched from Finder/`open` has a minimal PATH** (`/usr/bin:/bin:/usr/sbin:/sbin`) — `tmux` and `claude` not found. Expect: app resolves the login-shell PATH and finds both. Test in Task 2 (`login_path_contains_homebrew`), Task 3 (`tmux_bin_resolves_without_path`).
2. **Stale socket file** left by a crashed app — next launch must still bind. Test in Task 5 (`bind_replaces_stale_socket`).
3. **Existing user hooks** (the owner already has SessionStart/UserPromptSubmit hooks) must survive install/uninstall untouched, and re-install must not duplicate. Test in Task 6 (`install_preserves_foreign_hooks`, `install_is_idempotent`).
4. **Hook called by a Claude not started by Agmen** (owner's normal Claude sessions) must do nothing and print nothing. Test in Task 7 (`noop_without_agent_id`).
5. **Agent exits / tmux session killed externally** while pane attached — app must not hang or crash; pane shows ended state, status Stopped after reconcile. Test in Task 8 (`pty_on_exit_fires_when_session_killed`) and Task 4 (`reconcile_marks_missing_stopped`).

---

## File Structure

```
agmen/
  Cargo.toml                        # [workspace] members = crates/*, src-tauri
  package.json                      # root scripts: dev, build, test; devDeps @tauri-apps/cli
  crates/agmen-core/
    Cargo.toml
    assets/agmen.tmux.conf
    src/lib.rs                      # pub mod re-exports
    src/paths.rs                    # Paths, login_path()
    src/ids.rs                      # WorkspaceId, AgentId, session_name()
    src/tmux.rs                     # Tmux, SessionSpec
    src/store.rs                    # Store, Workspace, Agent, Status persistence, reconcile
    src/hook_event.rs               # HookEvent, HookMessage, parse_hook()
    src/status.rs                   # Status, Alert, ViewCtx, transition(), should_banner()
    src/ipc.rs                      # send(), HookServer
    src/spool.rs                    # append(), drain()
    src/installer.rs                # install_hooks(), uninstall_hooks(), hooks_installed()
    src/pty.rs                      # PtySession, spawn()
    tests/tmux_it.rs                # real tmux integration
    tests/pipeline_it.rs            # tmux + fake-claude + agmen-hook + HookServer end-to-end
  crates/agmen-hook/
    Cargo.toml
    src/main.rs
    src/relaunch.rs
  src-tauri/
    Cargo.toml  tauri.conf.json  build.rs  capabilities/default.json
    src/main.rs  src/lib.rs
    src/app_state.rs                # AppState: Store, Tmux, PtyRegistry, ViewState
    src/commands.rs                 # #[tauri::command]s
    src/hooks_runtime.rs            # HookServer + spool drain → status → events/banners
    src/notify/mod.rs  src/notify/macos.rs  src/notify/linux.rs
    src/lifecycle.rs                # tray, hide-on-close, --background, single instance
    src/eventlog.rs                 # append lines to events.log
  ui/                               # Angular app (ng new)
    src/app/api.service.ts
    src/app/terminal-pane.component.ts
    src/app/app.component.ts
    src/app/*.spec.ts
  tests/fixtures/fake-claude.sh
  scripts/e2e-phase1.sh
  docs/phase1-manual-checklist.md
```

---

### Task 1: Scaffold workspace, app shell and build

**Files:** Create everything at repo root listed above as empty-but-compiling skeletons: `Cargo.toml`, `crates/agmen-core` (lib with `pub fn version() -> &'static str`), `crates/agmen-hook` (bin, `fn main(){}`), `src-tauri` (Tauri 2 app showing the Angular index), `ui` (via `npx @angular/cli@22 new ui --style=css --ssr=false --routing=false --skip-git --zoneless`), root `package.json`, `.gitignore` (add `target/`, `node_modules/`, `ui/dist/`, `.angular/`).

**Interfaces:**
- Produces: `npm run dev` (= `tauri dev`), `npm run build` (= `tauri build --debug --bundles app`), `npm test` (= `cargo test --workspace && npm --prefix ui test -- --watch=false`).
- `tauri.conf.json`: `identifier: "com.agmen.app"`, `productName: "Agmen"`, `build.devUrl: "http://localhost:4200"`, `build.frontendDist: "../ui/dist/ui/browser"`, `beforeDevCommand: "npm --prefix ui start"`, `beforeBuildCommand: "npm --prefix ui run build"`, `bundle.externalBin: ["binaries/agmen-hook"]` (sidecar; build step copies `target/<profile>/agmen-hook` to `src-tauri/binaries/agmen-hook-<target-triple>` — add an npm `prebuild`/`predev` script `scripts/copy-hook.sh` that runs `cargo build -p agmen-hook` and copies it), `macOS.signingIdentity: "Developer ID Application: Sam Bailey (8J9PM26N5U)"` only in a `tauri.macos.conf.json` used for build (dev unsigned is fine).

- [ ] **Step 1:** Scaffold as above. Add `ui` Vitest config from Angular CLI defaults.
- [ ] **Step 2:** Run `cargo test --workspace` → PASS (0 tests ok). Run `npm --prefix ui test -- --watch=false` → PASS.
- [ ] **Step 3:** Run `npm run build` → produces `target/debug/bundle/macos/Agmen.app` containing `Contents/MacOS/agmen-hook`. Verify: `ls target/debug/bundle/macos/Agmen.app/Contents/MacOS/` lists `agmen` (or `Agmen`) and `agmen-hook`.
- [ ] **Step 4:** Verify `defaults read "$PWD/target/debug/bundle/macos/Agmen.app/Contents/Info" CFBundleIdentifier` → `com.agmen.app`.
- [ ] **Step 5: Commit** `chore: scaffold agmen workspace, tauri shell, angular ui`

---

### Task 2: Paths and login PATH

**Files:** `crates/agmen-core/src/paths.rs`, `src/ids.rs`.

**Interfaces — Produces:**
- `pub struct Paths { pub data_dir: PathBuf, pub store: PathBuf, pub socket: PathBuf, pub spool: PathBuf, pub tmux_conf: PathBuf, pub event_log: PathBuf }`
- `impl Paths { pub fn from_env() -> anyhow::Result<Paths>; pub fn at(dir: &Path) -> Paths; pub fn ensure(&self) -> anyhow::Result<()> }` — `ensure` creates dir and writes `tmux_conf` from `include_str!("../assets/agmen.tmux.conf")` (always overwrite, so config updates ship).
- `pub fn login_path() -> String` — runs `$SHELL -l -c 'printf %s "$PATH"'` (fallback `/bin/zsh`), 3 s timeout; on failure returns current `PATH` with `/opt/homebrew/bin:/usr/local/bin` prepended. Cache in a `OnceLock`.
- `ids.rs`: `pub struct WorkspaceId(pub String); pub struct AgentId(pub String);` (serde transparent, Clone/Eq/Hash/Display), `WorkspaceId::new()`, `AgentId::new()` (random 6 hex via `rand` or `getrandom`), `pub fn session_name(ws: &WorkspaceId, a: &AgentId) -> String` → `agm-{ws}-{a}`.
- `assets/agmen.tmux.conf` contents (exact): `set -g status off`, `set -g prefix None`, `unbind C-b`, `set -g mouse on`, `set -g history-limit 50000`, `set -sg escape-time 0`, `set -g default-terminal "tmux-256color"`, `set -as terminal-features ",xterm-256color:RGB"`, `set -g set-titles off`, `set -g remain-on-exit on`, `set -g window-size latest`, `set -g aggressive-resize on`, `set -g set-clipboard on`.

- [ ] **Step 1: Failing tests** in `paths.rs`:
  - `at_layout`: `Paths::at("/x")` → `socket == "/x/agmen.sock"`, `spool == "/x/spool.jsonl"`, `store == "/x/store.json"`, `tmux_conf == "/x/agmen.tmux.conf"`, `event_log == "/x/events.log"`.
  - `from_env_honours_override`: with `AGMEN_DATA_DIR=<tmp>` → `data_dir == tmp`.
  - `ensure_writes_conf`: after `ensure()`, conf file contains `remain-on-exit on`.
  - `login_path_contains_homebrew` (`#[cfg(target_os="macos")]`): `login_path()` contains `/opt/homebrew/bin` (owner's machine has Homebrew there).
  - `ids.rs`: `session_name_format` → regex `^agm-w[0-9a-f]{6}-a[0-9a-f]{6}$`; `ids_unique` (1000 AgentIds distinct).
- [ ] **Step 2:** `cargo test -p agmen-core` → FAIL (not defined).
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** `cargo test -p agmen-core` → PASS.
- [ ] **Step 5: Commit** `feat(core): paths, ids, login PATH, tmux config`

---

### Task 3: tmux manager

**Files:** `crates/agmen-core/src/tmux.rs`, `tests/tmux_it.rs`.

**Interfaces:**
- Consumes: `Paths.tmux_conf`, `login_path()`.
- Produces:
  - `pub struct SessionSpec { pub name: String, pub cwd: PathBuf, pub env: Vec<(String, String)>, pub command: Vec<String> }`
  - `pub struct Tmux { socket_name: String, conf: PathBuf, bin: PathBuf }`
  - `impl Tmux { pub fn new(socket_name: &str, conf: PathBuf) -> anyhow::Result<Tmux>; pub fn new_session(&self, s: &SessionSpec) -> anyhow::Result<()>; pub fn has_session(&self, name: &str) -> anyhow::Result<bool>; pub fn list_sessions(&self) -> anyhow::Result<Vec<String>>; pub fn kill_session(&self, name: &str) -> anyhow::Result<()>; pub fn attach_argv(&self, name: &str) -> Vec<String>; pub fn kill_server(&self) -> anyhow::Result<()> }`
  - `pub fn agent_command(shell: &str) -> Vec<String>` → `[shell, "-l", "-c", "exec claude"]`.
- `new` resolves tmux binary: search `login_path()` entries, then `/opt/homebrew/bin/tmux`, `/usr/local/bin/tmux`, `/usr/bin/tmux`; error `"tmux not found — install with: brew install tmux"`.
- Every invocation: `<bin> -L <socket_name> -f <conf> ...`. `new_session` → `new-session -d -s <name> -c <cwd> -x 200 -y 50 -e K=V ... -- <command...>`. `list_sessions` returns `[]` (not error) when no server is running ("no server running" / "error connecting"). `attach_argv` → `[bin, "-L", socket, "-f", conf, "attach-session", "-t", name]`.
- Production socket name `"agmen"`; tests use `format!("agmen-test-{}", random)` and `kill_server()` in a drop guard.

- [ ] **Step 1: Failing tests** `tests/tmux_it.rs`:
  - `create_list_kill`: new_session(cmd `["sleep","30"]`) → `has_session` true, `list_sessions` contains name; `kill_session` → `has_session` false.
  - `env_is_injected`: session cmd `["sh","-c","echo $AGMEN_AGENT_ID > <tmp>/out; sleep 5"]` with env `AGMEN_AGENT_ID=a123456` → file contains `a123456` within 2 s.
  - `list_empty_without_server`: fresh socket name → `Ok(vec![])`.
  - `remain_on_exit_keeps_session`: cmd `["true"]` → after 500 ms `has_session` still true.
  - `tmux_bin_resolves_without_path`: with process `PATH=/usr/bin:/bin`, `Tmux::new` succeeds.
  - `uses_private_socket`: after creating a session, `tmux list-sessions` on the default socket does not include the name.
- [ ] **Step 2:** `cargo test -p agmen-core --test tmux_it` → FAIL.
- [ ] **Step 3:** Implement with `std::process::Command`; stderr included in errors.
- [ ] **Step 4:** Tests PASS.
- [ ] **Step 5: Commit** `feat(core): tmux manager on private socket`

---

### Task 4: Store

**Files:** `crates/agmen-core/src/store.rs`.

**Interfaces — Produces:**
- `pub enum Status { Idle, Running, NeedsYou, Done, Stopped }` (serde lowercase snake: `"idle" | "running" | "needs_you" | "done" | "stopped"`) — defined in `status.rs` (Task 6) is NOT allowed to diverge: define `Status` here in `store.rs`? **No — define `Status` in `status.rs` in this task as a bare enum** and import it in store; Task 6 adds behaviour.
- `pub enum AgentKind { Claude, Shell }`
- `pub struct Agent { pub id: AgentId, pub workspace_id: WorkspaceId, pub name: String, pub kind: AgentKind, pub session: String, pub claude_session_id: Option<String>, pub status: Status, pub status_changed_ms: u64 }`
- `pub struct Workspace { pub id: WorkspaceId, pub name: String, pub path: PathBuf, pub agents: Vec<Agent> }`
- `pub struct Store { path: PathBuf, pub workspaces: Vec<Workspace> }`
- `impl Store { pub fn load(path: &Path) -> anyhow::Result<Store>; pub fn save(&self) -> anyhow::Result<()>; pub fn add_workspace(&mut self, name: &str, path: &Path) -> anyhow::Result<WorkspaceId>; pub fn add_agent(&mut self, ws: &WorkspaceId, name: Option<&str>, kind: AgentKind) -> anyhow::Result<AgentId>; pub fn agent(&self, id: &AgentId) -> Option<&Agent>; pub fn agent_mut(&mut self, id: &AgentId) -> Option<&mut Agent>; pub fn workspace(&self, id: &WorkspaceId) -> Option<&Workspace>; pub fn remove_agent(&mut self, id: &AgentId) -> Option<Agent>; pub fn reconcile(&mut self, live_sessions: &[String]) -> Vec<String> }`
- `load` of missing file → empty store; corrupt JSON → rename to `store.json.corrupt-<ms>` and start empty (log warning), never panic.
- `save` atomic: write `store.json.tmp` then rename.
- `add_workspace` errors if path is not an existing directory. Default agent names `agent 1`, `agent 2`… (lowest unused number in that workspace).
- `reconcile` sets agents whose `session` not in `live_sessions` to `Stopped`; returns live sessions starting `agm-` with no matching agent (orphans).

- [ ] **Step 1: Failing tests**: `load_missing_is_empty`, `roundtrip_save_load`, `corrupt_file_recovers` (file renamed, store empty), `add_workspace_rejects_missing_dir`, `default_agent_names_increment` (`agent 1`, `agent 2`; remove `agent 1` → next is `agent 1`), `reconcile_marks_missing_stopped`, `reconcile_returns_orphans` (input `["agm-wxxxxxx-ayyyyyy","personal"]` with no agents → `["agm-wxxxxxx-ayyyyyy"]`), `status_serializes_snake` (`NeedsYou` → `"needs_you"`).
- [ ] **Step 2:** Run → FAIL. **Step 3:** Implement. **Step 4:** Run → PASS.
- [ ] **Step 5: Commit** `feat(core): JSON store with reconcile`

---

### Task 5: Hook protocol, IPC and spool

**Files:** `crates/agmen-core/src/hook_event.rs`, `src/ipc.rs`, `src/spool.rs`.

**Interfaces — Produces:**
- `pub enum NotificationKind { PermissionPrompt, IdlePrompt, NeedsInput, Other(String) }` — `NeedsInput` = `elicitation_dialog | elicitation_url_dialog | agent_needs_input`.
- `pub enum HookEvent { SessionStart { claude_session_id: String }, PromptSubmitted, ToolStarting { tool_name: String }, ToolFinished, PermissionRequested { tool_name: String }, Notification { kind: NotificationKind, message: String }, Stopped { last_message: Option<String> }, SessionEnded { reason: String } }` (serde tagged `{"type": ...}`)
- `pub struct HookMessage { pub agent_id: String, pub event: HookEvent, pub ts_ms: u64 }`
- `pub fn parse_hook(event_name: &str, payload: &serde_json::Value) -> Option<HookEvent>` mapping Claude Code hook names → events: `SessionStart` (`session_id`), `UserPromptSubmit`, `PreToolUse` (`tool_name`), `PostToolUse`, `PermissionRequest` (`tool_name`), `Notification` (`notification_type`, `message`), `Stop` (`last_assistant_message`), `SessionEnd` (`reason`). Unknown event → `None`. Missing fields → defaults (`""`, `None`), never panic.
- `pub fn HookEvent::is_attention(&self) -> bool` — true for `PermissionRequested`, `Stopped`, `ToolStarting{tool_name=="AskUserQuestion"}`, `Notification{PermissionPrompt|NeedsInput}`.
- `ipc.rs`: `pub fn send(socket: &Path, msg: &HookMessage, timeout: Duration) -> std::io::Result<()>` (connect, write one JSON line, close); `pub struct HookServer`; `impl HookServer { pub fn bind(socket: &Path) -> anyhow::Result<HookServer>; pub fn spawn(self, on_msg: impl Fn(HookMessage) + Send + Sync + 'static) -> std::thread::JoinHandle<()> }`. `bind` removes an existing socket file only if connecting to it fails (stale); if a live server answers → error `"another Agmen is running"`. Socket file mode 0600. Malformed lines are logged and skipped.
- `spool.rs`: `pub fn append(path: &Path, msg: &HookMessage) -> std::io::Result<()>` (O_APPEND, one line, file mode 0600); `pub fn drain(path: &Path) -> std::io::Result<Vec<HookMessage>>` (rename to `<path>.draining`, read, delete; malformed lines skipped; missing file → `[]`).

- [ ] **Step 1: Failing tests**: `parse_session_start`, `parse_permission_request` (`{"tool_name":"Bash"}` → `PermissionRequested{tool_name:"Bash"}`), `parse_notification_kinds` (each of `permission_prompt`, `idle_prompt`, `elicitation_dialog`, `agent_needs_input`, `auth_success`→`Other`), `parse_stop_last_message`, `parse_unknown_is_none`, `parse_missing_fields_no_panic` (`{}` for every event), `is_attention_table`; `send_and_receive` (bind tmp socket, spawn, send 3 msgs → callback receives 3 in order within 1 s), `send_fails_without_server` (`Err`), `bind_replaces_stale_socket` (create a plain file / dead socket at path → bind ok), `bind_refuses_live_server`; `spool_append_drain_roundtrip`, `drain_missing_is_empty`, `drain_skips_malformed`.
- [ ] **Step 2:** FAIL. **Step 3:** Implement. **Step 4:** PASS.
- [ ] **Step 5: Commit** `feat(core): hook protocol, unix-socket IPC, spool`

---

### Task 6: Status state machine

**Files:** `crates/agmen-core/src/status.rs`.

**Interfaces — Produces:**
- `pub enum Alert { NeedsYou { reason: String }, Done { summary: Option<String> } }`
- `pub struct ViewCtx { pub pane_focused: bool, pub app_active: bool }`
- `pub fn transition(current: Status, ev: &HookEvent, view: ViewCtx) -> (Status, Option<Alert>)`
- `pub fn should_banner(view: ViewCtx) -> bool` → `!(view.pane_focused && view.app_active)`
- `pub fn on_viewed(current: Status) -> Status` → `Done → Idle`, else unchanged.

Transition table (exact):

| Event | New status | Alert (only if `current != new`) |
|---|---|---|
| SessionStart | Idle | — |
| PromptSubmitted, ToolFinished | Running | — |
| ToolStarting `AskUserQuestion` | NeedsYou | `NeedsYou{"Has a question for you"}` |
| ToolStarting other | Running | — |
| PermissionRequested{t} | NeedsYou | `NeedsYou{"Needs permission: {t}"}` |
| Notification PermissionPrompt | NeedsYou | `NeedsYou{"Needs permission"}` |
| Notification NeedsInput | NeedsYou | `NeedsYou{"Waiting for your input"}` |
| Notification IdlePrompt / Other | unchanged | — |
| Stopped{m}, view focused && active | Idle | — |
| Stopped{m}, otherwise | Done | `Done{summary: first non-empty line of m, truncated to 120 chars with "…"}` |
| SessionEnded | Stopped | — |

- [ ] **Step 1: Failing tests:** one test per table row, plus `no_repeat_alert_when_already_needs_you` (NeedsYou + PermissionPrompt → no alert), `idle_prompt_after_done_ignored` (Done + IdlePrompt → Done, no alert), `summary_truncates_120`, `should_banner_suppressed_only_when_focused_and_active` (4 combos), `on_viewed_done_to_idle`.
- [ ] **Step 2:** FAIL. **Step 3:** Implement. **Step 4:** PASS.
- [ ] **Step 5: Commit** `feat(core): status state machine`

---

### Task 7: Hook installer + `agmen-hook` CLI

**Files:** `crates/agmen-core/src/installer.rs`, `crates/agmen-hook/src/main.rs`, `crates/agmen-hook/src/relaunch.rs`, `tests/fixtures/fake-claude.sh`, `crates/agmen-core/tests/pipeline_it.rs`.

**Interfaces:**
- Consumes: `parse_hook`, `HookMessage`, `ipc::send`, `spool::append`, `HookEvent::is_attention`.
- Produces:
  - `pub const HOOK_EVENTS: [&str; 8] = ["SessionStart","UserPromptSubmit","PreToolUse","PostToolUse","PermissionRequest","Notification","Stop","SessionEnd"];`
  - `pub fn install_hooks(settings: &Path, hook_bin: &Path) -> anyhow::Result<bool>` (returns whether file changed); `pub fn uninstall_hooks(settings: &Path) -> anyhow::Result<bool>`; `pub fn hooks_installed(settings: &Path, hook_bin: &Path) -> anyhow::Result<bool>`.
  - Entry added per event: `{"hooks":[{"type":"command","command":"'<hook_bin>' <Event>","timeout":5}]}` (no matcher). An entry is "ours" iff any of its commands contains `agmen-hook`. Install removes existing ours then appends fresh ones (handles moved binary), preserves all other keys/entries and their order. Writes backup `settings.json.agmen-bak-<ms>` before changing an existing file. Missing file → created with only `hooks`. Invalid JSON → `Err`, file untouched. Output JSON pretty-printed 2-space.
  - `agmen-hook <EventName>`: if `AGMEN_AGENT_ID` unset/empty → exit 0. Read stdin (cap 1 MiB, 500 ms), parse JSON (invalid → exit 0). `parse_hook` → `None` → exit 0. Build `HookMessage`. `ipc::send(AGMEN_SOCKET, msg, 300ms)`; on error → `spool::append(AGMEN_SPOOL, msg)` and if `is_attention()` → `relaunch::relaunch()`. Exit 0 always; nothing on stdout; errors to stderr only.
  - `relaunch::relaunch()`: if env `AGMEN_RELAUNCH_CMD` set → run it via `sh -c` detached (tests); else macOS `open -g -b com.agmen.app --args --background`; Linux spawn `AGMEN_APP_BIN` (or `agmen` in PATH) with `--background`, detached (setsid). Never waits.
  - `fake-claude.sh <hook_bin>`: emits, via `printf '<json>' | "$1" <Event>`: `SessionStart {"session_id":"s-1"}`, `UserPromptSubmit {"prompt":"hi"}`, `PermissionRequest {"tool_name":"Bash"}`, `PostToolUse {}`, `Stop {"last_assistant_message":"All tests pass\nmore"}`; then `sleep 30`.

- [ ] **Step 1: Failing tests** (installer, temp files only): `install_into_missing_file`, `install_preserves_foreign_hooks` (fixture = owner's existing shape: SessionStart+UserPromptSubmit caveman node hooks plus `model`, `env` keys → all still present, ours appended), `install_is_idempotent` (twice → identical file, one entry per event), `install_replaces_moved_binary`, `install_writes_backup`, `install_rejects_invalid_json` (file unchanged), `uninstall_removes_only_ours`, `hooks_installed_true_after_install`.
- [ ] **Step 2: Failing tests** `pipeline_it.rs` (build `agmen-hook` via `env!("CARGO_BIN_EXE_agmen-hook")` — add `agmen-hook` as dev-dependency or use `escargot`/`cargo build` in test setup):
  - `noop_without_agent_id`: run hook with stdin `{}` and no env → exit 0, stdout empty, no socket traffic.
  - `stdout_always_empty`: with env set and server up, every event → stdout empty.
  - `end_to_end_via_tmux`: HookServer on tmp socket; tmux (test socket) session running `fake-claude.sh <hook_bin>` with env `AGMEN_AGENT_ID=a000001`, `AGMEN_SOCKET`, `AGMEN_SPOOL`; within 3 s receive 5 messages; feeding them through `transition` from Idle yields statuses `[Idle, Running, NeedsYou, Running, Done]` and exactly two alerts (`NeedsYou{"Needs permission: Bash"}`, `Done{Some("All tests pass")}`).
  - `spools_and_relaunches_when_app_down`: no server; `AGMEN_RELAUNCH_CMD="touch <tmp>/relaunched"` → after PermissionRequest: spool has 1 msg, marker exists; after UserPromptSubmit only: spool grows, no new relaunch (delete marker first, assert absent).
  - `hook_is_fast`: each invocation < 1 s with server down.
- [ ] **Step 3:** FAIL. **Step 4:** Implement. **Step 5:** PASS.
- [ ] **Step 6: Commit** `feat: hook installer and agmen-hook CLI with spool + relaunch`

---

### Task 8: PTY bridge (core)

**Files:** `crates/agmen-core/src/pty.rs` (+ tests in `tests/tmux_it.rs`).

**Interfaces — Produces:**
- `pub struct PtySession` (owns master, writer, child killer, reader thread)
- `pub fn spawn(argv: &[String], env: &[(String,String)], cols: u16, rows: u16, on_data: impl FnMut(&[u8]) + Send + 'static, on_exit: impl FnOnce() + Send + 'static) -> anyhow::Result<PtySession>` — uses `portable_pty::native_pty_system()`, sets `TERM=xterm-256color`, reader thread reads 16 KiB chunks → `on_data`; EOF/err → `on_exit` once.
- `impl PtySession { pub fn write(&self, data: &[u8]) -> anyhow::Result<()>; pub fn resize(&self, cols: u16, rows: u16) -> anyhow::Result<()>; pub fn close(self) }` — `close` kills the *attach client* only (tmux session keeps running).

- [ ] **Step 1: Failing tests:**
  - `attach_streams_output`: tmux session runs `sh -c 'echo HELLO_AGMEN; sleep 30'`; spawn `attach_argv` → collected bytes contain `HELLO_AGMEN` within 2 s.
  - `write_reaches_session`: session runs `cat`; write `ping\r` → output contains `ping`.
  - `close_keeps_session_alive`: after `close()`, `has_session` true.
  - `reattach_repaints`: close, spawn again → output again contains `HELLO_AGMEN`.
  - `pty_on_exit_fires_when_session_killed`: `kill_session` while attached → `on_exit` called within 2 s.
  - `resize_ok`: `resize(120,40)` → `tmux display -p -t <name> '#{window_width}'` = `120` within 1 s.
- [ ] **Step 2:** FAIL. **Step 3:** Implement. **Step 4:** PASS.
- [ ] **Step 5: Commit** `feat(core): PTY bridge for tmux attach`

---

### Task 9: Tauri app — state, commands, hook runtime

**Files:** `src-tauri/src/{lib.rs, app_state.rs, commands.rs, hooks_runtime.rs, eventlog.rs}`, `capabilities/default.json`.

**Interfaces:**
- Consumes: everything from core.
- Produces (commands, names exact — UI relies on them):
  - `get_state() -> StateDto` where `StateDto { workspaces: Vec<WorkspaceDto> }`, `WorkspaceDto { id, name, path, agents: Vec<AgentDto> }`, `AgentDto { id, name, status }` (camelCase serde).
  - `create_workspace(name: String, path: String) -> WorkspaceDto`
  - `create_agent(workspace_id: String, name: Option<String>) -> AgentDto` — store add, `tmux.new_session` with cwd = workspace path, env (`AGMEN_AGENT_ID`, `AGMEN_SOCKET`, `AGMEN_SPOOL`, `PATH`=login_path), command `agent_command($SHELL or /bin/zsh)`; save store.
  - `attach_pane(agent_id: String, cols: u16, rows: u16, on_data: Channel<InvokeResponseBody>) -> ()` — closes any existing attach for that agent first; streams `Raw` bytes; on exit emits `pane-exited {agentId}`.
  - `write_pane(agent_id: String, data: String)`, `resize_pane(agent_id: String, cols: u16, rows: u16)`, `detach_pane(agent_id: String)`.
  - `set_focused_agent(agent_id: Option<String>)` — updates ViewState; if that agent is Done → `on_viewed` → Idle, save, emit.
  - `stop_agent(agent_id: String)` — `kill_session`, status Stopped.
  - Events emitted: `agent-status {agentId, status}`, `focus-agent {agentId}`, `pane-exited {agentId}`.
- `AppState { store: Mutex<Store>, tmux: Tmux, paths: Paths, ptys: Mutex<HashMap<String, PtySession>>, view: Mutex<ViewState { focused_agent: Option<String>, app_active: bool }>, notifier: Box<dyn Notifier> }`. `app_active` updated from main window `WindowEvent::Focused`.
- `hooks_runtime::start(app: AppHandle)`: `HookServer::bind(paths.socket)` → on each msg: look up agent (unknown → log, ignore); `SessionStart` → store `claude_session_id`; `transition(...)` with `ViewCtx{pane_focused: focused_agent==id, app_active}`; persist; emit `agent-status`; if alert and `should_banner` → `notifier.notify(Banner{agent_id, title: "{workspace} · {agent}", body})` where body = NeedsYou reason or `"Finished"` + (`" — " + summary` if any). Then `spool::drain` and process those messages the same way (banners for attention events).
- Startup order in `setup`: `Paths::from_env()?.ensure()` → `Tmux::new("agmen", conf)` → `Store::load` → `reconcile(tmux.list_sessions())` (log orphans) → `install_hooks(~/.claude/settings.json, sidecar path)` if `!hooks_installed` (sidecar = `current_exe().parent()/agmen-hook`) → `hooks_runtime::start` → notifier permission request.
- `eventlog::log(line)` appends `"<iso8601> <line>"` to `events.log` for: startup steps, every hook msg, every transition, every banner posted/failed, attach/detach. (QA and debugging rely on it.)
- Startup failure (tmux missing, socket held by another instance) → show a native dialog with the message (`tauri-plugin-dialog`) and exit 1.

- [ ] **Step 1: Failing tests** (Rust unit tests in `hooks_runtime.rs` with a `FakeNotifier` recording banners and a temp Store): `banner_on_permission_when_unfocused`, `no_banner_when_focused_and_active`, `banner_when_focused_but_app_inactive`, `unknown_agent_ignored`, `session_start_records_claude_session_id`, `spool_drained_on_start_produces_banner`. Extract the per-message logic into `fn handle_msg(state: &CoreState, msg: HookMessage, sink: &mut impl EventSink) ` so it is testable without a Tauri runtime.
- [ ] **Step 2:** FAIL. **Step 3:** Implement. **Step 4:** `cargo test -p agmen` PASS; `cargo build -p agmen` OK.
- [ ] **Step 5: Commit** `feat(app): commands, hook runtime, event log`

---

### Task 10: Native notifications with click-to-focus

**Files:** `src-tauri/src/notify/{mod.rs, macos.rs, linux.rs}`.

**Interfaces — Produces:**
- `pub struct Banner { pub agent_id: String, pub title: String, pub body: String }`
- `pub trait Notifier: Send + Sync { fn request_permission(&self); fn notify(&self, b: Banner); }`
- `pub fn platform_notifier(on_click: Arc<dyn Fn(String) + Send + Sync>, log: Arc<dyn Fn(String) + Send + Sync>) -> Box<dyn Notifier>`
- macOS (`objc2-user-notifications`): `UNUserNotificationCenter::currentNotificationCenter()`; delegate object implementing `userNotificationCenter:willPresentNotification:withCompletionHandler:` → present `Banner | List | Sound`, and `didReceiveNotificationResponse:` → read `userInfo["agentId"]` → `on_click(agent_id)`. Request authorization `Alert | Sound | Badge`; log result (`granted=true/false` + error). Each banner: identifier = `"{agentId}-{ms}"`, `threadIdentifier` = agentId, sound default, completion handler logs `banner posted <id>` or `banner failed <err>`. **Guard:** if `NSBundle.mainBundle.bundleIdentifier` is nil (running unbundled `cargo run`), log `"notifications unavailable: not running from app bundle"` and no-op — never crash.
- Linux (`notify-rust`): `.summary(title).body(body).action("default","Open")`, `wait_for_action` on a thread → `on_click`.
- `on_click` (wired in lib.rs): show + unminimize + focus main window, `set_focused_agent`, emit `focus-agent {agentId}`.

- [ ] **Step 1: Failing test** (`mod.rs`): `banner_body_format` — helper `pub fn banner_for(ws: &str, agent: &str, alert: &Alert) -> (String, String)` → `("Scran · agent 2", "Needs permission: Bash")` and `("Scran · agent 2", "Finished — All tests pass")`, and `Done{None}` → `"Finished"`.
- [ ] **Step 2:** FAIL → implement → PASS.
- [ ] **Step 3:** Implement platform notifiers. Verify by building the bundle (`npm run build`), launching `open target/debug/bundle/macos/Agmen.app --env AGMEN_DATA_DIR=/tmp/agmen-qa` and checking `events.log` contains an `authorization granted=` line (value depends on whether the owner has clicked Allow — either is acceptable for automated verification; `granted=false` is a manual-checklist item).
- [ ] **Step 4: Commit** `feat(app): native notifications with click-to-focus`

---

### Task 11: Lifecycle — tray, hide on close, background launch, single instance, reattach

**Files:** `src-tauri/src/lifecycle.rs`, `src-tauri/src/lib.rs`, `tauri.conf.json`.

**Interfaces — Produces:**
- Tray icon (Tauri `tray-icon` feature; plain default icon, title text = needs-you count when > 0, e.g. `"2"`), menu: `Open Agmen`, `Quit Agmen`. Count updates on every `agent-status`.
- Main window close → `prevent_close` + hide. `Quit Agmen` / ⌘Q → detach all PTYs (`close()`), exit 0 — **tmux sessions untouched**.
- `--background` CLI arg → main window starts hidden (`visible: false` in config; `setup` shows it unless `--background`).
- `tauri-plugin-single-instance`: second launch → show/focus existing window (and if args contain `--background`, do nothing visible).
- macOS dock badge = needs-you count (`window.set_badge_count`).
- On launch, store state after reconcile is what UI shows; UI re-attaches panes itself (Task 12).

- [ ] **Step 1: Failing test:** `needs_you_count` pure fn over `&Store` → counts agents with `NeedsYou` (3 agents: NeedsYou, Done, NeedsYou → 2).
- [ ] **Step 2:** FAIL → implement → PASS.
- [ ] **Step 3:** Implement tray/close/quit/single-instance/background.
- [ ] **Step 4:** Verify: build bundle; `open` it; `osascript -e 'quit app "Agmen"'`; `tmux -L agmen ls` still lists any sessions created; `pgrep -f Agmen.app` empty.
- [ ] **Step 5: Commit** `feat(app): tray, hide-on-close, background launch, single instance`

---

### Task 12: Minimal Angular UI

**Files:** `ui/src/app/api.service.ts`, `terminal-pane.component.ts`, `app.component.ts`, `*.spec.ts`; `ui/package.json` deps `@tauri-apps/api@^2`, `@xterm/xterm@^6`, `@xterm/addon-fit`, `@xterm/addon-webgl`.

**Interfaces:**
- Consumes: Task 9 command/event names exactly.
- Produces:
  - `AgmenApi` (injectable): `getState(): Promise<StateDto>`, `createWorkspace(name, path)`, `createAgent(workspaceId, name?)`, `attachPane(agentId, cols, rows, onData: (bytes: Uint8Array) => void)`, `writePane(agentId, data)`, `resizePane(agentId, cols, rows)`, `detachPane(agentId)`, `setFocusedAgent(agentId | null)`, `stopAgent(agentId)`, `onAgentStatus(cb)`, `onFocusAgent(cb)`, `onPaneExited(cb)` (each `on*` returns an unlisten fn). TS interfaces `StateDto/WorkspaceDto/AgentDto` mirror Task 9 camelCase.
  - `TerminalPaneComponent` (`<agm-terminal-pane [agentId]>`): creates xterm `Terminal` (font Menlo 13, scrollback 0 — tmux owns history), fit + webgl addons (webgl failure → fall back silently), attaches on init with fitted cols/rows, `onData` → `writePane`, `ResizeObserver` → `fit()` → `resizePane` (debounced 50 ms), focus/blur → `setFocusedAgent`. All xterm work runs outside Angular signals; only `exited` is a signal. On `pane-exited` for its agent shows `"[session ended]"` line. `ngOnDestroy` → `detachPane`, dispose terminal.
  - `AppComponent` (plain HTML, no styling beyond a 2-column flex: 220 px sidebar, pane fills rest, `height: 100vh`): no workspace → form (name, folder path text input, Create). Otherwise sidebar shows workspace name, `New agent` button, list of agents as `● name — status` (dot is a plain coloured span: running blue, needs_you orange, done green, idle grey, stopped red), click selects. Main area shows `TerminalPaneComponent` for selected agent (`@if` keyed on agent id so switching re-creates pane). Listens `agent-status` (update signal), `focus-agent` (select that agent). On startup selects first agent.

- [ ] **Step 1: Failing tests** (Vitest, mock `@tauri-apps/api/core` `invoke`/`Channel` and `@tauri-apps/api/event` `listen`):
  - `api.service.spec.ts`: `createAgent` invokes `create_agent` with `{workspaceId, name}`; `attachPane` passes a `Channel` and forwards ArrayBuffer messages as `Uint8Array`.
  - `app.component.spec.ts`: `shows_create_form_when_no_workspace`; `lists_agents_with_status` (state with 2 agents → two rows containing `running` / `needs_you`); `status_event_updates_row`; `focus_event_selects_agent`.
  - `terminal-pane.component.spec.ts` (mock xterm): `attaches_on_init`, `detaches_on_destroy`, `forwards_typed_data`.
- [ ] **Step 2:** `npm --prefix ui test -- --watch=false` → FAIL. **Step 3:** Implement. **Step 4:** PASS.
- [ ] **Step 5: Commit** `feat(ui): minimal workspace/agent list and xterm pane`

---

### Task 13: Phase 1 end-to-end verification

**Files:** `scripts/e2e-phase1.sh`, `docs/phase1-manual-checklist.md`.

**Interfaces:** Consumes the built bundle and `events.log`.

`scripts/e2e-phase1.sh` (bash, `set -euo pipefail`, uses `AGMEN_DATA_DIR=$(mktemp -d)` passed via `open --env`; **must not modify the real `~/.claude/settings.json`**: pass `AGMEN_CLAUDE_SETTINGS=<tmp>/settings.json` — add this override to Task 9's install step: settings path = `AGMEN_CLAUDE_SETTINGS` or `~/.claude/settings.json`) and also an `AGMEN_AUTOTEST_WORKSPACE=<dir>` env: when set, app on startup creates workspace `autotest` at that dir if absent and one agent whose command is `AGMEN_AUTOTEST_AGENT_CMD` (default real claude). Add both env hooks to Task 9 `setup`.

Script steps and assertions:
1. `npm test` passes.
2. `npm run build` → bundle exists.
3. Launch with fake agent cmd = `tests/fixtures/fake-claude.sh <bundle>/Contents/MacOS/agmen-hook`. Within 10 s `events.log` shows: `hooks installed`, `hook server listening`, transitions `idle → running → needs_you → running → done`, and two lines `banner posted` or `banner failed` (accept either if authorization not granted; script prints a WARN).
4. `tmux -L agmen ls` lists the autotest session.
5. Quit app (`osascript -e 'quit app "Agmen"'`); session still listed; app process gone.
6. Start a second fake event while app is down: run `printf '{"tool_name":"Bash"}' | AGMEN_AGENT_ID=<id> AGMEN_SOCKET=... AGMEN_SPOOL=... <hook> PermissionRequest` → within 10 s Agmen process is running again (relaunched via `open -g -b com.agmen.app`; note the relaunched instance won't have `--env` vars — so relaunch must also work with defaults: for this step the script instead sets `AGMEN_RELAUNCH_CMD="open -g <bundle> --env AGMEN_DATA_DIR=$DIR --args --background"` and asserts the app is running and `events.log` shows the spooled PermissionRequest processed).
7. Reattach: `events.log` shows `attach <agentId>` after relaunch window opened (open window via `open <bundle>`).
8. Real Claude smoke (skippable with `SKIP_REAL_CLAUDE=1`): `AGMEN_AUTOTEST_AGENT_CMD` default (real `claude`); assert `SessionStart` hook message logged within 20 s (proves real hooks + env inheritance end-to-end).
9. Cleanup: kill autotest tmux sessions; leave data dir path printed.

`docs/phase1-manual-checklist.md`: the steps only a human can do — click **Allow** on the first macOS notification prompt; see a banner while in another app; click it → Agmen comes forward focused on that agent; banner suppressed while looking at that agent; type in the pane (latency feels fine); quit with ⌘Q and reopen → same agent still running.

- [ ] **Step 1:** Write script and checklist; add env overrides to Task 9 code (with a unit test `settings_path_override`).
- [ ] **Step 2:** Run `SKIP_REAL_CLAUDE=0 scripts/e2e-phase1.sh` → exits 0 (WARN about banner authorization acceptable).
- [ ] **Step 3: Commit** `test: phase 1 e2e script and manual checklist`

---

## Phase 1 done when

- `npm test` green; `scripts/e2e-phase1.sh` exits 0 including real-Claude smoke.
- QA pass (subagents) finds no open bugs of severity "blocks Phase 1 goal"; suggestions recorded in `docs/phase1-qa-report.md` for the owner to accept.
- Manual checklist written for the owner's notification-permission step.
