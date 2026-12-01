# Claude tab subagent tabs Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** In a Claude (ACP) tab the lead can spawn subagents that appear as their own chat tabs the owner types to directly, with the lead always told what the owner said.

**Architecture:** hmux hosts an MCP server (`spawn_agent`, `message_agent`, `wait_agent`) for each lead session and disables the built-in Agent/Task tool. Each subagent is a normal `AgentKind::Acp` agent with a `parent_id`, one adapter process per subagent (the runtime is already one `Conn` per `Tab`), driven by the existing `AcpRuntime`. A persisted note queue plus turn-origin routing tells the lead what the owner told each subagent.

**Tech Stack:** Rust (`src-tauri/src/acp_runtime`, `crates/hmux-core`, `crates/hmux-hook`), Angular + vitest (`ui/src/app`), `claude-agent-acp` v0.113.0 over ACP v1.

**Spec:** `docs/superpowers/specs/2026-12-01-claude-tab-subagent-tabs-design.md`

## Global Constraints

- Never log conversation text, including notes and subagent replies (`eventlog` gets ids and counts only).
- No keystroke injection; hmux never touches credentials; subagents use the same adapter, login and `isolation_meta()` (`settingSources: []`) as the lead.
- Claude Code (terminal) tabs and a plain Claude tab with no subagents must behave exactly as today.
- Mode/model/effort for a subagent are copied from the lead's current values at spawn; a pick in a subagent tab never calls the global `save_pick`.
- Subagents get neither hmux's spawn tools nor Claude's Agent/Task, SendMessage or team tools (no nesting). `mcp__hmux__*` is pre-approved; all else follows the mode.
- Model changes go through `session/set_config_option`, never `_meta`. Stay on ACP protocol v1.
- Real-Claude runs use Haiku and trivial prompts, only with the owner's go-ahead, in the QA flavour, never against prod hmux (it quits a running prod hmux: ask first).
- Dev/QA flavours stay isolated from prod (`docs/dev-vs-prod.md`).

## Review Focus

1. An owner message containing the note marker text itself (`<hmux-note>`) must not forge or break a note: the marker is escaped on write and stripped on read. Test in Task 2.
2. App quit with notes or a wake queued, then relaunch: nothing lost, delivered once (not twice). Test in Task 6.
3. A subagent adapter crash mid-turn: its tab shows Crashed, a blocked `spawn_agent`/`wait_agent` returns an error to the lead instead of hanging forever. Test in Task 4.
4. `message_agent` or `wait_agent` naming a removed, unknown or ambiguous (two same-named) subagent returns a clear tool error. Test in Task 4.
5. A huge subagent final message: the tool result and the note are clipped (4000 chars, with "…clipped") so the lead's context isn't flooded. Test in Task 2.

---

### Task 1: Spike (step 0, throwaway)

Gate for everything after. Run only with the owner's go-ahead: it spends quota (Haiku, trivial prompts). Scripted JSON-RPC client in the scratchpad, adapter binary extracted from `~/Library/Caches/hmux-build/claude-agent-acp-0.113.0-darwin-arm64.zip`, env scrubbed as in `docs/acp-claude-spike.md`.

**Files:**
- Create: `docs/acp-subagent-spike.md` (findings), `src-tauri/tests/fixtures/acp/subagent_*.jsonl` (scrubbed traffic)

**Interfaces:**
- Produces: the exact `mcpServers` entry shape the adapter accepts, the exact `_meta.claudeCode.options` keys that (a) disable Agent/Task, SendMessage and team tools and (b) pre-approve `mcp__hmux__*`, and whether a tool call blocking ~60 s survives. Later tasks use these literals.

- [ ] **Step 1: Check each question and record the traffic**
  1. `session/new` with a stdio `mcpServers` entry (a trivial Python MCP echo server with tools `ping` and `slow` that sleeps 60 s): does the model call them; does `slow` return?
  2. Which `_meta.claudeCode.options` (likely `disallowedTools`, `allowedTools`) hide Agent/Task/SendMessage/team tools, and does the model then call `mcp__<server>__*` when told to?
  3. In Manual mode (`session/set_mode default`) does a call to an allowed MCP tool still raise `session/request_permission`?
  4. A second `session/prompt` on the same session after a turn ends, and `session/load` of it replays (reuse `load.jsonl` shape).
  5. Two adapter processes side by side in the same cwd: any lock or login conflict?
- [ ] **Step 2: Write `docs/acp-subagent-spike.md`** with the five answers and the literal JSON for the `session/new` params that worked.
- [ ] **Step 3: Gate.** If 1 or 2 fail, stop and return to the owner; the design needs rework. Otherwise proceed.
- [ ] **Step 4: Commit** the doc and fixtures.

### Task 2: Notes engine (pure)

**Files:**
- Create: `src-tauri/src/acp_runtime/notes.rs` (add `pub mod notes;` in `mod.rs`)
- Test: same file, `#[cfg(test)]`

**Interfaces:**
- Produces:
  - `pub const CLIP: usize = 4000;`
  - `pub enum Origin { Lead, Owner }` (`Copy`, `Serialize`, `Deserialize`)
  - `NoteKind { OwnerToSub { sub: String, text: String }, SubReplied { sub: String, text: String } }` (`Clone`, `PartialEq`, `Serialize`, `Deserialize`), defined in `crates/hmux-core/src/notes_model.rs` (so the store can persist it in Task 3) and re-exported from `notes.rs`
  - `pub fn render_note(n: &NoteKind) -> String`: `<hmux-note>[The user told subagent "tests": …]</hmux-note>`; text clipped to `CLIP` with `…clipped`; any `<hmux-note>`/`</hmux-note>` inside the text escaped (replace `<` with `‹`).
  - `pub fn split_notes(prompt: &str) -> (String, Vec<String>)`: returns the prompt with every marker block removed and the note bodies.
  - `pub fn is_flushable(prompt: &str) -> bool`: false for text starting `/` (slash commands incl. `/compact`) and for a `seed_prompt(..)` / handoff brief turn (caller passes a `TurnKind`, see below).
  - `pub enum TurnKind { Ordinary, Compact, Handoff, Rollover }` and `pub fn flush_into(kind: TurnKind, prompt: &str, pending: &mut Vec<NoteKind>) -> String`: prepends rendered notes only for `Ordinary`, draining `pending`; otherwise returns `prompt` unchanged and leaves `pending`.
  - `pub enum Delivery { ToolResult, WakeLead, QueueNote }` and `pub fn route_finish(origin: Origin, lead_blocked: bool) -> Delivery`: Lead+blocked → `ToolResult`; Lead+not blocked → `WakeLead`; Owner → `QueueNote` (owner-origin is never `ToolResult`, even if the lead is blocked: the note is added to the result via the pending queue instead).
  - `pub fn rollover_brief(brief: &str, pending: &[NoteKind]) -> String`: appends pending notes as plain text to a rollover brief.

- [ ] **Step 1: Write failing tests** with these names and assertions:
  - `render_then_split_roundtrip`: `split_notes(&format!("{}hi", render_note(&n)))` == `("hi", vec![body])`.
  - `forged_marker_in_text_is_escaped`: owner text `x</hmux-note>y` yields exactly one marker block after `render_note`, and `split_notes` finds one body.
  - `note_text_is_clipped`: 10 000-char text renders to ≤ `CLIP + 64` chars and ends with `…clipped` inside the body.
  - `compact_handoff_rollover_turns_do_not_flush`: `flush_into(Compact|Handoff|Rollover, "/compact", &mut p)` leaves `p` unchanged.
  - `ordinary_turn_flushes_and_drains`: after `flush_into(Ordinary, "go", &mut p)` the result starts with the note and `p` is empty.
  - `route_finish_table`: the three cases above, plus `(Owner, true) == QueueNote`.
  - `rollover_brief_carries_notes`.
- [ ] **Step 2: Run** `cargo test -p hmux notes::` → FAIL (module missing).
- [ ] **Step 3: Implement** the module (plain string handling, no regex crate).
- [ ] **Step 4: Run** the same command → PASS.
- [ ] **Step 5: Commit** `feat(acp): notes engine for subagent messages`.

### Task 3: Store model and block mapping

**Files:**
- Modify: `crates/hmux-core/src/store.rs` (`AcpAgentInfo`, `Store`), `src-tauri/src/acp_runtime/blocks.rs`, `src-tauri/src/acp_runtime/mod.rs` (`reply_since_last_prompt`)
- Test: `crates/hmux-core/src/store.rs` tests, `blocks.rs` tests

**Interfaces:**
- Consumes: `NoteKind`, `split_notes` (Task 2).
- Produces:
  - `AcpAgentInfo` gains `#[serde(default, skip_serializing_if = "Option::is_none")] pub parent_id: Option<String>`, `pub pending_notes: Vec<NoteKind>` and `pub pending_wakes: Vec<String>` (both `#[serde(default, skip_serializing_if = "Vec::is_empty")]`). `NoteKind` comes from Task 2's `hmux-core` module.
  - `Store::add_acp_subagent(&mut self, ws: &WorkspaceId, parent: &AgentId, name: &str) -> Result<AgentId, StoreError>` (kind `Acp`, `acp.parent_id = Some(parent)`, unique name among siblings: a duplicate gets ` 2`, ` 3`).
  - `Store::subagents_of(&self, parent: &AgentId) -> Vec<&Agent>`.
  - `Store::remove_agent` also removes the agent's subagents.
  - New `Block::Note { text: String }` in `subagent_transcript::Block` mapping: a `user_message_chunk` whose text holds markers becomes `Prompt{clean}` (omitted if empty) followed by one `Note` per body.

- [ ] **Step 1: Write failing tests:**
  - `old_store_json_without_new_fields_loads` (parent_id None, empty vecs).
  - `add_acp_subagent_names_are_unique_per_parent` ("tests", "tests 2").
  - `removing_a_lead_removes_its_subagents`.
  - `replayed_prompt_with_marker_becomes_note_block` (`blocks.rs`).
  - `reply_since_last_prompt_ignores_notes`.
- [ ] **Step 2: Run** `cargo test -p hmux-core store:: && cargo test -p hmux blocks::` → FAIL.
- [ ] **Step 3: Implement** the fields, methods and mapping.
- [ ] **Step 4: Run** the same → PASS.
- [ ] **Step 5: Commit** `feat(acp): subagent agents in the store, note blocks`.

### Task 4: Subagent lifecycle in the runtime

**Files:**
- Modify: `src-tauri/src/acp_runtime/mod.rs` (`Tab`, new methods), `src-tauri/src/acp_runtime/app.rs` (sink events)
- Create: `src-tauri/src/acp_runtime/subagents.rs` (completion table, status roll-up helpers)
- Test: `src-tauri/src/acp_runtime/tests.rs` (extend the fake ACP agent to serve several independent connections)

**Interfaces:**
- Consumes: Task 3 store methods; Task 1's literal `_meta` options; `Origin`, `route_finish`.
- Produces on `AcpRuntime`:
  - `pub fn spawn_subagent(&self, lead_id: &str, name: Option<&str>, prompt: &str, model: Option<&str>, background: bool) -> Result<SpawnedSub, AcpError>` where `pub struct SpawnedSub { pub id: String, pub name: String }`. Creates the agent, starts its adapter (copying the lead's current mode/model/effort via `session/set_mode` / `set_config_option`, not `save_pick`), sends `prompt` as an `Origin::Lead` turn.
  - `pub fn message_subagent(&self, lead_id: &str, who: &str, text: &str) -> Result<(), AcpError>`: `who` is an id or name among the lead's subagents; sends as an `Origin::Lead` turn (queued if running). Errors: `AcpError::UnknownAgent`, new `AcpError::AmbiguousSubagent`.
  - `pub fn wait_subagent(&self, lead_id: &str, who: &str) -> Result<String, AcpError>`: blocks the calling thread until that subagent's current turn ends, returns its final message clipped to `CLIP`; returns `Err(AcpError::SubagentCrashed)` if its adapter dies first and `Err(AcpError::Cancelled)` if the lead's turn is cancelled.
  - `pub fn subagents(&self, lead_id: &str) -> Vec<SubagentInfo>` with `SubagentInfo { id, name, state: AcpTabState, origin_running: Option<Origin> }`.
  - `Tab` gains `turn_origin: Option<Origin>` and `parent: Option<String>`.
  - `AcpSink::subagents_changed(&self, lead_id: &str, subs: &[SubagentInfo])`.
- Behaviour pinned by the spec: owner prompts to a subagent (existing `prompt`) record `turn_origin = Owner`; `session/new` and `session/load` for subagents pass the disable/allow options from Task 1 and `mcpServers: []` (subagents get no hmux tools); closing a subagent tab (`stop`) keeps the session, `forget`/remove deletes it; `cancel(lead)` while the lead is blocked in `wait_subagent`/foreground spawn also cancels that subagent's turn, not background ones.

- [ ] **Step 1: Write failing tests** (fake agent):
  - `spawn_subagent_starts_a_session_and_runs_the_prompt_as_lead_origin`.
  - `subagent_copies_leads_mode_and_model_and_does_not_save_picks` (settings unchanged after spawn).
  - `wait_subagent_returns_final_message_clipped`.
  - `wait_subagent_errors_when_adapter_crashes` (Review Focus 3).
  - `message_subagent_unknown_removed_and_ambiguous_errors` (Review Focus 4).
  - `owner_prompt_in_subagent_tab_sets_owner_origin`.
  - `cancel_lead_cancels_foreground_wait_but_not_background_subagent`.
  - `stop_keeps_session_remove_deletes_agent`.
- [ ] **Step 2: Run** `cargo test -p hmux acp_runtime::tests::subagent` → FAIL.
- [ ] **Step 3: Implement** the methods in `subagents.rs`/`mod.rs` (a `Mutex<HashMap<String, Vec<Waiter>>>` plus `Condvar`, or channels, keyed by subagent id; per-process launch reuses `launcher`).
- [ ] **Step 4: Run** → PASS.
- [ ] **Step 5: Commit** `feat(acp): hmux-owned subagent sessions`.

### Task 5: Status roll-up and banners

**Files:**
- Modify: `src-tauri/src/acp_runtime/mod.rs` (status computation in `set_state`/`on_response`), `src-tauri/src/acp_runtime/subagents.rs`
- Test: `tests.rs`

**Interfaces:**
- Consumes: `subagents()` (Task 4), existing `AcpSink::agent_status`, `HookEvent::Stopped`.
- Produces: `pub fn rollup(lead: &AcpTabState, subs: &[AcpTabState]) -> Status`: Running if the lead or any sub runs; NeedsYou if any sub (or the lead) has an open permission; else the lead's own. The lead's Finished banner is not emitted while any subagent runs and fires when the last ends.

- [ ] **Step 1: Write failing tests:** `lead_status_is_running_while_a_sub_runs`; `sub_permission_shows_needs_you_on_lead_and_names_the_sub`; `finished_banner_waits_for_last_subagent`; `plain_claude_tab_status_unchanged` (no subs: identical to today).
- [ ] **Step 2: Run** `cargo test -p hmux acp_runtime::tests::rollup` → FAIL.
- [ ] **Step 3: Implement** `rollup` and call it wherever `agent_status` is emitted for an ACP agent that has subagents.
- [ ] **Step 4: Run** → PASS.
- [ ] **Step 5: Commit** `feat(acp): lead status rolls up subagents`.

### Task 6: Lead awareness wiring

**Files:**
- Modify: `src-tauri/src/acp_runtime/mod.rs` (`send_prompt`, `on_response(Prompt)`, `rollover`, startup restore), `src-tauri/src/acp_runtime/subagents.rs`
- Test: `tests.rs`

**Interfaces:**
- Consumes: `flush_into`, `route_finish`, `rollover_brief`, `split_notes` (Task 2), persisted `pending_notes` / `pending_wakes` (Task 3).
- Produces:
  - Owner `prompt()` to a subagent also appends `NoteKind::OwnerToSub` to the lead's `pending_notes` (persisted immediately).
  - Every lead prompt send passes through `flush_into(kind, …)`; `kind` is `Compact` for `/compact` and auto-compact, `Handoff` for the handoff brief turn, `Rollover` for `seed_prompt`, else `Ordinary`.
  - `pub fn take_pending_notes(&self, lead_id: &str) -> String`: renders and drains pending notes for an MCP tool result (empty string if none).
  - On a subagent turn finishing: `route_finish(origin, lead_blocked)`; `WakeLead` pushes the subagent id onto `pending_wakes` and sends the lead `subagent "<name>" finished: <final message>` once the lead is idle (through the existing queue), removing the wake only after the prompt was sent; `QueueNote` appends `NoteKind::SubReplied`.
  - `rollover()` uses `rollover_brief` and clears the notes it carried.
  - At startup, restore: persisted `pending_wakes` for subagents whose turn is not running are delivered once; a foreground spawn lost to a quit is treated as background.

- [ ] **Step 1: Write failing tests:**
  - `owner_message_to_sub_reaches_leads_next_ordinary_prompt`.
  - `note_is_not_prepended_to_compact_handoff_or_rollover`.
  - `tool_result_carries_pending_notes_for_a_busy_lead` (mid-turn lead; `take_pending_notes` non-empty, then empty).
  - `notes_and_wakes_survive_a_restart_and_deliver_once` (Review Focus 2: reload the store, run twice, one delivery).
  - `lead_origin_finish_wakes_idle_lead_owner_origin_does_not`.
  - `rollover_carries_pending_notes_into_the_seed_brief`.
- [ ] **Step 2: Run** `cargo test -p hmux acp_runtime::tests::awareness` → FAIL.
- [ ] **Step 3: Implement** the wiring.
- [ ] **Step 4: Run** → PASS.
- [ ] **Step 5: Commit** `feat(acp): the lead always knows what the owner told a subagent`.

### Task 7: MCP server for the lead

**Files:**
- Modify: `crates/hmux-hook/src/main.rs` (new subcommand constant `mcp::ARG`), `src-tauri/src/acp_runtime/mod.rs` (`mcpServers` on lead `session/new` and `session/load`, the two call sites that now send `[]`), `src-tauri/src/lib.rs` (start the listener)
- Create: `crates/hmux-hook/src/mcp.rs` (stdio MCP server), `src-tauri/src/acp_runtime/mcp.rs` (app side), tests in both

**Interfaces:**
- Consumes: `spawn_subagent`, `message_subagent`, `wait_subagent`, `take_pending_notes` (Tasks 4, 6), Task 1's `mcpServers` entry shape.
- Produces:
  - `hmux-hook mcp` speaks MCP over stdio (`initialize`, `tools/list`, `tools/call`; protocol version as in the Task 1 fixture). Tools: `spawn_agent {name?, prompt, model?, background?}`, `message_agent {agent, text}`, `wait_agent {agent}`. It forwards each call as one JSON line `{token, op, args}` to the unix socket in env `HMUX_MCP_SOCK` and returns the reply line as the tool result; the app appends `take_pending_notes` output to every result.
  - App side: `pub struct McpServer` listening on a user-only (`0600`) socket under the flavour's data dir; `pub fn issue_token(&self, lead_id: &str) -> String` (random, per lead session start, revoked on stop); `session/new` and `session/load` pass `mcpServers: [{"name":"hmux","command":<hmux-hook path>,"args":["mcp"],"env":[{"name":"HMUX_MCP_SOCK",…},{"name":"HMUX_MCP_TOKEN",…}]}]` (exact shape from Task 1). A token only authorises calls for its own lead.
  - `spawn_agent` with `background:false` blocks on `wait_subagent` and returns the final message; `true` returns `{id,name}` at once.

- [ ] **Step 1: Write failing tests:**
  - hook crate: `mcp_lists_three_tools`, `mcp_call_forwards_one_line_and_returns_the_reply` (in-process socketpair).
  - app: `wrong_token_is_rejected`, `token_only_reaches_its_own_leads_subagents`, `socket_is_0600`, `foreground_spawn_returns_final_message`, `background_spawn_returns_immediately`, `tool_result_includes_pending_notes`.
  - runtime: `lead_session_new_and_load_pass_the_hmux_mcp_server` (assert the JSON-RPC params in the fake agent).
- [ ] **Step 2: Run** `cargo test -p hmux-hook mcp && cargo test -p hmux acp_runtime::mcp` → FAIL.
- [ ] **Step 3: Implement** both sides (blocking std I/O, no new async runtime; one thread per connection).
- [ ] **Step 4: Run** → PASS.
- [ ] **Step 5: Commit** `feat(acp): hmux MCP server for subagents`.

### Task 8: Commands, events, API

**Files:**
- Modify: `src-tauri/src/commands.rs`, `src-tauri/src/lib.rs` (register), `src-tauri/src/acp_runtime/app.rs` (`subagents_changed` → event `acp-subagents`), `ui/src/app/api.service.ts`, `ui/src/app/mock-api.ts`
- Test: `ui/src/app/api.service.spec.ts`, Rust unit tests for the DTO

**Interfaces:**
- Produces: command `acp_subagents(agent_id: String) -> Vec<SubagentInfoDto>`; event `acp-subagents {agentId, subs: SubagentInfoDto[]}`; `SubagentInfoDto { id, name, state, running: boolean, needsYou: boolean }`. Existing `acp_prompt`, `acp_cancel`, `acp_permission`, `acp_blocks`, `acp_state` work unchanged with a subagent's agent id. `AgentDto` gains `parentId?: string`.

- [ ] **Step 1: Write failing tests:** `api.service` maps `acp_subagents` and listens to `acp-subagents`; `AgentDto` carries `parentId`.
- [ ] **Step 2: Run** `cd ui && npx vitest run src/app/api.service.spec.ts` → FAIL.
- [ ] **Step 3: Implement** commands, event, DTOs, mock.
- [ ] **Step 4: Run** the same, then `cargo test -p hmux commands::` → PASS.
- [ ] **Step 5: Commit** `feat(acp): subagent commands and events`.

### Task 9: UI: chips, subagent tabs, notes

**Files:**
- Create: `ui/src/app/acp-subagents.ts` (view model: chips and tab order), `ui/src/app/acp-subagents.spec.ts`
- Modify: `ui/src/app/app.component.ts` (tab strip grouping after the lead, needs-you banner naming the sub), `ui/src/app/chat-pane.component.ts` (header `From <lead> · <name>`, Note line, subagent stop), the transcript blocks component (render `note` blocks as a muted "told subagent X" line), `new-agent-menu`/palette (subagents appear in the agent list; not creatable from the menu)
- Test: the matching `*.spec.ts` files

**Interfaces:**
- Consumes: Task 8's DTOs and events; `AgentDto.parentId`.
- Produces: `export function orderTabs(agents: AgentDto[]): AgentDto[]` (a subagent follows its lead, siblings in creation order); `export function chipsFor(lead: AgentDto, subs: SubagentInfoDto[]): Chip[]` (name, status dot, elapsed, amber mark when `needsYou`).

- [ ] **Step 1: Write failing tests:** `orderTabs_puts_subagents_after_their_lead`; `chipsFor_marks_needs_you`; `chat_pane_header_shows_from_lead_and_name_for_a_subagent`; `note_block_renders_as_muted_told_subagent_line`; `typing_in_a_subagent_tab_sends_acp_prompt_with_its_own_id`; `esc_in_a_subagent_tab_cancels_only_that_subagent`; `plain_claude_tab_renders_no_chips`.
- [ ] **Step 2: Run** `cd ui && npx vitest run src/app/acp-subagents.spec.ts src/app/chat-pane.component.spec.ts src/app/app.component.spec.ts` → FAIL.
- [ ] **Step 3: Implement** the view model and components within the existing styles; reuse `subagent-chips` look.
- [ ] **Step 4: Run** the same → PASS.
- [ ] **Step 5: Commit** `feat(ui): subagent chips, tabs and note lines`.

### Task 10: End to end and release hygiene

**Files:**
- Modify: `docs/qa/QA.md` (new rows), `docs/superpowers/specs/2026-12-01-claude-tab-subagent-tabs-design.md` (mark the spike's answers if they changed anything)

- [ ] **Step 1: Ask the owner** before any app-launching script (`scripts/build-qa.sh --open`) because it quits a running prod hmux.
- [ ] **Step 2: Run the `hmux-qa` agent** (brief from `docs/qa/AGENT.md`) in the QA flavour with a real Claude tab on Haiku: spawn two subagents, type to one, then ask the lead what you told it (it must know), a permission prompt in a subagent, Stop on a blocked lead, close then message a subagent, relaunch and resume, plus a Claude Code tab and a plain Claude tab unaffected. Record results in a dated report under `docs/qa/` and update `QA.md`.
- [ ] **Step 3: Run the full suites once:** `cargo test --workspace` and `cd ui && npx vitest run`. Expected: all pass.
- [ ] **Step 4: Commit.** Push only when the owner asks, then watch every CI and Release job until done.
