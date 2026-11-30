# "Claude" tab (ACP client) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A new "Claude" tab that hmux drives over the Agent Client Protocol (`claude-agent-acp` adapter), with a chat view, permission cards, cancel and resume.

**Architecture:** Rust backend becomes an ACP client (`agent-client-protocol` crate) in a new `src-tauri/src/acp_runtime/` module: one adapter subprocess per Claude tab, started lazily, its `session/update`s mapped into the existing transcript `Block` model and pushed to the UI. A new `AgentKind::Acp` has no tmux session. The Angular tab body for it is a chat pane that reuses `hmx-transcript-blocks`.

**Tech Stack:** Rust (Tauri 2, `agent-client-protocol` 1.x, tokio), Angular (signals, vitest), the bundled `claude-agent-acp` standalone binary.

**Spec:** `docs/superpowers/specs/2026-11-30-hmux-claude-acp-tab-design.md`

## Global Constraints

- UI name of the new tab is **"Claude"**; terminal tabs stay **"Claude Code"**.
- hmux never collects, stores or forwards Claude credentials or tokens. Not logged in → message plus a **Log in** button that opens a Terminal tab running the user's installed `claude` (the user runs `/login` there). No Claude Code installed → "Claude Code isn't installed" message.
- A Claude tab does not load the user's Claude Code settings, CLAUDE.md, skills or plugins, and starts in the ask-before-acting permission mode. "Always allow" never writes into `~/.claude` or project `.claude/` settings.
- Adapter: `claude-agent-acp` v0.113.0 standalone binary per macOS architecture, bundled **without** its `claude` (proprietary; not redistributed), run with `CLAUDE_CODE_EXECUTABLE` = the user's installed Claude Code; no network access at launch. A dev-only override path is allowed. (Spike: `docs/acp-claude-spike.md`.)
- Adapter env: hmux's env minus `CLAUDE*`, `ANTHROPIC*`, `HMUX_*`, `TMUX*`.
- No keystroke injection. Never log conversation text.
- Claude Code tabs, their hooks and behaviour are unchanged.
- Dev and QA flavours stay isolated from prod; never run app-opening scripts against the owner's prod hmux. Real Claude runs spend quota: only with the owner's go-ahead.

## Review Focus

1. **Adapter dies mid-turn** (crash, killed, binary missing): tab goes Stopped with the stderr tail and a Restart button; no hung "Running". → Task 5 test `adapter_exit_mid_turn_stops_with_stderr_tail`.
2. **Prompt sent while a turn or a permission card is pending** (double Enter, typing during a run): rejected in the UI and in the backend, never two concurrent `session/prompt`s. → Task 5 test `second_prompt_while_running_is_rejected`, Task 7 test `input_disabled_while_running_or_permission_pending`.
3. **Cancel while a permission request is open:** the request is answered as cancelled, the card disappears, the status leaves NeedsYou. → Task 5 test `cancel_answers_open_permission_as_cancelled`.
4. **Tab closed or removed while its adapter runs:** the process is killed, no orphan `claude` processes, no events for a removed agent. → Task 5 test `remove_kills_adapter_and_drops_events`.
5. **Huge or odd update content** (multi-MB tool output, unknown update kinds, non-UTF-8 stderr): capped like transcripts (2000-char result text), unknown kinds ignored, never a panic. → Task 4 tests `oversized_tool_output_is_capped`, `unknown_update_kind_is_ignored`.

---

### Task 0: Spike: answer the open questions

Needs the owner's go-ahead (spends a little quota). QA flavour only, with a throwaway project; Haiku and trivial prompts.

**Files:**
- Create: `docs/acp-claude-spike.md` (findings)
- Create: `src-tauri/tests/fixtures/acp/*.jsonl` (raw ACP traffic, scrubbed: one plain reply, one tool call, one permission request + answer, one cancel, one logged-out start)

- [ ] **Step 1:** Fetch the pinned `claude-agent-acp` standalone binary for this Mac (record version and URL) and the `agent-client-protocol` crate version; write a minimal client (crate example `client.rs` adapted, in the scratchpad, not committed) that logs every JSON-RPC line both ways.
- [ ] **Step 2:** Run it against the adapter in a throwaway dir with the scrubbed env and record the fixtures above.
- [ ] **Step 3:** Answer in `docs/acp-claude-spike.md`, each with evidence:
  1. Does the adapter use the existing Claude login with no extra step? Exact error (method, code, message) when logged out, and at which call (`initialize`, `session/new`, first prompt).
  2. Is `session/load` advertised and does it replay history as updates?
  3. Permission options offered (ids and kinds); how the starting permission mode is set (`session/new` meta, `session/set_mode`, env, flag); where "Always allow" persists.
  4. How to stop it loading user/project settings, CLAUDE.md, skills, plugins while keeping the login (adapter option, `settingSources`, env).
  5. Do the bundled `claude` and an installed Claude Code share one login (log out in one, check the other)?
  6. Does a spawned subagent appear in `session/update`, and with what parent link?
  7. Which update kinds appear, and does the adapter report token usage?
- [ ] **Step 4:** Where an answer changes this plan (Tasks 3, 5, 8), edit those tasks in this file; then commit:

```bash
git add docs/acp-claude-spike.md src-tauri/tests/fixtures/acp docs/superpowers/plans/2026-11-30-hmux-claude-acp-tab.md
git commit -m "docs: ACP Claude adapter spike findings and fixtures"
```

---

### Task 1: `AgentKind::Acp` in the store

**Files:**
- Modify: `crates/hmux-core/src/store.rs` (enum at :14, `Agent` at :20, every `AgentKind::` match)
- Test: `crates/hmux-core/src/store.rs` tests module

**Interfaces:**
- Produces:
  - `AgentKind::Acp` (serde `"acp"`).
  - `Agent.acp: Option<AcpAgentInfo>` with `pub struct AcpAgentInfo { pub agent: String /* "claude" */, pub session_id: Option<String> }`, `#[serde(default, skip_serializing_if = "Option::is_none")]`.
  - `Agent::has_tmux(&self) -> bool` (false for `Acp`). For `Acp`, `Agent.session` is the empty string.
  - `Store::add_acp_agent(&mut self, ws: &WorkspaceId, name: Option<&str>, agent: &str) -> anyhow::Result<AgentId>` (default name "Claude").
  - `Store::set_acp_session_id(&mut self, id: &AgentId, session_id: Option<&str>) -> bool` (true when changed).

- [ ] **Step 1:** Failing tests: `acp_agent_round_trips_through_json` (add, save, load: kind, `acp.agent == "claude"`, `session == ""`, `has_tmux() == false`); `old_store_without_acp_field_loads` (a JSON agent with no `acp` key loads with `acp: None`); `set_acp_session_id_reports_change` (true, then false for the same id).
- [ ] **Step 2:** Run `cargo test -p hmux-core store::` → FAIL (no `Acp`).
- [ ] **Step 3:** Implement the interfaces above; give every existing `AgentKind` match in `store.rs` an explicit `Acp` arm (Acp behaves like neither Claude nor Shell: no model choice, no shell name).
- [ ] **Step 4:** `cargo test -p hmux-core` → PASS; `cargo build --workspace` compiles (other crates' matches get `Acp` arms in Task 2, so add `todo!()`-free minimal arms there now if the build needs them, marked `// Task 2`).
- [ ] **Step 5:** Commit `feat(store): AgentKind::Acp for the Claude (ACP) tab`.

### Task 2: No tmux for Acp agents across the backend

**Files:**
- Modify: `src-tauri/src/app_state.rs` (`spawn_agent_full` :778, remove/stop/restart/rename paths), `crates/hmux-core/src/tmux.rs`, `src-tauri/src/commands.rs` (`create_agent` :319, `attach_pane`, `restart_agent_for`, `AgentDto` :30), `src-tauri/src/term_ops.rs`, `src-tauri/src/hooks_runtime.rs`, `src-tauri/src/agent_model.rs`, `src-tauri/src/teams_runtime.rs`, `src-tauri/src/subagents_runtime.rs`, `src-tauri/src/subagent_transcript.rs`, `src-tauri/src/lifecycle.rs`, `src-tauri/src/qa_driver.rs`
- Test: `src-tauri/src/app_state.rs` tests

**Interfaces:**
- Consumes: Task 1.
- Produces: `create_agent(workspace_id, name, kind: "acp")` adds an Acp agent with status Idle and starts nothing. `AgentDto.kind` serialises `"acp"`. Restart/stop/remove of an Acp agent call `AcpRuntime::stop(agent_id)` (Task 5; until then a no-op hook `acp_stop(&self, id)` on `AppState`). `attach_pane` on an Acp agent returns `Err("not a terminal tab")`.

- [ ] **Step 1:** Failing tests in `app_state.rs`: `spawning_acp_creates_no_tmux_session` (fake tmux records zero `new-session`), `removing_acp_agent_touches_no_tmux`, `hooks_for_unknown_session_ignore_acp_agents` (a hook carrying an Acp agent's id changes nothing), `attach_pane_rejects_acp`.
- [ ] **Step 2:** Run `cargo test -p hmux` → FAIL.
- [ ] **Step 3:** Add explicit `Acp` arms everywhere `AgentKind` is matched (about 85 sites). Work: spawn, remove, restart, attach. No-op: teams, subagents, model and effort, statusline and usage, `hmux term` CLI (`term ls` lists it with kind `acp`, `read`/`send` refuse with "not a terminal tab").
- [ ] **Step 4:** `cargo test --workspace` and `cargo clippy --workspace --all-targets` → PASS, no new warnings.
- [ ] **Step 5:** Commit `feat: Acp agents have no tmux session`.

### Task 3: Bundled adapter and launch environment

**Files:**
- Create: `scripts/fetch-acp-adapter.sh` (downloads v0.113.0 `claude-agent-acp-darwin-{arm64,x64}.zip`, verifies pinned SHA-256s (arm64 `68064a101b35cb4b671861270909435c083fdcd35701043394d6e376b192b482`; x64 recorded on first fetch), extracts only `claude-agent-acp` into `src-tauri/resources/acp/<arch>/`)
- Modify: `src-tauri/tauri.conf.json` (`bundle.resources` for the adapter directory), `scripts/build-dev.sh`, `scripts/build-qa.sh`, `scripts/build-prod.sh` (call the fetch script; skip when present and checksum matches)
- Create: `src-tauri/src/acp_runtime/launch.rs`
- Test: `src-tauri/src/acp_runtime/launch.rs` tests

**Interfaces:**
- Produces:
  - `pub fn adapter_command(resource_dir: &Path, dev_override: Option<&Path>, cwd: &Path) -> anyhow::Result<std::process::Command>`: bundled binary (or override in dev/QA builds only), `current_dir(cwd)`, scrubbed env, args/env for isolation and ask mode exactly as Task 0 found.
  - `pub fn scrub_env(vars: impl IntoIterator<Item = (OsString, OsString)>) -> Vec<(OsString, OsString)>`: drops keys starting with `CLAUDE`, `ANTHROPIC`, `HMUX_`, `TMUX`.
  - `pub fn find_claude(path_env: Option<&OsStr>, home: Option<&Path>) -> Option<PathBuf>`: the user's installed Claude Code (`PATH` entries, then `~/.local/bin/claude`, then `~/.claude/local/claude`); set as `CLAUDE_CODE_EXECUTABLE` on the adapter and used by Log in.
  - `adapter_command` returns `Err(LaunchError::ClaudeNotInstalled)` when `find_claude` is `None` (typed error: `pub enum LaunchError { AdapterMissing(PathBuf), ClaudeNotInstalled }`).

- [ ] **Step 1:** Failing tests: `scrub_env_drops_claude_anthropic_hmux_tmux` (keeps `PATH`, `HOME`, `LANG`; drops `CLAUDE_CODE_SESSION_ID`, `ANTHROPIC_API_KEY`, `HMUX_AGENT_ID`, `TMUX`, `TMUX_PANE`); `adapter_command_uses_bundle_and_cwd`; `dev_override_ignored_in_prod_flavor`; `missing_bundle_is_a_clear_error` (message names the path); `find_claude_prefers_path_then_local_bin`; `no_claude_is_claude_not_installed`; `adapter_env_sets_claude_code_executable`.
- [ ] **Step 2:** `cargo test -p hmux acp_runtime::launch` → FAIL.
- [ ] **Step 3:** Implement; fetch script pins version and checksums from `docs/acp-claude-spike.md`.
- [ ] **Step 4:** Tests PASS; `scripts/build-dev.sh` (no `--open`) builds and the bundle contains the adapter (`ls "target/debug/bundle/macos/hmux Dev.app/Contents/Resources/"`).
- [ ] **Step 5:** Commit `feat(acp): bundle claude-agent-acp and build its launch command`.

### Task 4: ACP updates → transcript blocks

**Files:**
- Create: `src-tauri/src/acp_runtime/blocks.rs`
- Modify: `src-tauri/src/subagent_transcript.rs` (make `Block` and its 2000-char result cap reusable: `pub const RESULT_TEXT_CAP: usize = 2000` if not already public)
- Test: `src-tauri/src/acp_runtime/blocks.rs` tests, using `src-tauri/tests/fixtures/acp/*.jsonl`

**Interfaces:**
- Consumes: `subagent_transcript::Block`.
- Produces:
  - `pub struct ChatBlock { pub block: Block, pub parent: Option<String> }` (`parent` is set only when an update names a parent tool call/subagent; for round 2).
  - `pub struct Conversation` with `pub fn push_prompt(&mut self, text: &str)`, `pub fn apply(&mut self, update: &agent_client_protocol::SessionUpdate) -> Vec<usize>` (indices of blocks added or changed), `pub fn blocks_from(&self, from: usize) -> &[ChatBlock]`, `pub fn len(&self) -> usize`.
  - Message and thought chunks append to the last Text/Thinking block when it's still open, else start one. A tool call starts `ToolUse { id: tool_call_id, name: title/kind, arg: one-line summary }`; a tool call update with completed/failed status adds or replaces the matching `ToolResult` (`is_error` for failed), text capped at `RESULT_TEXT_CAP`.

- [ ] **Step 1:** Failing tests from the fixtures: `plain_reply_becomes_one_text_block`, `streamed_chunks_merge_into_one_block`, `thought_chunks_become_thinking`, `tool_call_then_completed_update_pairs_use_and_result`, `failed_tool_update_is_error_result`, `oversized_tool_output_is_capped` (result `text.len() <= 2000`), `unknown_update_kind_is_ignored` (no panic, no block).
- [ ] **Step 2:** `cargo test -p hmux acp_runtime::blocks` → FAIL.
- [ ] **Step 3:** Implement `Conversation`.
- [ ] **Step 4:** PASS.
- [ ] **Step 5:** Commit `feat(acp): map session updates into transcript blocks`.

### Task 5: ACP runtime: connection, prompts, permissions, status

**Files:**
- Create: `src-tauri/src/acp_runtime/mod.rs` (runtime + crate `Client` impl), `src-tauri/src/acp_runtime/fake_agent.rs` (`#[cfg(test)]` scripted agent using the crate's `Agent` trait over an in-memory duplex pipe)
- Modify: `src-tauri/src/app_state.rs` (own an `AcpRuntime`; replace Task 2's `acp_stop` no-op), `src-tauri/src/lib.rs` (module + setup)
- Test: `src-tauri/src/acp_runtime/mod.rs` tests

**Interfaces:**
- Consumes: Tasks 1–4; `hooks_runtime::EventSink` (`agent_status`), the existing alert and banner path (Needs you, Finished, focus → Idle rule, and the "no Finished banner while subagents/teammates run" rule).
- Produces `pub struct AcpRuntime` with:
  - `pub async fn prompt(&self, agent_id: &str, text: &str) -> anyhow::Result<()>`: lazy start (spawn via `adapter_command`, `initialize` with protocol v1, `session/load` if a stored session id and `loadSession`, else `session/new`; both with `_meta: {"claudeCode": {"options": {"settingSources": []}}}`; then `session/set_mode {modeId: "default"}`; store the session id via `Store::set_acp_session_id`); errors with `AcpError::Busy` if a turn is running or a permission is pending.
  - `pub async fn cancel(&self, agent_id: &str)`: `session/cancel`, and answers any open permission request as cancelled.
  - `pub fn answer_permission(&self, agent_id: &str, request_id: &str, option_id: &str) -> anyhow::Result<()>`.
  - `pub fn blocks(&self, agent_id: &str, from: usize) -> Vec<ChatBlock>`.
  - `pub fn stop(&self, agent_id: &str)`: kill the process, forget the connection, keep the stored session id.
  - `pub fn state(&self, agent_id: &str) -> AcpTabState` where `pub enum AcpTabState { NotStarted, Starting, Ready, Running, Permission { request_id: String, title: String, options: Vec<PermissionOption /* id, label, kind */> }, NotLoggedIn, ClaudeNotInstalled, Crashed { stderr_tail: String } }`.
  - Sink trait for UI events: `pub trait AcpSink { fn blocks_changed(&mut self, agent_id: &str, from: usize); fn state_changed(&mut self, agent_id: &str, state: &AcpTabState); }`.
  - Status mapping: prompt sent → Running; permission pending → NeedsYou (+ Needs-you alert); prompt response → Done (Idle if focused) with the Finished alert; process exit outside `stop` → Stopped and `Crashed` with the last 4 KiB of stderr (lossy UTF-8); auth-required error (JSON-RPC code -32000) or an `auth/status_update` with `state: "unauthenticated"` → `NotLoggedIn`, status Idle, no alert; `LaunchError::ClaudeNotInstalled` → `AcpTabState::ClaudeNotInstalled`.

- [ ] **Step 1:** Failing tests against the fake agent: `prompt_streams_reply_and_ends_done`, `permission_request_sets_needs_you_and_answer_resumes`, `cancel_answers_open_permission_as_cancelled`, `second_prompt_while_running_is_rejected`, `adapter_exit_mid_turn_stops_with_stderr_tail`, `auth_required_sets_not_logged_in_without_alert`, `remove_kills_adapter_and_drops_events`, `restart_loads_stored_session_when_supported` (fake advertises load) and `restart_starts_new_session_when_load_unsupported`.
- [ ] **Step 2:** `cargo test -p hmux acp_runtime` → FAIL.
- [ ] **Step 3:** Implement. One tokio task per connection; the crate's client side runs over the child's stdin/stdout; stderr is read into a ring buffer and never logged. Never log prompt or reply text.
- [ ] **Step 4:** `cargo test --workspace`, `cargo clippy --workspace --all-targets` → PASS.
- [ ] **Step 5:** Commit `feat(acp): runtime for Claude tabs: prompts, permissions, cancel, status`.

### Task 6: Tauri commands, events and Log in

**Files:**
- Modify: `src-tauri/src/commands.rs`, `src-tauri/src/lib.rs` (register commands), `src-tauri/src/app_state.rs`
- Test: `src-tauri/src/commands.rs` / `app_state.rs` tests

**Interfaces:**
- Consumes: Task 5.
- Produces commands: `acp_prompt(agent_id, text)`, `acp_cancel(agent_id)`, `acp_permission(agent_id, request_id, option_id)`, `acp_blocks(agent_id, from) -> { blocks: ChatBlock[], next: number }`, `acp_state(agent_id) -> AcpTabState`, `acp_login(workspace_id) -> AgentDto` (creates a Terminal tab named "Claude login" whose command is `find_claude(...)`). Events: `acp-blocks {agentId, from}`, `acp-state {agentId, state}` (state serialised with `#[serde(tag = "type", rename_all = "snake_case")]`).

- [ ] **Step 1:** Failing tests: `acp_blocks_returns_from_offset_and_next`, `acp_login_opens_terminal_running_installed_claude` (fake tmux sees the found path as the command), `acp_commands_reject_non_acp_agent`.
- [ ] **Step 2:** Run → FAIL. **Step 3:** Implement. **Step 4:** `cargo test --workspace` → PASS.
- [ ] **Step 5:** Commit `feat(acp): commands and events for Claude tabs`.

### Task 7: UI: "Claude" entry, chat pane, permission card, icons

**Files:**
- Modify: `ui/src/app/api.service.ts` (types `AcpTabState`, `ChatBlock`; methods `acpPrompt`, `acpCancel`, `acpPermission`, `acpBlocks`, `acpState`, `acpLogin`; listeners `onAcpBlocks`, `onAcpState`; `AgentKind` adds `'acp'`), `ui/src/app/mock-api.ts`, `ui/src/app/new-agent-menu.component.ts` (:21 entries), `ui/src/app/command-palette.component.ts`, `ui/src/app/app.component.ts` (:306–315 tab body: Acp → `hmx-chat-pane`, no terminal, no model/effort pills), `ui/src/app/agent-icon.component.ts` (Claude Code tabs: small `>_` corner mark; Acp: plain logo), `ui/src/app/status.ts` (`effectiveKind` handles `'acp'`)
- Create: `ui/src/app/chat-pane.component.ts`, `ui/src/app/chat-pane.component.spec.ts`

**Interfaces:**
- Consumes: Task 6 commands and events; `hmx-transcript-blocks` (existing).
- Produces: `<hmx-chat-pane [agent]="a" />`. Layout: `hmx-transcript-blocks` (live tool call expanded), then the permission card when `state.type === 'permission'` (one button per option, first focused, keyboard reachable), then the input (textarea; Enter sends, Shift+Enter newline, Esc cancels a running turn). States: `starting` → "Starting Claude…"; `not_logged_in` → "Claude isn't logged in." plus **Log in** (`acpLogin`); `crashed` → "Claude stopped." plus the stderr tail (collapsed) and **Restart**.
- New-agent menu entries in this order: `Claude` (hint "Claude in hmux's own view"), `Claude Code` (⌘T, unchanged), `Terminal`.

- [ ] **Step 1:** Failing vitest specs in `chat-pane.component.spec.ts`: `enter_sends_prompt_and_clears_input`, `shift_enter_inserts_newline`, `input_disabled_while_running_or_permission_pending`, `esc_cancels_running_turn`, `permission_card_shows_options_and_answers`, `not_logged_in_shows_log_in_button`, `crashed_shows_stderr_and_restart`, `new_blocks_event_fetches_from_offset`; in `new-agent-menu` spec: `menu_offers_claude_then_claude_code_then_terminal`; in `agent-icon` spec: `claude_code_tab_has_terminal_mark_acp_does_not`.
- [ ] **Step 2:** `npm --prefix ui test -- --watch=false` → those FAIL (rerun once if only `api.service.spec.ts` fails: known flake).
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** UI suite PASS; `npx tsc --noEmit -p ui/tsconfig.app.json` clean.
- [ ] **Step 5:** Commit `feat(ui): Claude tab chat pane`.

### Task 8: Resume after relaunch

Spike: `session/load` is supported and replays history as updates before it returns, so this is the replay path.

**Files:**
- Modify: `src-tauri/src/acp_runtime/mod.rs`, `ui/src/app/chat-pane.component.ts`
- Test: both test files

- [ ] **Step 1:** Failing tests: `relaunch_replays_history_without_duplicates` (Rust: replayed updates, including `user_message_chunk` as Prompt blocks, rebuild the `Conversation` once), `load_failure_starts_new_session_with_note` (stored id rejected → `session/new`, `AcpTabState` carries `restored: false`); UI: `shows_loading_history_while_starting_with_stored_session` and `shows_not_restored_note`.
- [ ] **Step 2:** Run → FAIL. **Step 3:** Implement. **Step 4:** Rust + UI suites PASS.
- [ ] **Step 5:** Commit `feat(acp): resume Claude tabs after relaunch`.

### Task 9: QA cases and real run

Needs the owner's go-ahead (quota). Never against prod hmux.

**Files:**
- Modify: `docs/qa/QA.md` (new area "Claude (ACP) tab", cases 10.1–10.9 below)

- [ ] **Step 1:** Add cases: 10.1 new Claude tab, reply streams; 10.2 tool call shown and grouped; 10.3 permission card in ask mode, allow and reject; 10.4 Esc cancels, including during a permission card; 10.5 logged-out → Log in opens Terminal with bundled `claude`; 10.6 kill the adapter → Stopped + Restart; 10.7 quit and relaunch → resume per Task 8; 10.8 Claude Code tabs unaffected (hooks, status, pickers); 10.9 user's CLAUDE.md/settings not applied (a project CLAUDE.md rule the reply would visibly follow is ignored).
- [ ] **Step 2:** Run `qa test` (the `hmux-qa` agent, briefed from `docs/qa/AGENT.md`) on the QA build for 10.x; file bugs in `docs/qa/QA.md`.
- [ ] **Step 3:** Commit `docs(qa): Claude (ACP) tab cases and first run`.
