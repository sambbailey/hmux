# hmux subagent chips Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Show a lead's running background subagents as quiet chips in its tray (label, live status, elapsed, done), keep them from corrupting the lead's status, and let the owner read what one is doing.

**Architecture:** Subagents live in the lead's own pane (no pane/config), so they are tracked from hooks (`SubagentStart/Stop`, and `agent_id`/`agent_type` on every event) plus `subagents/agent-<id>.meta.json` for labels. A runtime-only list per lead (like `teammates`) feeds chips; a read-only transcript panel reads `agent-<id>.jsonl`.

**Tech Stack:** Rust (hmux-core, hmux-hook, src-tauri), Angular UI.

**Spec:** `docs/superpowers/specs/2026-11-30-hmux-subagent-tabs-research.md` (read §3, §7, §9), builds on `docs/superpowers/plans/2026-11-30-hmux-agent-teams.md`.

## Owner decisions (2026-11-30)

1. Same tray as teammates, quieter style (small ◯ chip, no colour).
2. Lead status while background agents run: the lead shows **idle** (its own state) plus a "◯ N running" badge; subagent tool events never change the lead's status.
3. Steering: a "Message via lead" button **prefills the lead's prompt** (not submitted); no direct attach exists.
4. Background subagents only (`requestShape == "background"`); a chip appears only once the agent has lived 2 s.
5. Retention: a finished chip stays until the lead does something of its own (its next `UserPromptSubmit`, or its next tool start with no `sub`).

## Global Constraints

- Opt-in with the existing Settings → Agents → Claude Code switch "Show agent teams as tabs"? **No**: subagent chips are always on when a lead has background subagents (they are plain Claude behaviour); only the transcript panel reads files.
- Runtime only: nothing persisted. Transcript content is never logged (not to eventlog, not to events.log) and never sent over the hook socket.
- `meta.json` is undocumented: every read tolerates missing/extra/wrong-typed fields.
- Transcript reads skip `api-request*`, `data-flow-records` and `attachment` lines by `type` without full parse, cap rows (500) and line size (64 KiB), and read incrementally by byte offset.
- Hook payload extras (`agent_id`, `agent_type`) are optional: old payloads/old hooks behave as today.
- ⌥⌘←/→ keep cycling lead/teammates only (subagents are not selectable targets).
- Installed prod hooks need a reinstall for `SubagentStart/Stop` (installer replaces its own entries); Dev agents use the prod hook.

## Review Focus

- Nested subagents (depth 2, `parentAgentId`): shown flat under the lead, no crash, no duplicate chip.
- A subagent that was killed/abandoned: `finished` never written. Must not stay "running" forever (liveness: no jsonl write for 120 s while the lead is idle → treated done).
- Lead process exits/restarts while chips exist: list cleared; a new session id gets a fresh list.
- Teammates' own subagents arrive with the teammate's pane: attributed to nothing (ignored), never to the lead.
- `SubagentStop` before `SubagentStart` (spool/ordering): still creates then finishes the chip.
- Huge or binary transcript lines, partially written last line, non-UTF8: viewer skips, never panics.
- 10+ concurrent subagents: `+N` overflow, tray never grows past a cap (5 chips).

---

### Task 1: Attribution and new hook events

**Files:** Modify `crates/hmux-core/src/hook_event.rs`, `crates/hmux-core/src/installer.rs` (`HOOK_EVENTS` += `SubagentStart`, `SubagentStop`), `crates/hmux-hook/src/main.rs`, `src-tauri/src/hooks_runtime.rs`; Tests in each

**Interfaces:**
- Produces: `pub struct SubRef { pub id: String, pub agent_type: String }`; `HookMessage.sub: Option<SubRef>` (`#[serde(default, skip_serializing_if = "Option::is_none")]`); `HookEvent::SubagentStarted`, `HookEvent::SubagentStopped { last_message: Option<String>, transcript_path: Option<String> }` (both carry their subagent in `sub`); `parse_hook` handles `SubagentStart`/`SubagentStop`.
- Runtime: `handle_msg_with` routes any message with `sub` to `route_subagent(state, agent_id, &sub, &event, sink)` (Task 2) and **returns before touching the lead's status/session id**; exception: `Notification` permission prompts and `PermissionRequested` keep applying to the lead.

- [ ] **Step 1: Failing tests:** `parse_hook` of `SubagentStart`/`SubagentStop` payloads (`agent_id`, `agent_type`, `agent_transcript_path`, `last_assistant_message`); `HookMessage` roundtrip with and without `sub`; hook binary test (like `hook_forwards_its_tmux_pane`) forwards `sub` from a `PreToolUse` payload containing `agent_id`/`agent_type` and omits it for a lead payload; runtime test: a `ToolStarting` with `sub` leaves the lead's status and `claude_session_id` unchanged, a permission `Notification` with `sub` still raises needs-you on the lead; installer test lists the two new events.
- [ ] **Step 2:** run → FAIL. **Step 3:** implement (hook reads `agent_id`/`agent_type` for every event; `KNOWN_FIELDS` for the lenient parser). **Step 4:** PASS + `cargo test --workspace`. **Step 5: Commit** `feat: attribute subagent hooks`.

### Task 2: Subagent runtime list

**Files:** Create `src-tauri/src/subagents_runtime.rs`; Modify `src-tauri/src/app_state.rs` (`CoreState.subagents: Mutex<HashMap<String, Vec<Subagent>>>`), `hooks_runtime.rs` (`route_subagent`, `EventSink::subagents_changed`, `SubagentsEvent`), `commands.rs` (`AgentDto.subagents`, filled in `get_state` like teammates), `lib.rs`

**Interfaces:**
- Produces: `pub struct Subagent { pub id: String, pub agent_type: String, pub label: Option<String>, pub started_ms: u64, pub running: bool, pub background: bool, pub last_tool: Option<String>, pub last_message: Option<String> }` (camelCase, `last_message` capped 500 chars); `pub fn read_meta(path: &Path) -> Option<Meta { description, background, finished }>`; `pub fn tick(core, projects_dir, now_ms, sink)` (every 2 s: reads `<projects_dir>/*/<claude_session_id>/subagents/*.meta.json` for each lead with a known session id, fills labels/background/finished, applies liveness + retention); event `subagents-changed { agentId, subagents }`.
- Rules: only `background == true` listed; chip hidden until `now - started >= 2000`; running → done on `SubagentStop`, `finished:true`, or 120 s without jsonl mtime change; finished chips removed on the lead's next own `UserPromptSubmit` or `ToolStarting` (no `sub`) after they finished; list cleared when the lead's session id changes or the agent stops.

- [ ] **Step 1: Failing tests** (tempdir meta files, injected clock): `meta_label_and_background_are_read_tolerantly`, `chip_appears_after_two_seconds`, `foreground_subagents_are_not_listed`, `stop_hook_marks_done_and_last_message_is_capped`, `abandoned_agent_times_out_after_120s`, `finished_chip_clears_on_the_leads_next_own_event`, `stop_before_start_still_makes_a_finished_chip`, `teammate_pane_subagent_events_are_ignored`, `get_state_carries_subagents`.
- [ ] **Step 2:** FAIL. **Step 3:** implement. **Step 4:** PASS. **Step 5: Commit** `feat: runtime subagent list`.

### Task 3: Chips and badge (UI)

**Files:** Create `ui/src/app/subagent-chips.ts` (pure: `chipState(agent): { chips, overflow, running }` max 5 chips, running first, then newest done); Modify `api.service.ts` (`SubagentDto`, `onSubagentsChanged`), `mock-api.ts`, `app.component.ts` (apply event; render chips in the lead's tray after teammates; lead tab shows "◯ N" badge when `running > 0` and the lead is idle; `+N` opens a small popover listing the rest), `ui/src/styles.css`; Tests `subagent-chips.spec.ts`, `app.component.spec.ts`

- [ ] **Step 1: Failing tests:** `chipState` (cap 5 + overflow count, ordering, done chips after running), app spec: lead with 2 running subagents shows 2 quiet chips and the "◯ 2" badge while its status stays idle; 7 subagents → 5 chips + "+2"; event with empty list removes chips; a lead without teammates but with subagents gets a tray; chip tooltip shows type, current tool, last message.
- [ ] **Step 2:** FAIL. **Step 3:** implement (chips are `role="presentation"` spans with `aria-label` "<label>, running 0:42"; collapsed tray folds chips into the badge). **Step 4:** PASS (known flaky tauri-mock specs rerun). **Step 5: Commit** `feat(ui): subagent chips and running badge`.

### Task 4: Read-only transcript panel

**Files:** Create `src-tauri/src/subagent_transcript.rs` (`pub fn read_rows(path: &Path, from: u64, max_rows: usize) -> (Vec<Row>, u64)`, `Row { kind: "user"|"assistant"|"tool_use"|"tool_result", text: String }`), command `subagent_transcript(agent_id, sub_id, from_offset) -> { rows, offset }` (path resolved from the runtime list + the lead's session id, never from UI input), `ui/src/app/subagent-panel.component.ts`; Modify `app.component.ts` (click a chip → panel replaces the terminal area; ✕ or clicking the lead tab returns), `api.service.ts`, `mock-api.ts`

- [ ] **Step 1: Failing tests:** `read_rows` skips `api-request-blob`/`api-request`/`data-flow-records`/`attachment` lines, caps line size and row count, returns the new offset, ignores a partial last line and resumes it next call, survives invalid UTF-8; command rejects a `sub_id` not in the lead's list and any path outside `~/.claude/projects` (canonicalized); UI: panel polls every 1 s while open and stops when closed, shows rows, "Message via lead" button writes `Tell the "<label>" agent: ` (no Enter) to the lead's pane via the existing `writePane`, then closes the panel.
- [ ] **Step 2:** FAIL. **Step 3:** implement. **Step 4:** PASS. **Step 5: Commit** `feat: read-only subagent transcript panel`.

### Task 5: Real-run verification and docs

**Files:** Modify `docs/qa/QA.md`, `docs/superpowers/specs/2026-11-30-hmux-subagent-tabs-research.md` (verification section)

- [ ] **Step 1:** Build QA; with the hooks from Task 1 active (project-local hook set as in the teams spike), run one small lead job spawning 2 background subagents (one finishing quickly, one slow) and record: chips appear after 2 s with labels, lead stays idle with "◯ 2" badge, tool calls of subagents no longer flip the lead, done chip clears on the lead's next prompt, panel shows rows, "Message via lead" prefills the prompt.
- [ ] **Step 2:** Record raw `SubagentStart/Stop` payloads in the research doc (closes experiments E1–E3); fix blockers test-first.
- [ ] **Step 3: Commit** `docs: subagent chips QA`.

## Deferred

Foreground subagents, nested-depth display, scraping the lead TUI's activity sentence, banners for finished subagents, hmux-driven steering beyond the prefill, teammates' own subagents.
