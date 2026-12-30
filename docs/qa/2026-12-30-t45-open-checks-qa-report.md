# T-45: real-app checks left open by T-14 to T-32 (2026-12-30)

## Environment
Two rounds. Round 2 is the follow-up to the reviewer's notes.

- hmux QA (`com.hmux.app.qa`), opened after the owner approved it through `ticket_ask`.
- Round 1: **not rebuilt.** The disk had 1.9 GB free, too little for a fresh build. I copied the QA bundle
  built at 11:12 the same day in `.worktrees/planning-page` (tree of master `7cd012b2`, which holds
  every T-14 to T-32 commit).
- Round 2: built with `scripts/build-qa.sh` from `336d4021` (code is master `5fd3ac3b`, includes T-41),
  one low-priority build, then opened with `open -n` and the throwaway data dir and socket.
- Throwaway data dir `/tmp/t45-qa/data`, tmux socket `hmux-qa-t45`, repo `/tmp/t45-qa/repo`.
  The owner's `hmux-qa` data dir was not used.
- Driven with `hmux qa` (`eval`, `click`, `key`) and the app's own commands. No CSP overlay was needed.
  Agent tools were also called directly with each test agent's MCP token.
- **No screenshots** (screen capture is not allowed from an agent's shell). "Looked at" below means
  text and element geometry, not pixels. Colours, truncation styling and overlap were not seen.
- Widths: 1200x800 and 700x800 (set in `window-state.json`, then relaunch).
- Claude tabs ran on Haiku 5.5; a few short Codex turns.

## Results

| Ticket | Check | Result |
|---|---|---|
| T-14 | 1 merge with other edits in the checkout | PASS earlier (`unattended-board.md`), not repeated |
| T-14 | 2 true clash: merger, report, Apply, Undo | PASS on screen: held at level 8, report and diff shown, checkout unchanged until Apply; Undo (with an in-app confirm) brought the uncommitted edit back |
| T-14 | 3 Unattended: level 7 decided, level 10 blocks | PARTIAL: level 7 answered "yours to decide" and logged as `decided`; level 10 blocked. The level 7 one is not in the Stops view (O-38). macOS alert not observed |
| T-14 | 4 killed agent tab comes back | PASS (2/2): tab restarted, told "Your tab exited and was started again", `tab_exited` stop "hmux · retried". Reason text is wrong (B-18) |
| T-14 | 5 Stops view, wide and narrow, Copy report | PASS: the button (shown for a deleted ticket's stops) said "Copied" and the clipboard held the plain-text report. **This overwrote the owner's clipboard** (see Clean up) |
| T-14 | 5 merger result in the drawer, wide and narrow; Apply, Send back, Undo | PARTIAL: all three buttons PASS (Send back needs a note; the merger ran again with it, held, then applied). Wide PASS; narrow fails: 156px wide at 700px (B-15) |
| T-14 | 6 Stops view on `hmux-daemon` | UNTESTED: needs a remote |
| T-14 | stale permission refused when Unattended | PASS: rejected, with "Nobody is here to allow this..." |
| T-14 | review round 1: changed branch goes back to the reviewer; lock during a combine waits; held merger result is a stop ended by the owner | PASS: a commit made during review gave `branch_changed`, a second review, then a merge with both commits. With `index.lock` held the ticket stayed "merging", merged after the unlock, and kept the uncommitted edit |
| T-15 | 1 pictures and Pick in the ticket view, full size, arrows, Esc | PASS at 1200px (also in the tab and Overview). Once, on a first read, the picture was still listed after Esc; four repeats closed it |
| T-15 | 2 narrow cards | PASS: at a 412px pane the cards wrap 2+1, no horizontal scroll |
| T-15 | 3 typed non-answer keeps the question; "B" picks | PASS |
| T-15 | 4 free answer closed with `ticket_answer` | PASS |
| T-15 | 5 Pick sends the name | PASS |
| T-15 | 6 `file` only / plain question | PARTIAL: "Open file" shown; not clicked (opens another app) |
| T-15 | 7 typed "yes" leaves a plan change open | UNTESTED: needs an approved plan; covered by tests |
| T-15 | 8 on `hmux-daemon` | UNTESTED: needs a remote |
| T-16 | 1-2 Overview designs, full size, Pick | PASS. The designs show in the agent's cell, not in the sidebar's Needs you card (the sidebar redesign came later), and there is no "Answer…" row |
| T-16 | 3-6 remote and iPhone | UNTESTED: needs a remote and the iPhone |
| T-18 | chain created from chat; parallel; bad `after`; delete mid-chain; only first and parallel start; next starts when first is Done | PASS. Found B-16 and B-17 |
| T-19 | merge while `index.lock` is held | PASS: waited, merged by itself after the lock went, no error event |
| T-20 | "After T-n.1" on the card, wide and narrow | PASS |
| T-20 | "Starts after T-n.1" in the drawer | UNTESTED: an unplanned ticket opens the planning page, which has no wait line (O-39) |
| T-21 | tab stays Running through a board nudge | PASS |
| T-22 | 1 `command -v hmux` in a ticket agent's tab and a Codex chat; `--supported` | PASS |
| T-22 | 2 a second chat's full run waits; a stopped holder frees the queue | PASS. Two chat tabs: the second waited and started when the first ended, using a private lock file (`HMUX_FULL_RUN_LOCK`), because other tickets held the real one. Stopped holder: run from my shell with the app's `hmux` |
| T-22 | 3 card shows checks queued | PASS: "Waiting to run checks" (O-40) |
| T-24 | queued owner message and another agent's question survive a restart | PASS: each delivered once, one reply |
| T-24 | queued, then Stop, then restart | PASS: still queued, held, not sent again |
| T-25 | 8 lines at 1200 and 700px, long names | PASS |
| T-25 | 9 question joins a busy Claude turn | PASS: `reply_agent`, then the job finished; asker got only the reply |
| T-25 | 10 busy Codex queue row, dark and light | PASS at 1200 and 700px: "Sends when … finishes this turn", one line each, cut with an ellipsis (by geometry and computed colours, not pixels) |
| T-25 | 11 ask a busy Claude tab, restart before it replies | PASS: heard once |
| T-26 | sub-task labels: tab title, close label, review header, sidebar, Git view; wide and narrow | PASS at 1200 and 700px: `T-9.1` everywhere, no internal id, nothing cut. Toasts and confirms are not in the step; tests cover them |
| T-27 | sent back on a full board waits (by the owner and by the reviewer); card, Start now; starts first; notes once | PARTIAL: behaviour PASS both ways, also across a restart. Narrow layout fails: with the sidebar open Start now is cut off (B-15) |
| T-28 | 1 long turn compacts mid-turn | UNTESTED: needs about 180k tokens; a real adapter run is recorded in `QA.md` |
| T-28 | 2 Auto: ring is a share of 400k | PASS (34k shows 9%) |
| T-28 | 3 settings notes, both widths | PASS |
| T-28 | 4 terminal Claude Code tab | PARTIAL: it gets `CLAUDE_CODE_AUTO_COMPACT_WINDOW=200000`; `/autocompact` not typed (trust prompt, which would have written to `~/.claude.json`) |
| T-31 | 1-7 remotes | UNTESTED: needs a remote and a second Mac |
| T-17, T-23, T-29, T-30, T-32 | no real-app check (tests, build or release scripts; no T-23 exists). T-29's "Release daemon" workflow has not been run | n/a |

## Bugs

### B-15 Major: ticket page actions are off-screen in a narrow window (ticket T-50)
1. 700x800 window, sidebar open. Open a ticket in Review.
2. Expected: Send back, Approve & merge and close are reachable.
3. Actual: `hmx-ticket-bar` is 460px wide with `scrollWidth` 712. Approve & merge starts at x=767 and
   close ends at 952; nothing scrolls. Sidebar collapsed: Approve & merge still ends at 728.
   Waiting for a slot: Start now spans 658-755. The 240px right rail stays, leaving a 220px body.

Frequency: every time (two ticket states, measured repeatedly). No minimum window width is set.
Suspected: ticket bar and page layout in `ui/src/app/board/`.

Round 2 (`336d4021`): still there. Waiting for a slot at 700px with the sidebar open, Start now spans
650-747 and close ends at 783. With the sidebar collapsed (the default on a narrow launch) Start now
fits; the Approve & merge case was not measured again.

### B-16 Major: a refused Start clears a sub-task's "starts after" (ticket T-51)
1. Epic in Backlog, sub-tasks `.1` and `.2` (`.2` starts after `.1`).
2. `ticket_start` on `.2` (the app command behind Start).
3. Actual: refused with "Waiting for the epic to start", yet a `start_after_cleared` event is written
   and `startsAfter` is null. When the epic started, that sub-task started alongside the first.

Frequency: 2/2 (two epics).

### B-17 Minor: `board_create` says the ticket will auto-start when auto-start is off
Set `auto_start: false`; call `board_create`. Reply: "It starts on its own when a slot is free
(auto-start); no board_start needed." Nothing starts. Every time.
Suspected: `tickets/board_tools.rs` (only `agent_ticket_mode` is consulted).

### B-18 Minor: the `tab_exited` stop shows an internal log line as its reason
Kill a ticket agent's pane mid-turn; open Stops. Reason reads
"[idle-compaction] skip: context 37058 tokens is below the 200000 minimum". 2/2.
Suspected: the last adapter stderr line is used as the error.

### B-19 Minor: the Git side pane squeezes the chat to 75px in a narrow window
700px window, sidebar open, Git side pane on: chat pane and message box are 75px, the pane 341px. 2/2.

## Observations
- O-38 A question an Unattended agent decides for itself is logged but not listed under Stops
  (`unattended-board.md` step 3 expects it there).
- O-39 A waiting ticket with no plan says "Queued" on its page without saying what it waits for;
  only the board card does.
- O-40 A ticket's checks wait in the machine-wide queue even when the check command is `true`; one
  waited over 10 minutes behind other agents' runs, and quitting then left it Blocked
  ("hmux restarted during checks"). Reset is refused while checks run.
- The `kill-server` guard (B-13) refused my clean-up command, as designed.
- The installed `/Applications/hmux.app` was replaced at 13:17:21, during this run, and relaunched.
  Not by this ticket: it ran no install, build or quit against it.

## For the owner: checks that need a remote, a second Mac or the iPhone
Use builds that include `336d4021`; the remote needs the new `hmux-daemon`.
1. Remote workspace, Unattended on: open Stops after a question and a killed tab; wide and narrow (T-14 6).
2. Remote workspace: a ticket asking with three `options` pictures shows them, and Pick answers, in
   the tab and in Overview (T-15 8, T-16 3).
3. iPhone: the list row says "3 designs"; pictures stack, "Or type an answer" below; Answer appears
   once you type (T-16 4).
4. iPhone: tap a picture: full size with ‹ › Close Pick, clear of notch and home bar; Pick answers (T-16 5).
5. iPhone on mobile data with WireGuard: pictures arrive (T-16 6).
6. Settings › Context window 200k, connect a headless remote: its `settings.json` has
   `"contextWindow": 200000`; a new Claude Code tab there says "200k (from
   CLAUDE_CODE_AUTO_COMPACT_WINDOW)"; with "Run Claude on: This Mac" a chat's ring is a share of 200k;
   set Auto and both follow (T-31 1-4).
7. Second Mac B as remote: B set to Auto with Auto-compact off, A set to 200k at 75%. Connect, sleep A,
   reconnect: B's settings and own tabs are unchanged; a chat from A run on A compacts at 75% of 200k
   (T-31 5-7).

## Clean up
- **Clipboard overwritten.** The Copy report check (T-14 5) put a test ticket's debug report on the
  owner's system clipboard. What was there before is lost.
- Both rounds: quit the test app, ended the `hmux-qa-t45` tmux server, deleted `/tmp/t45-qa` (app copy,
  data, repo, worktrees, private lock file) and its `~/.claude/projects/-private-tmp-t45-qa-*`
  transcript folders (19, then 11).
- Round 2: also deleted the build output in this worktree (`target`, `node_modules`, sidecars, `ui/dist`).
- Left: the short Codex sessions in Codex's own history.
- Only files under `docs/qa/` changed. I did not quit, install over or type into hmux, hmux Dev or the
  owner's installed hmux QA.
  I read (read-only) the installed hmux's `hmux.db` for the ticket summaries, and its `app.log` tail.
