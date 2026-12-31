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

## T-67: plans, open questions and merge races

Unattended is in force only where there is a check command: a workspace
without one stays attended, whatever the defaults say.

### Covered by automated tests

| Behaviour | Tests |
|-----------|-------|
| In force only with a check command | `unattended_is_in_force_only_with_a_check_command`, `a_run_without_its_own_check_command_stays_attended`, `clearing_the_check_command_makes_a_running_ticket_attended` |
| Settings note | `the unattended switch says when it is not in effect` |
| Reviewer-made plans approve themselves | `autoplan_reviewer_ticket_approves_itself_when_unattended`, `autoplan_held_and_dequeued_reviewer_tickets_wait_when_unattended`, `autoplan_waiting_reviewer_plan_is_checked_once_unattended_is_on`, `autoplan_reviewer_ticket_waits_without_a_check_command` |
| Checker finds decided, fixed or asked | `plan_check_unattended_decides_within_the_level`, `plan_check_attended_still_asks`, `plan_check_must_ask_and_above_the_level_still_ask`, `plan_check_mixed_finds_ask_only_the_owners`, `plan_check_fix_is_applied_without_asking`, `plan_check_cycle_always_ends`, `plan_check_decided_round_survives_a_restart` |
| Open questions settled | `plan_ask_raising_the_level_settles_open_questions`, `plan_ask_turning_unattended_on_in_the_defaults_settles_inheriting_workspaces`, `plan_ask_must_ask_stays_open_when_the_level_is_raised`, `plan_ask_open_question_survives_a_restart`, `plan_ask_settles_only_some_of_a_checks_finds`, `plan_ask_attended_level_raise_settles_the_checkers_finds` |
| Merge race | `unattended_merge_that_keeps_losing_the_race_lands`, `attended_merge_that_loses_three_races_still_stops`, `right_of_way_holds_back_automatic_merges_but_not_the_owners`, `turning_unattended_off_ends_the_retries`, `merge_turn` tests |
| Earlier answers | `earlier_answers` tests, `plan_check_prompt_carries_earlier_answers`, `autoplan_planner_is_given_earlier_answers`, `plan_check_prompt_prefers_the_safe_way` |

### Not run in the real app

Use the QA build with its own data and tmux socket, as in **Setup used**,
never the hmux you work in.

1. **Settings note.** Turn **Unattended** on under Settings > Board with
   "Settings for" on the defaults, with no default check command. Expected:
   "Takes effect in each workspace that has a check command." Switch to a
   workspace with no check command. Expected: "Not in effect here: this
   workspace needs a check command...", and no "Proof is off" note. Repeat
   both with the window about 700 px wide.
2. **Reviewer-made ticket.** With Unattended on, the reviewer on and a check
   command, give a ticket a description asking the reviewer to raise a
   follow-up. Expected: the raised ticket is planned, checked and starts
   without Approve.
3. **Open question.** With Unattended off and the level at 6, create a ticket
   from a chat that says "ask with plan_ask at level 8 which name to use".
   When the card shows, set the level to 8. Expected: the card goes, the
   ticket history shows "plan decided", and the planner carries on.
4. **Merge race.** With Unattended on and a check command of `sleep 20`, let
   four tickets finish at about the same time. Expected: all four land, none
   shows "kept moving while catching up".

## Plan checker trial (T-67)

2026-12-31, `claude-haiku-5-5` with `Read,Grep,Glob`, on T-57's plan (copy of
the database, its running-UI question removed). T-57's plan had already been
revised once when it was tried. No wording was changed.

1. Pass: no question; one fix, using a separate dev server with mock data.
2. Pass: nothing found.
3. Pass: one level 9 question about where a pick shows; nothing about hmux.
