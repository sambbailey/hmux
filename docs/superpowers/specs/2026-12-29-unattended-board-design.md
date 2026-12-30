# Unattended board: design

Status: approved by the owner on 2026-12-29. The owner picked option A of `docs/design/unattended-board-mock.html` on 2026-12-29.

## Intent

Tickets should run 24/7 with nobody stepping in, and stay debuggable while they do. The owner hears only about what really needs them. When something does stop, the log says what, for how long, why, and who settled it.

T-9 showed the gap: it passed review, then waited on uncommitted edits in the main checkout. That wait has no level and no alert, and it gives up after 15 minutes.

## What the log shows today (all workspaces, 2026-12-29)

- 105 merges. All 17 merge errors were uncommitted edits in the main checkout; there were 6 real conflicts.
- 33 questions, 9 "agent stopped without finishing", no permission blocks.
- All 8 questions that carried a level were 8 or higher. The board's level is 6, so every one reached the owner.
- 160 submissions, 160 with checks skipped: no check command is set, and reviewer auto-merge is on.

## Goals

- Every stop goes through the existing 1-11 scale or is retried by hmux. None waits silently.
- Every stop and every decision made without the owner is recorded, and can be read across tickets.
- Code is tested, combined with the latest base, before it reaches the base branch.
- One stopped ticket never holds up the others.
- The owner and other agents can keep editing anywhere, including the main checkout, while tickets merge.

## Non-goals

- An agent for merges that git or hmux can do cleanly (see Approaches).
- Pushing, releasing or deploying.
- Changes to how usage limits hold the queue.

## Anti-goals

- Losing, committing or stashing someone's uncommitted edits.
- Endless retries that burn quota.
- Agents rating a question low to avoid asking.

## Approaches

| | Approach | Trade-off |
|---|---|---|
| **A (picked)** | hmux settles mechanical stops in code; a merger agent starts only for a real conflict; the rest use the existing level scale and alerts | Reuses what exists, and costs tokens only when judgement is needed |
| B | A merger agent for every merge | Costs tokens and time on merges that need no judgement: 105 went through, with 6 real conflicts |
| C | A supervisor agent that watches the board and unblocks tickets | Flexible, but hard to debug, uses quota to wait, and can act on the wrong ticket |

The first draft left the merger for later. The owner asked for it on 2026-12-29: they will keep editing everywhere, so conflicts are normal and need a proper way through.

## Behaviour

### 1. The log

- **Stops:** each stop is recorded with its ticket, run, kind, level (if it has one), reason, start, end, how it ended, and who ended it (owner, agent or hmux). Kinds: question, permission, agent stopped, tab exited, checks, review rounds, reviewer failed, merge waiting, merge failed.
- **Decisions:** the existing `decided` event stays the record of what an agent settled itself. The agent's instructions also tell it to record any choice it would have asked about.
- **Link to the chat:** questions, decisions and stops keep the agent's id and the place in its chat, so the log can open it there.
- **Waiting merges:** one stop with a retry count, not a row every 30 seconds.
- **Deleted tickets:** their history is kept and marked deleted.
- **Stops view:** one list across the workspace's tickets, newest first, with open stops on top. It shows how long each lasted and who settled it, can be filtered by kind, and marks what is new since the owner last looked. This is the morning summary.
- **Copy debug report:** puts one ticket's full history on the clipboard as text.

The look is option A of `docs/design/unattended-board-mock.html`, picked by the owner on 2026-12-29: a Board | Stops switch in the board header with a list (open stops on top, then by day), a merger's result in the ticket drawer, and the Unattended switch in board settings.

### 2. Checks before every merge

- hmux's own board gets a check command: a script in `scripts/` that runs what CI runs for Rust and the UI, at low priority.
- Checks run one at a time across the machine, to keep CPU use down. A waiting ticket shows "waiting to run checks".
- They run on submit, and again before merging when the base has moved (`rerun_checks_before_merge` already does this).
- Unattended mode can't be switched on without a check command. The settings page says why.

### 3. Conflicts

Edits happen everywhere, all the time, so a conflict is normal work and not an error. There are two steps: hmux combines what it can, and a merger agent handles the rest.

#### Combining uncommitted edits

When the merge and the uncommitted edits touch the same file, hmux tries a three-way combine of the base version, the merged version and the local version.

- **Every such file combines cleanly:** the ticket merges. The local edits stay in place, still uncommitted, on top of the merged version.
- **Any file doesn't:** nothing is changed, and the merger agent takes over.
- **Treated as a clash, never combined by hmux:** staged changes to that file, binary files, untracked files, deleted or renamed files, symlinks and mode changes.

Safety rules:

- All files are combined before any is written.
- The local versions are backed up under the git directory first. After a crash, hmux restores them or finishes the merge.
- A file that changed since it was read stops the attempt, and the next retry starts again.

#### The merger agent

It works like a senior developer who is called in to sort out a conflict: it learns what both sides were trying to do before it touches the code. It starts only for a real conflict, on the stronger model, and closes when done.

**What it is given:**

- **The ticket:** description, acceptance criteria, plan, decisions, questions and answers, reviewer notes, and the agent's chat.
- **The other side:** the commits that conflict, and the tickets and chats they came from. For uncommitted edits: the edits themselves, when they were made, and the chat of the session that made them, if hmux can tell.
- **The code:** the common starting version, both versions, and the whole repo to read.
- **Past merges:** earlier conflicts in the same files and how they were settled.

It can message the ticket's agent, or the session that made the edits, when the reason for a change isn't clear.

**What it does:**

| Conflict with | Merger works on | Then |
|---|---|---|
| Committed work on the base branch | The ticket's branch, in its worktree | Checks, reviewer, merge |
| Someone's uncommitted edits | A copy of the clashing files | The ticket lands exactly as reviewed. The local files become the merger's version: the ticket's change plus those edits, still uncommitted |

So uncommitted work never reaches the base branch through a merge.

- **Work in progress:** while a clashing file is still being changed, hmux waits until it has been quiet for 2 minutes. If it changes while the merger works, the merger starts again from the new version.
- **Undo:** the local versions from before are kept for 7 days, and the ticket's history has an Undo for them.
- **Who made the edits:** that session is told which files changed and why. The owner sees it in the log.
- **Levels:** the merger rates each resolution on the same scale. Keeping both sides' behaviour is its own to settle. Having to drop or change what one side does is at least an 8. Losing work that can't be undone is a 10.
- **Its report:** what clashed, what each side wanted, what it chose and why. This is stored with the ticket.
- **If it can't settle it:** after 2 attempts the owner gets one alert with that report, and the ticket waits. hmux keeps checking, and merges by itself if the clash goes away.

The merger replaces sending a conflicting ticket back to its own agent, so there is one way conflicts are handled. In an epic, the lead still handles its sub-tasks' conflicts.

#### Settings

A new Merger section in board settings, after Reviewer and built the same way. The existing merge settings (style, message, re-run checks) stay under Git. Like the rest, each has a global default and can be changed per workspace.

While the merger handles committed work, "Rebase when behind base" has no effect, and its note says so.

| Setting | Default | Choices |
|---|---|---|
| Combine uncommitted edits | On | On, or Off: wait for a clean checkout |
| Merger agent | Every conflict | Every conflict, committed work only, or Off |
| Model and effort | The stronger (advisor) model | Any model and effort, as for the reviewer |
| Merger decides up to | Same as the board's level | 1 to 9; on the merger's own scale 10 always goes to the owner |
| Show me before changing my files | Off | On: the owner approves the result before local files change |
| Wait until files are quiet for | 2 minutes | 0 to 60 minutes |
| Attempts before alerting | 2 | 1 to 5 |
| Keep Undo for | 7 days | 1 to 30 days |
| Merger instructions | Built in | Editable text, as for the reviewer |

- **Merger off:** a conflict with committed work goes back to the ticket's own agent, as today. A clash with uncommitted edits waits, retries, and alerts after 15 minutes.
- **Changes apply to the next conflict**, including for tickets already running. A merger that has started finishes on the settings it began with.
- **Unattended mode** leaves these settings alone, except that "Merger decides up to" follows the board's level, at most 9, unless it was set by hand. The merger keeps its own 1 to 10 scale, where 10 is work that can't be undone. If "Show me before changing my files" is on, or the merger is off, the switch says that conflicts can still wait for the owner.
- **Safety rules are not settings:** the backup, never committing uncommitted edits, and re-running the checks and reviewer after the merger changes a ticket's branch.

This part applies to every board, not only unattended ones.

### 4. Unattended mode

One switch in board settings, off by default. While it is on:

| Stop | What happens | If that isn't enough |
|---|---|---|
| Question at level 1-9 | The agent decides and records why | - |
| Question at level 10 | The agent decides if the saved level is 10; otherwise alert and wait | - |
| Question at level 11 (must ask) | Alert; the ticket waits | - |
| Permission prompt | Refused after the usual wait; the agent is told to find another way or ask with a level | Becomes a question |
| Agent stopped without finishing | Resumed once on the stronger model | Alert |
| Tab exited | Restarted, at most twice per run | Alert |
| Checks keep failing | One more set of tries on the stronger model | Alert |
| Review rounds used up | One more round on the stronger model | Alert |
| Reviewer failed | A new reviewer, once | Alert |
| Merge failed for another reason | Retried 3 times, 5 minutes apart | Alert |
| hmux restarts | Tickets resume | - |

- The switch also turns on the reviewer and merging when it passes.
- "The stronger model" is the advisor model. With the advisor off, retries stay on the model the owner chose.
- A stopped ticket gives up its slot, as Blocked tickets do today.
- Turning the switch off restores the board's own settings. It affects running tickets straight away.

### Levels 10 and 11

Changed on 2026-12-30. Unattended uses the higher of 9 and the saved level.

- **10** is for changes on this Mac outside the ticket's worktree that the owner won't notice, can be undone and cost nothing. It is the agent's to decide only when the board's level is 10.
- **11 (Must ask)** always goes to the owner and needs a reason. The reasons, and what each covers, are in `crates/hmux-core/src/must_ask.rs`.

Picking between mocks is at most 9, so agents pick for themselves in unattended mode. The owner agreed to this on 2026-12-29. The mocks and the reason for the pick are recorded.

The reviewer reads the ticket's decisions and sends the ticket back if one should have been an 11.

The merger keeps its own 1 to 10 scale, where 10 is work that can't be undone.

## Order of work

One plan, in this order. Each part is useful by itself:

1. The log and the Stops view.
2. Checks before every merge.
3. Conflicts: combining uncommitted edits, then the merger agent.
4. Unattended mode and the level definitions.

## Where it touches

- `crates/hmux-runtime/src/tickets/`: `git.rs` (`merge_around_local_changes`), `merge.rs` (retry loop, starting the merger), `prompts/` (the merger's instructions), `machine.rs` (stops), `reconcile.rs` (restarts), `tools.rs` (`ticket_ask`), `config.rs`, `db.rs` (history, `delete_ticket`), `checks.rs`.
- `ui/src/app/board/`: board settings, ticket history, the new Stops view.

## Testing

- **Merge:** clean combine, clash, staged, binary, untracked and deleted files, a file edited mid-merge, and a crash at each step. Every test asserts that the local edits survive.
- **Merge settings:** each one off its default, a workspace overriding the global value, and a change while a ticket runs.
- **Merger:** both kinds of conflict, edits that change while it works, Undo, and giving up after 2 attempts. Also replay the 6 conflicts in the log where their commits still exist, and read the results.
- **Each row of the unattended table:** the retry happens, its limit holds, and the stop is recorded and closed.
- **Off means off:** with the switch off, everything except part 3 behaves as it does now, apart from the extra logging.
- **Real app:** a ticket merges while the main checkout has edits in the same file.

## Left to the builder

- How stops are stored, and how a place in a chat is identified.
- The exact git steps for the combine, within the safety rules.

## Calls made while writing this

These were not discussed with the owner:

- The retry limits in the unattended table.
- The merger's settings, their defaults and ranges, and which safety rules can't be switched off.
- The merger replaces sending conflicts back to the ticket's own agent.
- The merger's level rules.
- Checks run one at a time across the machine.
- Unattended mode needs a check command.
- Deleted tickets keep their history.
- The reviewer checks agents' decisions.
