# Tickets That Start After Their Parent Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** An agent-created ticket flagged `after_this` is not auto-started until its parent ticket is Done (merged).

**Architecture:** One nullable `starts_after` column on `tickets`; `tool_create` sets it from a new `after_this` argument; `schedule_inner` skips Backlog tickets whose parent is not Done; the DTO, card and drawer show and override the wait.

**Tech Stack:** Rust (rusqlite board db, MCP tool in `crates/hmux-hook`), Angular standalone components, vitest.

**Spec:** `docs/superpowers/specs/2026-12-04-ticket-start-after-design.md`

## Global Constraints

- Column: `starts_after INTEGER` (nullable, ticket id in the same project), added as a new last entry in `MIGRATIONS` in `src-tauri/src/tickets/db.rs` (board data: the board's list is the right place).
- "Done" means `TicketState::Done` (merged). Parent in Backlog, InProgress, Blocked or Review keeps the child waiting. A parent that no longer exists means nothing to wait for.
- Manual start (`ticket_start` in `tickets/commands.rs`, `board_start`, `board_move` to in_progress) always works and clears `starts_after`.
- A waiting ticket does not count against `max_concurrent` and does not block other Backlog tickets.
- `proposed`, `auto_start` and `max_concurrent` behave exactly as before for everything else.
- Launching the app can quit a running prod hmux: ask the owner before any `npm run dev`, `dev:app`, `qa:app` or e2e script.
- Run the full suite (`npm test` at repo root) once at the end, before pushing.

## Review Focus

- **Parent merges while the child is waiting** → the child starts on that same transition without a restart. (Task 2 `child_starts_when_parent_is_merged`.)
- **Parent reset to Backlog, stopped or blocked** → child keeps waiting; nothing starts it early. (Task 2.)
- **Parent deleted or archived-while-Done** → deleted: child starts; archived Done: child starts. (Task 2.)
- **Waiting ticket at the top of Backlog with free slots** → the next ticket below it still starts. (Task 2 `waiting_ticket_does_not_block_others`.)
- **Existing database without the column** → migrates in place, old tickets have `starts_after = NULL`. (Task 1.)

---

## File Structure

| File | Responsibility |
|---|---|
| `src-tauri/src/tickets/db.rs`, `mod.rs` (modify) | Migration, `starts_after` on `Ticket` / `NewTicket`, row mapping, insert/update |
| `src-tauri/src/tickets/tools.rs`, `prompt.rs`, `crates/hmux-hook/src/mcp.rs` (modify) | `after_this` argument, reply text, agent guidance |
| `src-tauri/src/tickets/engine.rs`, `commands.rs`, `board_tools.rs` (modify) | Scheduler filter, manual-start clearing, events |
| `src-tauri/src/tickets/commands.rs` (modify) | `TicketDto.starts_after`, `waiting` |
| `ui/src/app/board/*` , `api.service.ts`, `mock-api.ts` (modify) | Card tag, drawer line and Start now, mock data |

---

### Task 1: Data model and migration

**Files:** Modify `src-tauri/src/tickets/db.rs` (`MIGRATIONS` ~L14-98, `TICKET_COLS`, `row_ticket`, insert/update ~L284/L373), `src-tauri/src/tickets/mod.rs` (`Ticket`, `NewTicket`)

**Interfaces:**
- Produces: `Ticket.starts_after: Option<u32>`, `NewTicket.starts_after: Option<u32>` (default `None` in every existing constructor); `Db` insert/update persist it.

- [ ] **Step 1: Write failing tests** in `db.rs`: `starts_after_roundtrips` (create with `Some(7)`, read back `Some(7)`, update to `None`, read back `None`); `old_database_without_column_migrates` (open a db at the previous schema version, reopen → rows have `starts_after == None`, version advanced).
- [ ] **Step 2: Run** `cargo test -p hmux tickets::db` — Expected: FAIL.
- [ ] **Step 3: Implement** the migration `ALTER TABLE tickets ADD COLUMN starts_after INTEGER;` and thread the field through `TICKET_COLS`, `row_ticket`, insert and update; fix every `NewTicket { .. }` and `Ticket { .. }` literal.
- [ ] **Step 4: Run** the same command — Expected: PASS.
- [ ] **Step 5: Commit** `feat(tickets): starts_after column`.

### Task 2: Scheduler waits for the parent

**Files:** Modify `src-tauri/src/tickets/engine.rs` (`schedule_inner` ~L310-345), `src-tauri/src/tickets/commands.rs` (manual start ~L443), `src-tauri/src/tickets/board_tools.rs` (`board_start`/`board_move` paths)

**Interfaces:**
- Consumes: `Ticket.starts_after` (Task 1).
- Produces: `fn is_waiting(t: &Ticket, all: &[Ticket]) -> bool` (true when `starts_after` is `Some(n)` and a ticket `n` exists whose state is not `Done`), used by the scheduler and the DTO; manual start clears `starts_after` and appends a ticket event `start_after_cleared`.

- [ ] **Step 1: Write failing tests** (engine tests with the existing fake host):
  - `waiting_ticket_is_not_auto_started`: parent InProgress, child Backlog with `starts_after` → not started.
  - `child_starts_when_parent_is_merged` (Review Focus): merge the parent → child InProgress after the same transition.
  - `child_keeps_waiting_while_parent_is_blocked_review_or_reset`.
  - `deleted_or_archived_done_parent_releases_child`.
  - `waiting_ticket_does_not_block_others`: waiting ticket first, ordinary ticket second, free slot → second starts.
  - `waiting_ticket_does_not_use_a_slot`.
  - `manual_start_overrides_and_clears_the_wait`: `ticket_start` on a waiting child → InProgress, `starts_after == None`, event `start_after_cleared` recorded.
  - `proposed_waiting_ticket_stays_parked_after_parent_done`.
- [ ] **Step 2: Run** `cargo test -p hmux tickets::` — Expected: FAIL.
- [ ] **Step 3: Implement** `is_waiting` and add `&& !is_waiting(t, &tickets)` to the Backlog filter in `schedule_inner`; clear the field on manual start paths. Confirm the merge-to-Done transition already reaches `after()` → `schedule_inner` (add the call if not).
- [ ] **Step 4: Run** — Expected: PASS.
- [ ] **Step 5: Commit** `feat(tickets): auto-start waits for the parent ticket`.

### Task 3: The `after_this` flag and agent guidance

**Files:** Modify `crates/hmux-hook/src/mcp.rs` (`ticket_create` schema ~L102), `src-tauri/src/tickets/tools.rs` (`tool_create` ~L158-205), `src-tauri/src/tickets/prompt.rs` (`DEFAULT_PROMPT` ~L23), matching tests

**Interfaces:**
- Consumes: `NewTicket.starts_after` (Task 1).
- Produces: `ticket_create` argument `after_this: boolean` (optional, default false); description text: `Set true when this follow-up needs the current ticket's changes merged first; it will not start until then.`

- [ ] **Step 1: Write failing tests:** `tools_tests.rs` `create_with_after_this_records_the_parent` (new ticket `starts_after == Some(parent id)`, reply contains `It will start after T-<parent> is done.`); `create_without_flag_is_unchanged`; `create_with_after_this_in_hold_mode_is_still_proposed_and_waiting`; `mcp.rs` `ticket_create_schema_lists_after_this`; `prompt.rs` `default_prompt_mentions_after_this`.
- [ ] **Step 2: Run** `cargo test -p hmux tickets::tools` and `cargo test -p hmux-hook` — Expected: FAIL.
- [ ] **Step 3: Implement** the schema field, the argument read in `tool_create`, the reply text and the prompt line (`If a follow-up needs this ticket's changes merged first, pass after_this=true so it waits.`).
- [ ] **Step 4: Run** both — Expected: PASS.
- [ ] **Step 5: Commit** `feat(tickets): ticket_create after_this flag`.

### Task 4: DTO and board UI

**Files:** Modify `src-tauri/src/tickets/commands.rs` (`TicketDto` ~L34, `From` ~L180), `ui/src/app/api.service.ts` (ticket DTO), `ui/src/app/mock-api.ts`, `ui/src/app/board/ticket-card.component.ts` (~L56), `ui/src/app/board/ticket-drawer.component.ts` (~L418), their specs

**Interfaces:**
- Consumes: `is_waiting` (Task 2).
- Produces: `TicketDto { starts_after: Option<u32>, waiting: bool }` (camelCase `startsAfter`, `waiting`); TS mirrors; mock board includes one waiting ticket.

- [ ] **Step 1: Write failing tests:** Rust `ticket_dto_marks_waiting`; card `shows an "after T-N" tag while waiting and none otherwise`; drawer `shows "Starts after T-N" with a link that opens the parent`, `Start now starts the ticket and the line disappears`, `no line for a non-waiting ticket`.
- [ ] **Step 2: Run** `cargo test -p hmux ticket_dto` and `npm --prefix ui test -- --watch=false` — Expected: FAIL.
- [ ] **Step 3: Implement** DTO fields, the tag next to the existing `proposed` tag (existing `hmx-tag` class), the drawer line and **Start now** (reuses the existing start action), mock data. Theme tokens only, no hex literals.
- [ ] **Step 4: Run** both — Expected: PASS.
- [ ] **Step 5: Commit** `feat(board): show and override a ticket's wait`.

### Task 5: Full suite

- [ ] **Step 1: Run** `npm test` at the repo root — Expected: all green; fix failures, do not skip tests.
- [ ] **Step 2: Ask the owner** before launching any app build; with approval, check a waiting ticket on the board (tag, drawer line, Start now).
- [ ] **Step 3: Commit** any fixes `fix(tickets): <what>`.
