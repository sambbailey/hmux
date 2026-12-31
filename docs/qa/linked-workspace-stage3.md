# Linked workspaces, stage 3: checks in the running app

## Not checked

**Nothing below has been run in the real app, the browser mock or against a real remote** (the ticket forbids opening the app). Automated tests cover the behaviour with fake remotes. The UI has not been compared with the mock by eye.

Set-up: a remote connected in Settings › Remotes and a git workspace linked to it (Settings › Board › Machines › Also runs on). Run the checks in a wide window and one under 760px, dark and light, with the remote connected and stopped.

Browser mock: `npx ng serve`, then `?mock=1&link=ready` or `link=offline`. The mock cannot move tickets.

1. **One board.** ⌘B from a Mac tab and from a remote tab: the same four columns, a machine name on each card, "n of m running" over both. No This Mac / devbox switch in the header.
2. **Actions.** Open, answer, approve and send back a ticket on each machine. Drag on each. Archive all. Stops, To check and Schedules show both.
3. **Runs on.** Move an unstarted ticket to the remote and back: text, design, plan, model pick, mock and screenshots arrive. Move an epic: sub-tasks go too.
4. **Cut connection.** Give a ticket five large screenshots, start a move and stop the remote's server during it (try several moments, both directions). After reconnecting the ticket is on exactly one machine, and it never started on both. While cut, "Keep it here" releases it.
5. **Ties.** A ticket with a planning chat, or a Start after tie, asks before moving; the one that loses its tie waits as a draft. While Claude is planning, the move is refused.
6. **New tickets run on.** Default This Mac; set the remote, then use +, ⌘K and ⌘K with a plan. With the remote down the ticket is made here and Runs on says so.
7. **Numbers.** On a new link and on one linked before, the remote's next ticket is above the next round thousand. Old tickets keep their numbers.
8. **Merged on.** A Done remote ticket says "Merged on <remote>" until brought in, then "Merged".
9. **Offline.** Loaded remote tickets stay, dimmed; opening one shows it read-only; Runs on can't be set to the remote.
10. **Settings.** Linking says settings are copied, and copies them. Change one while the remote is down: it arrives on reconnect. On an older link nothing is copied until "Use this Mac's settings", which lists changes first. Worktree folder, base branch and Run at once stay per machine.
11. **Check command.** A git workspace without one shows a warning under Check command in Settings › Board, for the remote too, gone once set.
12. **Older remote** (a server from before this change): settings it doesn't know are left out, its tickets show, Runs on says to update hmux there.
13. **Unlinked** workspaces look and behave as before.
14. **Chat tickets** (not run). In a linked workspace, ask a Mac chat to create a ticket with **New tickets run on** set to This Mac, then to the remote, then with the remote's server stopped: each reply names the right machine. Then have it create, edit, start, answer, approve and send back a remote ticket, and open the ticket: Activity has a line "… by a chat on the linked Mac" for each.
15. **Unlink while cut** (not run). Both directions: cut a move as in check 4, unlink with the remote's server stopped, then start the server. The ticket is on exactly one machine, is not "Arriving from …", and can be edited, started and deleted there.
16. **Unlink during a move** (not run). With two windows open and the remote connected, move a ticket with several screenshots in one and unlink in the other, both directions. The ticket is on exactly one machine and can be started there.
