# Epics, Sub-tasks and the Lead Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A board ticket can be an epic whose sub-tasks run in their own worktrees off the epic's branch, merge back into it under the epic's lead agent, and reach base as one reviewed merge.

**Architecture:** Two new ticket columns (`kind`, `parent_id`) and one run column (`conflict_attempts`). A sub-task's run snapshot sets `base_branch` to the epic's branch, so the existing start, catch-up detection, review and merge code target the epic branch unchanged; the machine adds a "ready to merge" stop for sub-tasks and a conflict hand-off to the lead. The lead is the epic's own ticket tab, given new `epic_*` MCP tools; the engine still owns every column move, check and merge.

**Tech Stack:** Rust (`crates/hmux-runtime/src/tickets`, rusqlite), MCP schemas in `crates/hmux-hook/src/mcp.rs`, Angular standalone components + vitest (`ui/src/app/board`).

**Spec:** `docs/superpowers/specs/2026-12-08-epic-pipeline-design.md` (Part 1 of "Build order" only).

## Global Constraints

- Part 1 only: planning is fixed to `me` (owner writes sub-tasks). No `plan_mode`, `qa_mode`, `epic_plan`, plan-doc import or QA in this plan.
- One level: a ticket with a `parent_id` cannot have children; only `kind = epic` tickets can be parents.
- Existing flat tickets (`kind = task`, no parent) behave exactly as today. Existing databases migrate in place (new columns default `'task'` / NULL / 0).
- New config keys and defaults: `epic_max_concurrent` = 1, `epic_max_conflict_attempts` = 3, `epic_questions_to` = `lead` (enum `lead` | `owner`), plus templates `epic_prompt`, `epic_ready_prompt`, `epic_conflict_prompt`, `epic_question_prompt`.
- The lead does not count against `max_concurrent`; sub-tasks do. `epic_max_concurrent` caps epics in In Progress, Blocked or Review.
- Sub-tasks never merge into base; their merge target is the epic branch. Only the epic merges to base, through the existing `merge_run`.
- Sub-task review follows the existing `reviewer_enabled` (per-epic `review_mode` comes with part 2). With the reviewer on or off, a passed/approved sub-task stops at "ready to merge"; `reviewer_auto_merge` never merges a sub-task.
- The engine decides states; `epic_*` tools only feed machine inputs. A lead's claim never moves a card.
- Tool arguments are ticket text and are never logged; log ids only.
- Every machine transition has a test in `machine.rs`'s tests; engine flows get a test in `tests/engine_tests.rs` with `tests/fake_host.rs`; tools in `tests/tools_tests.rs`.
- UI: read `docs/design/DESIGN.md` first; theme tokens only, accent never at rest, reuse `.hmx-tag`, `.hmx-pill`, `.mono`.
- Launching the app can quit a running prod hmux: ask the owner before `npm run dev`, `dev:app`, `qa:app` or any e2e script.
- Run the full suite (`npm test` at repo root) once at the end, before pushing.
- Planner calls that narrow the spec (intentional): sub-task branches use their real id (`hmux/t-93-…`); `T-90.1` is display only. No `epic_escalate`: the lead escalates with its existing `ticket_ask`. Siblings behind the epic branch get the engine's existing rebase message; the lead adds context with `epic_tell`. Epic states are sub-statuses of existing columns, so `columns` config is untouched.

## Review Focus

- **Merging a sub-task into the epic branch while the lead has uncommitted edits in the epic worktree** → nothing is lost or committed for the lead; the lead is told to commit and the sub-task stays ready. (Task 4 `subtask_merge_with_dirty_epic_worktree_keeps_lead_edits`.)
- **Two sub-tasks merged back to back** → serialized by the repo lock; the second either merges cleanly or hands a conflict to the lead; siblings, not top-level tickets, get flagged behind. (Task 4 `sibling_flagged_behind_epic_not_top_level_tickets`.)
- **Reset or delete the epic while sub-tasks run** → every sub-task tab stopped, every worktree and branch removed, no orphan. (Task 6 `reset_epic_resets_running_subtasks`.)
- **App restart while a sub-task is waiting on the lead to resolve a conflict** → still shows the conflict and the lead is told again, never stuck silently. (Task 6 `reconcile_reprompts_lead_for_open_conflict`.)
- **Old database and flat tickets** → migrate in place; scheduler counts and starts flat tickets exactly as before. (Task 1 `old_db_migrates_kind_task`, Task 2 `flat_tickets_schedule_unchanged_with_epic_open`.)

---

### Task 1: Data and config

**Files:**
- Modify: `crates/hmux-runtime/src/tickets/mod.rs` (`Ticket`, `NewTicket`, `Run`, new `TicketKind`)
- Modify: `crates/hmux-runtime/src/tickets/db.rs` (new last `MIGRATIONS` entry; row mapping; `children`)
- Modify: `crates/hmux-runtime/src/tickets/config.rs` (keys above, `EpicQuestionsTo`)
- Modify: `crates/hmux-runtime/src/tickets/prompt.rs` (default texts for the four templates)
- Modify: `crates/hmux-runtime/src/tickets/engine.rs` (`create` validation)
- Test: `db.rs` tests, `tests/engine_tests.rs`

**Interfaces:**
- Produces:
  - `pub enum TicketKind { Task, Epic }` (serde `snake_case`, `as_str`/`parse` like `TicketState`).
  - `Ticket.kind: TicketKind`, `Ticket.parent_id: Option<u32>` (both `#[serde(default)]`, default `Task`/`None`); same two fields on `NewTicket`.
  - `Run.conflict_attempts: u32` (`#[serde(default)]`).
  - `Db::children(&self, project: &str, parent: u32) -> Result<Vec<Ticket>>` ordered by `id`.
  - `BoardConfig.epic_max_concurrent: u32`, `epic_max_conflict_attempts: u32`, `epic_questions_to: EpicQuestionsTo`, `epic_prompt`, `epic_ready_prompt`, `epic_conflict_prompt`, `epic_question_prompt: String`.
  - `RunDelta.conflict_attempts: Option<u32>`.
  - `TicketEngine::create` rejects: `parent_id` naming a missing ticket, a non-epic, a ticket that itself has a parent, or a Done epic; `kind = Epic` with a `parent_id`. Error text: `"sub-tasks need an open epic as parent"`.

- [ ] **Step 1: Write failing tests**
  - `db.rs`: `old_db_migrates_kind_task` — open a db at the previous schema version with one ticket, migrate, assert `kind == Task`, `parent_id == None`, run `conflict_attempts == 0`.
  - `db.rs`: `children_lists_by_parent_in_id_order`.
  - `engine_tests.rs`: `subtask_needs_open_epic_parent` — creating with parent = a task → `Err` containing `"open epic"`; parent = sub-task → `Err`; epic with parent → `Err`; parent = open epic → `Ok`.
  - `config.rs`: `epic_defaults` — `epic_max_concurrent == 1`, `epic_max_conflict_attempts == 3`, `epic_questions_to == Lead`, templates non-empty.
- [ ] **Step 2: Run** `cargo test -p hmux-runtime tickets::` — new tests FAIL (missing fields).
- [ ] **Step 3: Implement.** Migration SQL:
  ```sql
  ALTER TABLE tickets ADD COLUMN kind TEXT NOT NULL DEFAULT 'task';
  ALTER TABLE tickets ADD COLUMN parent_id INTEGER;
  ALTER TABLE ticket_runs ADD COLUMN conflict_attempts INTEGER NOT NULL DEFAULT 0;
  ```
  Default `epic_prompt` tells the lead: it leads epic `{{title}}`; sub-tasks are worked by other agents in their own worktrees; it is woken when a sub-task is ready to merge, hits a merge conflict, or asks a question; it merges ready sub-tasks with `epic_merge` in the order it judges safest; resolves conflicts in this worktree, commits, then calls `epic_merge_resolved`; answers questions with `epic_answer` or escalates with `ticket_ask`; never edits sub-task worktrees; once every sub-task is merged, the board runs checks on this branch and fixes go here. Vars `{{title}}`, `{{description}}`, `{{acceptance}}`, `{{branch}}`, `{{base_branch}}`, `{{subtasks}}` (one `T-n title` per line). `epic_ready_prompt`: `"{{subtask}} passed review and is ready to merge into {{branch}}. Call epic_merge when you want it in."` `epic_conflict_prompt`: `"Merging {{subtask}} into {{branch}} conflicts in:\n{{paths}}\nThe merge is in progress in your worktree. Resolve, commit, then call epic_merge_resolved."` `epic_question_prompt`: `"{{subtask}} asks: {{question}}\nAnswer with epic_answer, or ask the owner with ticket_ask first."`
- [ ] **Step 4: Run** `cargo test -p hmux-runtime tickets::` — PASS.
- [ ] **Step 5: Commit** `feat(board): ticket kind, parent and epic config`

### Task 2: Scheduling and starting epics and sub-tasks

**Files:**
- Modify: `crates/hmux-runtime/src/tickets/engine.rs` (`schedule_inner`)
- Modify: `crates/hmux-runtime/src/tickets/effects.rs` (`start_run`, `vars`)
- Modify: `crates/hmux-runtime/src/tickets/machine.rs` (`Input::Start` for epics)
- Test: `tests/engine_tests.rs`, `machine.rs` tests

**Interfaces:**
- Consumes: Task 1 fields, `Db::children`.
- Produces:
  - `Input::Start` on an epic needs `children > 0`; the engine passes it as `Input::StartEpic { children: usize }` (new variant), refused with `MachineError::NotAllowed` when 0. Owner-facing error from `commands.rs` start: `"Add sub-tasks first"`.
  - Epic start uses `epic_prompt` instead of `prompt_template`.
  - Sub-task start: worktree from the epic run's **branch** head; the sub-task run's `config_json` snapshot has `base_branch = Some(<epic branch>)`. `vars` adds `{{parent}}` = `"T-<epic> <epic title>: <epic description>"` (empty for flat tickets).
  - `pub fn is_open_epic(t: &Ticket) -> bool` in `mod.rs`: `kind == Epic && state` in InProgress/Blocked/Review.

- [ ] **Step 1: Write failing tests** (`engine_tests.rs`)
  - `epic_without_subtasks_does_not_start` — auto_start on; epic stays Backlog; manual start errors `"Add sub-tasks first"`.
  - `epic_starts_lead_with_epic_prompt` — prompt text contains the epic title and `epic_merge`.
  - `subtasks_wait_for_epic_in_progress` — sub-task in Backlog under a Backlog epic is not started; once the epic is In Progress it starts.
  - `subtask_worktree_cut_from_epic_branch` — commit a file on the epic branch in the epic worktree; start the sub-task; file exists in the sub-task worktree; run snapshot `base_branch` equals the epic branch.
  - `lead_does_not_count_against_max_concurrent` — `max_concurrent: 1`, one open epic with 2 sub-tasks: exactly one sub-task In Progress.
  - `epic_max_concurrent_caps_open_epics` — two epics with sub-tasks, cap 1: second stays Backlog.
  - `flat_tickets_schedule_unchanged_with_epic_open` — flat ticket starts alongside an open epic, counted as before.
- [ ] **Step 2: Run** `cargo test -p hmux-runtime tickets::` — FAIL.
- [ ] **Step 3: Implement.** In `schedule_inner`: `running` counts `InProgress` tickets with `kind == Task`; skip Backlog sub-tasks whose parent is not In Progress or Blocked; skip epics with no children or when open epics ≥ `epic_max_concurrent`. In `start_run`: when `ticket.parent_id` is set, read the parent's active run, use `parent_run.branch` as start point and set `cfg.base_branch` before snapshotting; error `"epic has no active run"` if missing (→ existing Blocked-on-error path).
- [ ] **Step 4: Run** — PASS.
- [ ] **Step 5: Commit** `feat(board): start epics and sub-tasks off the epic branch`

### Task 3: Machine — ready to merge, lead hand-offs

**Files:**
- Modify: `crates/hmux-runtime/src/tickets/machine.rs`
- Modify: `crates/hmux-runtime/src/tickets/effects.rs` (execute `TellLead`)
- Test: `machine.rs` tests

**Interfaces:**
- Consumes: `Ticket.parent_id`, `Run.conflict_attempts`, config keys.
- Produces:
  - `pub const SUB_READY: &str = "ready to merge";` `pub const SUB_CONFLICT: &str = "conflict";` Both count as `busy`.
  - `Effect::TellLead { template: String, vars: Vec<(String, String)> }` — engine renders the template and prompts the parent epic's active-run agent (queued if busy). No-op when the parent has no live run.
  - Behaviour for a ticket with `parent_id`:
    - `ReviewPass` (any `reviewer_auto_merge`) and `Approve` in Review → stay Review, `sub_status = SUB_READY`, `StopReviewer` for ReviewPass, `TellLead(epic_ready_prompt)`. No `Merge` effect.
    - New `Input::LeadMerge` in Review + `SUB_READY` → `approve()` (SUB_MERGING + `Merge`). Otherwise `NotAllowed`.
    - `MergeFailed { conflict: true }` → stay Review, `sub_status = SUB_CONFLICT`, `run_delta.conflict_attempts = n + 1`, `TellLead(epic_conflict_prompt, paths)`; when `n + 1 > epic_max_conflict_attempts` → `block(BLOCK_MERGE, …)` instead and `Notify(Blocked)`.
    - `MergeOk` from `SUB_MERGING` or `SUB_CONFLICT` → Done as today but `FlagBehindBaseOthers` stays (Task 4 scopes it), plus new `Effect::SubtaskMerged`.
    - `Ask` when `epic_questions_to == Lead` → Blocked with `BLOCK_ASK` as today but no `Notify`; `TellLead(epic_question_prompt)`.
  - Behaviour for an epic: new `Input::LeadTurnEnded { ready: usize, open_children: usize }` replaces `TurnEnded` for epics (engine chooses). `open_children > 0 && ready == 0` → stay, no nudge. `ready > 0` → nudge with `epic_ready_prompt` listing them, counting `nudges`; past `max_nudges` → Blocked `BLOCK_STOPPED`. `open_children == 0` → existing `TurnEnded` path.
  - New `Input::SubtasksDone` on an In Progress epic → `sub_status = SUB_RUNNING_CHECKS`, `RunChecks`, event `integrating`. Existing `ChecksPassed`/`ChecksFailed` then apply unchanged.

- [ ] **Step 1: Write failing tests** (machine tests): `subtask_review_pass_waits_ready_even_with_auto_merge`, `subtask_approve_waits_ready`, `lead_merge_only_from_ready`, `subtask_conflict_goes_to_lead_and_counts`, `subtask_conflict_over_cap_blocks`, `subtask_ask_to_lead_no_notify`, `subtask_ask_to_owner_when_configured`, `lead_idle_without_ready_is_not_nudged`, `lead_idle_with_ready_is_nudged_then_blocked`, `subtasks_done_runs_epic_checks`, `flat_ticket_review_pass_auto_merge_unchanged`.
- [ ] **Step 2: Run** `cargo test -p hmux-runtime tickets::machine` — FAIL.
- [ ] **Step 3: Implement** the inputs/effects above; `TellLead` executor in `effects.rs` uses `prompt::render` with `vars` plus the extra pairs (`subtask` = `"T-n title"`, `paths`, `question`).
- [ ] **Step 4: Run** — PASS.
- [ ] **Step 5: Commit** `feat(board): sub-tasks stop ready-to-merge and hand off to the lead`

### Task 4: Merging sub-tasks into the epic branch

**Files:**
- Modify: `crates/hmux-runtime/src/tickets/git.rs` (new fn)
- Modify: `crates/hmux-runtime/src/tickets/merge.rs` (`merge_run` sub-task path; `flag_behind_base_others` scoping)
- Modify: `crates/hmux-runtime/src/tickets/effects.rs` (`SubtaskMerged`)
- Test: `git.rs` tests, `tests/engine_tests.rs`

**Interfaces:**
- Consumes: `SUB_READY`, `SUB_CONFLICT`, `Input::LeadMerge`, `Effect::SubtaskMerged`, `Input::SubtasksDone`.
- Produces:
  - `pub enum WorktreeMerge { Merged(String), Conflicts(Vec<String>), Dirty(Vec<String>) }` and `pub fn merge_into_worktree(wt: &Path, branch: &str, message: &str) -> Result<WorktreeMerge>` in `git.rs`: tracked changes in `wt` → `Dirty(paths)` without touching anything; otherwise `git merge --no-ff -m message branch` in `wt`; on conflict **leaves the merge in progress** and returns `Conflicts(paths)`.
  - `pub fn merge_completed(wt: &Path, branch: &str) -> Result<bool>`: no merge in progress, no unmerged paths, clean tree, and `HEAD` contains `refs/heads/<branch>` tip.
  - `merge_run` for a ticket with `parent_id`: **no catch-up loop**, no base checks re-run (integration checks cover it); takes the repo lock; calls `merge_into_worktree(<epic worktree>, sub branch, msg)`: `Merged` → `MergeOk`; `Conflicts` → `MergeFailed { conflict: true, error: paths joined }`; `Dirty` → `MergeFailed { conflict: false, error: "commit your changes in the epic worktree first: <paths>" }` and `TellLead` the same text (sub-task returns to `SUB_READY`).
  - `flag_behind_base_others(project, merged, base)` only flags tickets whose active run snapshot `base_branch == base` (siblings for a sub-task merge; flat tickets for a base merge).
  - `Effect::SubtaskMerged` executor: if every child of the parent is Done → apply `Input::SubtasksDone` to the parent.

- [ ] **Step 1: Write failing tests**
  - `git.rs`: `merge_into_worktree_leaves_conflict_in_progress`, `merge_into_worktree_refuses_dirty`, `merge_completed_after_resolve`.
  - `engine_tests.rs`: `subtask_merges_into_epic_branch_not_base` (base `main` unchanged, epic branch contains sub tip), `subtask_merge_with_dirty_epic_worktree_keeps_lead_edits` (uncommitted file survives byte-identical; sub-task back to `SUB_READY`), `sibling_flagged_behind_epic_not_top_level_tickets`, `last_subtask_merged_starts_epic_checks`, `epic_merge_to_base_after_review` (full path: epic Review → Approve → base contains every sub-task's file).
- [ ] **Step 2: Run** `cargo test -p hmux-runtime tickets::` — FAIL.
- [ ] **Step 3: Implement** as above.
- [ ] **Step 4: Run** — PASS.
- [ ] **Step 5: Commit** `feat(board): merge sub-tasks into the epic branch`

### Task 5: Lead tools (`epic_*`) and MCP wiring

**Files:**
- Modify: `crates/hmux-runtime/src/tickets/tools.rs` (`epic_call`, submit guard)
- Modify: `crates/hmux-runtime/src/acp_runtime/mod.rs` (`TicketTools` trait)
- Modify: `crates/hmux-runtime/src/acp_runtime/mcp.rs` (route `epic_` prefix)
- Modify: `crates/hmux-runtime/src/acp_runtime/subagents.rs` (feature `epic`)
- Modify: `crates/hmux-hook/src/mcp.rs` (`epic_tools()`, `tools_for`)
- Test: `tests/tools_tests.rs`, `crates/hmux-hook/src/mcp.rs` tests, `acp_runtime/tests.rs` fake impl

**Interfaces:**
- Consumes: `Input::LeadMerge`, `merge_completed`, `TicketEngine::answer`, `Db::children`.
- Produces:
  - Trait: `fn is_epic_lead(&self, agent_id: &str) -> bool { false }`, `fn epic_call(&self, agent_id: &str, tool: &str, args: &Value) -> Result<String, String> { Err("epic tools are not available here".into()) }`.
  - Feature `epic` is pushed alongside `tickets` when `is_epic_lead`; `tools_for` adds `epic_tools()` when `has("epic")`.
  - Tools (all take `subtask` as `"T-n"` or `n` unless noted; each refuses a ticket that is not a child of the caller's epic):

    | Tool | Args | Effect / result |
    |---|---|---|
    | `epic_status` | — | One line per sub-task: `T-n state[/sub_status] title`, plus `n/m merged`. |
    | `epic_merge` | `subtask` | `Input::LeadMerge`; returns after `MergeOk`/`MergeFailed` like `ticket_submit_for_review` waits on checks: `"Merged T-n."` or the conflict/dirty text. |
    | `epic_merge_resolved` | `subtask` | Requires sub-task `SUB_CONFLICT` and `merge_completed(epic wt, sub branch)`; then `Input::MergeOk` on the sub-task. Otherwise error naming what is left (unmerged paths / uncommitted / not merged). |
    | `epic_tell` | `subtask`, `text` | Prompt the sub-task's agent (queued if busy). |
    | `epic_answer` | `subtask`, `text` | `answer(project, sub, text)`; error if it has no open question. |
    | `epic_add_subtask` | `title`, `description?`, `acceptance?`, `after?` (`"T-n"` sibling) | Create a child (not proposed); counts against `max_created_per_run` via the epic run's `created_count`. Returns `"T-n"`. |
  - `ticket_submit_for_review` from an epic lead with open children → `Err("N sub-tasks are not merged yet; the board runs the epic's checks once they are")`.

- [ ] **Step 1: Write failing tests**
  - `tools_tests.rs`: `epic_tools_refuse_non_children`, `epic_merge_merges_ready_subtask`, `epic_merge_refuses_not_ready`, `epic_merge_resolved_checks_worktree`, `epic_answer_unblocks_subtask`, `epic_add_subtask_respects_cap`, `epic_lead_cannot_submit_with_open_children`, `subtask_agent_has_no_epic_tools`.
  - `hmux-hook` `mcp.rs`: `epic_tools_only_with_feature` (names listed with `tickets,epic`; absent with `tickets`; never with `review`).
- [ ] **Step 2: Run** `cargo test -p hmux-runtime tickets::tools && cargo test -p hmux-hook` — FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** — PASS.
- [ ] **Step 5: Commit** `feat(board): epic_* tools for the epic lead`

### Task 6: Epic lifecycle edges — review, reset, delete, restart

**Files:**
- Modify: `crates/hmux-runtime/src/tickets/tools.rs` (`tool_raise` for epics)
- Modify: `crates/hmux-runtime/src/tickets/commands.rs` (reset/delete cascade)
- Modify: `crates/hmux-runtime/src/tickets/reconcile.rs`
- Test: `tests/engine_tests.rs`, `tests/tools_tests.rs`

**Interfaces:**
- Consumes: everything above.
- Produces:
  - `review_raise_ticket` while reviewing an epic creates a **proposed child** of that epic (not top-level); a proposed child is never auto-started (same rule as top-level proposed).
  - Reset epic → each non-Done child gets `ResetToBacklog` first, then the epic; one confirm (existing confirm) lists the epic and children branches. Done children's branches are already merged; leave them.
  - Delete epic (Backlog/Done only, as today) deletes its children.
  - Reconcile: a child in Review with `SUB_CONFLICT` and a live epic lead → re-send `epic_conflict_prompt`; lead missing → epic Blocked as today, children untouched.

- [ ] **Step 1: Write failing tests:** `review_raise_on_epic_creates_proposed_child`, `reset_epic_resets_running_subtasks` (all child tabs stopped, worktrees and branches gone), `delete_epic_deletes_children`, `reconcile_reprompts_lead_for_open_conflict`, `reconcile_missing_lead_blocks_epic_only`.
- [ ] **Step 2: Run** — FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** — PASS.
- [ ] **Step 5: Commit** `feat(board): epic reset, delete, review raise and restart`

### Task 7: DTO, commands and board MCP tools

**Files:**
- Modify: `crates/hmux-runtime/src/tickets/commands.rs` (`TicketDto`, create command)
- Modify: `crates/hmux-runtime/src/tickets/board_tools.rs` (`board_create`, `board_list`)
- Modify: `crates/hmux-hook/src/mcp.rs` (`board_tools()` schema)
- Modify: `src-tauri/src/` command wrapper for ticket create, if it lists fields
- Test: `tickets/commands_tests.rs`, `tests/board_tools_tests.rs`

**Interfaces:**
- Produces on `TicketDto` (camelCase): `kind: "task" | "epic"`, `parentId: number | null`, `subtaskIds: number[]` (epics, id order), `subtasksMerged: number`, `subtaskIndex: number | null` (1-based position under parent, for the `T-90.1` label).
- Create command and `board_create` accept `kind` and `parent_id` (Task 1 validation errors surface verbatim).
- `board_list` prints sub-tasks indented under their epic as `  T-90.1 (T-93) state title`.

- [ ] **Step 1: Write failing tests:** `dto_epic_counts_and_indexes`, `create_command_with_parent`, `board_create_epic_and_child`, `board_list_nests_children`.
- [ ] **Step 2: Run** — FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** — PASS.
- [ ] **Step 5: Commit** `feat(board): epics in DTOs and board tools`

### Task 8: Board UI

**Files:**
- Modify: `ui/src/app/api.service.ts` (`TicketDto` fields from Task 7)
- Modify: `ui/src/app/board/ticket-card.component.ts` (+ spec)
- Modify: `ui/src/app/board/board.component.ts` (+ spec)
- Modify: `ui/src/app/board/ticket-drawer.component.ts` (+ spec)
- Modify: `ui/src/app/board/ticket-draft.component.ts`
- Modify: `ui/src/app/board/board-settings.component.ts` (+ spec)
- Modify: `ui/src/styles.css` only if a shared class is needed

**Interfaces:**
- Consumes: Task 7 DTO fields; existing create/start/approve API calls with the new `kind`/`parentId` args.
- Produces (UI behaviour):
  - Card label: epics `T-90` plus `.hmx-tag` `EPIC` and `3/5` (merged/total) on the top line; sub-tasks `T-90.1`. Line for `ready to merge`: `Ready to merge · lead`; for `conflict`: `Conflict · lead resolving` (uses the existing `.line` styles; no accent).
  - Board: sub-tasks hidden from columns by default; board header toggle "Show sub-tasks" (persisted like other board view prefs). Epic card expands a compact sub-task list (id, title, state dot).
  - Drawer for an epic: "Sub-tasks" list with state and an "Add sub-task" inline form (title, description, acceptance, optional "after"); Start disabled with tooltip "Add sub-tasks first" when empty. Sub-task drawer shows "Part of T-90 <title>" linking to the epic. Approve button reads "Approve" (not "Approve & merge") for sub-tasks.
  - New-ticket draft: "Epic" toggle; when on, the acceptance field label reads "Done when (whole epic)".
  - Settings: "Epics" section with `epic_max_concurrent`, `epic_max_conflict_attempts`, `epic_questions_to` (Lead / Me), and the four templates in the existing template editor style.

- [ ] **Step 1: Read** `docs/design/DESIGN.md`.
- [ ] **Step 2: Write failing specs:** card `shows EPIC tag and merged count`, `labels sub-task T-90.1`, `shows ready to merge line`; board `hides sub-tasks unless toggled`; drawer `lists sub-tasks and adds one`, `disables Start for epic without sub-tasks`, `sub-task approve label`; settings `edits epic keys`.
- [ ] **Step 3: Run** `npm --prefix ui test -- --watch=false` — FAIL.
- [ ] **Step 4: Implement.**
- [ ] **Step 5: Run** — PASS (theme lint included).
- [ ] **Step 6: Commit** `feat(ui): epics and sub-tasks on the board`

### Task 9: Full suite

- [ ] **Step 1: Run** `npm test` at repo root. Expected: all cargo workspace, dev, qa and UI tests pass.
- [ ] **Step 2:** Fix anything red in the owning task's files; commit `fix(board): …` per fix.
- [ ] **Step 3:** Do not launch the app without asking the owner (see Global Constraints).
