# Tickets that start after their parent: Design

**Date:** 2026-12-04
**Status:** Short design for owner approval. Small change; no builder check.

**Since T-42:** "start after" is a list of tickets and local branches (finished when merged), not one parent ticket.

## Intent

An agent working on a ticket can create follow-up tickets (`ticket_create`). Today a follow-up that is not held starts as soon as a slot is free, branching from base before the parent's change is merged. If the follow-up depends on the parent's change it builds on stale code. Let the agent mark such a ticket so it only starts once its parent is Done (merged).

## Decision (owner)

The agent decides per ticket, with a flag on the `ticket_create` tool. Not a board-wide setting.

## Goals

- `ticket_create` accepts an optional boolean `after_this` (default false). When true, the new ticket records its parent (the creating ticket) as the one it starts after.
- The scheduler never auto-starts a Backlog ticket whose parent is not Done. Done means merged into base, which is when the child's branch will contain the parent's change.
- When the parent reaches Done, the waiting ticket starts through the normal scheduler path (still subject to `max_concurrent`, `auto_start` and `proposed`).
- The board shows the wait: a "after T-N" tag on the card; in the drawer, "Starts after T-N" with a link to it, and a **Start now** action that overrides the wait.
- The agent's instructions and the tool description say when to set it: when the follow-up needs this ticket's changes merged first.

## Non-goals

- User-edited dependencies, several parents, or dependencies between arbitrary tickets (a chain still works: each ticket has one parent).
- Changing `board_create` (chat-created tickets) or the `proposed`/Hold behaviour.
- Auto-resolving a parent that never finishes (the owner starts the child manually).

## Approaches

| Approach | Verdict |
|---|---|
| **Per-ticket `starts_after` column, checked by the scheduler** | **Chosen.** One nullable column and one filter in `schedule_inner`; the existing "after a transition, schedule" path already runs when the parent is merged. |
| Board-wide "agent tickets wait for parent" setting | Rejected by the owner: too blunt; some follow-ups are independent. |
| A separate dependency table | Rejected: single parent only in v1, so a column is enough. |

## Design

- **Data:** new board migration appending `ALTER TABLE tickets ADD COLUMN starts_after INTEGER` (nullable ticket id in the same project) to `MIGRATIONS` in `src-tauri/src/tickets/db.rs` (this is board data, so the board's migration list is right). `Ticket` and `NewTicket` gain `starts_after: Option<u32>`; `TICKET_COLS`, row mapping, insert and update include it.
- **Tool:** `crates/hmux-hook/src/mcp.rs` `ticket_create` schema gains `after_this: boolean` with a description; `tools.rs` `tool_create` sets `starts_after: Some(run.ticket_id)` when true. The reply says "Created T-N. It will start after T-M is done." Default prompt (`prompt.rs`, the `ticket_create` line) adds the guidance.
- **Scheduler:** in `engine.rs` `schedule_inner`, the Backlog filter also requires the waiting condition to be clear: `starts_after` is `None`, or that ticket is Done, or it no longer exists (nothing to wait for). Parent in any other state (Backlog, InProgress, Blocked, Review) keeps the child waiting. A parent reset to Backlog or stopped keeps the child waiting until it is Done.
- **Manual start:** `ticket_start` (commands.rs ~L443) and the board tools' `board_start`/`board_move` still start a waiting ticket (the owner vouches for it) and clear `starts_after` so it never shows as waiting again.
- **DTO and UI:** `TicketDto` gains `startsAfter: number | null` and `waiting: boolean` (true when `starts_after` is set and that ticket is not Done). Ticket card: "after T-N" tag while waiting. Drawer: a line "Starts after T-N" (click opens it) and **Start now** while waiting. Mock board data gets a waiting ticket.
- **Events:** a ticket event records the dependency at creation and when it is cleared by a manual start, so the activity log explains why it did or did not start.

## Constraints

- A waiting ticket must not count against `max_concurrent` and must not block other Backlog tickets from starting.
- No schema change outside the one column; existing databases migrate in place.
- Launching the app can quit a running prod hmux: ask the owner before `npm run dev`, `dev:app`, `qa:app` or e2e scripts.
- Run the full suite once at the end, before pushing.

## Left to the builder

Exact DTO/field names beyond the above, tag styling within existing tag classes, event payload shape, copy of the drawer line.
