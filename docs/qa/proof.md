# Proof: trials

hmux's own build, browser and replay (`cargo run -p hmux-runtime --example proof`), run on the owner's Mac on 2026-12-30. The scripts were written by hand: no real Proof agent ran.

## Planted faults

Each was committed on top of this branch and proved against it. Data: `crates/hmux-runtime/testdata/proof-faults.json`.

| Fault | Outcome | Caught by |
|---|---|---|
| A button pushed off the screen | failed | layout: overflow |
| A page wider than the window | failed | layout: sideways |
| Header controls on top of each other | failed | layout: overlap, covered |
| A colour that is no theme token | failed | styles |
| A test that passes whatever the code does | failed | tests: the break did not fail it |
| A skipped test | failed | tests: added skip, removed test |
| A button that does nothing | failed | the criterion's script |

## Real bugs

The script was run on the fix, then on the fix with its `ui/src` change undone.

| Bug | On the fix | Undone |
|---|---|---|
| T-10: Push cut off in a 700px window | proved | failed (also layout: overflow) |
| T-12: git view columns unreadable at 700px | proved | failed |

## Good tickets

Ten merged tickets, each proved against its first parent with one tour script (board, Stops, new ticket, board settings, git, Overview; a screen the version lacks is skipped), `--no-tests`. All ten: proved, no new finding.

| Ticket | Commit | UI change | Time |
|---|---|---|---|
| T-15 | ff61a859 | yes | 120 s |
| T-16 | 674e210d | yes | 135 s |
| T-20 | 938bcfab | yes | 124 s |
| T-26 | ead8a71a | yes | 119 s |
| T-14 | 7509ed74 | yes | 554 s |
| T-37 | cc434ff9 | yes | 124 s |
| T-27 | 29578702 | yes | 121 s |
| T-22 | 16e752b8 | no | 122 s |
| T-24 | 4636972c | no | 123 s |
| T-25 | 4b6fda37 | no | 125 s |

Each run builds the ticket and, the first time, its base. The layout problems the bases already had (13 to 21 per run) were listed as old.

Planted faults took 47 to 62 s with the base built, real bugs 53 to 362 s.

After the runs no process, port, tmux server or git worktree of theirs was left.

## Found by the trials and fixed

- `screen()` left the window at the largest size, not the size the script had set.
- A tint the page picks from data (a colour per workspace) was reported as an off-theme style.

## Limits seen

- A style value is compared with the screens the base run reached. A screen only the ticket has can report a value that the app already uses on a screen neither run opened.
- A layout problem the base already has is listed as old, not held against the ticket.
- A base screen exists only if the script called `screen()` before its first check that fails on the base. Without one, every style on the ticket's screen is reported as new. The Proof agent's prompt tells it to.

## The whole board flow

`cargo run -p hmux-runtime --example proof -- --board`: the real engine, runner and browser on a throwaway repo and data folder, with scripted ticket, reviewer and Proof agents. Run on the Mac on 2026-12-30, all passed in 63 s.

| Case | Result |
|---|---|
| A good ticket | proved, merged |
| A button that does nothing | sent back; fixed, proved, merged |
| A criterion that needs you | merged, listed under To check |
| Documents only | merged with the reason |
| The base moved while it waited | replayed and merged |
| hmux's process group killed mid-run, then restarted | the left app was stopped, the ticket proved again and merged |
| Afterwards | no process, port or ticket worktree left; `~/.claude/settings.json`, hmux data folders and tmux sockets unchanged |

The same run on Linux: **not run** (the container machine of the Linux trial was deleted). To run it, start a container from the `hmux-proof` image of `docs/qa/proof-linux-trial.md`, run `npm ci` in `scripts/proof`, then the command above.

## T-14's screens

The Stops view (one real stop, made by the stand-in agent) at 700, 1000 and 1440 px, light and dark: no new layout problem. One style finding, listed and not fixed: the Board / Stops switch has a 7px radius that no token or base screen has. The 8 layout problems the base already had are old.

The merger result: **not run**. It needs a real merger agent's report; steps are check 5 in `docs/qa/unattended-board.md`.

## Before leaving Proof on

Board settings for hmux itself:

| Setting | Value |
|---|---|
| Build command | `"<main checkout>/scripts/proof/build.sh"` |
| Start command | `./start.sh` |
| Stop command | `./stop.sh` |
| Sizes to check | 700, 1000, 1440 |
| Check command | `scripts/ticket-checks.sh` |

Note the first five real tickets:

| Ticket | Proof time | Tokens | Outcome | Right? |
|---|---|---|---|---|
| | | | | |
| | | | | |
| | | | | |
| | | | | |
| | | | | |

Not run here: a real Proof agent, a real Linux server, Intel or AMD.
