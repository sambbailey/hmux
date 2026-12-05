# Cursor ACP Tab Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A "Cursor" chat tab, sitting next to "Claude" in the "+" menu, that drives the user's installed `cursor-agent` over ACP.

**Architecture:** `cursor-agent acp` is a native ACP server (verified 2026-12-05: `initialize` returns `loadSession: true`, `promptCapabilities.image: true`, mcp http/sse, auth method `cursor_login`, no `_meta.steering`). So no sidecar: hmux runs the user's own install and login, like it does for Claude Code. Keep `AgentKind::Acp`; the existing `AcpAgentInfo.agent` string (`"claude"` today) becomes the discriminator (`"cursor"`). Everything Claude-specific is capability-gated or switched off for `agent == "cursor"`.

**Tech Stack:** Rust (`src-tauri/src/acp_runtime/`, `crates/hmux-core`), Angular UI (`ui/src/app/`).

**Spec:** none written (user opted out of the design conversation on 2026-12-05). Rulings below are the design; first review them.

## Rulings (the design)

- R1: Cursor tab = `AgentKind::Acp` + `acp.agent = "cursor"`, not a new `AgentKind`. Reuses chat pane, persistence, tmux-host launch, tab strip. Cost if wrong: a later split into a new kind.
- R2: Binary is `cursor-agent` only (found on login `PATH`, then `~/.local/bin/cursor-agent`). Never `agent`: `~/.grok/bin/agent` is a different tool.
- R3: v1 Cursor tabs have no subagents, teams, background-task tray, ticket-agent role, or Claude slash commands. Steering falls back to queue because `_meta.steering.supported` is absent (existing detection, `mod.rs:2994`).
- R4: Auth is never handled by hmux: "not logged in" shows `cursor-agent login` guidance; status read from `cursor-agent status`.
- R5: Entry points: "+" menu row and palette action "New Cursor tab". No keyboard shortcut in v1.

## Global Constraints

- Prod hmux must never be quit or relaunched; verify with `hmux Dev` / `hmux qa` only.
- Claude tab behavior and persisted state must be unchanged (`agent: "claude"` rows load as before).
- Don't log or display the user's Cursor account email.

## Review Focus

- `cursor-agent` not installed: tab shows a clear state, doesn't crash or spin.
- Installed but logged out: auth-required state, recoverable after `cursor-agent login` without restarting hmux.
- Restart of hmux with a Cursor tab open: resumes with `session/load`, or starts fresh if the session is gone.
- Cursor tab inside a ticket/team flow: Claude-only actions are not offered for it.
- A Claude tab and Cursor tab in one workspace don't share session ids or adapter processes.

---

### Task 1: Spike the real protocol

**Files:**
- Create: `docs/acp-cursor-spike.md` (model on `docs/acp-claude-spike.md`)

- [ ] **Step 1:** Drive `cursor-agent acp` by hand (stdin JSON-RPC, cwd a scratch dir): `initialize`, `session/new` (with `mcpServers: []`), one `session/prompt`, a tool-permission request, `session/load` of the returned id, `session/cancel`. Record in the doc: method names and shapes that differ from the Claude adapter, the `configOptions`/`modes`/`models` it returns, how permission requests look, what stderr/exit looks like when logged out (`HOME` pointed at an empty dir).
- [ ] **Step 2:** Add a "Consequences for hmux" list. If anything contradicts R1-R5, amend the Rulings above and tell the owner before continuing.
- [ ] **Step 3: Commit** `docs: cursor-agent ACP spike`.

### Task 2: Launch spec for cursor-agent

**Files:**
- Modify: `src-tauri/src/acp_runtime/launch.rs` (add `args: Vec<OsString>` to `LaunchSpec`, applied in `command()`; existing Claude spec passes `vec![]`)
- Modify: `src-tauri/src/acp_runtime/mod.rs:104` (`LaunchError::CursorNotInstalled`, plus its `Display`)
- Test: `launch.rs` tests module

**Interfaces:**
- Produces: `pub fn find_cursor_agent(path_env: Option<&OsStr>, home: Option<&Path>) -> Option<PathBuf>`; `pub fn cursor_spec(cwd: &Path, base_env: Vec<(OsString, OsString)>, path_env: Option<&OsStr>, home: Option<&Path>) -> Result<LaunchSpec, LaunchError>` (program = found binary, args = `["acp"]`, env = `scrub_env` + login `PATH`).

- [ ] **Step 1: Failing tests:** `find_cursor_agent_prefers_path_then_local_bin`, `agent_binary_is_never_used` (only `agent` on PATH → `None`), `no_cursor_is_cursor_not_installed`, `cursor_spec_runs_acp_in_cwd_with_login_path`, `scrub_env_still_drops_claude_vars_for_cursor`. Mirror the existing Claude tests in this file.
- [ ] **Step 2:** Run `cargo test -p hmux launch::` (crate name per `src-tauri/Cargo.toml`); expect FAIL (undefined).
- [ ] **Step 3:** Implement as specified; `find_cursor_agent` mirrors `find_claude`.
- [ ] **Step 4:** Same command; expect PASS. **Commit** `feat(acp): launch spec for cursor-agent`.

### Task 3: Agent model and creation

**Files:**
- Modify: `crates/hmux-core/src/store.rs:572` (`add_acp_agent(ws, name, agent)` already takes the agent string; default name from agent: `"Claude"` / `"Cursor"`)
- Modify: `src-tauri/src/app_state.rs:1093` (`create_agent` Acp branch takes the agent string instead of hard-coded `"claude"`), `src-tauri/src/commands.rs:34` (accept kind `"cursor"` → `AgentKind::Acp` + `"cursor"`), `src-tauri/src/qa_driver.rs:339` (`"cursor"`)
- Modify: the agent DTO (find where `acp` info reaches the UI via `grep -n "AcpAgentInfo" src-tauri/src`) to expose `acpAgent: 'claude' | 'cursor'`; `ui/src/app/api.service.ts:13` (`AgentKind` gains `'cursor'` for creation; `AgentDto.acpAgent?`)
- Test: `store.rs` tests, `app_state.rs` tests

**Interfaces:**
- Produces: creating with kind `"cursor"` yields an agent with `kind == Acp`, `acp.agent == "cursor"`, name `"Cursor"`, persisted and reloaded unchanged; existing `"claude"` rows load with `acpAgent == 'claude'`.

- [ ] **Step 1: Failing tests:** `add_acp_agent_cursor_defaults_name_cursor`, `cursor_agent_roundtrips_through_save_and_load`, `create_agent_cursor_kind_makes_acp_cursor`.
- [ ] **Step 2:** Run `cargo test -p hmux-core store::` and `cargo test -p hmux app_state::`; expect FAIL. **Step 3:** implement. **Step 4:** PASS. **Commit** `feat: cursor agent kind in store and create_agent`.

### Task 4: Runtime dispatch, state and gating

**Files:**
- Modify: `src-tauri/src/acp_runtime/mod.rs` (`Launcher` becomes `Fn(&str agent_id, &Path cwd, &str acp_agent)`; the runtime passes the tab's `acp.agent`; `AcpTabState::CursorNotInstalled` next to `ClaudeNotInstalled` at `:104` and `:1646`; `:3554` treats it like `NotLoggedIn`), `host.rs:276-290` and `app.rs:268-280` (launchers choose `cursor_spec` vs `build_spec` by `acp_agent`), `tests.rs` closures (mechanical third parameter)
- Modify: `src-tauri/src/acp_runtime/subagents.rs`, `bg_tasks.rs`, `teams.rs`, `notes.rs` entry points: no-op or `Err` for `acp.agent == "cursor"` leads (R3). Add one helper `fn is_claude(agent: &AcpAgentInfo) -> bool` and use it at each gate.
- Create: `src-tauri/src/acp_runtime/cursor_auth.rs`: `pub fn parse_status(text: &str) -> AuthStatus` for `cursor-agent status` output (logged in/out; never store the email in `AuthStatus`), and `pub fn status(path_env, home) -> Result<AuthStatus, String>`. Use the Task 1 spike output as the fixture.
- Test: `tests.rs`, `cursor_auth.rs`

**Interfaces:**
- Consumes: Task 2 `cursor_spec`, Task 3 `acp.agent`.
- Produces: `AcpTabState::CursorNotInstalled`; `cursor_auth::status`.

- [ ] **Step 1: Failing tests:** `cursor_tab_launches_cursor_spec_not_claude_adapter`, `missing_cursor_agent_sets_cursor_not_installed_state`, `cursor_lead_rejects_subagent_spawn`, `cursor_tab_without_steering_capability_queues_midturn_message`, `claude_tab_dispatch_unchanged`, `parse_status_logged_in`, `parse_status_logged_out`. Use the fake-adapter pattern already in `tests.rs`.
- [ ] **Step 2:** `cargo test -p hmux acp_runtime::`; expect FAIL. **Step 3:** implement. **Step 4:** whole `cargo test -p hmux` PASS. **Commit** `feat(acp): run cursor-agent tabs, gate Claude-only features`.

### Task 5: UI entries and gating

**Files:**
- Modify: `ui/src/app/new-agent-menu.component.ts:21` (row `{ kind: 'cursor', label: 'Cursor', hint: '' }` after Claude; Cursor icon, plain monochrome mark is fine), `ui/src/app/app.component.ts:934` (palette action `new:cursor` "New Cursor tab"), `ui/src/app/app.component.ts` tab rendering (`:462`, `:481`) and `status.ts:9` (Cursor tabs use the ACP status path), `:976` `checkAccount` (use `acpAgent` to call the Cursor status command; add the matching `#[tauri::command]` and `api.service.ts` method), `chat-footer.component.ts`, and chat-pane controls tied to subagents/teams/bg tasks (hide when `acpAgent === 'cursor'`)
- Modify: `ui/src/app/mock-api.ts:646` (default name `'Cursor'`)
- Test: `new-agent-menu.component.spec.ts` (row order becomes `Claude, Cursor, Claude Code, Terminal`; update the hint assertion at `:46` accordingly), `app.component.spec.ts`, `chat-pane` spec

- [ ] **Step 1: Failing tests:** `menu_offers_claude_cursor_claude_code_terminal`, `palette_has_new_cursor_tab`, `cursor_tab_hides_subagent_and_team_controls`, `cursor_not_installed_state_shows_install_hint` (text names `cursor-agent`, not Claude), `cursor_logged_out_shows_login_hint` (text: run `cursor-agent login`).
- [ ] **Step 2:** `cd ui && npx ng test --watch=false`; expect FAIL. **Step 3:** implement. **Step 4:** PASS. **Commit** `feat(ui): Cursor tab in + menu and palette`.

### Task 6: Verify in the real app

**Files:** `docs/qa/QA.md` (add a Cursor section)

- [ ] **Step 1:** `npm test` (full cargo + UI suites) passes.
- [ ] **Step 2:** `./scripts/build-dev.sh`, then ask the owner before opening `hmux Dev`. In it: open a Cursor tab, send a prompt, approve a tool call, quit and reopen hmux Dev (tab resumes), run with `PATH` lacking `cursor-agent` (not-installed state). Record results in `docs/qa/QA.md`.
- [ ] **Step 3:** Fix any divergences found; each fix gets a failing test first. **Commit** `docs(qa): cursor tab checks`.
