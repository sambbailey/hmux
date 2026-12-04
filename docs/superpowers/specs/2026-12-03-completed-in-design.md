# "Completed in" on Done tickets (short design)

## Intent
A Done ticket's card shows how long the agent actually worked on it, so the owner can see what a ticket cost. Time spent idle in Review (waiting on the owner) must not count. Review send-backs return the ticket to In Progress, so every round counts toward the total.

## Goals
- Done card shows "Completed in 1h 12m" at the bottom right.
- Value = sum of time spent in `in_progress` across all rounds.
- Works for tickets already Done (no backfill needed).

## Non-goals / anti-goals
- No live ticking on Done cards; value is static.
- No new column or migration; no second counter that can drift.
- Not shown for Backlog / In Progress / Blocked / Review (existing live timer stays as is).

## Constraints
- `Blocked` time is excluded (owner decision): the agent is waiting on the owner.
- Time in `in_progress` sub-statuses (running checks, merging) counts; they are the same state.

## Approaches
- **A. Derive from `ticket_events` (chosen).** Sum intervals between a `state` event `to=in_progress` and the next `state` event leaving `in_progress`. No schema change, covers old tickets, cannot drift.
- B. Stored `active_ms` column. Faster reads, but needs migration/backfill and corrupts silently if a transition is missed.
- C. `ticket_runs` start/end. Rejected: a run spans Review, so idle time would count.

## Design
- Backend: pure function `active_ms(events: &[EventRow], end_ms) -> u64` over the ticket's `state` events (`payload.from`/`payload.to`, `ms`). Open interval at end is closed at the Done transition's `ms` (a Done ticket has no open interval; if events end in `in_progress`, ignore the open tail). Called when building `TicketDto` for tickets with `state == done`; `None` otherwise.
- `TicketDto` gains `active_ms: Option<u64>` (`activeMs` in the UI DTO).
- Card (`ticket-card.component.ts`): when `state === 'done'` and `activeMs` is set, render "Completed in {formatElapsed}" in a bottom-right row, muted mono style matching `.time`.

## Left to the builder (my calls, flag if wrong)
- Reset to Backlog then restarted: intervals before the reset still count (the work was done). Revisit if reset should clear history.
- Manual moves into/out of `in_progress` are `state` events too, so they count naturally.
- A Done ticket with no recorded `in_progress` interval shows nothing rather than "0m".
- Reuse `formatElapsed` for formatting; check it handles hours/days.
- Tests: Rust unit tests for the interval sum (send-back loop, blocked excluded, review excluded); card spec for shown/hidden.
