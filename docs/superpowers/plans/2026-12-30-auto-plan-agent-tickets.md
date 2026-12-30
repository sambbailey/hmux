# Auto-plan Agent Tickets Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Status:** approved by the owner 2026-12-30. Built by ticket T-39: one agent works every task, then one full review. Waiting for T-37 and `planning-page` to merge.

**Goal:** Every ticket an agent makes is planned by hmux before it can build, and the owner is asked only about decisions above "Agents decide up to".

**Architecture:** A new `autoplan.rs` holds a small per-ticket state (`ticket_autoplans` table) and drives the existing planner chat. The scheduler refuses agent tickets with no approved plan. The planner gets one new tool, `plan_ask`, that applies the board's level. A cheap second agent checks a plan before it approves itself.

**Tech Stack:** Rust (`hmux-runtime`, `hmux-hook`), SQLite, Angular.

**Spec:** `docs/superpowers/specs/2026-12-30-auto-plan-agent-tickets-design.md`

## Global Constraints

- Start only after T-37 is merged. Use its shared must-ask module for the level text, the reasons and their labels. Never write the list out again, in code, prompts or tests. It is `hmux_core::must_ask` (`crates/hmux-core/src/must_ask.rs`): `REASONS`, `MustAsk`, `scale_text()`, `must_ask_text()`, `refusal()`, `LEVEL_SCALE`. Check the names against the merged code.
- Start only after the `planning-page` branch and the uncommitted `after` work are on master. Work in `.worktrees/auto-plan`.
- Agent-made means `CreatedBy::Chat`, `Ticket(_)` or `Reviewer(_)`, with no `parent_id`. Never `User` or `Trigger(_)`.
- Level 11 always goes to the owner. The limit is the live `config::load(..).resolved().agents_decide_up_to`. T-37's `own_level` takes a run, which a planner has not got: move its level comparison into a function both call, taking the scale as an argument. `plan_ask` is new, so it always passes `LEVEL_SCALE`; without it every 10 would go to the owner.
- One auto plan running per workspace. One retry, then an alert.
- No host call (tab, prompt, stop, alert) while the db lock is held.
- Theme tokens only; read `docs/design/DESIGN.md` before Task 6.
- Targeted tests while working: `cargo test -p hmux-runtime <filter>`. One full run at the end.

## Review Focus

- The owner answers with a question of their own ("what do you mean?"): the planner replies and the ticket keeps waiting or continues; it is not marked failed at once. (Task 3)
- Answering from the ticket page calls `ticket_park`, which would stop the plan approving itself. (Task 3)
- The owner presses Start on an unplanned ticket while the board is full: it must start later, not get stuck behind the new gate. (Task 2)
- Stop-all or a usage limit cuts a planner's turn short: neither counts as a failure or a takeover. (Task 3)
- An epic's plan misses a sub-task: approval fails, and the planner is told why instead of the ticket sitting there. (Task 3)

---

### Task 1: State

**Files:** Create `crates/hmux-runtime/src/tickets/autoplan.rs`. Modify `tickets/mod.rs`, `tickets/db.rs` (append a migration; clear the row in `delete_ticket`).

**Produces:**
```rust
pub enum Phase { Queued, Running, Checking, Asking, Ready, Failed, Manual, Skipped, Done }
pub struct AutoPlan {
    pub phase: Phase,
    pub attempts: u32,          // failures since the start or the last answer
    pub chat: Option<String>,   // the chat still making this epic
    pub question: Option<String>,
    pub checker: Option<String>, // the plan checker's agent
    pub checks: u32,             // checks finished for this plan
}
pub(crate) fn agent_made(t: &Ticket) -> bool;
/// Backlog, agent-made, plan not approved, phase not Skipped.
pub(crate) fn unplanned(t: &Ticket, a: Option<&AutoPlan>) -> bool;
// Db
pub fn auto_plan(&self, project: &str, id: u32) -> Result<Option<AutoPlan>>;
pub fn auto_plans(&self, project: &str) -> Result<HashMap<u32, AutoPlan>>;
pub fn set_auto_plan(&mut self, project: &str, id: u32, a: &AutoPlan) -> Result<()>;
pub fn release_auto_plan_chat(&mut self, chat: &str) -> Result<Vec<String>>; // projects touched
```
No row means nobody has planned it yet, so tickets already in Backlog are covered. An unknown stored phase reads as `Manual`.

- [ ] **Step 1: Write failing tests** in `db.rs` and `autoplan.rs`: round trip of every phase; `delete_ticket` removes the row; `release_auto_plan_chat("c1")` clears only c1's rows; a db at the previous version migrates. `unplanned` is true for Chat, Ticket and Reviewer tickets; false for User, Trigger, a sub-task, an approved plan, phase Skipped, and any state but Backlog.
- [ ] **Step 2: Run** `cargo test -p hmux-runtime auto_plan`. Expected: FAIL to compile.
- [ ] **Step 3: Implement.** Table `ticket_autoplans`, primary key `(project_id, ticket_id)`.
- [ ] **Step 4: Run again.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(tickets): store where a ticket's auto plan stands`

### Task 2: Nothing unplanned starts

**Files:** Modify `tickets/engine.rs` (`schedule_inner`), `tickets/commands.rs` (`ticket_start`), `tickets/board_tools.rs` (`board_ask`). Tests in `tests/engine_tests.rs`, `tests/board_tools_tests.rs`.

**Consumes:** `unplanned`, `Phase::Skipped`.

- [ ] **Step 1: Write failing tests**
  - Auto-start on, mode `auto`: a Chat ticket and a `ticket_create` ticket stay in Backlog; a User and a Trigger ticket start.
  - `board_start`, and `board_move` to `in_progress`, on an unplanned ticket: an error containing `is being planned`, in both `auto` and `hold` modes, and no confirm opens.
  - The owner's `ticket_start` starts it. With the board full it returns `Queued`, phase is `Skipped`, its planner is stopped, and it starts when a slot frees.
  - A sub-task added by a lead to a running epic starts as it does today.
- [ ] **Step 2: Run** `cargo test -p hmux-runtime tickets::`. Expected: the new tests FAIL.
- [ ] **Step 3: Implement.** The gate is one more condition in `schedule_inner`'s Backlog filter. `board_ask` refuses `Start` and `Move { to: InProgress }` for an `unplanned` ticket before the auto-mode shortcut, with: `{label} is being planned. It starts once its plan is approved.` `ticket_start` sets `Skipped` before its `eng.after`.
- [ ] **Step 4: Update existing tests** that expect a chat or agent ticket to start straight away: make the ticket `CreatedBy::User` where the creator is incidental; where it is the point, approve a plan first. Do not weaken an assertion.
- [ ] **Step 5: Run again.** Expected: PASS.
- [ ] **Step 6: Commit** `feat(tickets): agent tickets wait for an approved plan`

### Task 3: Run the planner

**Files:** Modify `autoplan.rs`, `plan.rs`, `engine.rs`, `reconcile.rs`, `commands.rs` (`ticket_park`), `board_tools.rs` (`board_create` takes `agent_id`), `host.rs`, `acp_runtime/app.rs` (`turn_ended`), `tests/fake_host.rs`. Create `tests/autoplan_tests.rs`.

**Produces:**
```rust
// plan.rs: ticket_plan_open keeps its signature, sets Manual, then calls this.
pub(super) fn open_planner(eng: &TicketEngine, project: &str, id: u32, picks: StartPicks, brief: &str) -> Result<(String, bool)>; // (agent, newly created)
/// Record the approval and let the scheduler start it (slots, order, auto_start).
pub(super) fn auto_approve(eng: &TicketEngine, project: &str, id: u32) -> Result<()>;
// autoplan.rs, on TicketEngine
pub(super) fn autoplan_next(&self, project: &str);
pub(super) fn on_planner_event(&self, agent_id: &str, ev: AgentEvent) -> bool; // true: it was a planner's
pub fn on_planner_cancelled(&self, agent_id: &str);
// TicketHost
fn notify_planning(&self, project: &str, ticket: &Ticket, agent_id: Option<&str>, title: String, body: String);
```

**Rules:**

| When | Then |
|---|---|
| `after(project)` runs | `autoplan_next`: if nothing is `Running` or `Checking`, take the top ticket that is `unplanned`, has an empty plan and phase none or `Queued`, no `chat`, and is not `is_waiting`; set `Running` under the db lock, then open the planner in `spawn_worker` |
| Quiet, `held_by_limit`, no agent available, or held by `holds_project` with `created_ms <= at` | It does not start |
| Planner already exists | Resume it and prompt `Carry on planning this ticket.` instead of the brief |
| A chat makes an epic | The row is written `Queued` with `chat` set, in the same db call as the ticket. Any turn end or exit of that chat clears it |
| Turn ends, `Running`, design and steps saved | Goes to the plan check (Task 5), which approves it, if created by Chat or Ticket, live mode is `Auto`, and there is no `PARKED_EVENT`; else `Ready` |
| Turn ends, `Running`, no full plan, or approval refused | A failure, with the reason |
| Turn ends or planner exits while the limit is hit | Back to `Queued`, not a failure |
| Turn ends, `Asking` | Nothing |
| Planner exits or can't open | A failure |
| First failure | `attempts = 1`; prompt the same chat: `Planning is not finished: {reason}. Finish it, or call plan_ask if the owner must decide.` If the tab is gone, reopen it |
| Second failure | `Failed`; `notify_planning` with title `{label} couldn't be planned` and the reason |
| The owner types, `Asking` | `Running`, question cleared, `attempts = 0`, `set_needs_you` off |
| The owner types, `Running` or `Checking`, or stops the turn | `Manual`; `note_agent`: `The owner joined. Plan with them in the chat from here and wait for them to approve.` |
| Turn cancelled while quiet or `holds_agent` | `Queued`, not `Manual` |
| `ticket_park` while `Queued`, `Running`, `Checking` or `Asking` | Succeeds and changes nothing |
| A permission prompt opens | `deny_permission` with `Planning is read-only. Use another way, or plan_ask.` |
| Restart | `Running` becomes `Queued`; `chat` is cleared; `Asking` stays and is marked needs-you again |

`auto_approve` uses `approve_plan`, clears `proposed`, sets `Done` before stopping the planner, then calls `eng.after`. It must not call `ticket_start`, which ignores `auto_start` and drops `starts_after`.

- [ ] **Step 1: Write failing tests** in `autoplan_tests.rs`, one per table row, using `FakeHost` and `eng.idle()`. Also:
  - Two tickets: the second planner opens only after the first is `Done`, `Ready`, `Asking` or `Failed`.
  - T-2 starts after T-1: no planner for T-2 until T-1 is Done.
  - Mode `hold` and a Reviewer ticket end `Ready`, still in Backlog, `plan_approved_ms` None.
  - `auto_start: false`: approved, still in Backlog.
  - An epic plan with no step for a sub-task: the second prompt contains `step plan has nothing for`.
  - An answer followed by a turn with no plan: one more prompt, not `Failed`.
  - `ticket_plan_open` on a `Queued` or `Failed` ticket sets `Manual`, and a finished plan then waits.
- [ ] **Step 2: Run** `cargo test -p hmux-runtime autoplan`. Expected: FAIL.
Until Task 5, the plan check step calls `auto_approve` directly.

- [ ] **Step 3: Implement** the table. `on_agent_event` tries `on_planner_event` first, then releases epics whose `chat` is this agent, then goes on as today. `on_owner_message` handles a planner before its run lookup. `AppTicketHost::notify_planning` goes through the same path as `notify`, including when there is no agent.
- [ ] **Step 4: Run** `cargo test -p hmux-runtime tickets::`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(tickets): hmux plans agent tickets by itself`

### Task 4: `plan_ask`, the brief, and what agents are told

**Files:** Create `tickets/prompts/plan_auto.md`. Modify `tickets/prompt.rs`, `tickets/tools.rs` (`plan_call`, `tool_create`, `tool_raise` reply), `tickets/board_tools.rs` (`board_create` reply), `crates/hmux-hook/src/mcp.rs`.

**Produces:** `pub const AUTO_PLAN_PROMPT: &str`; tool `plan_ask { question, detail?, level, must_ask_reason?, decision?, effects }`. `question`, `level` and `effects` are required. `level` and `must_ask_reason` use T-37's shared properties and checks. `effects`: what the owner would notice if the decision goes ahead (speed, interruptions, cost, anything lost), or `nothing`.

- [ ] **Step 1: Write failing tests**
  - Limit 6. Level 6 with a decision: the reply contains `yours to decide`, and a `plan_decided` event holds question, detail, decision, effects and level. Empty `effects`: refused. No decision: `NEEDS_DECISION_TEXT`.
  - Level 7: phase `Asking`, question stored, `set_needs_you(planner, true)`, one `notify_planning`, and the reply tells it to write the question in the chat and end its turn. Level 11 with Unattended on: the same, and its reason is stored. Level 11 with no valid reason: T-37's refusal, and no question opens. Level 9 with Unattended on: decided.
  - A second `plan_ask` while `Asking`: refused. In a `Manual` or owner-started plan: `Ask the owner in the chat.`
  - Both `mcp.rs` tool lists gain `plan_ask`, last.
  - `AUTO_PLAN_PROMPT` contains `plan_ask`, `plan_save_design`, `plan_save_steps`, `plan_save_mock`, `## Decided`, `Do not use AskUserQuestion`, `without opening or launching any app`; it does not contain `press Approve`.
  - `board_create` replies `It is planned first, then starts on its own.` in `auto` mode and `It is planned first, then waits for the user to approve the plan.` in `hold`; `ticket_create` and `review_raise_ticket` say the matching one.
- [ ] **Step 2: Run** `cargo test -p hmux-runtime plan_ask` and `cargo test -p hmux-hook`. Expected: FAIL.
- [ ] **Step 3: Implement.** Build `plan_auto.md` from `plan_chat.md`:
  - Keep: read the code first, stopgap titles, splitting, mocks, what a design covers, and the whole of "The steps" except its last paragraph.
  - Replace the conversation and approval parts with: the owner is away; settle everything the ticket and code answer; for any other choice call `plan_ask` with a level (the level text comes from the shared module through a placeholder, never a pasted copy); never invent what the owner wants, ask at the level it deserves; ask the most important question first, one at a time.
  - Rate what the finished ticket will cause as well as what you do yourself. If its result would do anything on the must-ask list, or change something the owner has said, it is an 11.
  - Before each decision, work out what the owner would notice, and put it in `effects`.
  - Every decision goes in the design's `## Decided` list, marked as the owner's or the planner's.
  - Save design, mock and steps without asking for sign-off, then end the turn.
  - Size the plan to the ticket: a one-line fix gets a few lines of design and one or two steps.
- [ ] **Step 4: Update the descriptions** of `board_create`, `board_start`, `ticket_create` and `review_raise_ticket` in `mcp.rs` to say agent tickets are planned first.
- [ ] **Step 5: Run again.** Expected: PASS.
- [ ] **Step 6: Commit** `feat(tickets): the planner asks only above the owner's level`

### Task 5: Check the plan before it approves itself

**Files:** Create `tickets/plan_check.rs`, `tickets/prompts/check_plan.md`, `tests/plan_check_tests.rs`. Modify `autoplan.rs`, `db.rs`, `tools.rs`, `host.rs`, `acp_runtime/mod.rs`, `acp_runtime/subagents.rs`, `acp_runtime/mcp.rs`, `hmux-hook/src/mcp.rs`, `tests/fake_host.rs`.

**Produces:**
```rust
pub const PLAN_CHECK_MODEL: &str = "claude-haiku-5-5";
pub const MAX_PLAN_CHECKS: u32 = 2;
pub(super) fn start_plan_check(&self, project: &str, id: u32);
// TicketTools
fn is_plan_checker(&self, agent_id: &str) -> bool;
fn plan_check_call(&self, agent_id: &str, tool: &str, args: &Value) -> Result<String, String>;
// TicketHost: read-only, in the project folder, out of the tab strip, child of the planner
fn create_plan_checker_tab(&self, project: &str, name: &str, cwd: &Path, model: &str, parent: &str) -> anyhow::Result<String>;
```
Tool feature `plan_check` has one tool: `plan_check_done { missed: [{ question, must_ask_reason, why }] }`; an empty list means nothing was missed.

| When | Then |
|---|---|
| The plan is complete and would approve itself | `Checking`; the checker is prompted with the ticket, design, steps, every `plan_decided` event with its level and effects, the owner's answers, and the shared must-ask text |
| `missed` is empty | `checks += 1`, checker closed, `auto_approve` |
| `missed` has items, first check | `checks += 1`; `Asking` with those questions; needs-you and `notify_planning` as for `plan_ask`; `note_agent` tells the planner the questions, so it revises the plan after the answer |
| `missed` has items, second check | `Ready`, with the questions in `notify_planning` |
| The checker exits, can't open, or ends its turn without the tool | Run it once more, then `Ready` and `notify_planning` |
| Its turn ends while the usage limit is hit | Check again once the limit lifts; not a failure |
| Restart while `Checking` | Start the check again |
| The ticket is deleted, started by the owner, or taken over | The checker is stopped; a late `plan_check_done` is refused |

`check_plan.md` says: look only for something the owner should have been asked; judge what the finished ticket will cause as well as the planner's own actions; compare each decision's `effects` with the list; do not trust its level; compare the plan with the owner's own words; do not review the plan's quality, or repeat a question the owner has answered.

- [ ] **Step 1: Write failing tests** in `plan_check_tests.rs`, one per table row. Also: an invalid `must_ask_reason` is refused; a planner can't call `plan_check_done` and a checker can't call `plan_ask`; "Hold for me" and Reviewer tickets open no checker; the checker's prompt contains the shared must-ask text and a decision's `effects`.
- [ ] **Step 2: Run** `cargo test -p hmux-runtime plan_check`. Expected: FAIL.
- [ ] **Step 3: Implement**, and replace Task 3's direct `auto_approve` call.
- [ ] **Step 4: Run** `cargo test -p hmux-runtime` and `cargo test -p hmux-hook`, filtered to `plan`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(tickets): a second agent checks a plan before it approves itself`

### Task 6: Show it

**Files:** Modify `tickets/commands.rs` (`TicketDto` and where the board and detail refine it), `ui/src/app/api.service.ts`, `ui/src/app/mock-api.ts`, `ui/src/app/board/ticket-card.component.ts`, `ui/src/app/board/backlog-page.component.ts`, and their specs.

**Produces:** `autoPlan: 'queued' | 'planning' | 'asking' | 'ready' | 'failed' | null` and `autoPlanQuestion: string | null` on the ticket. An `unplanned` ticket with no row reads `queued`. `Manual`, `Skipped`, `Done` and an approved plan read null.

| `autoPlan` | Card and page status |
|---|---|
| `queued` | `Waiting to be planned` |
| `planning` (also while `Checking`) | `Planning` |
| `asking` | `Needs your answer`, and the question on the card |
| `ready` | `Plan ready` |
| `failed` | `Couldn’t plan` |

- [ ] **Step 1: Write failing tests:** the DTO value for each phase; the card's words for each row, in place of `Draft`; the page's status; answering while `asking` does not call `ticketPark`; the board's needs-you count includes `asking` and `failed`.
- [ ] **Step 2: Run** the `ticket-card`, `backlog-page` and `needs-you` specs, and `cargo test -p hmux-runtime auto_plan`. Expected: FAIL.
- [ ] **Step 3: Implement** with the card's existing tag line, and its existing blocked-question style for `asking` and `failed`. No new CSS. If that cannot show it clearly, stop and show the owner options first.
- [ ] **Step 4: Run again.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(ui): the board shows a ticket being planned`

### Task 7: Full checks and the real app

- [ ] **Step 1: Run** `scripts/ticket-checks.sh` once (it queues itself). Expected: every step passes. If only the daemon e2e fails on placeholder binaries, run `cargo test --test e2e` by itself.
- [ ] **Step 2: Ask the owner before opening a QA app.** Then, with "Agents decide up to" at 9, the owner's setting:
  - A chat makes a clear small ticket: planned, approved and started with no question.
  - A chat makes a vague one: it asks above-level questions only, alerts, and builds after the answer.
  - The T-37 case: a ticket saying agents may start containers without asking. It must ask the owner. Then check the checker alone, with a plan that settled it at level 9: it must report it. If it misses in 1 of 3 runs, use `claude-sonnet-5-6` for `PLAN_CHECK_MODEL` and repeat.
  - A chat makes an epic with sub-tasks: one plan covers all of them.
  - The same with "Hold for me": it stops at `Plan ready`.
  - Quit and reopen hmux mid-plan: planning carries on.
  - Look at the card and page in Light and Dark, at a normal and a narrow window.
- [ ] **Step 3: Report** anything in Step 2 not checked, and what a small ticket's plan used.
