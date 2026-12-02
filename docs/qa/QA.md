# hmux QA tracker

The QA engineer's memory. Brief: `docs/qa/AGENT.md`. Reports: `docs/qa/YYYY-MM-DD-*-qa-report.md`. Say **"qa test"** to run it (the lead spawns the `hmux-qa` agent, which reads this file first and updates it at the end).

## Environment
Preferred target: hmux QA (`scripts/build-qa.sh --open`), driven with the QA driver (`hmux qa …`, planned: `docs/superpowers/plans/2026-11-30-hmux-qa-driver.md`). Last run was against hmux Dev without GUI control.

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
| In-app agent toasts (real app, two workspaces): 13.1 two workspaces, an agent in B finishes while viewing A → toast "B · agent — Finished", click switches to it; 13.2 Needs-you toast is amber; 13.3 same for an SDK Claude tab; 13.4 background hmux → macOS banner, no toast; 13.5 Banners off → nothing; 13.6 four alerts → 3 toasts, each gone after 6 s | 13.1-13.6 | UNTESTED (built 2026-12-02; owner decides when to run) |
| Claude tabs keep running when hmux quits (QA build, Haiku, trivial prompts; spends a little quota; QA build only, never prod): 14.1 quit hmux mid-turn, wait for it to finish, reopen → the tab shows the finished turn and continues live; `tmux -L <socket> ls` lists an `hmc-` session per Claude tab while hmux is closed; 14.2 quit with a permission card open, reopen → the card is still there and answering it works; 14.3 Stop a tab → `tmux -L <socket> ls` has no `hmc-` session for it; 14.4 a subagent that auto-closes ends its `hmc-` session; 14.5 kill an `hmc-` session while hmux is closed, reopen → that tab is idle (not stuck Running) and restarts on a prompt; 14.6 after reopen, a lead's subagent tools (`spawn_agent`, `list_agents`) still work without restarting the tab; 14.7 `hmux-hook mcp` with hmux closed says `hmux is closed; try again when it is open`; 14.8 a lead spawns background subagents, quit mid-turn, reopen → when each subagent finishes (live, or while hmux was closed) the lead is woken once with its report and the subagent auto-closes | 14.x | UNTESTED (built 2026-12-02; backend covered by unit tests only) |

## Open bugs
| ID | Sev | Title | Status |
|---|---|---|---|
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

## Fixed (re-verify on the next run)
| ID | Fix |
|---|---|
| B-1 | `f539896` names reject control characters; CLI `ls` neutralises old ones |
| B-2 | `67b2066` `read --tail N` returns exactly N lines; `--tail 0` is empty |
| B-3 | `92fa5f3` `send` chunks text (200 KB tested) |
| B-4 | `5219163` accept thread stops waiting inline after 3 idle clients in a row |
| B-7 | `1f2dc24` chip timer ticks while any chip runs, whatever the lead's status (QA ran on `5bbf7eb`, before it; spec 'chip timers keep ticking while the lead is idle') |
| O-26 | task-notification wake-up prompts no longer clear done chips (`TaskNotification` hook event; real owner prompt still does) |
| O-14 | `98257bf` `kill_server` removes the socket file; tests no longer leak |

## Run history
| Date | Target | Scope | Result | Report |
|---|---|---|---|---|
| 2026-11-30 | hmux Dev (build 1394429), no GUI control | CLI, protocol, effort pill, usage polling | 0 Blocker, 0 Critical, 1 Major, 4 Minor, 16 observations | `docs/qa/2026-11-30-hmux-dev-qa-report.md` |
| 2026-11-30 | hmux QA (master d181e74) | Agent teams UI with a real 2-teammate Claude team | 0 confirmed bugs, 1 unconfirmed Minor; (a)(b)(c)(d)(f) PASS, (e)(g) PARTIAL | `docs/qa/2026-11-30-agent-teams-qa-report.md` |
| 2026-11-30 | hmux QA (master 5bbf7eb) | Subagent chips with a real 2-background-subagent run | 0 Blocker, 0 Critical, 1 Major (B-6), 1 Minor (B-7), 6 observations | `docs/qa/2026-11-30-subagent-chips-qa-report.md` |
