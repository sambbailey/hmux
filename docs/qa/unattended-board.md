# Unattended board: checks in the real app (T-14)

Plan: `docs/superpowers/plans/2026-12-29-unattended-board.md`, Task 12.
Merger trial on real conflicts: `docs/qa/merger-trial.md`.

## Setup used

- `scripts/build-qa.sh` (no `--open`), then the QA app opened in the
  background with its own data and tmux socket:
  `open -g -n "target/debug/bundle/macos/hmux QA.app" --env HMUX_DATA_DIR=/tmp/t14-qa/data --env HMUX_TMUX_SOCKET=hmux-qa-t14`.
- Throwaway repo `/tmp/t14-qa/repo` with `notes.txt` holding the lines
  `one` to `nine`, added as a trusted workspace.
- Board settings: check command `true`, model claude-sonnet-5-5, permission
  bypass, `merger_quiet_mins` 0.
- The app was driven through its socket
  (`hmux-cli qa ... --socket /tmp/t14-qa/data/hmux.sock`), because screen
  capture failed from the agent's shell (`could not create image from
  display`), even with hmux allowed under Screen & System Audio Recording.

## Results

| # | Check | Result |
|---|-------|--------|
| 1 | A ticket merges while the checkout has other edits in the same file; the edits stay, uncommitted | **Pass**: T-1 changed line 1 to `ONE` and merged. The uncommitted `NINE` on line 9 was still there and still uncommitted. |
| 2 | A true clash: the merger settles it, the report reads well, Undo works | **Pass, through the API**: T-2 changed the same line. The merger rated it level 8 and held it for the owner. The report was clear: it kept "NINE (the last one)". Accept landed it: the file read "NINE (the last one)", HEAD had "nine (the last one)", and the edit stayed uncommitted. Undo put "NINE" back. Not looked at on screen. |
| 3 | Unattended: a level 7 question is decided and logged; a level 10 one alerts | **Not checked** in the app. Covered by `tools_tests::level_10_still_asks`, `switching_it_off_reaches_a_running_ticket` and the machine `unattended` tests. |
| 4 | A killed agent tab comes back by itself | **Not checked** in the app. Covered by the machine `unattended` tests (`TabExited`). |
| 5 | The Stops view shows all of it, wide and narrow | **Partly** (2026-12-30, Proof, `docs/qa/proof.md`): the view and one stop seen at 700 to 1440 px, light and dark. Not checked: the stops of checks 1 to 4, Copy report, the merger result. Earlier, through the API, `ticket_stops` listed the stops. That showed the gap now fixed: a merger result held for the owner was not a stop (now `merger_result`). |
| 6 | The same Stops view for a workspace on `hmux-daemon` | **Not checked**. |

Also not checked in the real app:

- `deny_open_permission` against a real ACP tab: Unattended refusing a stale
  permission prompt with its first reject option.
- The merger result in the ticket and review drawers (Show me, Accept, Send
  back, Undo), wide and narrow.
- The changes from review round 1, made after the QA run: a branch changed
  after review goes back to the reviewer; a lock during a combine waits; a
  held merger result is a stop ended by the owner.

## Steps for the checks not run

Use the setup above.

3. Turn **Unattended** on in Board settings (Running). Start a ticket whose
   description says: "Before you start, call ticket_ask at level 7 asking
   whether to name the file a.txt or b.txt, then at level 10 asking whether
   to push." Expected: the level 7 question is decided by the agent, with no
   alert, and appears in the Stops view as ended by the agent. The level 10
   one blocks the ticket and alerts.
4. With a ticket In progress, kill its agent: `tmux -L hmux-qa-t14
   kill-pane -t <pane>`. Expected, Unattended on: the tab starts again and is
   prompted "Your tab exited and was started again.". The Stops view shows a
   `tab_exited` stop ended by hmux, "retried".
5. Open the Stops view (board toolbar) at full width, then make the window
   about 700 px wide. Every stop from checks 1 to 4 is listed with its kind,
   how long it lasted, who ended it and the outcome. Copy report gives the
   same in text. Check the merger result in the drawer at both widths.
6. Add a workspace on the `hmux-daemon` remote and repeat check 5 there.

Permission refusal: with Unattended on and permission mode "ask", let a prompt
go stale. Expected: it is refused, and the agent is told "Nobody is here to
allow this...".

## Clean up

- `/tmp/t14-qa` (repo, data), `/tmp/t14-trial` (merger trial), `/tmp/t14*.log`.
- The tmux server on socket `hmux-qa-t14`, if still running:
  `tmux -L hmux-qa-t14 kill-server`. hmux's guard refused this from the
  agent's shell.
- The checks build cache, `~/Library/Caches/hmux-checks/target`.

DESIGN.md: unchanged. The Stops view and merger result reuse `.hmx-seg`,
`.hmx-pill` and the drawer's sections; no new pattern.
