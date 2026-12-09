# Plan with AI Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A "Plan with AI" button on a Backlog ticket's quick look opens a planning chat beside the ticket. Claude reads the ticket and the code (read-only), asks what blocks starting, and edits the ticket directly; every edit can be undone. On Start, the ticket's agent gets the chat as planning notes, and the chat stays readable.

**Architecture:** A *planner* is an ordinary ACP Claude agent in the store, tagged `plan_of` and hidden from the tab strip (the reviewer pattern: `review_of`). The board records planner ↔ ticket in a new `ticket_plans` table. The planner's MCP bridge gets a new `plan` feature with three tools scoped to its own ticket (`plan_ticket_get`, `plan_ticket_update`, `plan_add_subtask`). Each edit writes a ticket event holding enough to undo it, and a new `ticket_plan_undo` command reverses one. Its session gets the reviewer's read-only `_meta`. The quick look renders the planner with the existing `hmx-chat-pane` in a side column.

**Tech Stack:** Rust (`crates/hmux-runtime`, `crates/hmux-hook`, `src-tauri`), SQLite migrations in `tickets/db.rs`, Angular 22 + Vitest (`ui/`).

**Spec:** Canvas artboards `PlanAI.dc.html` and `NewTicket.dc.html` at https://claude.ai/artifact/YHrhmF8SMHWi8fUHVGCpmL plus the owner's answers on 2026-12-09:
- Direct edits + undo, not proposals.
- On Start, pass the chat on as notes and keep it.
- Backlog tickets only.

Builds on `docs/superpowers/plans/2026-12-09-ticket-quick-look.md` (merged). Owner, 2026-12-09: the full-screen New ticket form gets the quick look's layout and a Plan with AI button (Task 7).

## Global Constraints

- UI: read `docs/design/DESIGN.md`; tokens only; accent only for focus/drop; shared CSS in `ui/src/styles.css`; component CSS ≤ 7 kB.
- Rust: `cargo fmt --all` before each commit; no new crates.
- Planner is read-only: `disallowedTools` = `DISALLOWED_TOOLS` + `REVIEWER_DISALLOWED_TOOLS`; `allowedTools` = `ALLOWED_TOOLS` + `REVIEWER_READ_TOOLS` (no check command).
- Planner tools act only on the planner's own ticket (and sub-tasks it created), and only while that ticket is Backlog. Otherwise they return the error `T-<n> is <state>; planning edits stop once a ticket leaves Backlog`.
- Event kinds, exactly: `plan_edit` payload `{"before":{"title","description","acceptance"},"after":{…same}}`; `plan_subtask` payload `{"id":<u32>}`; `plan_undone` payload `{"event":<i64>}`.
- Planning notes in the ticket prompt are capped at 8000 chars, keeping the newest. Lines are `Owner: …` / `Claude: …` from `Block::Prompt` / `Block::Text` only (no tool calls, no thinking).
- UI copy, exactly: New ticket blurb `Not sure it's complete? Claude reads it and the code, asks what's missing and fills the gaps with you.`; New ticket hints `⌘↵ create · ⌘J plan with AI · Esc back to the board`; button `Plan with AI`; chat header `Planning · read-only`; changes strip title `Changes from chat`; undo button `Undo`; key hint `⌘J plan with AI`.
- ⌘J (`KeyJ`) is free today (checked: no binding in `ui/src/app/shortcuts.ts`).

- Owner, 2026-12-09 (mid-build): "more clean, round edges and less tiny". Quick look, plan panel and New ticket use a larger scale than the rest of hmux:
  - dialog radius 20, boxes and inputs 12, buttons 10, chips 14;
  - body 14.5px, labels and meta 13px, smallest 12px, titles 25px;
  - buttons 38px tall, icon buttons 34px, header 56px, hint row 44px.
  Task 6 applies this to the merged drawer styles (`DRAWER_STYLES`, `ticket-nav.component.ts`) as well.

## Review Focus

1. A planner must never edit a ticket other than its own (or its own new sub-tasks), even if it passes another id.
2. The ticket is started (or moved) while the planner is mid-turn: later planner edits are refused with the constraint's error, and the chat becomes read-only.
3. Undo after the owner hand-edited the same field: refuse with `T-<n> changed since; undo it by hand` rather than clobbering.
4. The planner never shows in the tab strip, ⌘1–9, the All-tabs menu or the command palette, and its notifications don't banner.
5. Restart hmux with a planner open: the ticket ↔ planner link survives and the chat resumes.

---

### Task 1: `ticket_plans` table and lookups

**Files:** Modify `crates/hmux-runtime/src/tickets/db.rs` (MIGRATIONS; new methods). Test in the same file's `mod tests`.

**Interfaces — Produces on `Db`:**
- `set_plan_agent(&self, project: &str, ticket: u32, agent: &str) -> Result<()>`
- `plan_agent(&self, project: &str, ticket: u32) -> Result<Option<String>>`
- `plan_by_agent(&self, agent: &str) -> Result<Option<(String, u32)>>`
- `clear_plan(&self, project: &str, ticket: u32) -> Result<()>`

- [ ] Failing tests:
  - `plan_agent_round_trips`: set, then both lookups return it.
  - `set_plan_agent_replaces`: a second set for the same ticket keeps one row.
  - `plan_by_agent_unknown_is_none`.
  - `deleting_ticket_clears_plan`: the existing ticket-delete path drops the row.
- [ ] `cargo test -p hmux-runtime tickets::db` → FAIL.
- [ ] Implement. New migration: `CREATE TABLE ticket_plans (project_id TEXT NOT NULL, ticket_id INTEGER NOT NULL, agent_id TEXT NOT NULL, PRIMARY KEY (project_id, ticket_id))`, plus an index on `agent_id`. Ticket delete also deletes its plan row.
- [ ] Same command → PASS. Commit `feat(tickets): ticket_plans table`.

### Task 2: Planner edit tools and undo (engine)

**Files:**
- Create `crates/hmux-runtime/src/tickets/plan.rs`.
- Register it in `tickets/mod.rs`.
- Add `ticket_plan_undo` to `tickets/commands.rs`.
- Tests in `tickets/commands_tests.rs`.

**Interfaces — Produces:**
- `pub fn plan_ticket_update(eng: &TicketEngine, project: &str, id: u32, title: Option<String>, description: Option<String>, acceptance: Option<String>) -> Result<i64>` (returns the `plan_edit` event id). Same validation as `ticket_update`.
- `pub fn plan_add_subtask(eng: &TicketEngine, project: &str, parent: u32, title: String, description: String, acceptance: String) -> Result<(u32, i64)>`:
  - A Task parent becomes an Epic first, in the same transition.
  - The sub-task is created through `ticket_create(..., kind Task, parent_id Some(parent))` with `draft=false`.
  - Writes `plan_subtask` on the parent.
- `pub fn ticket_plan_undo(eng: &TicketEngine, project: &str, id: u32, event: i64) -> Result<()>`:
  - `plan_edit`: restore each `before` field whose current value equals `after`. If any differ, bail with the constraint copy.
  - `plan_subtask`: delete that sub-task if it is still Backlog.
  - Both write `plan_undone`. An already-undone event bails with `already undone`.

- [ ] Failing tests:
  - `plan_update_records_before_after`
  - `plan_update_refused_outside_backlog`: exact error text.
  - `plan_subtask_turns_task_into_epic`
  - `undo_edit_restores`
  - `undo_edit_refuses_after_hand_edit`
  - `undo_subtask_deletes_it`
  - `undo_twice_refused`
- [ ] `cargo test -p hmux-runtime plan_` → FAIL.
- [ ] Implement.
- [ ] Same command → PASS. Commit `feat(tickets): planner edits with undo`.

### Task 3: `plan` MCP feature, dispatch and read-only session

**Files:**
- `crates/hmux-hook/src/mcp.rs`: add `plan_tools()` and a branch in `tools_for`.
- `crates/hmux-runtime/src/acp_runtime/subagents.rs`: feature selection in `mcp_servers`, and `session_meta`.
- `crates/hmux-runtime/src/acp_runtime/mcp.rs`: `plan_*` dispatch.
- `crates/hmux-runtime/src/tickets/tools.rs`: `TicketTools` trait additions.

**Interfaces:**
- Consumes: Task 1 lookups and Task 2 functions.
- Produces on `TicketTools`:
  - `fn is_planner_agent(&self, agent_id: &str) -> bool`
  - `fn plan_call(&self, agent_id: &str, tool: &str, args: &Value) -> Result<String, String>`
  - The project and ticket always come from `plan_by_agent`. Any `id` argument is ignored.
- Tool schemas:
  - `plan_ticket_get{}`: the ticket and its sub-tasks as text.
  - `plan_ticket_update{title?,description?,acceptance?}`
  - `plan_add_subtask{title,description?,acceptance?}`
- Results end with `(undo: event <id>)`.

- [ ] Failing tests:
  - hmux-hook `tools_for_plan_is_only_plan_tools`: names equal `["plan_ticket_get","plan_ticket_update","plan_add_subtask"]`.
  - runtime `planner_gets_plan_feature_and_reviewer_meta`: features `plan`; `disallowedTools` includes `Edit`.
  - `plan_call_ignores_other_ticket_ids`
  - `plan_call_from_non_planner_errors`
- [ ] `cargo test -p hmux-hook mcp && cargo test -p hmux-runtime plan` → FAIL.
- [ ] Implement. In `mcp_servers`, the planner check goes before the reviewer branch: `f.clear(); f.push("plan")`. In `session_meta`, a planner gets `reviewer_meta(setup, REVIEWER_READ_TOOLS…)` without the check command.
- [ ] PASS. Commit `feat(tickets): plan MCP tools for planners`.

### Task 4: Planner lifecycle, notes on Start, Tauri commands

**Files:**
- `crates/hmux-core/src/store.rs`: `AcpInfo.plan_of: Option<String>`, serde default and skip like `review_of`.
- `tickets/host.rs`: trait plus impl:
  - `create_planner_tab(&self, project: &str, name: &str, cwd: &Path, ticket_label: &str) -> anyhow::Result<String>`
  - `chat_lines(&self, agent_id: &str) -> Vec<(bool /*owner*/, String)>`, built from `AcpRuntime::blocks`.
- `tickets/plan.rs`: `ticket_plan_open`.
- `tickets/commands.rs`: `ticket_start` gathers the notes.
- `tickets/prompt.rs`: `DEFAULT_PLAN_PROMPT`, and a planning block in `DEFAULT_PROMPT`.
- `crates/hmux-runtime/src/api/tickets.rs` and `src-tauri/src/ticket_cmds.rs`: commands `ticket_plan_open`, `ticket_plan_undo`.
- Tests in `commands_tests.rs` (fake host already exists there).

**Interfaces — Produces:**
- `pub fn ticket_plan_open(eng: &TicketEngine, project: &str, id: u32) -> Result<String>`:
  - Returns the planner agent id.
  - Reuses a live planner (`host.tab_alive`).
  - Otherwise it does four things in order:
    1. Creates a tab named `Plan T-<n>`, with cwd = project root and `plan_of = "T-<n>"`.
    2. Records it with `set_plan_agent`.
    3. Starts its session so the `plan` feature applies (the reviewer's ordering note).
    4. Prompts it with `DEFAULT_PLAN_PROMPT` rendered with the ticket vars.
  - Errors when the ticket is not Backlog.
- `DEFAULT_PLAN_PROMPT` copy: the planner is planning `{{label}}` with the owner, read-only. In order, it should:
  - read the ticket (`plan_ticket_get`) and the code it touches;
  - reply with a two-line summary of what it understood;
  - ask only the questions that block starting;
  - edit the ticket with `plan_ticket_update` and `plan_add_subtask` as the owner agrees;
  - keep acceptance as a `- ` checklist;
  - never run commands that change anything.
- `DEFAULT_PROMPT` gains, after the notes block, `{{planning_block}}`:
  - `Planning chat with the owner (newest last):\n{{planning}}` when there are notes;
  - empty when there are none.
- `ticket_start` reads `plan_agent`. If there is a planner:
  - its `chat_lines` (capped per Global Constraints) go into `PromptVars.extra`;
  - `host.stop_agent(planner)` runs after the start succeeds;
  - the plan row is kept.

- [ ] Failing tests:
  - `plan_open_creates_once_and_reuses`
  - `plan_open_refused_outside_backlog`
  - `start_includes_planning_notes_capped`: 9000 chars in, ≤8000 out, the last line kept.
  - `start_stops_planner`
  - `start_without_planner_has_no_planning_block`
  - store test `plan_of_round_trips_and_is_skipped_when_none`
- [ ] `cargo test -p hmux-runtime && cargo test -p hmux-core store` → FAIL.
- [ ] Implement. Wire the Tauri commands and add them to the invoke handler list.
- [ ] `cargo test --workspace` → PASS. Commit `feat(tickets): open a planner per ticket; planning notes go to the agent`.

### Task 5: UI API, hide planners from the strip

**Files:**
- `ui/src/app/api.service.ts`:
  - `AgentDto.planOf?: string`
  - `ticketPlanOpen(ws: string, id: number): Promise<string>`
  - `ticketPlanUndo(ws: string, id: number, event: number): Promise<void>`
- `ui/src/app/mock-api.ts`.
- `ui/src/app/strip.ts:71` and `ui/src/app/acp-subagents.ts:14`: exclude `planOf`.
- Anywhere else that lists tabs: the palette (`palette-entries.ts`), the All-tabs menu (`shownTabs`) and the ⌘1–9 order.
- Notifications: `notifications.service.ts` drops banners for planner agents.
- Tests: `strip.spec.ts`, `acp-subagents.spec.ts`, `palette-entries.spec.ts`, `app.component.spec.ts`.

- [ ] Failing tests:
  - A workspace with a planner (`planOf: 'T-9'`):
    - the strip shows 2 tabs, not 3;
    - the palette entries contain no `Plan T-9`;
    - ⌘3 does not select it.
  - A needs-you event from a planner raises no banner.
- [ ] `cd ui && npx ng test --watch=false --include='src/app/{strip,acp-subagents,palette-entries,notifications.service,app.component}.spec.ts'` → FAIL.
- [ ] Implement.
- [ ] PASS. Commit `feat(ui): planners stay out of the tab strip`.

### Task 6: Plan panel in the quick look and ticket tab

**Files:**
- `ui/src/app/board/ticket-drawer.component.ts`: button, `planOpen` signal, aside, ⌘J.
- Create `ui/src/app/board/plan-panel.component.ts`: chat pane plus the changes strip.
- `ui/src/app/chat-pane.component.ts`: `readOnly = input(false)` hides `hmx-chat-footer`.
- `ui/src/app/board/ticket-nav.component.ts`: the hint copy.
- `ui/src/styles.css` if shared.
- Tests: `plan-panel.component.spec.ts`, `ticket-drawer.component.spec.ts`, `chat-pane.component.spec.ts`.

**Interfaces:**
- `hmx-plan-panel`:
  - inputs `workspaceId: string`, `ticket: TicketDto`, `agentId: string`, `events: TicketEventDto[]`;
  - no outputs.
- It renders `hmx-chat-pane [agent]` (AgentDto from `WorkspaceStore` by id), with `readOnly` when `ticket.state !== 'backlog'`.
- Above the composer is a `Changes from chat` list: one row per `plan_edit` / `plan_subtask` event without a later `plan_undone` for it, each with an `Undo` button that calls `ticketPlanUndo`. Errors show inline.

- [ ] Failing tests:
  - Drawer, Backlog ticket: a `Plan with AI` button exists. Clicking it calls `ticketPlanOpen('w1', id)` and renders `hmx-plan-panel`; the host gets `data-plan="open"`.
  - ⌘J toggles the panel (not while typing in a field).
  - Drawer, in-progress ticket with no planner: no button.
  - With a planner from an earlier plan (`planAgent` set in detail): the panel opens read-only.
  - Plan panel:
    - two `plan_edit` events, one undone → one row;
    - Undo calls `ticketPlanUndo('w1', 4, <id>)`;
    - a rejected undo shows its message.
  - Chat pane: `readOnly` → no `hmx-chat-footer`.
- [ ] `cd ui && npx ng test --watch=false --include='src/app/board/*.spec.ts' --include='src/app/chat-pane.component.spec.ts'` → FAIL.
- [ ] Implement.
  - With the panel open, the modal width becomes `min(1200px, 100% - 48px)`.
  - The rail moves under the title as a one-line meta row, so the ticket column is 600px and the panel takes the rest.
  - Panel styling: `border-left: 1px solid var(--hairline)`, `background: var(--sidebar-bg)`.
  - In page layout the panel is a right column at 480px.
  - `TicketDetailDto` needs the planner id. Add `planAgent: string | null` to the Rust `ticket_detail` DTO here, with its Rust test, in this task.
- [ ] `npm test -- --watch=false` and `cargo test --workspace` → PASS. Commit `feat(board): plan with AI panel`.

### Task 7: New ticket form in the quick look layout, with Plan with AI

**Files:** `ui/src/app/board/ticket-draft.component.ts` (expanded template + styles), `ui/src/app/board/board.component.ts` (handle `planWithAi`), tests `ui/src/app/board/board.component.spec.ts`, `ui/src/app/board/ticket-draft.component.spec.ts` (create if missing).

**Interfaces:**
- Consumes: Task 5 `ticketPlanOpen`; the quick look modal from the merged quick-look plan.
- Produces: `TicketDraftComponent.planWithAi = output<void>()`. The inline (collapsed) card is unchanged.

Layout (expanded only):
- A centred dialog using the drawer's modal box: same tokens, radius 14, `min(1000px, 100% - 48px)` wide.
- Header `New ticket · Backlog` with a close button.
- Left column: title (22px, hairline under it), Description textarea, Acceptance textarea.
- Right rail (260px, `border-left: 1px solid var(--hairline)`):
  - Type as a two-button segmented control (Task / Epic, `aria-pressed`) in place of the checkbox, with the hint `Epic: split into sub-tasks, run by a lead.`;
  - Screenshots;
  - at the bottom, the blurb and a `✻ Plan with AI` button (disabled without a title).
- Footer: key hints left; Cancel, Save draft, Create right (Create stays primary).

- [ ] Failing tests:
  - Draft spec, expanded:
    - `.rail` contains Type buttons `['Task','Epic']`; clicking Epic sets `aria-pressed="true"` and `epic()`;
    - a `Plan with AI` button exists, disabled while the title is empty;
    - clicking it emits `planWithAi`;
    - Meta+J in the title field emits `planWithAi`;
    - the footer hint text equals the Global Constraints copy.
  - Board spec: draft with title `Multi-select` → click `Plan with AI`:
    - `ticketCreate` is called with `draft=true`;
    - `ticketPlanOpen('w1', 9)` is called with the created id;
    - the draft form closes and the quick look opens on T-9 with the plan panel open (`hmx-ticket-drawer[data-plan="open"]`);
    - a create error keeps the draft and opens nothing.
- [ ] `cd ui && npx ng test --watch=false --include='src/app/board/*.spec.ts'` → FAIL.
- [ ] Implement.
  - The board's handler runs `createTicket(draft=true)` (reusing the Save draft path, which clears the saved draft), then `svc.select(ws, id)`, and asks the drawer to open its plan panel.
  - The drawer gets `openPlan = input(false)`, applied once on init.
  - Keep the existing Esc behaviour: full-screen collapses to the inline card.
- [ ] `npm test -- --watch=false` → PASS. Commit `feat(board): new ticket form in the quick look layout, with plan with AI`.

### Task 8: Check in the real app

- [ ] Ask the owner before launching anything (memory: e2e scripts quit the running hmux).
- [ ] With OK, check on the QA build (also: New ticket → Plan with AI saves a draft and opens the chat beside it):
  - Plan with AI on a Backlog ticket: the chat answers, and an edit appears and undoes.
  - Start: the agent's first prompt shows the planning notes, and the chat goes read-only.
  - The planner never shows in the strip.
  - Quit and relaunch: the chat comes back.
- [ ] Full suite once before any push: `cargo test --workspace`, then `cd ui && npm test -- --watch=false`.
