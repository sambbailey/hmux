# Scheduled Tickets Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Schedules that create board tickets by themselves, and a clean end for a scheduled ticket that finds nothing to change.

**Architecture:** A `triggers` table in `hmux.db`. The 2-second session watch, shared by the app and the daemon, calls `TicketEngine::trigger_tick()`, which creates a ticket for each due schedule; the existing board does the rest. A new agent tool, `ticket_nothing_to_do`, ends such a ticket without checks, review or merge. The board header gets a Schedules button with a list and a form.

**Tech Stack:** Rust, rusqlite, `jiff` 1.x (already in `Cargo.lock` as 1.0.3; new direct dependency of `hmux-runtime`), Angular, vitest.

**Spec:** `docs/superpowers/specs/2026-12-27-scheduled-tickets-design.md`. **Look:** option B and the form in `docs/design/scheduled-tickets-mock.html`.

## Global Constraints

- The user reads "schedule"; code, table and commands say `trigger`.
- Every N hours (1 to 168), or chosen days at `HH:MM`, in the host machine's time zone. No cron syntax.
- One catch-up ticket after downtime. Skip while the previous ticket is not Done; a deleted ticket counts as finished.
- `ticket_nothing_to_do` works only on tickets a schedule created, with no commits and no uncommitted changes, and needs a reason.
- Never hold the database lock across host or git calls.
- UI: theme tokens only, `.hmx-pill`, `.hmx-pop`, `.hmx-seg`, `.hmx-modal`; amber only for "needs you" and the unattended warning; component styles under 7 kB.
- Work in `.worktrees/scheduled-tickets`, branch `feat/scheduled-tickets`, cut from master. Another agent has uncommitted UI work in the main checkout: don't touch it. Bring over only this spec, plan and mock, and commit them first.
- Ticket agents and tests never open the app.

## Review Focus

- The Mac changes time zone: "02:00" means 02:00 where it is now (Task 2).
- Editing only a schedule's text must not move an every-N-hours schedule's next time (Task 2).
- A schedule in a removed workspace: no ticket, no error loop (Task 2).
- Closing with "nothing to do" archives the tab that is still mid-turn; the later turn-ended or exit event must not reopen or block the ticket (Task 3).
- A remote running an older daemon doesn't know the commands: the Schedules button is hidden, with no error (Task 5).

---

### Task 1: Schedule rules and storage

**Files:**
- Create: `crates/hmux-runtime/src/tickets/trigger.rs` (types, `next_due`, tests)
- Modify: `crates/hmux-runtime/Cargo.toml` (`jiff = "1"`), `tickets/mod.rs` (`pub mod trigger;`, `CreatedBy`), `tickets/db.rs`, `tickets/commands.rs` (`created_by_label`: `Some("schedule")`)

**Interfaces, produces:**

```rust
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "every", rename_all = "snake_case")]
pub enum Schedule {
    Hours { n: u32 },
    /// ISO weekdays, 1 = Monday to 7 = Sunday; `at` is "HH:MM".
    Days { days: Vec<u8>, at: String },
}
impl Schedule { pub fn validate(&self) -> anyhow::Result<()>; }
/// The first due time after `now_ms`. `prev_due_ms` anchors `Hours`.
pub fn next_due(s: &Schedule, prev_due_ms: Option<u64>, now_ms: u64, tz: &jiff::tz::TimeZone) -> anyhow::Result<u64>;

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TriggerInput { pub name: String, pub schedule: Schedule, pub description: String, pub acceptance: String, pub enabled: bool }
pub struct Trigger { pub id: u32, pub project_id: String, pub name: String, pub schedule: Schedule, pub description: String, pub acceptance: String, pub enabled: bool, pub next_run_ms: Option<u64>, pub last_ticket_id: Option<u32>, pub last_ms: Option<u64>, pub skipped_ms: Option<u64> }
pub enum Fired { Created(Ticket), Skipped, NotDue }

// CreatedBy::Trigger(u32), stored as "trigger:<n>"

// Db
pub fn triggers(&self, project: &str) -> Result<Vec<Trigger>>;            // by id
pub fn all_triggers(&self) -> Result<Vec<Trigger>>;
pub fn trigger(&self, project: &str, id: u32) -> Result<Option<Trigger>>;
pub fn create_trigger(&mut self, project: &str, i: &TriggerInput, next_ms: Option<u64>) -> Result<Trigger>;
pub fn update_trigger(&mut self, t: &Trigger) -> Result<()>;
pub fn delete_trigger(&mut self, project: &str, id: u32) -> Result<()>;   // its tickets stay
/// One transaction. Not due any more: NotDue. Last ticket still open: set skipped_ms, move next. Else create the ticket, set last_*, clear skipped_ms, move next.
pub fn fire_trigger(&mut self, id: u32, title: &str, now_ms: u64, next_ms: u64) -> Result<Fired>;
/// As fire_trigger, but ignores due time and enabled, and leaves next_run_ms alone.
pub fn run_trigger_now(&mut self, id: u32, title: &str, now_ms: u64) -> Result<Fired>;
pub fn archive_ticket(&mut self, project: &str, id: u32) -> Result<()>;
```

The spec stores the last result. This plan stores only the last ticket's id and works the result out when listing, so it can't go stale.

- [ ] **Step 1: Write failing tests for `next_due` and `validate`** in `trigger.rs`. Build times with jiff in the named zone.

| Test | Schedule, zone, now | Expected |
|---|---|---|
| `hours_from_now_without_anchor` | Hours 6, now 10:00 | 16:00 |
| `hours_keep_their_anchor_after_downtime` | Hours 6, prev due 04:00, now 17:30 | 22:00 |
| `days_later_today` / `days_tomorrow_when_passed` | all 7 at 02:00, now 01:00 / 02:00 exactly | today 02:00 / tomorrow 02:00 |
| `weekdays_skip_the_weekend` | 1-5 at 06:00, now Fri 07:00 | Mon 06:00 |
| `crosses_year_end` | all 7 at 02:00, now 31 Dec 03:00 | 1 Jan 02:00 |
| `spring_gap_shifts` | all 7 at 01:30, Europe/London, now 2027-03-28 00:00 | 02:30 BST that day |
| `autumn_repeat_runs_once` | all 7 at 01:30, Europe/London, now = first 01:30 on 2027-10-31 | 01:30 on 1 Nov |

`validate` rejects: `n` 0 and 169, no days, day 0 or 8, `at` of `"25:00"`, `"2:00"` and `""`.

- [ ] **Step 2: Run** `cargo test -p hmux-runtime trigger` and see it fail to compile.
- [ ] **Step 3: Implement** the types and `next_due`. For `Days`, try today and the next 7 dates and take the first instant after `now_ms`; jiff's default ("compatible") handling gives the daylight-saving results above.
- [ ] **Step 4: Write failing db tests:** `trigger_round_trips`; `fire_creates_ticket_and_moves_due` (title, description and acceptance copied, `created_by == CreatedBy::Trigger(id)`, `proposed == false`); `fire_twice_creates_one` (second call is `NotDue`); `fire_skips_while_last_ticket_open` for Backlog and Blocked; `fire_after_last_ticket_deleted_creates`; `fire_after_last_ticket_archived_creates`; `failed_fire_changes_nothing` (drop the `tickets` table first; `next_run_ms` is unchanged); `run_now_leaves_due_time`; `migrates_from_previous_version` (follow the existing migration tests). Extend the `CreatedBy` round-trip test in `mod.rs`, including `"trigger:x"` read as `User`.
- [ ] **Step 5: Implement storage.** Append one migration:

```sql
CREATE TABLE triggers (
    id INTEGER PRIMARY KEY AUTOINCREMENT, project_id TEXT NOT NULL, name TEXT NOT NULL,
    kind TEXT NOT NULL DEFAULT 'schedule', spec TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '', acceptance TEXT NOT NULL DEFAULT '',
    enabled INTEGER NOT NULL DEFAULT 1, next_run_ms INTEGER,
    last_ticket_id INTEGER, last_ms INTEGER, skipped_ms INTEGER
);
CREATE INDEX triggers_project ON triggers (project_id);
```

Move the body of `Db::create_ticket` into `fn insert_ticket(conn: &Connection, project: &str, t: NewTicket, now_ms: u64) -> Result<Ticket>` so `create_ticket` and the fire functions share it inside their own transactions.

- [ ] **Step 6: Run** `cargo test -p hmux-runtime tickets`. Expected: PASS.
- [ ] **Step 7: Commit** `feat(tickets): schedules and when they are due`

### Task 2: Create tickets when due

**Files:**
- Create: `crates/hmux-runtime/src/tickets/trigger_run.rs` (`impl TicketEngine`), `tickets/tests/trigger_tests.rs`
- Modify: `tickets/mod.rs`, `tickets/engine.rs` (`Inner.trigger_zone: Mutex<Option<TimeZone>>`), `tickets/host.rs`, `tickets/tests/fake_host.rs`, `boot.rs`

**Interfaces:**
- Consumes: Task 1.
- Produces:

```rust
// TicketHost
fn time_zone(&self) -> jiff::tz::TimeZone { jiff::tz::TimeZone::system() }
// FakeHost: `zone: Mutex<TimeZone>` (starts as UTC) and `set_now(ms: u64)`
// TicketEngine
pub fn trigger_tick(&self);
pub fn trigger_create(&self, project: &str, i: TriggerInput) -> Result<Trigger>;
pub fn trigger_update(&self, project: &str, id: u32, i: TriggerInput) -> Result<Trigger>;
pub fn trigger_delete(&self, project: &str, id: u32) -> Result<()>;
pub fn trigger_run_now(&self, project: &str, id: u32) -> Result<Ticket>;
```

- [ ] **Step 1: Write failing tests:**
  - `due_schedule_creates_and_starts_a_ticket`: titled `Nightly QA · 27 Dec`, In Progress after the tick.
  - `long_downtime_creates_one`: three days late gives one ticket and a next time in the future.
  - `blocked_last_ticket_skips`: no new ticket, `skipped_ms` set, due time moved.
  - `off_does_nothing`, and `switching_on_does_not_catch_up`: next time is after now.
  - `usage_limit_leaves_it_in_backlog` and `auto_start_off_leaves_it_in_backlog`.
  - `text_edit_keeps_the_due_time` and `new_schedule_moves_it`, both with `Hours`.
  - `zone_change_moves_future_day_schedules`: UTC to America/New_York moves 02:00; an overdue one still fires once; `Hours` doesn't move.
  - `removed_workspace_creates_nothing`: `project_dir` is `None`; nothing changes and nothing is logged.
  - `run_now_refuses_while_open`: error `T-1 is not done yet`. `run_now_works_while_off`.
  - `empty_name_is_refused`: error `Give the schedule a name`.
- [ ] **Step 2: Run** `cargo test -p hmux-runtime trigger_tests`. Expected: compile failure.
- [ ] **Step 3: Implement.**
  - `trigger_tick`: read the zone. If it differs from the remembered one (or none is remembered), recompute the next time of enabled `Days` schedules that aren't due yet. Then fire each enabled one whose time has come and whose `project_dir` is `Some`. Call `self.after(project)` once per changed project, with the lock released. One schedule's failure is logged and doesn't stop the others.
  - Title: name, ` · `, then the date as `%-d %b` in the host zone.
  - `trigger_update`: recompute the next time only when `schedule` changed or `enabled` went from off to on; off sets it to `None`.
  - Every change calls `host().board_changed(project)`.
  - `boot::start_session_watch`: call `engine.trigger_tick()` after `engine.limit_tick()`.
- [ ] **Step 4: Run** `cargo test -p hmux-runtime tickets`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(tickets): create tickets when a schedule is due`

### Task 3: "Nothing to do"

**Files:**
- Modify: `tickets/machine.rs`, `tickets/effects.rs`, `tickets/tools.rs`, `tickets/prompt.rs`, `acp_runtime/mod.rs` (`TicketTools`), `acp_runtime/subagents.rs`, `crates/hmux-hook/src/mcp.rs`
- Test: in those files, and `tickets/tests/tools_tests.rs`

**Interfaces:**
- Consumes: `CreatedBy::Trigger`, `Db::archive_ticket`.
- Produces: `Input::NothingToDo { reason: String }` (name `nothing_to_do`), `Effect::ArchiveTicket`, `TicketTools::is_scheduled_agent(&self, agent_id: &str) -> bool` (default false), MCP feature `scheduled`, run outcome `"nothing_to_do"`, ticket event `nothing_to_do` with `{"reason"}`.

- [ ] **Step 1: Write failing tests.**
  - Machine: `nothing_to_do_finishes`: from In Progress on a `Trigger` ticket goes to Done; effects are exactly `ArchiveTab`, `RemoveWorktree { delete_branch: true }`, `ArchiveTicket` (no `Merge`, `RunChecks`, `StartReviewer`, `Notify` or `FlagBehindBaseOthers`), whatever `archive_tab_on_done` says. `nothing_to_do_not_allowed`: on a `User` ticket, while checks run, and from Review.
  - Machine: a `Trigger` ticket submitted without commits is nudged with `Make at least one commit, or call ticket_nothing_to_do if there was nothing to change.` Other tickets keep today's text.
  - Tools: `nothing_to_do_cleans_up`: worktree and branch gone, ticket off `db.tickets()`, still found by `db.ticket()`. Refusals, each leaving the ticket In Progress:

| Case | Error |
|---|---|
| ordinary ticket | `Only a scheduled ticket can end with nothing to do.` |
| blank reason | `Say what you checked and why nothing needs changing.` |
| commits | `Your branch has commits: call ticket_submit_for_review.` |
| uncommitted changes | `You have uncommitted changes: commit and submit them, or discard them first.` |

  - Tools: `late_agent_events_change_nothing`: `TurnEnded` and `Exited` after it leave the ticket Done and archived.
  - Hook: `nothing_to_do_only_when_scheduled`: listed for `tickets,scheduled`, not for `tickets`, `scheduled` or `review,scheduled`.
  - Prompt: a scheduled ticket's first prompt names `ticket_nothing_to_do`, also with a custom `prompt_template`; an ordinary ticket's doesn't.
- [ ] **Step 2: Run** `cargo test -p hmux-runtime nothing_to_do; cargo test -p hmux-hook nothing_to_do`. Expected: FAIL.
- [ ] **Step 3: Implement.** Run the git checks in the tool before the input, as `tool_submit` does. Append the prompt text after rendering the first prompt, so custom templates get it too:

> This ticket was created by a schedule. Do the check it describes first. If nothing needs changing, call `ticket_nothing_to_do` with what you checked; don't make a change just to have one.

Tool description: "End this scheduled ticket when the check found nothing to change. Only with no commits and no uncommitted changes. This closes the ticket and your tab." One required string, `reason`.

- [ ] **Step 4: Run** `cargo test -p hmux-runtime; cargo test -p hmux-hook`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(tickets): a scheduled ticket can end with nothing to do`

### Task 4: Commands

**Files:**
- Modify: `tickets/commands.rs`, `api/tickets.rs`, `api/mod.rs` (`rpc_commands!`), `src-tauri/src/ticket_cmds.rs`, `src-tauri/src/lib.rs`
- Test: `tickets/commands_tests.rs`, `api/tests.rs`

**Interfaces, produces** (JSON is camelCase; every command takes `workspaceId`):

| Command | Other arguments | Returns |
|---|---|---|
| `trigger_list` | | `TriggersDto` |
| `trigger_create` | `input` | `TriggerDto` |
| `trigger_update` | `id`, `input` | `TriggerDto` |
| `trigger_delete` | `id` | nothing |
| `trigger_run_now` | `id` | nothing |
| `trigger_preview` | `schedule` | next time in ms, or the validation error |

```rust
pub struct TriggersDto { pub triggers: Vec<TriggerDto>, pub time_zone: Option<String>, pub unattended: bool, pub auto_start: bool }
pub struct TriggerDto { pub id: u32, pub name: String, pub schedule: Schedule, pub description: String, pub acceptance: String, pub enabled: bool, pub next_run_ms: Option<u64>, pub skipped_ms: Option<u64>, pub last: Option<TriggerLastDto> }
/// `result`: waiting | running | needs_you | review | merged | nothing_to_do
pub struct TriggerLastDto { pub ticket_id: u32, pub label: String, pub result: String, pub ms: u64, pub reason: Option<String> }
```

- `unattended`: Bypass permissions, reviewer on and auto-merge on, from the effective config.
- `last` is `None` when the ticket was deleted. `ms` is when the ticket last changed. `reason` comes from the `nothing_to_do` event.

- [ ] **Step 1: Write failing tests:** `trigger_list_reports_each_result` (all six), `trigger_last_gone_after_delete`, `unattended_needs_all_three`, `trigger_commands_check_the_workspace` (another workspace's id fails with `no such schedule`), and an `api/tests.rs` create, list and delete over RPC.
- [ ] **Step 2: Run** `cargo test -p hmux-runtime trigger`. Expected: FAIL.
- [ ] **Step 3: Implement** and register all six in both places.
- [ ] **Step 4: Run** `cargo test -p hmux-runtime; cargo check -p hmux-daemon; cargo check --manifest-path src-tauri/Cargo.toml`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(tickets): commands for schedules`

### Task 5: Schedules button and list

**Files:**
- Create: `ui/src/app/board/schedules.service.ts`, `schedule-text.ts`, `schedules-menu.component.ts`, each with a spec
- Modify: `ui/src/app/api.service.ts`, `mock-api.ts`, `board/board.component.ts` and its spec, `docs/design/DESIGN.md` (a **Schedules** pattern entry)

**Interfaces:**
- Consumes: Task 4's commands, as `HmuxApi.triggerList`, `triggerCreate`, `triggerUpdate`, `triggerDelete`, `triggerRunNow`, `triggerPreview`.
- Produces:

```ts
export type ScheduleDto = { every: 'hours'; n: number } | { every: 'days'; days: number[]; at: string };
export function scheduleText(s: ScheduleDto): string;
export function whenText(ms: number, now: number, timeZone: string | null): string;
export function resultText(t: TriggerDto, now: number, timeZone: string | null): { text: string; needsYou: boolean } | null;
// SchedulesService: data = signal<TriggersDto | null>; stuck = computed<boolean>; open(ws); close(); refetch()
// <hmx-schedules-menu>: outputs edit(TriggerDto), add(), closed()
```

- [ ] **Step 1: Write failing text tests.** `scheduleText`: `Every hour`, `Every 6 hours`, `Every day at 02:00`, `Weekdays at 06:00`, `Mondays at 06:00`, `Mon, Thu at 06:00`. `whenText`: `Today 14:00`, `Tomorrow 02:00`, `Mon 06:00` within a week, else `12 Jan 06:00`, with days counted in the given zone. `resultText`: `Nothing to do · today 02:14`, `T-88 merged · 20 Dec`, `T-93 needs you, so the next run waits` (needsYou true), `T-93 running`, `T-93 in review`, `T-93 waiting in Backlog`, and null when it never ran.
- [ ] **Step 2: Write failing component tests:** the button sits left of New ticket on a git board and opens the list; a switch calls `triggerUpdate` with only `enabled` changed; a click on a row emits `edit`; Esc and an outside click close it and focus goes back to the button; `stuck` adds the amber class; `board-changed` for this workspace refetches; a failed `triggerList` hides the button and reports nothing; no schedules shows `No schedules yet` above Add schedule…; `autoStart: false` shows `Start tickets automatically is off, so new tickets wait in Backlog.`
- [ ] **Step 3: Run** `npm test -- --watch=false` in `ui/`. Expected: the new specs FAIL.
- [ ] **Step 4: Implement** to match option B: 410px `.hmx-pop`; a row has the name, schedule, last result, next time (`Off` when off) and a switch. The reason is the result line's `title`. Give `mock-api.ts` the mock's three schedules.
- [ ] **Step 5: Run** the UI tests and `npx tsc --noEmit -p tsconfig.app.json`. Expected: PASS.
- [ ] **Step 6: Commit** `feat(ui): schedules on the board`

### Task 6: The form

**Files:**
- Create: `ui/src/app/board/schedule-dialog.component.ts` and its spec
- Modify: `board.component.ts` (opens it from `edit` and `add`), `README.md` (Ticket board section), `docs/remote-daemon.md` (schedules run on the server, in its time zone), `docs/qa/QA.md`

**Interfaces:**
- Consumes: Task 5.
- Produces: `<hmx-schedule-dialog>` with inputs `workspaceId`, `workspaceName`, `trigger: TriggerDto | null`, and output `closed()`.

- [ ] **Step 1: Write failing tests:**
  - Hours, Every day, Weekdays and Days… map to the right `ScheduleDto` and back; `[1,2,3,4,5]` reopens as Weekdays, all seven as Every day.
  - A change to the schedule asks for a preview after 300 ms and shows `Next: tomorrow 02:00, this Mac’s time`, or `, the server’s time` for a remote workspace. A stale preview never replaces a newer one.
  - An empty name, or Days… with no day picked, disables Save. A command error shows in the form, which stays open with its text.
  - `unattended` shows `Runs commands without asking and merges by itself (your board settings).` in `--st-needs-you`.
  - Run now and Delete… show only when editing. Delete asks through `confirmAction`. Run now is disabled with unsaved edits; its error shows in the form.
  - Focus starts in Name and stays in the dialog; Esc closes.
- [ ] **Step 2: Run** the UI tests. Expected: FAIL.
- [ ] **Step 3: Implement** to match the mock, with the `.hmx-modal` backdrop and focus handling of `remote-connect-dialog.component.ts`. Defaults: Every day at 02:00, on.
- [ ] **Step 4: Look at it.** Run `ng serve`, open `?mock=1` in headless Chrome, and compare screenshots of the list and the form, dark and light, with the mock. Fix what differs.
- [ ] **Step 5: Write the docs**, and add these to `QA.md` as "not run": an hourly schedule in hmux QA, Run now, a run that finds nothing, a time missed while hmux was closed, and a remote workspace.
- [ ] **Step 6: Run everything once:** `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, and in `ui/`: `npx tsc --noEmit -p tsconfig.app.json`, `npm test -- --watch=false`, `npm run build`. Expected: all pass.
- [ ] **Step 7: Commit** `feat(ui): add and edit schedules`
