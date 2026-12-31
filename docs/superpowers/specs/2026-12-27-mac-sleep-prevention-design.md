# Mac sleep prevention: design

Status: approved by the owner 2026-12-27.

## Intent

hmux should run agents unattended. A Mac left alone with the lid open can go to sleep in the middle of an agent's turn. hmux should keep it awake while local agents work, and let it sleep normally otherwise.

## Goals

- With the lid open, the Mac doesn't idle-sleep while a local agent is working, on power or battery.
- It can sleep again once the work ends.
- No admin rights and nothing left behind after a crash.

## Non-goals

- Lid closed: macOS sleeps anyway (unless on power with an external display). Use a server for that.
- Agents on a remote: they don't count.
- `hmux-daemon`, including on a Mac.
- Keeping the screen on.
- New UI.

## Anti-goals

- A Mac kept awake all night by an idle, finished or forgotten tab.

## Approaches

| | Approach | Trade-off |
|---|---|---|
| **A (picked)** | The app holds a macOS activity (`NSProcessInfo`) while agents work | Uses a library hmux already has. macOS drops it if hmux dies. Ends when hmux quits. |
| B | The app runs `caffeinate -i` | An extra process to track and clean up. |
| C | Wrap each agent in `caffeinate` | Survives quitting hmux, but idle agents keep the Mac awake too. |

## Behaviour

The Mac is kept awake while any of these is true for a local agent:

- It is working on a turn and isn't waiting for a usage limit. A chat tab shown as Running only because of a background command or a subagent doesn't count by itself: those have their own rules below.
- It is waiting for a usage limit that resets within 5 hours. Longer waits let the Mac sleep.
- One of its subagents or teammates is running. A terminal subagent's silent tool call counts for up to 2 hours.
- A background command of its Claude chat tab is running and started less than 2 hours ago.

Idle, Done, Stopped and Needs You don't keep it awake on their own.

The ticket board on this Mac counts too, for every workspace's board (added by T-82). It keeps the Mac awake while:

- A ticket's check is running, or waiting for its turn (up to 8 hours of waiting).
- A merge or catch-up is in progress.
- A ticket is being set up: its worktree and setup command, before its agent exists.
- A ticket has a free slot and only a usage limit that resets within 5 hours holds it back.

A merge that waits for uncommitted edits or a git lock doesn't count, except while a retry has new checks or a proof replay to run. Tickets that wait for the owner don't count. A remote's board doesn't either: it runs in the remote's own engine.

- **Release delay:** 60 seconds after the last work ends, so the gap between two ticket steps doesn't let the Mac sleep.
- **Quitting hmux:** protection ends, though agents keep running in tmux.
- **Setting:** Settings › General › Keep this Mac awake: Off, While working (default) or Always (as long as hmux is open). Stored as `keepAwake` and `keepAwakeAlways`, so older versions can still read `settings.json`. Until 2026-12-27 it was only `keepAwake` in the file.

## Design

- **Decision:** a pure function in `hmux-runtime` takes the settings, the store, the running subagents, teammates and background commands, the limit waits and the time, and says whether to stay awake. It reuses `subagents_runtime::has_running`, `teams_runtime::has_running`, `CoreState.limit_waits` and the ACP runtime's background tasks.
- **Loop:** a thread in the desktop app checks every 5 seconds, applies the release delay, and starts or ends the activity only when the answer changes. Each change is written to the event log.
- **macOS:** `beginActivityWithOptions` with `IdleSystemSleepDisabled` and the reason "hmux: agents working". On Linux the desktop app does nothing.

## Calls made without the owner

- The 2 hour cap on background commands. Without it a forgotten dev server would keep the Mac awake for good.
- The 60 second release delay.

## Left to the builder

- Module names, and how the loop reads the background tasks.
- Whether the option set also needs to stop App Nap from slowing the loop.

## Tests

- Decision: each case above, both sides of the 5 hour and 2 hour limits, and the setting off.
- Release delay: work that resumes within 60 seconds never releases; work that doesn't releases once.
- `keepAwake` defaults to on for an existing `settings.json`.
- By hand on a Mac, in hmux QA: `pmset -g assertions` lists hmux while an agent works, and stops listing it after the delay, on quit and after a kill.
