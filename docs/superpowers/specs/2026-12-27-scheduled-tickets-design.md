# Scheduled tickets: design

Status: approved by the owner 2026-12-27. Look: option B of `docs/design/scheduled-tickets-mock.html` (a Schedules button in the board header).

## Intent

hmux should run agents 24/7. The board already takes a ticket from start to merge without help, but only the owner, an agent or a chat can create one, so agents run out of work. A schedule creates tickets by itself: nightly QA, dependency updates, a weekly security pass.

Scheduled work often finds nothing to change. Today such a ticket can't finish: a submit without commits is rejected (`require_commits_to_submit`). It needs a clean way to end.

## Goals

- The owner sets up a schedule per workspace: a name, when, and what the agent should do.
- When it is due, a ticket is created and goes through the normal board: slots, usage limit hold, checks, reviewer, merge.
- An agent with nothing to change can close its scheduled ticket, with a reason.
- Same behaviour in the desktop app and `hmux-daemon`.

## Non-goals (this slice)

- Other sources: polling a command (GitHub issues, failed CI) and webhooks. Command polling is the likely next slice.
- Board tools that let Claude create schedules.
- Phone alerts.
- Cron syntax, or a schedule more often than hourly.
- Scheduled epics.

## Anti-goals

- Tickets piling up, from a stuck run or after the machine was off.
- Two tickets for one due time.
- An ordinary ticket's agent using "nothing to do" to get out of its work.
- A Done column full of "found nothing".

## Approaches

| | Approach | Trade-off |
|---|---|---|
| **A (picked)** | hmux checks for due schedules in its own 2-second loop and creates tickets | Works the same in the app and the daemon and reuses the whole board. Runs only while hmux runs. |
| B | System cron or launchd calls an `hmux ticket create` command | Little code, but setup on every machine, not visible in the app, and hmux must be running anyway. |
| C | A long-lived agent that decides when to start work | Flexible, but uses quota to wait, and its context drifts. |

The owner agreed to A on 2026-12-27.

## Behaviour

### When

Every N hours, every day, weekdays, or chosen days of the week, with a time of day. Times are in the host machine's time zone; for a remote workspace that is the server's, and the form says so.

- **Machine or hmux was off:** one ticket when it is back, however many times were missed.
- **Previous ticket not Done:** skip this time and record why. A blocked run therefore stops its own schedule until the owner deals with it, and the normal "needs you" alert has already gone out. A deleted ticket counts as finished; one reset to Backlog doesn't.
- **Daylight saving:** a time that doesn't exist that day runs at the shifted time; one that happens twice runs once.
- **Usage limit hit:** the ticket is created and waits in Backlog, as any ticket does.
- **"Start tickets automatically" is off:** the ticket is created and waits for the owner. The schedule says so.
- **Off switch:** no tickets while off. Switching back on waits for the next due time and doesn't catch up.
- **Run now:** creates the ticket at once, if the previous one is Done, and leaves the next due time alone.
- **Deleting a schedule** leaves its tickets.

### Nothing to do

A new agent tool, `ticket_nothing_to_do(reason)`:

- Offered only on tickets a schedule created. On any other ticket it is refused.
- Refused if the worktree has uncommitted changes or the branch has commits: those go through `ticket_submit_for_review`.
- The reason is required.
- The ticket goes straight to Done, with no checks, reviewer or merge. The tab is archived and the worktree and branch are removed.
- The ticket is archived too, so it doesn't fill the Done column. The schedule shows it as its last result: "Nothing to do · 02:14".

The prompt of a scheduled ticket tells the agent about the tool, and to use it only after doing the check.

## Design

- **Storage:** a new migration in `tickets/db.rs` adds `triggers`: project, name, kind (`schedule` only, for now), spec (JSON), description, acceptance, enabled, next due time, last ticket, last result and its time. The kind leaves room for command polling.
- **Origin:** `CreatedBy::Trigger(id)`, stored as `trigger:<n>`. It decides who may use `ticket_nothing_to_do`.
- **Next due time:** a pure function of the spec, the time zone and now.
- **Tick:** `engine.trigger_tick()`, called next to `limit_tick()` in `boot::start_session_watch`. For each due schedule, one database transaction creates the ticket (or records the skip) and moves the due time on, so a crash can't create it twice. `after(project)` then runs outside the database lock, as in `create`. `Db::create_ticket` opens its own transaction today, so its body has to become callable from inside another.
- **State machine:** a new input, `NothingToDo { reason }`, allowed where `Submit` is. It reuses the `MergeOk` cleanup but always deletes the branch and flags no other tickets, since the base didn't move. The run ends as `nothing_to_do`.
- **Commands:** list, create, update, delete and run now, for local and remote workspaces.
- **Ticket title:** the schedule's name and the date, for example "Nightly QA · 27 Dec".

## Safety

Scheduled tickets use the board's permission mode and auto-merge. With Bypass permissions and auto-merge both on, a schedule changes the base branch while nobody watches. The form says so in one line when both are on. It is a warning, not a block: the text comes from the owner, not from outside. That changes with command polling, which needs its own decision.

## Calls I made (approved with the design)

- No cron syntax: four choices instead.
- One catch-up ticket after downtime, not zero.
- No daily cap or pause after failures. I suggested both earlier; the "previous ticket not Done" rule and the hourly minimum already cover them.
- "Nothing to do" tickets are archived straight away and send no alert.
- The user-facing word is "schedule"; "trigger" stays in the code.

## Left to the builder

- The date library. `jiff` and `chrono` are both in `Cargo.lock` through other crates; `hmux-runtime` uses neither yet.
- How a removed workspace's schedules are cleaned up, in line with its tickets.
- The exact prompt wording.

## Tests

- Next due time: each choice, month and year ends, both daylight-saving changes.
- Tick: due once creates one ticket; long downtime creates one; previous ticket not Done skips and records it; off does nothing; two ticks for one due time create one.
- The ticket and the new due time are saved together or not at all.
- `ticket_nothing_to_do`: works on a scheduled ticket; refused for an ordinary ticket, with commits, with uncommitted changes, and without a reason. The worktree, branch and tab are gone afterwards.
- A database from the previous version migrates.
- By hand in hmux QA: an hourly schedule, Run now, and a run that finds nothing.
