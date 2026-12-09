# Plan-first Tickets Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** ⌘K → New ticket starts as a chat that follows the brainstorming flow, produces a design and a step plan the owner approves, and Approve starts a fresh agent that builds only that plan; the reviewer checks the work against it.

**Architecture:** The existing planner (`tickets/plan.rs`, `plan` MCP feature, `ticket_plans` table, hidden `plan_of` tab) gains a design and a step plan stored on the ticket, two save tools with a file-path grounding check, and an approve command that distributes steps to sub-tasks and starts the ticket. Ticket agents get `ticket_step_done` and `ticket_plan_change` (a plan change is an ask that carries a proposed edit). Prompts are copied from superpowers into `tickets/prompts/*.md` and built in with `include_str!`. The UI gets a chat-first planning dialog in ⌘K and a shared step-list component used there and in the ticket quick look.

**Tech Stack:** Rust (`crates/hmux-runtime`, `crates/hmux-hook`, `src-tauri`), SQLite migrations in `tickets/db.rs`, Angular 22 + Vitest (`ui/`).

**Spec:** `docs/superpowers/specs/2026-12-09-plan-first-tickets-design.md`. Mock (approved, build as drawn): `docs/design/plan-first-ticket-mock.html`. Builds on `docs/superpowers/plans/2026-12-09-plan-with-ai.md` (merged).

## Global Constraints

- UI: read `docs/design/DESIGN.md`; tokens only (theme lint in `npm test`); accent only for focus/drop; reuse `.hmx-cmd*`, `.hmx-pill`, `.hmx-pop`, `.hmx-tag`, `.mono`; shared CSS in `ui/src/styles.css`; component CSS ≤ 7 kB. Quick-look scale: dialog radius 20, boxes/inputs 12, buttons 10, chips 14; body 14.5px, labels 13px, smallest 12px; buttons 38px, header 56px, hint row 44px.
- Render the UI and compare it with the mock before calling a UI task done. Never open/launch/quit the running hmux app; use the mock API (`ui/src/app/mock-api.ts`) in the dev server or a headless screenshot.
- Rust: `cargo fmt --all` before each commit; no new crates.
- Planner stays read-only (`REVIEWER_DISALLOWED_TOOLS`), boxed to its own ticket; planner tools only act while the ticket is Backlog (existing error text: `T-<n> is <state>; planning edits stop once a ticket leaves Backlog`).
- No runtime dependency on the superpowers plugin. Copied text lives in `crates/hmux-runtime/src/tickets/prompts/` with `LICENSE-superpowers` (the MIT text, `Copyright (c) 2025 Jesse Vincent`) beside it.
- Planner model default: `claude-opus-5-5`; `planner_effort` default `None`.
- Event kinds, exactly: `plan_design` payload `{"before":<string>,"after":<string>}`; `plan_steps` payload `{"before":[…],"after":[…]}`; `plan_approved` payload `{"steps":<n>}`; `step_done` payload `{"n":<u32>,"note":<string>}`; `plan_change` payload `{"n":<u32>,"reason":<string>,"before":<step>,"after":<step>}`; `plan_change_approved` payload `{"n":<u32>}`.
- Error copy, exactly:
  - grounding: `step <n>: <path> does not exist in the project; read the code and use a real path, or mark it new`
  - path escape: `step <n>: <path> is outside the project`
  - approve without a plan: `<label> has no plan steps yet`
  - approve without a design: `<label> has no design yet`
  - step out of range: `no step <n>; the plan has <count> steps`
  - plan change while one is open: `You already have a question open.` (existing)
- UI copy, exactly (from the mock):
  - capture placeholder `What are you thinking? Claude reads the code, talks it through with you, and writes the plan.`
  - rows `Plan it with Claude` (↵), `Write it myself` (⌘E)
  - hints `↵ plan with Claude · ⇧↵ new line · Esc close`
  - dialog header `Planning T-<n>`; stages `Talk › Design › Plan › Approve`
  - side sections `Design`, `Design ✓ agreed`, `Plan · <n> steps`
  - footer before steps `Approve unlocks once there's a plan`; with steps `Starts T-<n> with a fresh agent that follows these steps only`; button `Approve ⌘↵`
  - composer placeholders `Reply…` (stages Talk/Design), `Ask for a change…` (stage Plan)
  - building: progress `<done> / <total> steps`; change card title `Plan change for step <n>`; buttons `Reply`, `Approve change`.

## Data shapes (shared by all tasks)

Rust, in `crates/hmux-runtime/src/tickets/mod.rs` (serde `camelCase` like `Ticket`):

```rust
pub enum StepStatus { Todo, Done, Changed }          // serde "todo" | "done" | "changed"
pub struct PlanStep {
    pub n: u32,                 // 1-based, numbered across the whole plan
    pub title: String,
    pub files: Vec<String>,     // project-relative
    pub new_files: Vec<String>, // subset of `files` that the step creates
    pub change: String,
    pub check: String,
    pub sub: Option<u32>,       // sub-task id this step belongs to (epics)
    pub status: StepStatus,
    pub note: String,           // agent's note on done / change
}
```

New `Ticket` fields: `design: String`, `plan: Vec<PlanStep>`, `plan_approved_ms: Option<u64>`, `plan_change: Option<PlanChange>` where `PlanChange { n: u32, reason: String, after: PlanStep }`, and computed `plan_stage: &'static str` ∈ `"talk" | "design" | "plan" | "approved"` (on the DTO only).

TypeScript mirrors in `ui/src/app/api.service.ts`: `PlanStepDto`, and `TicketDto` gains `design`, `plan`, `planApprovedMs`, `planChange`, `planStage`.

## Review Focus

1. **Paths that escape the project.** A plan step with `../x`, `/etc/passwd` or a symlink out of the project is refused with the path-escape error, never "exists". (Task 2 test `save_steps_refuses_escaping_paths`.)
2. **Approve while the planner is mid-turn.** Approve stops the planner like Start does today; a planner save that lands after Approve is refused with the Backlog error and the approved plan is unchanged. (Task 4 test `save_after_approve_is_refused`.)
3. **Epic whose steps reference a sub-task that was undone.** Approve refuses with `step <n>: sub-task T-<id> no longer exists` instead of starting a broken epic. (Task 4 test `approve_refuses_step_for_missing_subtask`.)
4. **Closing ⌘K mid-plan and reopening.** The draft remembers the planning ticket id; ⌘K → New ticket reopens that ticket's chat, not a blank question, until it is approved or discarded. (Task 9 spec `reopens_open_planning_ticket`.)
5. **Agent reports the same step twice or out of order.** `ticket_step_done` is idempotent for a done step and accepts any order; progress counts done steps, not the highest n. (Task 5 test `step_done_twice_is_idempotent`.)

---

### Task 1: Ticket design and plan columns

**Files:** Modify `crates/hmux-runtime/src/tickets/mod.rs` (types above), `crates/hmux-runtime/src/tickets/db.rs` (MIGRATIONS, `TICKET_COLS`, row mapping, setters). Tests in `db.rs` `mod tests`.

**Interfaces — Produces on `Db`:**
- `set_design(&self, project: &str, id: u32, design: &str) -> Result<()>`
- `set_plan(&self, project: &str, id: u32, plan: &[PlanStep]) -> Result<()>`
- `set_plan_change(&self, project: &str, id: u32, change: Option<&PlanChange>) -> Result<()>`
- `Ticket.plan_approved_ms` is written through the existing `transition`.
- `fn plan_stage(t: &Ticket, planner_edited: bool) -> &'static str` in `mod.rs`: `approved` if `plan_approved_ms`; else `plan` if design or plan non-empty; else `design` if `planner_edited`; else `talk`.

- [ ] Failing tests: `design_and_plan_round_trip` (set both, re-read equal, step order kept); `plan_change_round_trips_and_clears`; `old_rows_read_empty_plan` (a row written before the migration reads `design == ""`, `plan == []`, `plan_approved_ms == None`); `plan_stage_order` (the four cases).
- [ ] `cargo test -p hmux-runtime tickets::db` → FAIL.
- [ ] Implement. One migration: `ALTER TABLE tickets ADD COLUMN design TEXT NOT NULL DEFAULT ''`, `plan TEXT NOT NULL DEFAULT '[]'` (JSON), `plan_approved_ms INTEGER`, `plan_change TEXT` (JSON or NULL).
- [ ] Same command → PASS. Commit `feat(tickets): design and plan on tickets`.

### Task 2: Planner saves design and steps, with grounding and undo

**Files:** Modify `crates/hmux-runtime/src/tickets/plan.rs`; tests in `crates/hmux-runtime/src/tickets/commands_tests.rs` (beside the existing `plan_*` tests).

**Interfaces:**
- Consumes: Task 1 setters; `eng.host().project_dir(project)`.
- Produces:
  - `pub struct StepInput { title: String, files: Vec<String>, new_files: Vec<String>, change: String, check: String, sub: Option<u32> }` (serde from the tool args).
  - `pub fn plan_save_design(eng: &TicketEngine, project: &str, id: u32, markdown: String) -> Result<i64>` → `plan_design` event id.
  - `pub fn plan_save_steps(eng: &TicketEngine, project: &str, id: u32, steps: Vec<StepInput>) -> Result<i64>` → `plan_steps` event id. Numbers steps 1..N, status `Todo`, replaces the whole plan.
  - `ticket_plan_undo` handles `plan_design` and `plan_steps` (restore `before` only if the current value equals `after`, else the existing `T-<n> changed since; undo it by hand`).
- Grounding: each path is joined to `project_dir`, canonicalised, and must stay under the canonical project dir (path-escape error otherwise). Paths in `new_files` must not escape but need not exist; their parent dir must exist. Every other path must exist (grounding error). `sub`, when set, must be a child of `id`.

- [ ] Failing tests: `save_design_records_before_after`; `save_steps_numbers_from_one`; `save_steps_refuses_missing_file` (exact grounding error); `save_steps_allows_new_file_in_existing_dir`; `save_steps_refuses_escaping_paths` (`../x` and an absolute path, exact path-escape error); `save_steps_refuses_foreign_sub`; `undo_steps_restores_previous_plan`; `save_refused_outside_backlog`.
- [ ] `cargo test -p hmux-runtime plan_` → FAIL.
- [ ] Implement. The fake host's `project_dir` points at a temp dir the tests populate.
- [ ] Same command → PASS. Commit `feat(tickets): planner saves design and grounded steps`.

### Task 3: Planner tools and the planner model setting

**Files:**
- `crates/hmux-hook/src/mcp.rs`: add two schemas to `plan_tools()`.
- `crates/hmux-runtime/src/tickets/tools.rs`: `plan_call` dispatch; `plan_ticket_get` output gains the design and numbered steps.
- `crates/hmux-runtime/src/tickets/config.rs`: `planner_model: Option<String>` (default `Some("claude-opus-5-5")`), `planner_effort: Option<String>` (default `None`), load/save like `reviewer_model`.
- `crates/hmux-runtime/src/tickets/host.rs` + `src-tauri` host impl: `create_planner_tab` takes `StartPicks { model: cfg.planner_model, effort: cfg.planner_effort, mode: None }`.
- `ui/src/app/board/board-settings.component.ts`: Planner model and effort pickers beside the reviewer's, same component and copy pattern (`Planner model`, `Planner effort`).

**Interfaces — tool schemas:**
- `plan_save_design{markdown}`: "Save the agreed design to the ticket (replaces it). Call only after the owner agreed it in chat. The owner can undo it."
- `plan_save_steps{steps:[{title, files, new_files?, change, check, sub?}]}`: "Save the whole implementation plan (replaces it). Every path must be one you read, relative to the project; list files the step creates in new_files. sub is the id of a sub-task you added with plan_add_subtask."
- Results end with `(undo: event <id>)`; errors return the Task 2 copy unchanged so the planner can fix and retry.

- [ ] Failing tests: hmux-hook `tools_for_plan_lists_save_tools` (names equal `["plan_ticket_get","plan_ticket_update","plan_add_subtask","plan_save_design","plan_save_steps"]`); runtime `plan_call_save_steps_ignores_other_ids`; `planner_tab_uses_planner_model` (fake host records picks: model `claude-opus-5-5`); config `planner_model_defaults_to_opus`; UI `board-settings` spec `saves_planner_model`.
- [ ] `cargo test -p hmux-hook mcp && cargo test -p hmux-runtime plan && (cd ui && npx vitest run src/app/board/board-settings.component.spec.ts)` → FAIL.
- [ ] Implement.
- [ ] Same command → PASS. Commit `feat(tickets): planner save tools and planner model setting`.

### Task 4: Approve the plan

**Files:** `crates/hmux-runtime/src/tickets/plan.rs` (`ticket_plan_approve`), `crates/hmux-runtime/src/api/tickets.rs` + `api/mod.rs`, `src-tauri/src/ticket_cmds.rs` + `lib.rs` registration, `ui/src/app/api.service.ts` + `mock-api.ts` (`ticketPlanApprove(workspaceId, id): Promise<void>`). Tests in `commands_tests.rs` and `api/tests.rs`.

**Interfaces — Produces:** `pub fn ticket_plan_approve(eng: &TicketEngine, project: &str, id: u32) -> Result<StartOutcome>`:
1. Require Backlog, a non-empty design and plan (exact errors).
2. Every `step.sub` must still be a child (`step <n>: sub-task T-<id> no longer exists`).
3. In one transition: set `plan_approved_ms`; write `plan_approved`. For an epic, copy each sub-task's steps (keeping their global `n`) onto that sub-task with `plan_approved_ms` set; steps with `sub == None` stay on the epic.
4. Stop the planner, then call the existing `ticket_start` and return its outcome.

- [ ] Failing tests: `approve_needs_design_and_steps` (both errors); `approve_starts_ticket` (state In Progress, `plan_approved` event); `approve_epic_copies_steps_to_subtasks`; `approve_refuses_step_for_missing_subtask`; `save_after_approve_is_refused`; api `ticket_plan_approve_round_trip`.
- [ ] `cargo test -p hmux-runtime approve_ && cargo test -p hmux-runtime api::tests::ticket_plan_approve` → FAIL.
- [ ] Implement.
- [ ] Same command → PASS. Commit `feat(tickets): approve a plan and start the ticket`.

### Task 5: Agents follow the plan: step done and plan change

**Files:** `crates/hmux-hook/src/mcp.rs` (`ticket_tools()`), `crates/hmux-runtime/src/tickets/tools.rs` (`tool()` dispatch, `tool_step_done`, `tool_plan_change`), `crates/hmux-runtime/src/tickets/commands.rs` (`ticket_plan_change_approve`), api + tauri + `api.service.ts`/`mock-api.ts` (`ticketPlanChangeApprove(workspaceId, id): Promise<void>`). Tests in `tickets/tests/tools_tests.rs` and `commands_tests.rs`.

**Interfaces:**
- Tools (listed only when the ticket has `plan_approved_ms`; otherwise calls return `This ticket has no approved plan.`):
  - `ticket_step_done{n, note}`: marks step n `Done` with the note, writes `step_done`, sets progress to `step <done>/<total>: <title>`.
  - `ticket_plan_change{n, reason, title?, files?, new_files?, change?, check?}`: grounding-checks the proposed step (Task 2 rules, against the worktree), stores `plan_change`, writes `plan_change`, then blocks exactly like `ticket_ask` with question `Plan change for step <n>: <reason>` and waits.
- `pub fn ticket_plan_change_approve(eng, project, id) -> Result<()>`: replaces step n with `after` (status `Changed`), clears `plan_change`, writes `plan_change_approved`, then answers the ask with `Plan change approved: step <n> is now "<title>". Carry on from step <n>.` via the existing `eng.answer`.
- **Reply** is the existing `ticket_answer`; it also clears `plan_change` (the step is unchanged).

- [ ] Failing tests: `step_done_marks_and_reports_progress`; `step_done_twice_is_idempotent`; `step_done_out_of_range` (exact error); `plan_change_blocks_with_question`; `plan_change_approve_edits_step_and_answers`; `answer_clears_plan_change_without_editing`; `plan_tools_hidden_without_approved_plan` (hmux-hook `tools_for` with and without a `plan` flag in features — add feature flag `planned` to the ticket agent's MCP features when `plan_approved_ms` is set).
- [ ] `cargo test -p hmux-hook mcp && cargo test -p hmux-runtime step_done plan_change` → FAIL.
- [ ] Implement.
- [ ] Same command → PASS. Commit `feat(tickets): agents report plan steps and ask for plan changes`.

### Task 6: Prompts copied from superpowers

**Files:**
- Create `crates/hmux-runtime/src/tickets/prompts/plan_chat.md`, `prompts/execute_plan.md`, `prompts/review_plan.md`, `prompts/LICENSE-superpowers`.
- Modify `crates/hmux-runtime/src/tickets/prompt.rs`: `DEFAULT_PLAN_PROMPT = include_str!("prompts/plan_chat.md")`; new placeholders `{{plan_block}}` (ticket and reviewer prompts) and `{{design}}`.
- Modify `crates/hmux-runtime/src/tickets/effects.rs`: when the ticket has `plan_approved_ms`, render `plan_block` from `execute_plan.md` + numbered steps (and the design) and **drop** `planning_block` (the plan is the contract, not the chat); the reviewer's prompt gets `review_plan.md` + steps + step notes.

**Content (adapted from `~/.claude/plugins/cache/claude-plugins-official/superpowers/7.0.2/skills/`):**
- `plan_chat.md` ← `brainstorming/SKILL.md` + `writing-plans/SKILL.md`. Keep: look before asking; one question at a time; open questions until the why is known; play back 200–300 words; lay out 2–3 approaches with a pick in their own message; size the work; design covers intent, goals, non-goals, anti-goals, constraints, approaches, decisions. Replace: "write `docs/superpowers/specs/…` and commit" → `plan_save_design` after the owner agrees; writing-plans → steps saved with `plan_save_steps` (each step one checkable action with files, change, check; only paths you read). Drop: visual companion, builder-check subagent, worktrees, execution handoff, skill invocation. First message: call `plan_ticket_get`, read the code, then `plan_ticket_update` the title within the first reply. End: "When the steps are saved, tell the owner to read the plan card and press Approve."
- `execute_plan.md` ← `executing-plans/SKILL.md`. Keep: follow steps in order exactly; nothing outside the plan; stop when blocked instead of guessing; verify each step's check. Replace: checkbox tracking → `ticket_step_done{n, note}` after each step's check passes; "ask your human partner" → `ticket_plan_change` with the proposed step; follow-up work → `ticket_create`. Drop: worktree setup, subagent dispatch, finishing-a-branch.
- `review_plan.md`: "Check the diff against the approved plan, step by step: send back any step not done or done differently from its approved text, and any change no step covers. Work that is needed but not in the plan goes to `review_raise_ticket`."

- [ ] Failing tests in `prompt.rs`: `plan_prompt_is_built_in` (non-empty, contains `plan_save_steps` and `plan_save_design`, no `docs/superpowers`); `ticket_prompt_has_plan_block_when_approved` (renders numbered steps, no `Planning chat with the owner`); `ticket_prompt_without_plan_is_unchanged`; `reviewer_prompt_has_plan_steps`; `license_file_present` (`include_str!` of the license contains `Jesse Vincent`).
- [ ] `cargo test -p hmux-runtime prompt` → FAIL.
- [ ] Write the prompts and wire them.
- [ ] Same command → PASS. Commit `feat(tickets): built-in planning and plan-following prompts (from superpowers, MIT)`.

### Task 7: Ticket DTO and plan stage in the UI types

**Files:** `crates/hmux-runtime/src/dto.rs` / `api/tickets.rs` (add `planStage`, computed with `plan_stage(t, has plan_edit event)`), `ui/src/app/api.service.ts` (`PlanStepDto`, `PlanChangeDto`, `TicketDto` fields from "Data shapes"), `ui/src/app/mock-api.ts` (a mock ticket in each stage, including one In Progress with 2/3 steps done and an open plan change, for the dev server and screenshots).

- [ ] Failing tests: runtime api `ticket_dto_carries_plan_stage` (talk → design after a `plan_edit` → plan after save → approved); UI `mock-api` spec `mock_has_plan_stages`.
- [ ] Run `cargo test -p hmux-runtime api::tests::ticket_dto && (cd ui && npx vitest run src/app/mock-api)` → FAIL.
- [ ] Implement.
- [ ] Same → PASS. Commit `feat(tickets): plan stage on the ticket DTO`.

### Task 8: Plan steps component (cards in frames 3 and 4)

**Files:** Create `ui/src/app/board/plan-steps.component.ts` (+ `.spec.ts`); shared step/stage/change-card CSS in `ui/src/styles.css` under `.hmx-plan-*`.

**Interfaces — Produces:** `<hmx-plan-steps [steps]="PlanStepDto[]" [subtasks]="TicketDto[]" [change]="PlanChangeDto|null" [mode]="'review'|'building'" (approveChange) (reply)>`.
- `review`: numbered steps grouped under `T-<id> · <title>` sub headings when `sub` is set; file chips in mono, `· new` suffix for `newFiles`; the check line under each step. Click on a step emits nothing in v1 (edits go through chat).
- `building`: `<done> / <total> steps` with a bar; done steps struck through with ✓ in `--st-done`; the first not-done step on `--row-active`; the change card (needs-you tint, old files struck, new files, `Reply` / `Approve change`) when `change` is set.

- [ ] Failing specs: `groups_steps_by_subtask`; `marks_new_files`; `building_counts_done_steps`; `shows_change_card_and_emits_approve`.
- [ ] `cd ui && npx vitest run src/app/board/plan-steps.component.spec.ts` → FAIL.
- [ ] Implement as drawn in mock frames 3 (right column) and 4.
- [ ] Same → PASS; `npm test` (theme lint) passes; screenshot against the mock. Commit `feat(board): plan steps component`.

### Task 9: ⌘K New ticket is a chat first

**Files:** Create `ui/src/app/board/plan-dialog.component.ts` (+ spec) for frames 1–3; modify `ui/src/app/app.component.html` / `app.component.ts` (palette capture renders `hmx-plan-dialog`; `Write it myself` swaps in today's `hmx-ticket-draft`), `ui/src/app/board/board.service.ts` (draft gains `planTicket: number | null` and `mode: 'plan' | 'manual'`, persisted like the rest of the draft).

**Behaviour:**
- Frame 1: one textarea (placeholder from Global Constraints), rows `Plan it with Claude ↵` / `Write it myself ⌘E`, hint row. Last mode is remembered; `manual` opens the existing capture directly.
- ↵ on `Plan it with Claude`: `ticketCreate(ws, title, thought, '', screenshots, false, 'task')` with `title` = first line of the thought, cut at 60 chars on a word boundary; then `ticketPlanOpen`; store `planTicket`; the dialog grows to `.cmd.wide` (1100×600) with `hmx-chat-pane` on the planner agent in the left column (reuse what `plan-panel.component.ts` uses) and the side card on the right.
- Side card: `T-<n> · Backlog · <kind>` mono line, title, `Design` (pending bars until set, then text and `✓ agreed`), `Plan · <n> steps` via `hmx-plan-steps mode="review"`; footer copy by stage; `Approve ⌘↵` primary, disabled until steps exist; calls `ticketPlanApprove`, then closes ⌘K and selects the ticket on the board.
- Header: `✻ Planning T-<n>` and the stage strip from `planStage` (current stage on `--hover-strong`, past stages `--text-2`).
- Esc closes and keeps `planTicket`; reopening New ticket returns to that chat. Approve or deleting the ticket clears it.

- [ ] Failing specs: `enter_creates_ticket_and_opens_planner` (title cut rule); `write_it_myself_shows_manual_form`; `remembers_last_mode`; `approve_disabled_until_steps`; `approve_calls_api_and_closes`; `reopens_open_planning_ticket`; `stage_strip_follows_plan_stage`.
- [ ] `cd ui && npx vitest run src/app/board/plan-dialog.component.spec.ts src/app/app.component.spec.ts` → FAIL.
- [ ] Implement as drawn in mock frames 1–3.
- [ ] Same → PASS; `npm test`; screenshot each frame against the mock. Commit `feat(palette): New ticket starts as a planning chat`.

### Task 10: Quick look shows the plan; old "Plan with AI" uses the new flow

**Files:** `ui/src/app/board/ticket-drawer.component.ts` (+ spec), `ui/src/app/board/plan-panel.component.ts` (+ spec), `ui/src/app/board/ticket-draft.component.ts` (manual capture's `Plan with AI first` action opens `hmx-plan-dialog` on the created ticket instead of the board side panel).

- Backlog ticket with a planner: the side panel shows the same side card as Task 9 (design, steps, Approve).
- Approved ticket (any state after Backlog): a `Plan` section with `hmx-plan-steps mode="building"`; when `planChange` is set, the ticket shows needs-you and the change card; `Approve change` → `ticketPlanChangeApprove`, `Reply` → focuses the existing answer field.
- Board card: `step <done>/<total>` in the progress line (already set by `ticket_step_done`; no extra UI).

- [ ] Failing specs: `drawer_shows_building_steps`; `drawer_change_card_approves`; `backlog_drawer_shows_approve`; `manual_plan_action_opens_plan_dialog`.
- [ ] `cd ui && npx vitest run src/app/board` → FAIL.
- [ ] Implement as drawn in mock frame 4.
- [ ] Same → PASS; `npm test`; screenshot. Commit `feat(board): approved plans and plan changes in the quick look`.

### Task 11: Full suite

- [ ] `cargo fmt --all --check && cargo test --workspace && (cd ui && npm test)` → all pass.
- [ ] Manual checks the owner runs in the real app (do not launch it yourself), written into `docs/qa/QA.md` as "not run": ⌘K plan a small change end to end; plan an epic with two sub-tasks; trigger a plan change by approving a plan with a deliberately wrong file in a `new_files` dir; restart hmux mid-plan and reopen ⌘K.
- [ ] Commit `docs(qa): plan-first tickets checks`.
