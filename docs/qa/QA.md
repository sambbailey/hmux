# hmux QA tracker

The QA engineer's memory. Brief: `docs/qa/AGENT.md`. Reports: `docs/qa/YYYY-MM-DD-*-qa-report.md`. Say **"qa test"** to run it (the lead spawns the `hmux-qa` agent, which reads this file first and updates it at the end).

## Environment
Preferred target: hmux QA (`scripts/build-qa.sh --open`), driven with the QA driver (`hmux qa …`, planned: `docs/superpowers/plans/2026-11-30-hmux-qa-driver.md`). Last run (2026-12-02) used the QA build with GUI control through the driver, but needed a CSP overlay (B-12).

## Test plan (cases, status as of last run)
Legend: PASS · FAIL(bug) · PARTIAL · UNTESTED (reason). Detail per case in the report named in the run history.

| Area | Cases | Status |
|---|---|---|
| `hmux term` CLI: exit codes, usage errors, new/ls/read/send/close, quoting, `--cwd` containment, volume, concurrency | 1.1–1.x | PASS except B-1, B-2, B-3 |
| Socket protocol: version, unknown agent/op, malformed and oversized lines, idle clients | 1.x | PASS except B-4, O-10 |
| Effort picker: pill shown/hidden, ✓, panel, keyboard, pending, restart `--effort` | 2.x | pill logic PASS; panel/keyboard/restart UNTESTED (no GUI) |
| Model picker regression (style refactor) | 3.x | UNTESTED (no GUI) |
| Usage meter: polling fg/bg with pushes arriving, card, Refresh, settings | 4.x | polling PASS; card/Refresh/settings UNTESTED (no GUI) |
| Settings → Claude Code (dev toggles disabled) | 5.x | UNTESTED (no GUI) |
| Regression sweep: tabs, project dropdown, shortcuts, restart/stop, resize | 6.x | UNTESTED (no GUI) |
| Persistence across quit/relaunch (§6.4) | 6.4 | PASS (sessions, store, statuses survive; O-17) |
| Subagent chips (real run): chips/labels, badge, no flap, done retention, read-only panel, Message via lead, panel close | 8.x | a (timer B-7), b, c, d-panel, e PASS; Message via lead FAIL (B-6); overflow, liveness, nested, E3 UNTESTED |
| Subagent transcript view (real run, QA build, a background subagent running three foreground `sleep 25`): 9.1 prompt block pinned, long prompt clipped + expand; 9.2 finished tool group collapsed to a summary ("Ran 3 shell commands") and expands to `● Bash(sleep 25)` + `⎿` result; 9.3 the running call shows its group open with `⎿ running…`; 9.4 status line while running (`<verb>… (Ns · ↓ tokens)`) and `Done in … · … tokens` after; 9.5 "no activity for …" appears only for a running subagent idle over 30 s; 9.6 thinking collapsed; 9.7 long result preview + "show more"; 9.8 over 1000 blocks shows "N earlier blocks hidden", prompt still pinned; 9.9 still read-only, "Message via lead" and close unchanged | 9.x | UNTESTED (feature built 2026-11-30, first QA run pending) |
| Claude (ACP) tab, real run in the QA build (Haiku, trivial prompts; spends a little quota): 10.1 + menu → Claude opens an empty Claude tab (welcome); a prompt shows at once, "Starting Claude…", then the reply streams and the tab goes Done/Idle; 10.2 tool calls are grouped like the subagent view; 10.3 a file write shows the amber permission card (Yes / Yes for this session / No), tab Needs you; Yes writes, No refuses and Claude says so; 10.4 Esc / Stop cancels a running turn, also while a permission card is open; 10.5 logged out (`claude` → /logout in a throwaway setup only) → "Claude isn't logged in." + Log in opens a Terminal tab running `claude`; 10.6 kill the `claude-agent-acp` process → tab Stopped, "Claude stopped." with details + Restart; 10.7 quit and relaunch → opening the tab shows "Loading conversation…" then the old conversation; 10.8 Claude Code tabs unaffected (hooks, status, model/effort pickers, >_ badge on their icon); 10.9 a project CLAUDE.md rule (e.g. "answer in French") is NOT followed in the Claude tab; 10.10 no orphan `claude-agent-acp`/`claude` processes after closing or removing a Claude tab | 10.x | UNTESTED (feature built 2026-11-30; backend checked once against the real adapter: `real_adapter_answers_a_prompt`) |
| Claude tab commands and actions menu (QA build, two Claude tabs open; one login switch spends no quota): 10.11 typing `/` in the Claude tab opens the menu (hmux: /login /logout, then Claude Code commands); typing filters (prefix matches first), Up/Down move, Enter/Tab pick, Esc closes without cancelling a turn; 10.12 `/login` switching Team → personal: the account line in `⋯` updates and the other open Claude tabs reload; 10.13 `/logout` (throwaway setup only): tabs show "not logged in" and Log Out is disabled; 10.14 switching account mid-turn: the turn finishes, then the tab reloads; 10.15 `⋯` (top right of the tab) opens Account (email · org) and Agent sections with focus inside, Esc / outside click / second click close it, and while a login is pending Log In and Log Out are disabled; 10.16 `⋯` → Reload Agent keeps the conversation history | 10.11-10.16 | UNTESTED (built 2026-11-30) |
| Claude tab subagent tabs (QA build, Haiku, trivial prompts; spends a little quota; Settings → the QA build only, never prod): 11.1 ask the lead to `spawn_agent` two subagents ("tests", "docs", each told to write one sentence) → a tab appears for each right after the lead, status dots follow Running/Done, the lead's own tab is Running while any works, the Finished banner comes only after the last one; 11.2 open one and type to it → it replies in its own chat; then ask the lead what you told it → it knows (note line `told subagent …` in the lead's chat); 11.3 a subagent's permission request (ask it to write a file) → its tab and the lead's tab show Needs you, the banner names the subagent, answering resumes it; 11.4 Esc / Stop in a subagent tab stops only that one; Stop on a lead blocked in a foreground `spawn_agent` also stops the subagent it waits on, background ones keep running; 11.5 close a subagent tab → it becomes a chip, the process is gone, clicking the chip reopens it with its history; 11.6 quit and relaunch → subagent tabs return and answer with their history; a note queued before the quit reaches the lead once; 11.7 a plain Claude tab and a Claude Code tab are unaffected (no chips, no extra tools); 11.8 a foreground `spawn_agent` that runs over two minutes still returns (MCP tool timeout untested); 11.9 `/compact` and a handoff in the lead never carry the notes; 11.10 no orphan `claude-agent-acp` processes after closing or removing the lead | 11.x | UNTESTED (built 2026-12-01; backend and UI covered by unit tests only) |
| Agent teams tray, real 2-teammate team: 7a tray/names/dots/status, 7b click-zoom + typing + lead unzoom, 7c ⌥⌘←/→, 7d collapse + relaunch, 7e teardown, 7f lead status/needs_you, 7g layout/console | 7.x | 7a-d,f PASS; 7e,g PARTIAL (zoomed-at-teardown, long names, console errors untested) |
| Claude tab agent teams, agent folders, default settings (QA build, Haiku, trivial prompts; spends a little quota; Settings → the QA build only, never prod): 12.1 Settings → Agents → Claude Code: "Agent teams" is off by default, and with it off the lead has no team tools; 12.2 with it on, ask the lead to spawn a teammate → it appears as a tab; 12.3 type to a teammate → it replies, and the lead hears it (note line in the lead's chat); 12.4 a peer message (`team_message`) wakes an idle teammate that then answers; 12.5 a message storm trips the guard → the lead gets a pause note and the team stops until resumed; 12.6 `stop_agent` on a teammate → it becomes a chip; opening the chip shows its transcript and the tab stays open; a message to it restarts it; 12.7 the Tasks popover lists the shared team tasks and updates as teammates claim and finish them; 12.8 Agent folders = same: subagents share the project folder; 12.9 Agent folders = lead: subagents get a git worktree of the lead's branch; 12.10 Agent folders = always: every subagent gets its own worktree; 12.11 a non-git project falls back to the project folder for every setting; 12.12 delete a subagent that has changes → its branch is kept and the lead is told; 12.13 Use default settings on (default): plugins and skills show in the Claude tab, and the default model, effort and mode are preselected in the dropdowns; 12.14 Use default settings off: the Claude tab is isolated as before (no plugins, skills, hooks, or CLAUDE.md; no default model/effort/mode) | 12.x | UNTESTED (built 2026-12-01; backend and UI covered by unit tests only) |
| Teammate characters (QA build, "Agent teams" on, Haiku): 12.15 ask the lead for two teammates, a frontend and a tests one → each shows its pixel character in the sidebar (also collapsed), Overview and tab header; the lead's chat shows one "joined" line; 12.16 ask one to tell the lead something → "Message from" line, and the lead's message to it shows "Messaged"; a click opens the text; 12.17 the party under the lead's message box shows both with status dots; a click opens that teammate; one that asks has `!`; 12.18 close a teammate with ×, quit and relaunch the QA app → it stays a chip and leaves the party; a message to it brings it back; 12.19 tab menu → Character → pick another → sidebar, party and chat lines change and it survives a relaunch | 12.15–12.19 | NOT RUN (built 2026-12-29; unit tests and the ui-mock server `?mock=1&scenario=team` only) |
| In-app agent toasts (real app, two workspaces): 13.1 two workspaces, an agent in B finishes while viewing A → toast "B · agent — Finished", click switches to it; 13.2 Needs-you toast is amber; 13.3 same for an SDK Claude tab; 13.4 background hmux → macOS banner, no toast; 13.5 Banners off → nothing; 13.6 four alerts → 3 toasts, each gone after 6 s | 13.1-13.6 | PASS (2026-12-02, test/all 7dfefa3; re-run ff4baed: one sound per burst, single lead Finished, Play sound copy mentions toasts) |
| Subagent auto-close (QA build): 15.1 a finished subagent stays ~30 s then leaves the tray (no chip; `message_agent` from the lead brings it back); 15.2 one you are viewing stays; 15.3 ~15 s after you look away it closes; 15.4 a chip reopened then left closes again after ~15 s; 15.5 a subagent you typed to stays open, also across quit/reopen; 15.6 when the lead's run is over its finished chips are removed | 15.x | PASS (2026-12-02); O-30 (chip lingers into the next run) |
| Claude tab question card (QA build, Haiku, trivial prompts; spends a little quota): 17.1 ask Claude to use AskUserQuestion with one single-select question → an amber card "Which …?" with radio options and an Other box, tab Needs you (banner/toast "Has a question for you"); Submit → Claude gets the pick; 17.2 two questions, one multi-select (tick boxes) + Other text → all answers reach Claude; 17.3 Skip → Claude is told you skipped; 17.4 Esc / Stop with the card open → card closes, turn cancelled, not Needs you; 17.5 ↑/↓ move between options, Space ticks, Enter submits; an option with a preview shows it in a monospace block when focused/picked; 17.6 a subagent's question lands in its own tab and rolls up Needs you to the lead; 17.7 a question while a permission card is open waits until the permission is answered; 17.8 quit and relaunch with a card open → it comes back and can be answered; 17.9 a message typed while the card is open is queued, not sent | 17.x | UNTESTED (built 2026-12-02; backend, UI and real-adapter shapes covered by unit tests; recorded fixtures `elicitation*.jsonl`) |
| Terminal tabs never show a false Stopped: 16.1 a new terminal tab, and 5 created at once, stay Idle in state and UI, after the periodic check and after relaunch | 16.1 | PASS (2026-12-02) |
| Leads don't get Claude's Workflow tool: 17.1 "run 4 agents …" → 4 × spawn_agent, 4 subagent tabs, no Workflow denial | 17.1 | PASS (2026-12-02); O-33 |
| Claude tabs keep running when hmux quits (QA build, Haiku, trivial prompts; spends a little quota; QA build only, never prod): 14.1 quit hmux mid-turn, wait for it to finish, reopen → the tab shows the finished turn and continues live; `tmux -L <socket> ls` lists an `hmc-` session per Claude tab while hmux is closed; 14.2 quit with a permission card open, reopen → the card is still there and answering it works; 14.3 Stop a tab → `tmux -L <socket> ls` has no `hmc-` session for it; 14.4 a subagent that auto-closes ends its `hmc-` session; 14.5 kill an `hmc-` session while hmux is closed, reopen → that tab is idle (not stuck Running) and restarts on a prompt; 14.6 after reopen, a lead's subagent tools (`spawn_agent`, `list_agents`) still work without restarting the tab; 14.7 `hmux-hook mcp` with hmux closed says `hmux is closed; try again when it is open`; 14.8 a lead spawns background subagents, quit mid-turn, reopen → when each subagent finishes (live, or while hmux was closed) the lead is woken once with its report and the subagent auto-closes | 14.x | PASS on re-run (ff4baed): 14.1-14.8 incl. 6/6 relaunches with reports owed, kill-after-wake keeps reports, identical-text reports both delivered (first run 7dfefa3: B-8, B-9, B-10) |
| 14.9 quit while a lead has a leftover finished chip and a running subagent, reopen → the running subagent keeps running and reports; 14.10 kill hmux right after a wake is logged → owed reports arrive once after relaunch; 14.11 two subagents with identical replies → both reports reach the lead | 14.9-14.11 | PASS (re-run ff4baed); 14.10 exact pre-write window not hit |
| Ticket board (QA build, Haiku, trivial tickets; spends a little quota; Settings → the QA build only, never prod; ⌘B opens the board): 18.1 autostart: with auto-start on and max concurrent 2, add three tickets → two go In Progress with a tab and worktree each (`T-<n>` tab names, branch `hmux/t-<id>-…` cut from base), the third waits in Backlog in order; finishing one starts the next; 18.2 checks: set a failing check command → submit gives the agent the output tail, the card shows retries n/3; after the max the ticket is Blocked; a passing command moves it to Review; 18.3 ask/answer: the agent calls `ticket_ask` → card Blocked with the question, answer in the drawer → back In Progress and the agent continues; a permission card left open past `blocked_after_secs` (stricter mode only) → Blocked with the command shown; 18.4 approve clean: Approve & merge → `T-<id>: <title>` merge commit on base (`--no-ff`), worktree removed, branch deleted, tab archived, ticket Done; the main checkout is untouched otherwise; 18.5 approve dirty: base checked out in the main checkout with uncommitted changes → refused with "commit or stash in <path> first", base and ticket unchanged; 18.6 approve conflict: a merge conflict → nothing merged, ticket stays in Review with the error; 18.7 behind base: merge another ticket first → the other Review ticket shows "behind base", Approve becomes "Rebase first", which sends the rebase prompt and moves it to In Progress; 18.8 restart mid-run: quit hmux with a ticket In Progress, reopen → it is Blocked ("hmux restarted; resume or reset"), resume works, reset removes worktree and branch after confirm and keeps history; 18.9 agent-created tickets: an agent calls `ticket_create` → bottom of Backlog with a "from …" badge (the creator's ticket) and an event linking the two; beyond `max_created_per_run` the tool returns an error; 18.10 hold mode: `agent_ticket_mode` = hold → agent-created tickets sit in Backlog flagged "proposed" and never auto-start until Start is pressed; 18.11 send back: notes reach the same tab (it keeps its context) and the ticket returns to In Progress; 18.12 drag rules: Backlog → In Progress starts, Review → Done approves, any → Backlog resets, other drags are refused with a toast; 18.13 config: change a project's board setting → the next run uses it, a running ticket keeps its start-time config (visible in run history); "Inherited"/Reset restores the global value; 18.14 no ticket data in the repo: `git status` and `git log` of the project show nothing from `hmux.db` | 18.1-18.14 | UNTESTED (built 2026-12-03; engine, git and UI covered by unit tests only; no GUI run yet) |
| Plan-first tickets (QA build or prod with owner's OK): 19.1 ⌘K → New ticket, type a thought, ↵ → planning dialog opens, Claude reads code and asks one question at a time, stage strip moves Talk → Design → Plan; 19.2 the plan card lists numbered steps with real files (new files marked), Approve ⌘↵ starts the ticket with a fresh agent and the quick look shows step progress; 19.3 an epic plan with two sub-tasks → Approve creates/starts them with their own steps; 19.4 a plan change rated above Board settings → "Agents decide up to" (default 6): the agent proposes a different file for a step → ticket Needs you, change card, Approve change edits the step and the agent carries on, Reply answers instead; one at or below it, the ticket keeps running and its timeline shows "Plan updated (level n)"; 19.5 Esc mid-plan, reopen ⌘K → the same chat returns; restart hmux mid-plan → it still returns; 19.6 Write it myself (⌘E) still creates a ticket the old way; a Backlog ticket with a plan shows "Approve plan and start", not Start; 19.7 Board settings → Planner: model defaults to Opus 5.5 and the planner tab uses it | 19.1-19.7 | UNTESTED (built 2026-12-09; backend and UI covered by unit tests only) |
| Plan-first tickets, T-85 (QA build or prod with owner's OK): 20.1 ⌘K → New ticket: the first prompt is 880px wide with an 8-row box, and after ↵ the chat dialog fills the window with an even ~48px margin on all four sides, centred (1600px wide at most; the first-prompt frame stays top-anchored); 20.2 paste a screenshot (and pick one) on the first prompt before Plan it with Claude → thumbnail shows, the planner's first reply describes the image, the strip clears after start; 20.3 the real Claude logo shows in place of ✻ in the dialog header, the Plan it with Claude row, Plan with AI buttons, the ticket drawer's Plan row and the ticket tab's planning header; 20.4 once the plan has steps the trail sits on Approve (Talk, Design, Plan done), also in the ticket tab's planning chat header; 20.5 ⧉ in the dialog header closes ⌘K and opens the ticket tab with the same chat; close the tab, click the ticket on the board → the same chat resumes; 20.6 a new ticket shows Naming… on the board card and plan card, and the header reads Planning T-n, until the planner retitles it; then the header reads Planning {title} with T-n muted; renaming it yourself clears Naming… too; 20.7 while Claude is mid-reply (e.g. revising steps after a change request) Approve is disabled with the note Claude is still working on the plan, ⌘↵ does nothing, and the ticket view's Approve plan and start row is disabled; both enable when it goes idle; 20.8 expand the message box (planning dialog, ticket tab, a normal agent tab): in the chat panes it takes at most half the pane, messages stay visible above it, the send button is never clipped; in a normal agent tab it looks as before | 20.1-20.8 | NOT RUN (built 2026-12-09, T-85; unit tests only, no app launched) |
| Agent needs you (T-87; QA build or prod with owner's OK): 21.1 a ticket agent calls ticket_ask with approval=true, a file and a detail → ticket quick look and ticket tab show the block FIRST, above the Plan, with a one-line question, folded Details, Open <file>, Approve / Request changes (box only after Request changes); 21.2 the board card shows 'Needs you — <question>' (max two lines); 21.3 the agent's own tab shows the same block above the composer; 21.4 Open launches the file (a path outside the worktree is refused); 21.5 Approve in the tab → the block disappears in the tab, ticket view and card, the agent continues and does NOT ask again; repeat answering from the ticket view; 21.6 a plain ticket_ask (no approval) shows a text box + Answer (+ Resume in the ticket view only); 21.7 a long multi-line question is cut to its first line, the rest under Details | 21.1-21.7 | UNTESTED (built 2026-12-09; unit tests only, not run in the app) |
| Simulator pane (QA build, on a simulator made for the test; needs Xcode): 22.1 open from ⌘K, tap, type, scroll, rotate, screenshot; 22.2 helper killed, device shut down, deleted and added elsewhere; 22.3 split survives a restart, no helper left after closing or quitting; 22.4 speed | 22.x | PASS (2026-12-28), gaps listed in `docs/qa/2026-12-28-simulator-pane.md` |
| Agents open the simulator (QA build, only `hmux-sim-test` ticked for the workspace; spends a little quota): 23.1 a Claude chat asked to open the simulator on the side shows it beside the chat, live, with no permission prompt; 23.2 the same in a Claude Code tab; 23.3 asked for a simulator that is not ticked, it is refused and names the ticked one; 23.4 typing in another tab, and in the same chat, while it opens: no letter lost, same tab selected; 23.5 switch off, ask again in the same chat: refused, with the reason; 23.6 the settings section against the mock | 23.x | The owner confirmed that `sim_open` works (2026-12-28); the single checks were not recorded; 23.6 seen in the browser mock only |
| Agents use the simulator (QA build, only `hmux-sim-test`; spends a little quota): 24.1 a Claude chat turns on Reduce Motion; 24.2 the same in a Claude Code tab; 24.3 a tap in landscape; 24.4 the owner takes over, Hand back; 24.5 focus lost or a touch during a swipe; 24.6 a second agent; 24.7 in the background; 24.8 accents and emoji; 24.9 terminal delay; 24.10 the window against the mock | 24.x | PASS (2026-12-28) but for 24.2 (partly), 24.7 (hmux in the background) and 24.10 (not checked); see `docs/qa/2026-12-28-agent-sim-control.md` |

## Open bugs
| ID | Sev | Title | Status |
|---|---|---|---|
| B-15 | Major | Ticket page actions (Approve & merge, Send back, Start now, close) are off-screen at 700px; rail keeps 240px (2026-12-30) | open, ticket T-50 |
| B-16 | Major | A refused Start on a waiting sub-task still clears its "starts after" (2/2, 2026-12-30) | open, ticket T-51 |
| B-17 | Minor | `board_create` says the ticket auto-starts when auto-start is off | open |
| B-18 | Minor | `tab_exited` stop shows an internal adapter log line as its reason (2/2) | open |
| B-19 | Minor | Git side pane squeezes the chat to 75px in a 700px window (2/2) | open |
| B-13 | Critical | All agents (6 Claude tabs + 6 Claude Code tabs) died in the same ms on 2026-12-06 18:01:52Z: the shared `tmux -L hmux` server went away; cause unknown. See `docs/qa/2026-12-08-tmux-server-death-investigation.md` | recovery built 2026-12-23 (feat/tmux-recovery): agents are brought back after a server death, the death is logged (`tmux server gone`), and `kill-server` from an agent is refused. Seen again 2026-12-16 15:03:11Z and 2026-12-27 18:58:12Z. Cause of the last one found: Force Quit in the Dock on a Chrome an agent had opened made macOS SIGTERM the tmux server too. Not fixed |
| B-14 | Minor (tests) | `hmux-test-api-*` tmux servers from cargo tests leak (10 alive on 2026-12-08); same doc | fixed 2026-12-23: one test ended with its pane attached, which kept its server alive; it now detaches. Fixtures also name their socket after the test pid, and each test run ends servers whose test process is gone |
| B-6 | Major | Subagent panel "Message via lead" fails: `pane not attached`, nothing typed (2/2) | open |
| U-1 | Minor (unconfirmed) | Beta tab click right after alpha once selected the lead instead (not reproduced) | open: single sighting |
| B-5 | Minor (unconfirmed) | Restart passes `--effort <old level>` after the model moved to one without effort | open: verify claude's behaviour first |

## Observations backlog (not bugs; owner's call)
- O-1 Usage never decreases within a window (`merge_window`); one bad high reading sticks until reset.
- O-2 Duplicate tab names and id-shaped names are allowed; name addressing then fails.
- O-3 `close` works on any CLI-created tab in the project, not just the caller's (`created_by` stores a display name).
- O-4 `ls` status of terminal tabs is always `idle`.
- O-5 `-- cmd…` is an argv run via `/bin/sh "$@"`, not a login-shell string; no aliases or `&&` in one string; document `-- sh -c '…'`.
- O-6 Unknown or stale `HMUX_AGENT_ID` exits 1; spec's "not in hmux" is 2.
- O-7 CLI: no `--help`; `hmux foo` says "expected a command"; error text mentions "numbered" though numbers aren't supported; names can't start with `-`.
- O-8 `--cwd` relative paths resolve against the project root (undocumented).
- O-9 `--json` does not cover errors (plain stderr only).
- O-10 Malformed request-shaped lines get no reply (fall into the `Usage` variant); a 1 MB `agent_id` is echoed back whole.
- O-11 Effort pending state: re-picking the reported level while pending dims for 30 s; reverts on timeout, not on the next push.
- O-13 Tab overflow: only ~5 tabs visible, no count/menu/fade cue; an agent can bury the owner's tabs.
- O-15 Effort pill depends on an up-to-date `hmux-hook`; hint in the UI would help.
- O-16 Title ring can differ from Claude's own statusline (`merge_window` plus fresher poll).
- O-17 After an app relaunch the effort pill is hidden until the agent's next statusline push (~50 s): the live flag isn't persisted (by design: hidden until reported). Model pill unaffected.
- O-18 A blank Dev screenshot came from capturing a covered window, not a crash.
- O-19 Lead tab shows Done/check right after spawning a team while teammates still run; teammate label flips finished -> idle. FIXED in c52e1b3 (lead goes Idle, not Done, while teammates run); re-verify.
- O-20 `hmux qa key` sends no `code` and no xterm input, so ⌥⌘←/→ and typing need `eval` workarounds (KeyboardEvent with code; input event on `.xterm-helper-textarea`).
- O-21 QA screenshots taken while the window is not frontmost show a blank terminal; activate it first.
- O-22 Claude's trust dialog blocks fresh throwaway projects with project hooks.
- From the effort review (deferred minors): `/effort`/`/model` typed into a half-typed prompt; picker specs use real sleeps; mock-api has no effort; no focus ring in the effort list when busy.
- O-23 Global agent-teams env makes named background agents teammates (no Subagent hooks); O-24 panel shows injected system-reminder prompt row; O-25 one "Finished" banner per lead wake-up while subagents run [FIXED in c52e1b3, re-verify]; O-26 synthetic task-notification prompt clears done chips; O-27 lead shows Done not Idle while subagents run [FIXED in c52e1b3, re-verify]; O-28 SubagentStop has no last_assistant_message.

- O-29 `hmux qa new-agent --kind acp` rejected by the CLI though the app accepts it. O-30 A subagent in its finish grace when a new lead run starts lingers as a chip through that run (sets off B-10). O-31 Each subagent finish gets a toast + Glass sound; a 4-subagent burst gave 6 overlapping sounds in 3 s. O-32 Settings "Play sound: With each banner" also covers toasts now. O-33 Lead ran "4 agents in parallel" serially (model choice). O-34 Relay logs `exit 0` for a signalled adapter (tab still marked crashed). O-35 Context meter 10% → 4% across a mid-turn reconnect (single). O-30 still present at ff4baed (stale chips id1/id2 lingered through the next run) but no longer sets off B-10. O-31/O-32 fixed in 3df3633 (verified). O-36 (single) after `stop_agent`, viewing an old Claude tab restarted its adapter (`start gen 4`) while state stayed `stopped`; a live `hmc-` session was left at quit. O-37 (unconfirmed) right after `hmux qa add-project`, `button.new` created the tab in the previously shown project. Test note: Claude Code refuses `sleep N` in Bash; use long text output for long turns. System Events scoped to `com.hmux.app.qa` can answer the native Remove sheet.
- O-38 A question an Unattended agent decides itself is not listed under Stops. O-39 A waiting ticket with no plan says "Queued" on its page without naming what it waits for. O-40 Ticket checks queue behind other full runs even when the command is `true`; Reset is refused meanwhile.

## Cursor tab (T-75), 2026-12-05
Protocol checked by hand against the real `cursor-agent acp` (2026.11.22): `docs/acp-cursor-spike.md`. Automated: fake-adapter runtime tests (launch dispatch, not installed, logged out, no subagents for Cursor leads, queue instead of steering, Claude account reload skips Cursor tabs) and UI specs (+ menu row, palette entry, notices, hidden Claude-only controls). Full `npm test` green.

**Not yet run in hmux Dev** (needs the owner's go-ahead to open it). Checks to run:
1. + menu > Cursor opens a "Cursor" tab; a prompt gets a reply.
2. A command not on Cursor's allowlist shows a permission card; Allow runs it.
3. Quit and reopen hmux Dev: the tab resumes through `session/load` (an unknown id should fall back to a fresh session).
4. Start hmux Dev with `PATH` lacking `cursor-agent` and no `~/.local/bin/cursor-agent`: "cursor-agent isn't installed" notice, no spinner.
5. Logged out (`cursor-agent logout`): "Cursor isn't logged in"; Log in opens a "Cursor login" Terminal tab; after login, sending again works without restarting hmux.

Known gap: `session/cancel` makes cursor-agent end the turn with `stopReason: "end_turn"`, so a stopped Cursor turn is recorded as done, not cancelled.

## Cursor settings (T-76), 2026-12-05
Automated, all green (`npm test`: full cargo + UI): settings fields and old-file defaults; `cursor_models` parse/list (fake `cursor-agent`, not installed, auth required); runtime tests with the fake adapter (new Cursor session gets saved mode then model, unoffered model skipped, mode already current sends nothing, resumed session untouched, Claude tab ignores Cursor defaults, Cursor tab ignores Claude `defaultModel`); settings-panel specs (nav, page contents, model list with Auto first, saves, not installed / not logged in, saved model missing from list). `./scripts/build-dev.sh` built `hmux Dev.app` fine.

Checked by hand against the real `cursor-agent acp` (2026.11.x, script, no app): `session/new` reports `configOptions` with `mode` (agent|plan|ask) and `model` (bracketed ids such as `composer-2.5[fast=true]`); `session/set_mode` `plan` and `session/set_config_option` on `model` are both accepted. Finding: `cursor-agent models` prints ~350 variant ids (`composer-2.5-fast`) that the adapter does not accept, so the Cursor page lists models from a throwaway `cursor-agent acp` session instead (same live source, correct ids).

**Not run (needs the owner to open hmux Dev; ticket agents must not launch apps).** Steps:
1. Settings nav shows Claude and Cursor (brand icons); Claude page unchanged from the old Agents page.
2. Cursor page: Default model lists Auto first, then Cursor's models; Default mode lists Agent / Plan / Ask. Pick a model and Plan; reopen Settings: both kept.
3. Open a new Cursor tab (+ menu > Cursor): footer shows the picked model and Plan.
4. Quit and reopen hmux Dev, resume that tab: model and mode unchanged (even after changing the defaults in between).
5. New Claude tab: unaffected by the Cursor defaults.
6. Start hmux Dev with `cursor-agent` off `PATH` (and no `~/.local/bin/cursor-agent`): Cursor page shows the not-installed message and keeps the saved model selectable.
7. `cursor-agent logout`: Cursor page shows the login hint.

## Split groups (T-77), 2026-12-05
Automated: group model and `set_groups` validation (cargo), layout logic, group view, drag into groups, focused-cell routing (UI specs). Not run in the app (ticket agents must not launch apps). Checks to run in hmux Dev:
1. Build a 1+2 layout (drag a tab onto a cell's edge, then another onto the other cell's edge) and a 2×2 layout. Each cell shows its own terminal or chat, status line and footer; the focused cell has the accent outline.
2. Strip cluster: group members sit together in a labelled cluster, visibly distinct from solo tabs in dark, light and Nord. ⌘1-9 and the tab list follow the displayed (clustered) order.
3. Drag a member out onto the strip: it becomes a solo tab; a pair dissolves back to two solo tabs.
4. Drop refusals: a 5th tab onto a full 2×2 group, and a subagent tab onto any cell or tab, change nothing (no group saved).
5. Restart one member (⌘R / menu): only that cell remounts; the others keep their scrollback.
6. Close the focused member (⌘W): that agent closes, focus moves to its neighbour, the group shrinks; closing one of a pair leaves two solo tabs.
7. A Claude tab's subagent opened inside a cell shows its panel in that cell only; the other cells are unaffected.
8. Drag a divider, quit and relaunch: ratios are kept. After a drag, every terminal's size is correct (type `stty size` or resize a full-screen app in each cell).
9. Finder file drop with a group on screen: the escaped paths are typed into the focused cell's agent, not the others.
10. Notifications and "Needs you" banners are suppressed only for the focused cell's agent; a needs-you in an unfocused cell still notifies.
11. Model / effort pickers in an unfocused cell: after picking, that cell becomes focused and its terminal has the keyboard.
12. ⌘K, the Board's open-tab and notification clicks on a grouped agent show its group focused on that agent. Opening Board / Git / Settings or switching project and back restores the group with the same focused cell.
13. Escape during a tab drag cancels only the drag (an open palette stays open).
14. **Background-task panel is global:** `bg.open` is one value, so only one background-task panel is open at a time across all cells (opening one in another cell closes the first). Expected, not a bug.
15. Open a subagent, teammate or ticket-reviewer tab of a grouped Claude tab (strip, Board, notification or ⌘K): the group stays on screen with the same number of cells and the child shows inside its lead's cell. Click the lead's tab to go back; clicking inside the cell keeps the child.
16. Press Escape mid-drag, then release the mouse over the same tab: the tab is not selected by the release click.

## Project commands (T-84), 2026-12-09
Automated: file loading and merge, Zed variables, bad files, add/ensure (cargo `project_commands`); run, focus-existing, Restart rerun, cwd refusal (cargo `app_state`); API (cargo `api`); ⌘K rows, Restart button, Add form (UI specs). Not run in the app (ticket agents must not launch apps). Checks to run in hmux Dev, in a project with a `.hmux/commands.json` and a `.zed/tasks.json`:
1. **Run from ⌘K:** ⌘K shows a Commands group first, rows tagged `hmux` / `zed`, command line as detail. Run one: a Terminal tab named after it opens in the command's folder with its env (`pwd`, `echo $VAR`), and stays open with its output after the command exits.
2. **Focus existing:** run the same command again from ⌘K: the open tab is selected, no second tab or process starts (also after the command exited).
3. **Restart:** hover a command tab: ⟳ shows left of ×, `text-3`, no accent at rest. Click it, and the tab menu's Restart: the command runs again in the same folder with the same env.
4. **Restart after relaunch:** quit and relaunch hmux, then Restart a command tab: it reruns the saved command (not a plain shell).
5. **Zed merge:** a Zed task with the same label as an hmux command shows once, tagged `hmux`. A Zed task using `$ZED_WORKTREE_ROOT` runs in the project; one using `$ZED_FILE` is not listed. Comments and trailing commas in `tasks.json` are fine.
5b. **VS Code merge:** in a project with a `.vscode/tasks.json`, `shell`/`process` tasks list tagged `vscode`, after hmux and Zed; a same-named one shows once, from the earlier source. `${workspaceFolder}` runs in the project; tasks using `${file}`, `${input:…}` or `${env:…}`, `dependsOn`-only and `npm`-type tasks are not listed.
6. **Bad file:** break `.hmux/commands.json` (e.g. `[{`): ⌘K shows a row "`.hmux/commands.json: <error>`"; Zed tasks still list.
7. **Edit commands…:** in a project without `.hmux/commands.json`, ⌘K Edit commands… creates it with one example and opens it in the default editor; a second run opens it unchanged. Not offered for a remote project.
8. **Add command…:** ⌘K Add command… turns the palette into the form (compare with `docs/design/add-command-mock.html`). Add with folder and env appends to `.hmux/commands.json` and closes; the next ⌘K lists it. A duplicate name shows the error under Name; an env line without `=` shows it under Env; Esc / Cancel close without writing. Works on a remote project too.

## Usage limit wait, 2026-12-26

Only a real limit shows these. Next time one is hit, check:

- A Claude tab mid-turn shows a hollow dot and the reset time within about a minute, and carries on after the reset. Same for a weekly limit.
- A tab with subagents running: all of them carry on.
- Restart hmux during the wait: the tab still waits, then carries on.
- With several agents waiting, how much of the new window they use at once.

## Scheduled tickets, 2026-12-27

Covered by cargo and UI tests only; not run in the app (ticket agents must not launch apps). All **not run**. Use hmux QA:

1. An hourly schedule: a ticket appears when due, named after the schedule and the date, and goes through the board.
2. Run now: the ticket appears at once and the next due time stays; with the last ticket not Done, the form says why.
3. A run that finds nothing: the agent calls `ticket_nothing_to_do`, the ticket leaves the board and the schedule reads "Nothing to do · <time>".
4. A time missed while hmux was closed: reopening makes one ticket, not one per missed time.
5. A remote workspace: the form says "the server’s time" and the ticket is created on the server.
6. Closing a ticket with "nothing to do" in the real app: the agent's own tab closes during its call; nothing errors or is left behind.
7. New ticket still takes keyboard focus (it doesn't in headless Chrome).

## Ask a mentioned agent, 2026-12-29

Spends a little of each account's usage. From a Claude tab, in one workspace with a Codex, a Grok and a second Claude tab. 1 passed on 2026-12-29 through the daemon (all three replied); the rest is not run.

Run 2026-12-30 (T-45): 8, 9, 10, 11 PASS (10 in dark and light, at 1200 and 700px).

1. `@` the Codex tab, "ask it to reply with the word ready": the Claude tab shows "Messaged Codex", the Codex tab "Message from" the Claude tab, and the reply wakes Claude once under "Message from Codex". A click on a line opens its text. Same for Grok and the other Claude tab.
2. No `@`: Claude says it can't message the agent and why.
3. A fourth question after one `@` is refused; a new `@` allows three more.
4. The target is working: the question waits in its queue, and removing it there tells Claude within a few seconds.
5. Close the target, or press Stop in it, while Claude waits: Claude is told once.
6. Quit and reopen hmux while the target works: Claude hears the reply once.
7. The target's account is at 90% or more of a limit: refused, nothing reaches the target.
8. Both chats at desktop width and in a narrow window: the lines stay on one line, long names cut.
9. T-25. Give a second Claude tab a long job (for example "run `sleep 20` six times, one call each, then say done"), then `@` it from another and ask a question. It takes the question at its next step, calls `reply_agent`, carries on and finishes its job; the asker gets only the reply, not "done".
10. T-25. Ask a busy Codex tab: the queue row reads "Sends when <name> finishes this turn", cut with an ellipsis in a narrow window, the question text still visible. Check dark and light.
11. T-25. Ask a busy Claude tab, then quit and reopen hmux before it replies: it replies once, and the asker hears it once.
12. T-54, not run. With "Chats can message ticket agents" off and a ticket T-44 running, tell a chat "message T-44's agent": it is refused and the answer names the setting.
13. T-54, not run. Turn the setting on and repeat in a chat that was already open: it is sent, T-44's tab shows "Message from" the chat, and the reply wakes the chat.
14. T-54, not run. Ask the chat to send four messages in one go: the fourth is refused. Write to the chat again: it is sent.
15. T-54, not run. Name a ticket with no running agent: the chat says so and nothing is sent.
16. T-54. The switch in board settings (Agent group, after "Chat confirm timeout"), in the global defaults and in a workspace, at a wide and a narrow window. 2026-12-30:
    - Mock page (`?mock=1`, headless browser, 1200 and 700px, dark): PASS. The row matches the mock; off at first, a click turns it on and says Saved; a workspace says Inherited; no sideways scroll.
    - hmux Dev: not run. It builds (`scripts/build-dev.sh`), but a ticket agent may not launch an app. Steps: `npm run build:dev`, open the built `hmux Dev.app` with a new `HMUX_DATA_DIR` and `HMUX_TMUX_SOCKET`, then Settings → Board, globally and for one workspace, wide and narrow.

## Fixed (re-verify on the next run)
| ID | Fix |
|---|---|
| B-8 | `a4a2839` no view refresh under the tabs lock; verified 6/6 relaunches on ff4baed |
| B-9 | `40680aa`, `ff4baed` owed reports kept until written; verified 2/2 kill-after-wake |
| B-10 | `65a48da` reconnect never ends the run of a lead whose subagent still works; verified |
| B-11 | `86bb463` no Finished while a wake is owed; verified |
| B-1 | `f539896` names reject control characters; CLI `ls` neutralises old ones. Re-verified 2026-12-02 |
| B-2 | `67b2066` `read --tail N` returns exactly N lines; `--tail 0` is empty. Re-verified 2026-12-02 |
| B-3 | `92fa5f3` `send` chunks text (200 KB tested). Re-verified 2026-12-02 |
| B-4 | `5219163` accept thread stops waiting inline after 3 idle clients in a row. Re-verified 2026-12-02 (5 idle clients) |
| B-7 | `1f2dc24` chip timer ticks while any chip runs, whatever the lead's status (QA ran on `5bbf7eb`, before it; spec 'chip timers keep ticking while the lead is idle') |
| O-26 | task-notification wake-up prompts no longer clear done chips (`TaskNotification` hook event; real owner prompt still does) |
| B-12 | driver `eval` / `text` / `click` worked with no CSP overlay on master `7cd012b2`, 2026-12-30 |
| O-14 | `98257bf` `kill_server` removes the socket file; tests no longer leak |

## Git view in a narrow window (T-12), 2026-12-29
Not run (needs the running app). Steps:
1. Open `?mock=1&link=ready` (or a real repo), sidebar open, window 700px, Git view. Expect Branches · History · Changes under the toolbar, History shown, commit subjects readable.
2. Click a commit: Changes shows its files with whole names. Click a file: the diff takes the full width; its Changes button and Esc go back, focus on the file row.
3. Branches: click a branch far down the history. History shows with that row scrolled into view.
4. Check the Uncommitted pane's commit box, a stash, and Push still fit. Repeat in dark and light.
5. Widen past about 1000px: three columns again, no switcher.

## Mid-turn compaction (T-28), 2026-12-29
Real run, without the app: the installed `hmux-acp claude` adapter driven over ACP with
`CLAUDE_CODE_AUTO_COMPACT_WINDOW=200000`, `CLAUDE_AUTOCOMPACT_PCT_OVERRIDE=80`, user settings loaded,
on Opus 5.5, for which this Mac's settings save a 1M window. One turn reading ten files: Claude compacted
by itself at 149k tokens (75% of 200k), 25k after, finished all ten and answered correctly. No `/compact`.
Claude Code 2.1.358, `claude -p /autocompact`: saved setting alone "1m (from settings)"; with the variable
"200k (from CLAUDE_CODE_AUTO_COMPACT_WINDOW)"; with a settings file's `env` naming 300000 as well, "300k",
so a value in a settings file's `env` wins over hmux's.

Run 2026-12-30 (T-45): 2, 3 PASS; 4 PARTIAL (variable set, `/autocompact` not typed); 1 not run. Steps:
1. Settings › Context window 200k, Compact at 90. Start a new Claude tab and give it a long task in one turn.
   Expect "Compact conversation" mid-turn before the ring reaches 100%, and the work going on after.
2. Window Auto, a model with no saved window: the ring is a share of 400k.
3. Settings: check the two changed notes (Auto-compact, Context window) at the normal and a narrow width.
4. A terminal Claude Code tab: `/autocompact` says "from CLAUDE_CODE_AUTO_COMPACT_WINDOW".

## Remotes get the context window settings (T-31), 2026-12-30
The app sends Auto-compact, Compact at and Context window to each remote on connect and on change
(`set_compaction`, with its install id). The remote uses them for the tabs whose Claude runs on that
Mac. A headless `hmux-daemon` also saves them as its own, so its other tabs follow (two apps: the last
to send wins for those). Another Mac running hmux keeps its own Settings and its tabs.

Not run (needs a remote and a second Mac; owner's list in the T-45 report). Headless remote with the new `hmux-daemon`:
1. Settings › Context window 200k, then connect. Its `settings.json` has `"contextWindow": 200000`.
2. New Claude Code terminal tab on it: `/autocompact` says "200k (from CLAUDE_CODE_AUTO_COMPACT_WINDOW)".
3. With "Run Claude on: This Mac", a new Claude chat on it: the ring is a share of 200k.
4. Set Context window to Auto while connected: its `settings.json` follows; a new tab has no variable.

Another Mac (B) as the remote, both with this build:
5. On B set Context window Auto and Auto-compact off. On A set 200k at 75%. Connect A to B.
6. B's Settings page and `settings.json` stay as they were, also after A sleeps and reconnects, and a new
   tab opened on B itself has no `CLAUDE_CODE_AUTO_COMPACT_WINDOW`.
7. A chat from A on B with "Run Claude on: This Mac": the ring is a share of 200k and compacts at 75%.

## Open checks of T-14 to T-32 (T-45), 2026-12-30
| Case | Result |
|---|---|
| 25.1 Unattended: merger Apply/Send back/Undo, lock, re-review, level 7/10, tab restart, stale permission, Stops, Copy report (T-14) | PARTIAL: actions PASS; level 7 not under Stops (O-38), macOS alert not observed, merger drawer narrow fails (B-15), remote UNTESTED |
| 25.2 Designs in questions: ticket view, tab, Overview, typed and picked answers (T-15, T-16) | PARTIAL: those PASS; "Open file" not clicked (opens another app); plan change, remote, iPhone UNTESTED |
| 25.3 Sub-task chain and labels, wide and narrow (T-18, T-20, T-26) | PARTIAL: chain, card and labels PASS; drawer wait line UNTESTED (O-39); B-16, B-17 |
| 25.4 Locked merge, nudge status, full-run queue, queue after restart (T-19, T-21, T-22, T-24) | PASS (two-chat queue run used a private lock file) |
| 25.5 Send-back by owner and reviewer waits for a slot (T-27) | PARTIAL: behaviour PASS; narrow Start now cut with sidebar open (B-15) |

## Run history
| Date | Target | Scope | Result | Report |
|---|---|---|---|---|
| 2026-11-30 | hmux Dev (build 1394429), no GUI control | CLI, protocol, effort pill, usage polling | 0 Blocker, 0 Critical, 1 Major, 4 Minor, 16 observations | `docs/qa/2026-11-30-hmux-dev-qa-report.md` |
| 2026-11-30 | hmux QA (master d181e74) | Agent teams UI with a real 2-teammate Claude team | 0 confirmed bugs, 1 unconfirmed Minor; (a)(b)(c)(d)(f) PASS, (e)(g) PARTIAL | `docs/qa/2026-11-30-agent-teams-qa-report.md` |
| 2026-11-30 | hmux QA (master 5bbf7eb) | Subagent chips with a real 2-background-subagent run | 0 Blocker, 0 Critical, 1 Major (B-6), 1 Minor (B-7), 6 observations | `docs/qa/2026-11-30-subagent-chips-qa-report.md` |
| 2026-12-02 | hmux QA (test/all 7dfefa3, 0.3.14; QA build plus a CSP overlay so the driver works) | Combined build: Claude tabs in tmux (14.x), subagent auto-close, toasts, terminal Stopped fix, no Workflow for leads; CLI/protocol regression | 0 Blocker, 1 Critical (B-8), 3 Major (B-9, B-10, B-12 tooling), 1 Minor unconfirmed (B-11), 7 observations; B-1 to B-4 re-verified fixed | `docs/qa/2026-12-02-combined-build-qa-report.md` |
| 2026-12-02 | hmux QA (test/all ff4baed, CSP overlay again) | Re-run of B-8 to B-11, sound burst, identical-text reports, 14.x and auto-close smoke | B-8, B-9, B-10, B-11, O-31, O-32 verified fixed; B-12 still open; 2 new observations (O-36, O-37) | same report, re-run section |
| 2026-12-30 | hmux QA (master 7cd012b2, reused build; follow-up built from 336d4021; throwaway data) | Real-app checks left open by T-14 to T-32 | 0 Blocker, 0 Critical, 2 Major (B-15, B-16), 3 Minor, 3 observations; B-12 fixed | `docs/qa/2026-12-30-t45-open-checks-qa-report.md` |
