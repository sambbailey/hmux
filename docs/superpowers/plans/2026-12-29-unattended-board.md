# Unattended Board Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Tickets run and merge with nobody stepping in, the owner hears only about what needs them, and every stop can be looked up afterwards.

**Architecture:** The ticket engine stays a pure state machine (`machine.rs`) with effects. A new `ticket_stops` table is written from the same transitions. Merges combine with uncommitted edits in code; a real conflict starts a merger agent, built like the reviewer. One `unattended` setting is laid over the board's config when it is read, so switching it off restores everything.

**Tech Stack:** Rust (`hmux-runtime`, `hmux-hook`, Tauri wrappers, daemon API), SQLite, git, Angular with signals.

**Spec:** `docs/superpowers/specs/2026-12-29-unattended-board-design.md`. Read both.

## Global Constraints

- Do the tasks in order, one commit or more per task. Task 2 is a gate for all new UI except plain settings rows.
- Never commit, stash or lose someone's uncommitted edits. Tests assert the bytes.
- `machine.rs` does no IO and has no clock.
- Every new command goes in all four places: `api/mod.rs` list, `api/tickets.rs`, `src-tauri/src/ticket_cmds.rs` + `lib.rs`, and `api.service.ts` + `mock-api.ts`. It must work in the app and in `hmux-daemon`.
- Level 10 always goes to the owner. No setting changes that.
- Part 3 (Tasks 5 to 9) applies to every board. Everything in Task 10 and 11 applies only while `unattended` is on.
- UI: `docs/design/DESIGN.md`, theme tokens only, shared classes first, no native controls. Look at it in the running app, wide and in a narrow window.
- Relevant tests while iterating, the full suites once at the end. One build or test run at a time, at low priority. Ask before opening a QA app.

## Review Focus

1. **The owner saves a file while hmux is merging into it.** Their save survives and the merge tries again. (Task 5)
2. **hmux is killed halfway through a merge into edited files.** On the next start each file is either the old local version or the combined one, never the plain merged version. (Task 5)
3. **The clashing edits came from a Local chat.** Its text is never copied to the merger, because that would send a private chat to Anthropic. The merger is told only "a private chat". (Task 7)
4. **Undo after the owner kept working on the file.** Undo is refused and says where the old version is; it doesn't overwrite newer work. (Task 8)
5. **Unattended is switched off mid-run.** The next question at level 7 goes to the owner again. (Task 10)

## Files

| File in `crates/hmux-runtime/src/tickets/` | Job |
| --- | --- |
| `stops.rs` (new) | open, close and list stops; the debug report |
| `combine.rs` (new) | three-way combine, backup, journal, recovery, undo |
| `merger.rs` (new) | start and stop the merger, its context folder, its results |
| `recover.rs` (new) | the unattended retry rules |
| `prompts/merger.md` (new) | the merger's built-in instructions |
| `git.rs`, `merge.rs` | call `combine`, report a clash, no 15-minute give-up |
| `machine.rs`, `engine.rs`, `config.rs`, `db.rs`, `tools.rs`, `host.rs`, `checks.rs` | inputs, settings, tables, tools, host calls |

Outside it: `crates/hmux-hook/src/mcp.rs` (tools, level text), `scripts/ticket-checks.sh` (new), `ui/src/app/board/`.

---

## Part 1: the log

### Task 1: Record stops, keep history

**Files:** Create `stops.rs`. Modify `db.rs`, `engine.rs` (`apply_step`, `block_directly`), `host.rs`, `tools.rs`, `api/`. Tests in `stops.rs`, `db.rs`, `tests/engine_tests.rs`.

**Produces:**
- `enum StopKind { Question, Permission, Stopped, TabExited, Checks, ReviewRounds, ReviewerFailed, MergeWaiting, MergeFailed }`, stored in snake_case
- `enum EndedBy { Owner, Agent, Hmux }`
- `struct Stop { id: i64, project_id: String, ticket_id: u32, title: String, run_id: Option<i64>, kind: StopKind, level: Option<u32>, reason: String, tries: u32, agent_id: Option<String>, chat_mark: Option<String>, opened_ms: u64, closed_ms: Option<u64>, ended_by: Option<EndedBy>, outcome: Option<String> }`
- `Db::open_stop(&mut self, s: NewStop) -> Result<i64>`: if the ticket has an open stop of that kind, it adds 1 to `tries` and updates `reason` instead
- `Db::close_stops(&mut self, project: &str, ticket: u32, by: EndedBy, outcome: &str, now: u64) -> Result<()>`
- `Db::stops(&self, project: &str) -> Result<Vec<Stop>>`: open first, then newest first, at most 500
- `TicketHost::chat_mark(&self, agent_id: &str) -> Option<String>`: the id of the newest item in that chat
- commands `ticket_stops(workspaceId)` and `ticket_debug_report(workspaceId, id) -> String`

- [ ] **Step 1: Failing tests**
  - `asking_opens_a_stop_and_answering_closes_it`: kind `question`, level kept, `ended_by = owner`, outcome is the answer.
  - `each_block_kind_opens_its_stop`: `ask`, `permission`, `stopped`, `checks`, `error` (tab exited) and `merge` map to their kinds.
  - `a_waiting_merge_is_one_stop`: three `MergeWaiting` inputs give one row with `tries == 3`, and one `merge_waiting` event, not three.
  - `review_gave_up_and_reviewer_failed_open_stops`.
  - `a_stop_closed_by_a_merge_is_ended_by_hmux`.
  - `decided_events_keep_the_chat_mark`: `ask` and `decided` payloads gain `agent` and `mark`.
  - `deleting_a_ticket_keeps_its_history`: events, checks, runs and stops remain, a `deleted` event is last, the ticket row is gone, and the scheduler, `run_by_agent` and `active_run` don't see the ended run.
  - `the_debug_report_has_everything_in_order`: runs, every event with its time and full payload, check output, stops.
- [ ] **Step 2:** Run `cargo test -p hmux-runtime --lib tickets`. The new tests fail.
- [ ] **Step 3:** Add one migration for `ticket_stops` (columns as in `Stop`, index on `project_id, ticket_id`). The title is stored so a deleted ticket still reads well.
- [ ] **Step 4:** Implement. Stops are opened and closed in `apply_step` from the previous and new ticket plus the input. Owner inputs (answer, resume, approve, send back, move, reset) close as `owner`; a tool call by the ticket's agent as `agent`; anything else as `hmux`. `delete_ticket` ends live runs with outcome `deleted` instead of removing rows.
- [ ] **Step 5:** Run the tests again: pass. Commit `feat(tickets): record every stop and keep deleted tickets' history`.

### Task 2: Mocks (gate)

- [ ] **Step 1:** Read `docs/design/DESIGN.md`. Draw two or three options in `docs/design/unattended-board-mock.html`, each covering:
  - the **Stops view**: open stops on top, how long, why, who settled it, filter by kind, new since you last looked, Open chat
  - **a merger's result** on the ticket: its report, the before and after of each local file, Apply and Send back with a note, and later Undo
  - the **Unattended switch** in board settings, off, on, and refused because there is no check command
  - **Copy debug report** on the ticket
- [ ] **Step 2: Gate.** `ticket_ask` at level 9 with the file attached. Link the choice in the spec. Commit `docs: the unattended board's look`.

### Task 3: The Stops view

**Files:** Create `ui/src/app/board/stops-view.component.ts` and its spec. Modify `board.component.ts`, `ticket-drawer.component.ts`, `api.service.ts`, `mock-api.ts`.

**Consumes:** `ticket_stops`, `ticket_debug_report`, `Stop`.

- [ ] **Step 1: Failing specs**
  - open stops come first with a running duration; closed ones show who settled them and how
  - the kind filter hides the rest
  - stops newer than the last visit are marked, and the mark is gone on the next visit (saved per workspace)
  - Open chat selects the agent's tab at the mark; when the tab is gone the button isn't there
  - a deleted ticket's stops show its title and "deleted"
  - Copy debug report puts the command's text on the clipboard
- [ ] **Step 2:** Implement as in the picked mock. Update on the existing board-changed event; don't poll.
- [ ] **Step 3:** Specs pass, theme lint passes, look at it in the running app. Commit `feat(ui): what stopped, for how long and who settled it`.

## Part 2: checks

### Task 4: Real checks, one at a time

**Files:** Create `scripts/ticket-checks.sh`. Modify `effects.rs` (`check_once`), `checks.rs`, `commands.rs` (ticket DTO), `ticket-card.component.ts`, `ticket-drawer.component.ts`.

**Produces:** `checks::slot() -> MutexGuard<'static, ()>`; ticket DTO field `checksQueued: bool`.

- [ ] **Step 1: Failing tests**
  - `two_checks_never_overlap`: two tickets in different projects; their recorded time ranges don't cross.
  - `a_queued_check_says_so`: `checksQueued` is true while waiting and false once it runs.
  - `the_timeout_starts_when_the_check_does`: waiting in the queue doesn't use up `check_timeout_secs`.
  - UI spec: the card and drawer read "Waiting to run checks" while queued.
- [ ] **Step 2:** Implement. `check_once` is the only caller, so it covers both submit and the run before a merge. A stopped or reset ticket leaves the queue.
- [ ] **Step 3:** Write `scripts/ticket-checks.sh`. It re-runs itself under `nice -n 19`, uses 3 cargo jobs and one shared target folder outside the worktree, and stops at the first failure. It runs:
  - `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`
  - `cargo test --workspace` and the two `hmux-daemon` feature runs from `.github/workflows/ci.yml`. A worktree has placeholder sidecars, which makes the daemon's `e2e` test fail in a workspace run, so run `--test e2e` separately after building the real one.
  - in `ui/`: `npm ci` when `node_modules` is missing, `npx tsc --noEmit -p tsconfig.app.json`, `npm test -- --watch=false`
- [ ] **Step 4:** Run it in this ticket's worktree. It passes. Then break one Rust test and one UI spec in turn: it fails each time and the output names the test. Undo both. Record how long a cold and a warm run take in the commit message.
- [ ] **Step 5:** Commit `feat(tickets): checks run one at a time, and hmux has a check script`.
- [ ] **Step 6:** `ticket_ask` (approval): set this workspace's check command to `scripts/ticket-checks.sh` with a timeout of 3600 seconds, giving the measured times.

## Part 3: conflicts

### Task 5: Combine with uncommitted edits

**Files:** Create `combine.rs`. Modify `git.rs` (`merge_around_local_changes`, `MergeError`), `merge.rs`, `engine.rs` (recovery at start).

**Produces:**
- `struct Clash { path: String, why: ClashWhy }`, `enum ClashWhy { Overlap, Staged, Binary, Untracked, DeletedOrRenamed, NotAPlainFile }`
- `struct Combined { path: String, local: Vec<u8>, result: Vec<u8> }`
- `combine::plan(checkout: &Path, old: &str, new: &str, paths: &[String]) -> Result<Vec<Combined>, Vec<Clash>>`: reads only
- `combine::land(checkout: &Path, old: &str, new: &str, files: &[Combined], label: &str) -> Result<LandId, MergeError>`
- `combine::recover(checkout: &Path) -> Result<()>`
- `MergeError::Clash(PathBuf, Vec<Clash>)` replaces `Dirty`; new `MergeError::Changed` means try again
- setting `combine_local_edits: bool`, default `true`

- [ ] **Step 1: Failing tests**, in a real temporary repo. Each asserts the exact bytes of the local file, that it is still uncommitted, and that the new base commit holds only the ticket's work.
  - `edits_in_other_lines_combine`
  - `the_same_change_on_both_sides_combines`
  - `overlapping_lines_clash_and_change_nothing`
  - one test for each other `ClashWhy`
  - `one_clash_stops_all_files`: with two files, neither is written
  - `other_staged_files_stay_staged`
  - `a_save_during_the_merge_wins`: change the file between `plan` and `land`; get `Changed`, keep the save, base not moved
  - `a_crash_at_each_point_recovers`: stop after the backup, after each file is written, after the index update and after the base moved; `recover` leaves every file as its old local version or its combined one, matching where the base is
  - `file_mode_and_line_endings_are_kept`
  - `off_means_wait`: with `combine_local_edits` false, a shared file is a clash
- [ ] **Step 2:** Implement `plan` with `git merge-file -p` on the local version, the `old` blob and the `new` blob.
- [ ] **Step 3:** Implement `land` in this order, under the repo lock:
  1. Save each local version and a journal under `<git common dir>/hmux-merges/<id>/`, and sync them to disk.
  2. Check that `HEAD` is `old` and every file still has its planned bytes; otherwise `Changed`.
  3. Write each result to a temporary file beside its target and rename it into place.
  4. Point the index entries for these paths at the `new` blobs. A fast-forward then keeps the working files, because the index already matches the target.
  5. `git merge --ff-only new`. If it fails, put the index entries and files back.
  6. Mark the journal done.
- [ ] **Step 4:** Call `recover` for each project when the engine starts, before `reconcile_all` retries merges.
- [ ] **Step 5:** `cargo test -p hmux-runtime --lib tickets`: pass. Commit `feat(tickets): merge around edits in the same file`.

### Task 6: Merger settings, and waiting without giving up

**Files:** Modify `config.rs`, `merge.rs`, `machine.rs`, `board-settings.component.ts`; tests beside each.

**Produces**, all with a global default and a workspace override:

| Key | Type and default | Valid |
| --- | --- | --- |
| `combine_local_edits` | `true` (Task 5) | |
| `merger_for` | `MergerFor::All` | `all`, `committed`, `off` |
| `merger_model`, `merger_effort` | `None` = `advisor_model`, its default effort | as the reviewer's |
| `merger_decides_up_to` | `None` = `agents_decide_up_to` | 1 to 9 |
| `merger_show_first` | `false` | |
| `merger_quiet_mins` | `2` | 0 to 60 |
| `merger_max_attempts` | `2` | 1 to 5 |
| `merger_undo_days` | `7` | 1 to 30 |
| `merger_prompt` | `prompts/merger.md` | |

- [ ] **Step 1: Failing tests**
  - `merger_settings_validate`: each bound, one past each end is refused with the key named.
  - `an_old_saved_config_loads_with_the_defaults`.
  - `merger_settings_are_read_live`: a change reaches a ticket already running.
  - `a_clash_with_the_merger_off_waits_and_alerts_once`: still waiting after 15 minutes on the fake clock, exactly one alert naming the files, and it merges by itself once the checkout allows it.
  - `another_ticket_merges_while_one_waits`.
  - UI spec: a Merger section after Reviewer with these rows; "Rebase when behind base" says it has no effect while the merger handles committed work.
- [ ] **Step 2:** Implement. Remove `DIRTY_TRIES`; keep the 30-second retry and the `latest_approve` check that ends an old worker. `Input::MergeWaiting` gains `alert: bool`, which adds a `Notify` effect once per stop.
- [ ] **Step 3:** Pass, commit `feat(tickets): merger settings; a waiting merge no longer gives up`.

### Task 7: The merger agent

**Files:** Create `merger.rs`, `prompts/merger.md`. Modify `machine.rs`, `merge.rs` (`catch_up`), `engine.rs`, `host.rs`, `tools.rs`, `db.rs`, `crates/hmux-hook/src/mcp.rs`.

**Consumes:** `Clash`, `combine::land`, the settings above.

**Produces:**
- `SUB_RESOLVING: &str = "resolving conflict"`, which counts as busy
- `Input::ConflictFound { with: ConflictWith, paths: Vec<String> }`, `enum ConflictWith { Base, LocalEdits }`
- `Input::MergerDone`, `Input::MergerFailed { error: String }`; `Effect::StartMerger`, `Effect::StopMerger`
- table `ticket_merges`: `id, project_id, ticket_id, run_id, with_kind, paths, attempt, level, report, status, land_id, created_ms, ended_ms`; `status` is `working`, `waiting_owner`, `applied`, `rejected`, `failed` or `undone`
- `TicketHost::create_merger_tab(...)`, same arguments as `create_reviewer_tab`
- `TicketHost::sessions_that_edited(&self, project: &str, paths: &[String]) -> Vec<EditSession>`, `struct EditSession { agent_id: String, name: String, private: bool, last_ms: u64 }`
- tools for the merger's tab only: `merge_context()`, `merge_resolved(report, level)`, `merge_give_up(report)`

- [ ] **Step 1: Failing tests** with the fake host
  - `a_base_conflict_starts_the_merger_not_the_agent`: no `rebase_prompt`, no `DeliverRebase`. With `merger_for = off`, today's behaviour is unchanged.
  - `a_resolved_base_conflict_is_checked_and_reviewed_again`: checks run, then a new review, and only then the merge. With no check command it goes straight to review.
  - `a_local_clash_lands_the_reviewed_commit`: the base commit's tree is what the reviewer passed plus base; the local files hold the merger's version, uncommitted.
  - `the_merger_may_only_change_the_clashing_files`: for local edits, another changed file is refused and named. Conflict markers left in a file are refused.
  - `it_waits_until_files_are_quiet`, measured from the newest change time of the clashing files.
  - `edits_during_the_work_start_it_again` without using up an attempt.
  - `two_failed_attempts_alert_once_with_the_report`, and the ticket still merges if the clash goes away.
  - `a_level_above_the_limit_waits_for_the_owner`, and so does `merger_show_first`.
  - `a_restart_starts_the_merger_again` without using up an attempt.
  - `sub_tasks_still_go_to_the_lead`.
  - `a_private_chat_never_reaches_the_merger`: the context folder has no text from a Local chat, only "a private chat edited this", and it can't be asked.
  - `the_merger_can_ask_both_sides`: it may use `ask_agent` with the ticket's agent and the other sessions, up to 3 times each, as if the owner had mentioned them.
  - In `mcp.rs`: the three tools are listed only for a merger tab, and it gets no `ticket_*` or `review_*` tools.
- [ ] **Step 2:** Implement where it works:
  - **Base:** the ticket's worktree, with the merge of the base started and its conflicts in the files. `merge_resolved` commits it. Giving up aborts the merge and leaves the branch as it was.
  - **Local edits:** a detached worktree of the merge commit under the board's worktree root, with conflict markers in the clashing files. hmux takes only those files from it, passes them to `combine::land`, then removes the worktree.
- [ ] **Step 3:** Write the context into a folder in hmux's data directory, listed by `merge_context`, and remove it when the merge ends:
  - `ticket.md`: description, acceptance, plan, decisions, questions and answers, review notes
  - `ticket-chat.md` and one file for each other chat, through the existing `chat_copy::chat_text`
  - `other-side.md`: the conflicting commits with their messages and tickets, or the uncommitted edits as a diff with their times
  - `past-merges.md`: earlier `ticket_merges` reports that touched the same files
- [ ] **Step 4:** Write `prompts/merger.md`. It says, in this order: read the context first; say what each side wanted; keep both behaviours; ask when a reason isn't clear; run the tests nearest the change; change nothing beyond the conflict. Then the level rules, with these exact limits: keeping both sides' behaviour is 1 to 7; dropping or changing what one side does is at least 8; losing work that can't be undone is 10. The report has four parts: what clashed, what each side wanted, what I chose, why.
- [ ] **Step 5:** After a landed local clash, tell the sessions that made the edits which files changed and why. Use an hmux note that goes with their next message and starts no turn.
- [ ] **Step 6:** Pass, commit `feat(tickets): a merger agent settles real conflicts`.

### Task 8: Show me, and Undo

**Files:** Modify `merger.rs`, `combine.rs`, `commands.rs`, `api/`, `ticket-drawer.component.ts`, `ticket-page.component.ts`.

**Produces:** commands `ticket_merge_get(workspaceId, id)`, `ticket_merge_accept(workspaceId, id)`, `ticket_merge_send_back(workspaceId, id, notes)`, `ticket_merge_undo(workspaceId, mergeId)`; `combine::undo(checkout: &Path, land: &LandId) -> Result<(), UndoError>`

- [ ] **Step 1: Failing tests**
  - `accept_lands_what_was_shown`; if the files changed since, it works again and shows the new result.
  - `send_back_gives_the_merger_the_notes` and counts as an attempt.
  - `undo_restores_the_exact_bytes` and leaves the base commit alone.
  - `undo_is_refused_when_the_file_changed_since`: nothing is written, and the error gives the path of the saved version.
  - `old_undo_copies_are_removed` after `merger_undo_days`, never one whose journal isn't done.
  - UI specs, as in the picked mock: report, before and after, Apply, Send back, Undo. Undo asks first and says: "Your version comes back. The ticket's change to these files will show as removed until you add it again."
- [ ] **Step 2:** Implement, look at it in the running app, commit `feat: approve or undo what the merger did`.

### Task 9: Try the merger on real conflicts

- [ ] **Step 1:** Find which of the 6 logged conflicts (`merge_conflict` and `base_conflict` events, 4 to 9 December) still have their commits. Replay each in a temporary clone, never in the owner's repos.
- [ ] **Step 2:** Make two local-edit clashes in a temporary clone of hmux: one where both sides can stay, one where they can't.
- [ ] **Step 3:** Record in `docs/qa/merger-trial.md` for each: the result, its level, time, tokens, and whether the relevant tests pass. The second local clash must be rated 8 or higher.
- [ ] **Step 4:** Improve `merger.md` where a result was wrong and replay it. Commit `docs(qa): the merger on real conflicts`.

## Part 4: unattended

### Task 10: The switch and level 10

**Files:** Modify `config.rs`, `engine.rs`, `tools.rs`, `prompt.rs` (`review_decisions_block`), `prompts/execute_plan.md`, `crates/hmux-hook/src/mcp.rs` (`level_prop`), `board-settings.component.ts`.

**Produces:** `BoardConfig.unattended: bool`, default `false`; `BoardConfig::resolved(self) -> BoardConfig`

- [ ] **Step 1: Failing tests**
  - `unattended_lays_over_the_settings`: `resolved()` gives `agents_decide_up_to = 9`, reviewer on, auto-merge on, `on_restart = AutoResume`. The saved values and run snapshots keep their own.
  - `switching_it_off_reaches_a_running_ticket`: a level 7 question goes to the owner again.
  - `it_needs_a_check_command`: refused, with the error on the `unattended` key. Clearing the check command while it is on is refused too.
  - `a_hand_set_merger_level_wins`.
  - `level_10_still_asks`.
  - `the_level_text_defines_10`: the tool schema and `execute_plan.md` both hold this text: "Level 10 is only for: pushing, releasing or publishing; spending money; deleting data outside your own worktree; accepting a security or privacy risk. Picking between mocks is at most 9."
  - `agents_are_told_to_record_choices`: the `ticket_ask` description says to call it for any choice they would have asked about, even when they may decide it.
  - `the_reviewer_is_told_to_check_levels`: the decisions block tells it to send the ticket back if a decision should have been a 10.
  - UI specs: the switch, the refusal, and the note that conflicts can still wait when the merger is off or `merger_show_first` is on.
- [ ] **Step 2:** Implement. The live `unattended` value is applied wherever a run's snapshot is read.
- [ ] **Step 3:** Pass, commit `feat(tickets): an unattended switch, and what level 10 means`.

### Task 11: Retry before stopping

**Files:** Create `recover.rs`. Modify `machine.rs`, `engine.rs`, `db.rs`, `host.rs`.

**Produces:**
- `struct Recoveries { stopped: u8, tab: u8, checks: u8, review: u8, reviewer: u8, merge: u8 }`, a JSON column on `ticket_runs`
- `recover::allow(kind: StopKind, used: &Recoveries) -> bool` with limits: stopped 1, tab 2, checks 1, review 1, reviewer 1, merge 3
- `TicketHost::deny_permission(&self, agent_id: &str, why: &str) -> bool`

- [ ] **Step 1: Failing tests**, one per row, each checking the retry happens, the limit holds, the owner is alerted once after it, and the stop is recorded with its `tries`
  - `a_stopped_agent_is_resumed_once`
  - `a_dead_tab_is_restarted_twice`
  - `failing_checks_get_one_more_set_of_tries`: `check_failures` starts again from 0, once
  - `used_up_reviews_get_one_more_round`
  - `a_failed_reviewer_is_replaced_once`
  - `a_failed_merge_is_retried_three_times_five_minutes_apart`
  - `a_permission_prompt_is_refused`: after `blocked_after_secs`, with the text "Nobody is here to allow this. Find another way, or call ticket_ask with a level."
  - `an_owner_stop_is_never_retried`: pressing Stop, Stop all, and a usage limit are left alone
  - `off_means_off`: with the switch off, every row does what it does today
  - `a_new_run_starts_with_no_recoveries_used`
- [ ] **Step 2:** Implement. The stopped, checks and review retries call `escalate`, which switches model only when the advisor is on. With it off, the owner chose the model, so the retry stays on it.
- [ ] **Step 3:** Pass, commit `feat(tickets): unattended tickets retry before they stop`.

### Task 12: The whole thing

- [ ] **Step 1:** Update `docs/design/DESIGN.md` if the picked mock added a pattern. Write `docs/qa/unattended-board.md` with the checks below.
- [ ] **Step 2:** Run `scripts/ticket-checks.sh`.
- [ ] **Step 3:** `ticket_ask` before building and opening a QA app. In it, with a throwaway repo and data folder:
  1. A ticket merges while the checkout has other edits in the same file. The edits are still there and uncommitted.
  2. The same with a true clash: the merger settles it, its report reads well, Undo works.
  3. With Unattended on, a question at level 7 is decided and logged, and one at level 10 alerts.
  4. A killed agent tab comes back by itself.
  5. The Stops view shows all of it, wide and in a narrow window.
  6. The same Stops view for a workspace on `hmux-daemon`.
- [ ] **Step 4:** Record the results, including anything not checked. Commit and submit.
