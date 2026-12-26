# Waiting out a usage limit: design

Status: approved by the owner 2026-12-26.

## Intent

hmux should run agents 24/7, unattended. Today a Claude chat tab that hits the plan's usage limit fails its turn and goes idle, and nothing resumes it. A ticket's agent is nudged once (default), hits the limit again, and the ticket goes Blocked.

Seen twice on 2026-12-21: `You've hit your 5-hour limit · resets 4:10pm`, logged by hmux as `Prompt error Some(-32603)`, then `running → idle`.

## Goals

- A Claude chat tab that hits the session or weekly limit waits, then carries on with the same turn. This includes ticket agents, reviewers and subagents.
- The owner can see that a tab or ticket is waiting, and until when.
- No new tickets start while the limit is hit. They start by themselves after the reset.
- Same behaviour in the desktop app and `hmux-daemon`.

## Non-goals

- Switching to another model, account or Cursor at the limit (owner: waiting is enough).
- Claude Code terminal tabs: Claude Code already waits and continues there by itself. It doesn't for resets over 24 h away or for team teammates, and it stops after 3 continues in a row. Left as is.
- Monthly spend limits and exhausted usage credits with no reset to wait for: these still fail.
- Cursor tabs.

## Anti-goals

- A tab that waits forever with no visible reason.
- Stop, or a new message from the owner, not working during a wait.
- A waiting ticket being nudged or Blocked.

## Approaches

| | Approach | Trade-off |
|---|---|---|
| **A (picked)** | Claude Code waits (`CLAUDE_CODE_RETRY_WATCHDOG=1`); hmux shows it and holds new tickets | Small. The turn survives and subagents are covered. Overload errors (429/529) are also retried without a limit. |
| B | hmux catches the error, stores a timer and sends "continue" after the reset | Full control, but the turn breaks, and it needs timers, ticket states and subagent handling. The fallback if the test below fails. |

## Design

### 1. Test first (throwaway)

Against the pinned adapter (0.113.0) and the installed Claude Code (2.1.358), confirm that:

1. The prompt stays open through a limit and completes after it lifts, including when the account is "out of usage credits", as in both recorded hits.
2. Stop ends a waiting turn promptly.
3. A message sent during a wait isn't lost.
4. hmux restarting mid-wait reattaches to the waiting turn.
5. What, if anything, the adapter reports while waiting. This decides the signal in section 3.

Use a stubbed limit response if Claude Code accepts one with a subscription login; otherwise test at a real limit. If 1 or 2 fails, stop and come back to the owner with approach B.

### 2. Turn on waiting

`adapter_spec` (`acp_runtime/launch.rs`) sets `CLAUDE_CODE_RETRY_WATCHDOG=1` after `scrub_env`, which removes every inherited `CLAUDE*` variable. No cap on the wait, so weekly limits are waited out too. Also set `CLAUDE_CODE_RETRY_WATCHDOG_USAGE_LIMIT_RECHECK_MS=600000`, so a limit lifted early is noticed within about 10 minutes.

Tabs already open get it at their next adapter start.

### 3. Show the wait

A waiting tab and its ticket show that they wait for the limit, and the reset time. The status underneath stays Running, so nothing announces Finished.

- Signal: the adapter's own report if the test finds one. Otherwise: the turn is running, a usage window is at 100%, its reset is in the future, and the tab has had no output since.
- **Look:** option B of `docs/design/usage-limit-wait.html` (owner, 2026-12-26): a hollow dot, the reset time on the tab, and a line on each held ticket.

### 4. Hold new tickets

While the session or weekly window is at 100% and its reset is in the future, the engine's auto-start and the reviewer start are skipped. They run again once the window resets. The owner starting a ticket by hand still works. An unknown or stale reading never holds anything.

## Calls I made (owner to check)

- Weekly limits are waited out, even for days.
- No setting to turn this off.
- Recheck every 10 minutes.
- Reviewers are held as well as new tickets.
- Agents are not staggered after a reset. Add that only if waking together proves to be a problem.

## Left to the builder

- Exact place of the hold check, and how the reset wakes the ticket engine.
- How long "no output" is, if the fallback signal is needed.

## Tests

- `adapter_spec` sets both variables, even when the parent environment has other values; `cursor_spec` sets neither.
- Tickets and reviewers hold at 100%, start after the reset, and are not held by a missing or expired reading.
- A waiting ticket isn't nudged or Blocked.
- The waiting signal clears on output, Stop, and turn end.
