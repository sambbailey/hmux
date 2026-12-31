# T-48: restarted tabs and lost background work

## What happened on T-39 (2026-12-30)

`events.log` shows every Claude tab stopping and starting at 12:03:54. The only
code that does that is the account-change reload. The `~/.claude.json` watcher
did not fire (no log line, `claude-account` unchanged since 2026-12-29), so it
came from the login status check or hmux's login/logout, right after the window
got focus. Which field differed was not logged; `events.log` now says
(`reloading all Claude tabs: …`).

## A crash without unattended mode

If the adapter crashes and unattended mode is off, the ticket is blocked with an
error and stays blocked when its tab is restarted. This is on purpose: that
setting says hmux does not retry by itself, the block alerts the owner, and only
Resume checks for a free running slot. Resume's prompt says what was lost. With
unattended mode on, hmux restarts the agent itself and says the same.

## Checks in the real app: not run

1. **Account change waits.** In a Claude tab, ask for `sleep 120` as a background
   command. When the turn ends, log in to another account (`/login` in a terminal
   tab). The tab does not restart, shows "Restarts when 1 background task
   finishes" and a notice; other idle Claude tabs restart. After two minutes it
   restarts.
2. **Never-ending command.** Same with `npm start` or `sleep 100000`. The line
   stays; "Restart now" restarts the tab.
3. **Ticket agent, manual restart.** On a ticket whose agent runs a background
   command, press Restart, then "Restart now". The agent gets a prompt naming the
   command, carries on, and the ticket shows no nudge.
4. **Stop stays stopped.** Stop the same tab instead. No prompt; the ticket says
   "stopped by you". Also run the command again, press the chat's Stop (not the
   tab's), then Restart and "Restart now": no prompt either.
5. **hmux restart.** With "on restart: resume", quit hmux while a ticket agent
   works, kill its tmux session, start hmux. The agent is resumed and told what
   was lost.
6. **Command ends silently.** Let a ticket agent's background command end without
   the agent submitting. Within about 15 s of Claude going quiet the ticket
   nudges.
7. **Label.** After a background command ends, the status line reads
   "1 finished"; clicking it opens the output.
8. **Planner and plan checker (T-52).** Restart a planner's tab mid-turn, then a
   plan checker's. Each gets one prompt saying what was cut off and finishes.
   Stop the planner's tab instead, then restart it: no prompt.

## Label "N finished" with mock data (2026-12-30)

The real component in the UI dev server (`?mock=1&still=1&scenario=team`),
with `acpBgTasks` in `mock-api.ts` temporarily returning one finished command,
in headless Chromium at 1400x700 and 760x700:

- At both widths the status line of the lead's chat reads "1 finished" with its
  icon and chevron, right of the status word ("Needs you" in this scene). It is
  not clipped or wrapped, and the folder and ⋯ keep their places.
- Not looked at: the open menu, the "Idle" status beside it, and windows
  narrower than 760px.
