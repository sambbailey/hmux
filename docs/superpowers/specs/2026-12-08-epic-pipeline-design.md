# Epic pipeline: prompt to merged, with sub-tasks

Status: draft for approval. Date: 2026-12-08. Size: project, built in three parts.
Builds on `2026-12-03-ticket-board-design.md`, `2026-12-04-ticket-reviewer-agent-design.md`
and `2026-12-04-ticket-start-after-design.md`.

## Intent

The owner types one prompt and the board carries it to a merge: plan, a main ticket
(epic) with sub-tasks, agents finish every sub-task and then the epic, review, optional
QA, merge. Every hand-off point (plan, review, QA) can be done by an agent, by the
owner, or skipped, so the same pipeline fits someone who wants to walk away and
someone who wants to stay in the loop. Not every project or user has QA, so QA must
be optional without leaving a hole.

Why: today the board runs one flat ticket per agent. Bigger work is either one huge
ticket (one agent's context, no parallelism) or hand-made tickets with no shared
owner. The owner's current habit is "one board ticket per plan"; epics with sub-tasks
replace that habit.

## Goals

- A ticket can be an **epic** with **sub-tasks** (one level).
- Each sub-task gets its own worktree and branch, cut from the **epic's branch**, and
  merges back into the epic branch, never into base. The epic merges to base once.
- Sub-tasks run in parallel up to the board's concurrency limit; ordering uses the
  existing `starts_after`.
- The epic's own tab is the **lead**: it plans (when planning is by an agent),
  supervises sub-tasks, picks merge order, resolves merge conflicts on the epic
  branch, and tells sibling sub-tasks to rebase with context.
- **Planning mode** per epic (project default): `me`, `together`, `approve` (default),
  `auto`.
- **Review** of sub-tasks and of the integrated epic: `agent` (existing reviewer) or
  `me`.
- **QA** stage after epic review: `agent`, `me`, or `off` (default `off`).
- Board state follows real state at every step, as today.

## Non-goals

- Sub-sub-tasks (more than one level). A sub-task may still use subagents or teams.
- Dependencies beyond `starts_after` (no DAG editor).
- PRs, CI, remote push. Merges stay local.
- A QA framework. hmux runs a QA agent from a brief the project provides; it does
  not know how to test any given app.
- Epics in Claude Code (terminal) tabs. Leads and sub-tasks are Claude (ACP) tabs.

## Anti-goals

- The board showing an epic Done, or a sub-task merged, that isn't true.
- The lead's claims deciding board state. The lead decides judgement calls; the
  engine decides columns, checks and merges.
- Anything reaching base without passing the epic's review (and QA when on).
- Endless loops: lead conflict retries, review rounds and QA rounds are all capped.
- A lead whose context fills up because it watches every sub-task turn.

## Constraints

- Engine stays a pure state machine (`tickets/machine.rs`: `Input` -> `Step` with
  `Effect`s run by `effects.rs`), every move one SQLite transaction plus a
  `ticket_events` row. New behaviour goes in there with tests.
- Schema changes are new last entries in `MIGRATIONS` (`tickets/db.rs`).
- Existing flat tickets behave exactly as today. An epic is opt-in.
- `git::create_from` already cuts a worktree from a given start point; `git::merge`
  already merges a branch into a named target branch.
- UI follows `docs/design/DESIGN.md` (tokens, `.hmx-*` classes).

## Approaches

1. **Extend the ticket engine (picked by owner).** Parent link on tickets, epic
   states in the machine, the epic tab as lead with new `epic.*` tools. Engine keeps
   board truth; lead does judgement. Most Rust, same pattern as the reviewer agent.
2. **Lead orchestrates with existing tools** (`ticket.create`, `spawn_agent`, teams);
   engine only shows a parent label. Least code, but board truth depends on the LLM,
   which the board spec already rejected.
3. **Plan doc as source of truth**: engine parses checkboxes in
   `docs/superpowers/plans/*.md`. Fragile parsing, and ticket state would land in git
   history (board anti-goal). Kept only as an import source for `me` planning.

Branching: **nested branches** (sub-task branches off the epic branch, merge into
it) over a shared epic branch (serial only) or sub-tasks straight to base (no
integrated review). Owner agreed; owner also decided **the lead owns conflicts**.

## Design

### Data

- `tickets.parent_id INTEGER NULL`: set on sub-tasks. One level: a ticket with a
  parent cannot have children.
- `tickets.kind TEXT NOT NULL DEFAULT 'task'`: `task` or `epic`. A flat ticket is a
  `task` with no parent.
- `tickets.plan_mode`, `tickets.review_mode`, `tickets.qa_mode` (nullable; null =
  project default from board config).
- `tickets.plan_doc TEXT NULL`: path of an imported plan doc (`me` mode).
- Sub-task ids show as `T-90.1`, `T-90.2` (display only; the real id is the normal
  counter, the suffix is position under the parent).

### Epic states

Epics reuse the existing columns plus three new states. Sub-tasks use the existing
task states unchanged, except where they merge to (below).

```
Backlog ─start─▶ Planning ─plan ready─▶ Plan review ─approve─▶ Building ─all subs Done─▶ Integrating
                    │  (auto: skip review) ─────────────────────▲                         │ checks pass
                    └── me: owner writes sub-tasks, presses Start                          ▼
                                                                  QA ◀── epic review passes ── Review
                                                                   │ pass / off
                                                                   ▼
                                                             merge to base ─▶ Done
```

- **Planning**: epic worktree + lead tab started from base. Lead reads the prompt,
  explores, and writes sub-tasks with `epic.plan(...)`.
- **Plan review**: sub-tasks exist in Backlog as `proposed` under the epic; nothing
  starts. Owner edits, adds, removes, reorders, then **Approve plan**.
- **Building**: sub-tasks become startable; scheduler starts them like normal
  tickets, counting against `max_concurrent`, honouring `starts_after`. Lead idles.
- **Integrating**: all sub-tasks Done (merged into epic branch). Engine runs the
  check command on the epic worktree; fail goes to the lead (like a ticket's checks
  failing), capped by `max_check_retries`.
- **Review**: the integrated epic diff vs base, by reviewer agent or owner.
  Send-back goes to the lead, who may fix directly or add sub-tasks (back to
  Building).
- **QA**: see below. Fail = send-back to the lead with the QA report.
- **Blocked**: as today, for lead asks, stalls, caps reached.

`Planning`, `Plan review`, `Building`, `Integrating`, `QA` show as sub-statuses or
columns per `board_config.columns` (builder's call; must not break existing column
config).

### Planning modes

| Mode | Behaviour |
|---|---|
| `me` | Owner creates sub-tasks in the epic drawer, or picks a plan doc to import (each `### Task` heading becomes a sub-task; best-effort, owner edits after). Lead starts at Building. |
| `together` | Lead tab opens in Planning and talks with the owner in the tab; it drafts sub-tasks with `epic.plan`; owner presses **Start building**. |
| `approve` (default) | Lead plans alone, epic stops in Plan review until the owner approves. |
| `auto` | Lead plans and the epic goes straight to Building. |

The lead's planning prompt is a board config template (`epic_plan_prompt`), so the
owner can point it at their own process (e.g. superpowers skills).

### Sub-tasks

- Worktree + branch `hmux/t-<epic>.<n>-<slug>` cut from the **epic branch head** at
  start time (`git::create_from`).
- Sub-task flow is today's ticket flow: work, `ticket.submit_for_review`, checks,
  review (`review_mode`), then merge. The only change: **merge target is the epic
  branch**, and "Done" for a sub-task means merged into the epic branch.
- Sub-task review mode inherits the epic's unless set. Default: `agent` if the
  reviewer is enabled, else `me`.
- `starts_after` between siblings works unchanged (a sibling is Done once merged into
  the epic branch).
- Sub-task agents get `ticket.*` tools as today; their `ticket.ask` goes to the
  **lead first** (see Lead), not straight to the owner.

### The lead

The epic's own Claude tab, in the epic worktree, alive from Planning to Done. It is
woken only by events, never by every sub-task turn:

- a sub-task passed review and is ready to merge,
- a merge into the epic branch conflicted,
- a sub-task asked a question,
- integration checks failed, or review/QA sent the epic back.

Tools (`epic.*`, only the epic's lead tab may call them):

| Tool | Effect |
|---|---|
| `epic.plan(subtasks[])` | Create/replace proposed sub-tasks (title, description, acceptance, starts_after). Only in Planning / Plan review. |
| `epic.add_subtask(...)` | Add a sub-task later (Building, or after send-back). Capped by `max_created_per_run`. |
| `epic.merge(subtask_id)` | Merge a reviewed sub-task into the epic branch. Engine does the git work; on conflict the merge is left in the epic worktree for the lead to resolve, then `epic.merge_resolved(subtask_id)`. |
| `epic.tell(subtask_id, text)` | Message a sub-task agent (e.g. "API renamed `foo` to `bar`, rebase on epic"). |
| `epic.answer(subtask_id, text)` | Answer a sub-task's `ticket.ask`. |
| `epic.escalate(question)` | Same as `ticket.ask` for the epic: Blocked, owner answers. |

Merge order: when several sub-tasks are ready, the engine wakes the lead once with
the list and the lead picks the order by calling `epic.merge`. If the lead does not
merge a ready sub-task within its turn, the engine nudges as today (`max_nudges`),
then Blocked.

Conflict ownership: conflicts on the epic branch go to the lead, not to Blocked.
Cap `epic_max_conflict_attempts` (default 3) per sub-task, then Blocked for the
owner. After each merge, siblings that are behind the epic branch are flagged
"behind epic"; the lead decides whether and what to `epic.tell` them; with
`auto_rebase_on_behind` on, the engine sends the default rebase prompt if the lead
says nothing that turn.

Sub-task questions: routed to the lead; the lead answers or calls `epic.escalate`.
Board config `epic_questions_to`: `lead` (default) or `owner`.

The lead does not count against `max_concurrent` (it is idle most of the time);
`epic_max_concurrent` (default 1) caps how many epics are open at once.

The engine, not the lead, owns: columns, starting sub-tasks, running checks,
performing merges, caps. A lead claiming something has no effect on the board.

### Review of the epic

Same reviewer agent and tools as tickets, run on the epic worktree against base,
with the epic prompt, plan and sub-task summaries as context. `review.raise_ticket`
creates a proposed sub-task under the epic (not a top-level ticket) while the epic
is open. `reviewer_auto_merge` is ignored for epics when QA is on (QA comes first).

### QA

- `qa_mode`: `off` (default), `agent`, `me`. Project default in board config.
- `agent`: hmux starts a QA tab in the epic worktree with model/effort from
  `qa_model` / `qa_effort` and the prompt `qa_prompt`, which includes the project's
  QA brief from `qa_brief_path` (e.g. `docs/qa/AGENT.md`). Tools: `qa.pass(report)`,
  `qa.fail(report)`. Fail = send back to the lead with the report. Cap
  `qa_max_rounds` (default 2), then the epic waits in QA for the owner.
- If `qa_mode = agent` but `qa_brief_path` is empty or missing, the board settings
  show a warning and the epic falls back to `me` (never silently skips QA).
- `me`: epic waits in QA; card shows **QA passed** / **QA failed (notes)**.
- `off`: Review pass goes straight to merge (subject to `reviewer_auto_merge`, or
  owner Approve).
- QA runs only on epics (and on flat tickets if the owner sets `qa_mode` on them);
  never per sub-task.

### Merge to base

Existing merge flow (`merge.rs`), unchanged, run once for the epic branch. On Done:
epic worktree removed, sub-task branches and worktrees already removed at their own
merges (per `delete_branch_on_merge`), lead tab archived.

### Reset, delete, restart

- Reset epic to Backlog: stops lead and all running sub-tasks, removes all their
  worktrees and branches after one confirm listing them.
- Reset one sub-task: as today; the epic stays in Building.
- Delete: epic only from Backlog/Done; deleting removes its sub-tasks.
- App restart reconcile: epic and sub-tasks reconciled as today; a missing lead tab
  makes the epic Blocked ("resume or reset"); sub-tasks keep running.

### UI

- Board card for an epic: title, mode chips (plan / review / QA), sub-task progress
  `3/5`, and a collapsible sub-task list. Sub-tasks do not appear as separate cards
  in columns by default (toggle "Show sub-tasks on board").
- Epic drawer: prompt, plan (editable list of sub-tasks in Plan review / `me`),
  Approve plan, Start building, events timeline across epic and sub-tasks.
- New ticket form: "Epic" toggle with the three mode pickers (default from config).
- Board settings: sections "Epics" (`epic_plan_prompt`, default modes,
  `epic_max_conflict_attempts`, `epic_questions_to`) and "QA" (`qa_*`).

### MCP board tools (owner's agents)

`board_create` takes `kind`, `parent_id`, modes. New `board_approve_plan(id)` and
`board_qa(id, pass, notes)`. `board_list` returns sub-tasks nested under epics.

## Build order

1. **Epics, sub-tasks and the lead**: data, epic states (with planning fixed to `me`),
   nested branches, merge into epic branch, `epic.*` tools, integrating checks,
   epic review, UI card/drawer.
2. **Planning modes**: `together`, `approve`, `auto`, plan doc import,
   `epic_plan_prompt`.
3. **QA stage**: `qa_mode`, QA agent and tools, `me` sign-off, settings.

Each part is its own plan and one board epic ticket.

## Left to the builder

Exact tool argument shapes and prompt wording; whether new states are real columns
or sub-statuses (must keep existing `columns` config working); migration layout;
UI layout within DESIGN.md; test layout. Plan-doc import heading format may be
tightened to whatever the current `writing-plans` output uses.
