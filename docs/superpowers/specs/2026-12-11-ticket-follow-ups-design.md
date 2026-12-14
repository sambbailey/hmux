# Ticket follow-ups: design

Status: draft for approval. Date: 2026-12-11. Builds on plan-first tickets (`2026-12-09-plan-first-tickets-design.md`) and zero-intervention tickets (T-90).

## Intent

Tickets now run end to end without the owner. When the owner later finds an issue in something a ticket built and merged, they want to send the fix back to *that* ticket's agent, which still remembers what it built and why, instead of re-explaining everything to a fresh agent.

Why: re-explaining context costs the owner time, and a fresh agent re-derives (or mis-derives) decisions the original already made.

## Goals

- A Done ticket has a **Follow up** action. The owner describes the issue (text plus optional screenshots).
- This creates a linked follow-up ticket that runs the normal pipeline: worktree, checks, review, merge.
- The follow-up's agent resumes the original agent's Claude session, so it has the full prior conversation.
- When the session can't be resumed, the agent starts fresh with a briefing built from the ticket's record.
- Follow-ups chain: a follow-up of a follow-up resumes the newest session in the chain.

## Non-goals

- A plain "chat with the old agent" tab outside the pipeline (option A in discussion). It may come later.
- Reopening the Done ticket itself. Done stays terminal; the follow-up is a new ticket.
- Running two follow-ups of the same ticket at once.
- Follow-ups of epics in this version (the lead's session is a different shape). Flat tasks, and sub-tasks once their epic is Done.
- The reviewer-raised follow-up tickets counted by `Run.review_raised`. That is a different thing (new tickets a reviewer files); this design doesn't touch it.

## Anti-goals

- A follow-up that silently starts without the old context and doesn't say so. The owner must see whether it resumed or used a briefing.
- Fixes landing on master without review.
- Depending on Claude Code's private session-file layout (e.g. copying `~/.claude/projects/<slug>/<id>.jsonl`).

## Current state (2026-12-11)

- Done is terminal; `ManualMove` out of Done is rejected (`tickets/machine.rs`, `illegal_drag_rejected`).
- On finish, `Effect::ArchiveTab` → `archive_tab` (`tickets/host.rs:316`) stops the adapter and removes the agent. Claude's transcript stays on disk, but the ACP session id lives only on the agent (`hmux-core/src/store.rs:756 set_acp_session_id`), so it is lost.
- The `Run` row (`tickets/mod.rs:285`, table `ticket_runs`) keeps `agent_id`, `branch`, `worktree_path`, `base_sha`, `outcome`.
- Reconnecting already works: on `initialize`, a tab with a session id sends `session/load` with its `cwd` (`acp_runtime/messages.rs:319`).
- Worktrees: `worktree::create_from` (`acp_runtime/worktree.rs:94`) picks `<root>/<last branch segment>[-n]`. It cannot target a given path.

## Approaches

1. **Same worktree path (picked by the owner).** Save the session id on the run. The follow-up recreates its worktree at the original run's `worktree_path`, on a new branch off the base branch, and its tab `session/load`s the saved id with that cwd. Claude Code finds the session because the cwd matches. Only hmux-controlled paths are involved. Cost: two follow-ups of one ticket can't run at once (same path).
2. Copy the session file into the follow-up's own worktree slug, then load. Parallel follow-ups, but depends on Claude Code's internal storage. Rejected (anti-goal).
3. Briefing only. Always works and is cheap, but loses the reasoning the owner wants. Kept as the **fallback** (builder's call, confirmed in design).

## Design

### Data

- `ticket_runs` gains `session_id TEXT` (nullable). Written when the run's agent is archived: read the agent's ACP session id *before* `remove_agent`. Also written whenever the session id changes during the run, so a crash before archive doesn't lose it.
- `tickets` gains `follows INTEGER` (nullable): the id of the Done ticket this follows up. Shown as `T-90 → follow-up of T-88` on the card and page.
- Label: follow-ups get normal ids (`T-91`). The link carries the relationship. No new numbering scheme.

### Creating a follow-up

- UI: **Follow up** on a Done task's ticket page / drawer. Opens the ticket-draft form prefilled: title `Follow-up: <original title>`, description empty (the owner writes the issue), screenshots allowed.
- MCP: `board_follow_up { id, text }` for chat agents, behind the usual board confirm.
- The follow-up is created in **In Progress** and starts immediately, with no planning stage (see Open questions).
- Guard: refuse if the original isn't Done, is an epic, is a sub-task whose epic isn't Done, or already has a follow-up in progress (same worktree path).
- A follow-up is always a **flat task** off the project base branch, even when the original was a sub-task (its work is on the base branch once the epic is Done). `follows` does not set `parent_id`. *(Builder's call.)*
- Screenshots use the existing `Ticket.screenshots` field and go with the first prompt as for any ticket; `board_follow_up` takes the same optional screenshot paths as `board_create`.

### Starting the run

In `start_run` (`tickets/effects.rs` ~540), when `ticket.follows` is set:

1. Find the **resume source**: walk the `follows` chain to the newest Done ticket whose `db.last_run` (the run that merged; a reset ends earlier runs) has a `session_id`. Its run's `worktree_path` is the target path. *(Builder's call.)* A run keeps one agent tab for its life (model switches reuse it); capturing the session id on every change keeps it current.
2. Create the worktree **at that path** on a new branch (the follow-up's own `branch_name`, so no clash with a kept original branch) off the project base branch. Needs a `worktree::create_at(repo, path, branch, start_point)` variant. If the path is occupied (e.g. a later ticket took that slug), **don't block**: use a normal `create_from` worktree and take the briefing fallback. *(Builder's call: zero-intervention beats a blocked card.)*
3. Create the tab with the saved session id preset on its ACP info, so the existing `initialize` → `session/load` path resumes it. `force_new` stays false.
4. First prompt: the follow-up prompt template (new, in `tickets/prompts/`). It says: this was merged, here's the issue the owner found, your branch is fresh off `<base>` containing your merged work, fix it, report as usual.

### Fallback: briefing

If there is no session id, the agent kind can't load sessions (`load_supported` false, e.g. Cursor), or `session/load` errors:

- Start a fresh session (`force_new`) in the same worktree.
- The first prompt prepends a briefing: original title, description, design, plan steps with their notes, the merge commit's diff stat and subject, and the last review result.
- The ticket records which path was taken (`sub_status`/progress line: "resumed T-88's session" or "fresh agent, briefed from T-88"), visible on the card.

Detecting a `session/load` failure after the tab is created needs a signal from the ACP runtime back to the ticket engine (the load error currently surfaces only in the tab). The card says "resuming T-88's session…" until the load succeeds, and switches to "resumed" or "fresh agent, briefed" from that signal, never assuming success. On failure the tab is restarted with `force_new` and the briefing prompt. *(Builder's call; mechanism left to the builder.)*

### Pipeline after start

Unchanged: checks, reviewer, merge, archive. The reviewer gets the owner's issue text as the acceptance for this ticket. On archive, the follow-up's run saves its own session id, which becomes the source for any later follow-up.

### UI

- Ticket page/drawer of a Done task: **Follow up** button (`.hmx-pill`), next to existing actions.
- Card of a follow-up: small `.hmx-tag` "follow-up of T-88" (clickable). The Done ticket shows "followed up by T-91".
- Per `docs/design/DESIGN.md`: theme tokens, no accent at rest.

## Cost note

A resumed session replays its whole conversation; the first turn is expensive. Claude Code auto-compacts long sessions. No extra handling.

## Open questions (for the owner)

- Planning: should follow-ups skip planning (the issue text is the contract), or should the resumed agent first propose plan steps for approval like other tickets?

## Left to the builder

- Exact migration and schema wiring; where the session id gets captured during the run.
- `create_at` implementation and handling a stale directory at the path.
- The load-failure → fallback signal.
- Prompt wording.
- Tests: chain resolution, guard cases, fallback selection, session id saved on archive (fake host).

## Verify early

Step 1 of the plan should confirm that `claude-agent-acp`'s `session/load` resumes a session whose original worktree was deleted and then recreated at the same path on a different branch. If it doesn't, stop and revisit approach 2.
