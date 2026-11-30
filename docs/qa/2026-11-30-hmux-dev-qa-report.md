# hmux Dev — QA report (2026-11-30)

## Environment

| | |
|---|---|
| Build | `1394429` (master), debug dev bundle `target/debug/bundle/macos/hmux Dev.app` (binaries built 09:29), app pid 87068 until **one owner-approved quit + relaunch at 09:44** (§6.4); no other restarts |
| macOS | 27.0 (26A428) |
| Claude Code | 2.1.332 |
| Data dir / sockets | `~/Library/Application Support/hmux-dev`, `tmux -L hmux-dev`, `hmux-dev/hmux.sock` |
| Throwaway project | `hmux-qa-proj` (`w7083f2`, `/Users/sambailey/hmux-qa-proj`), added by the owner through the GUI. Its Claude tab `agent 1` (`a8c7abb`) was the only CLI caller used. No owner agent id was used as a caller. |

**How the app was driven:** this session had **no computer-use tools**, so I could not click, type, hover or use the keyboard in the window. Everything was driven through the `hmux` CLI (`<data dir>/bin/hmux`), raw socket clients (Python), `target/debug/hmux-hook usage` (simulated statusline), read-only `tmux -L hmux-dev` inspection, and the data files. For visual checks I took **read-only window screenshots** with `screencapture -x -o -l <window id>`. Those can only show what the owner happened to have on screen: no panels opened, no hovers, no tooltips. Screenshots are in the QA scratchpad (not in the repo, as the brief requires): `/private/tmp/claude-501/-Users-sambailey-Development-agmen/ccb4df70-9d12-4ae0-9d58-01b297ba66a2/scratchpad/shots/` (`00-initial.png`, `01-effort-reported.png`, `02-cli-tabs.png`, `03-odd-names.png`, `04-110-tabs.png`, `05-crop.png`, `06-crop.png`). That folder may be cleared by a reboot.

**Usage numbers:** I sent plausible statusline pushes (5 h 12–14 %, week 78 %, the real reset times). They go to the account-wide meter. Because of the never-decrease rule (O-1), they did not change what the owner saw.

## Test plan and results

Legend: PASS, FAIL (bug filed), PARTIAL, UNTESTED (with reason).

### 1. `hmux term` CLI

| # | Case | Result |
|---|---|---|
| 1.1 | No `HMUX_AGENT_ID` / no `HMUX_SOCKET` / empty socket var → exit 2 | PASS |
| 1.2 | Socket path missing → "cannot reach the hmux app", exit 2 | PASS |
| 1.3 | Unknown agent id → `no agent <id>`, exit 1 | PASS (works). Spec ambiguity: see O-6 |
| 1.4 | Usage errors (no args, `term`, unknown subcommand, unknown flag, bad `--tail`, `--cwd` without value, extra args to `ls`) → usage text, exit 1 | PASS; nits O-7 |
| 1.5 | `new` without cmd → shell; with cmd → runs, then stays open as a login shell (`dev` printed started/finished, then a prompt) | PASS |
| 1.6 | New tab shows in the window live and does not take focus (screenshots 02/03: `agent 1` stays selected) | PASS (screenshot) |
| 1.7 | Tooltip ends `· created by <agent>` | UNTESTED (needs hover). `created_by` is set in store.json for every CLI tab (`agent 1`; `sh1` for a nested call) |
| 1.8 | `ls`, `ls --json` | PASS; see B-1 (control chars) and O-4 (status) |
| 1.9 | `read` | PASS for content; **FAIL `--tail` semantics, B-2** |
| 1.10 | `send` text, `--enter`, empty text + Enter, text starting with `-` (after `--`), tmux key names `Enter` / `C-c` / `-n` typed literally, embedded newline, raw `\x03` stops `sleep` and leaves the shell (tab stays) | PASS |
| 1.11 | `send` 10 000 chars | PASS (0.06 s, all echoed) |
| 1.12 | `send` ≥ ~32 KB | **FAIL, B-3** |
| 1.13 | `close` a CLI tab; then `read` / `send` / `close` it again → exit 3; tmux session gone | PASS |
| 1.14 | `close` the Claude agent (by name and by id) → refused, exit 1 | PASS |
| 1.15 | `close` a tab created by *another* caller | Allowed; see O-3 |
| 1.16 | Self-close from inside a CLI tab | PASS (tab and session gone) |
| 1.17 | Empty / whitespace name → rejected | PASS |
| 1.18 | 40-char name OK, 41 rejected; long name truncated with an ellipsis in the tab bar | PASS (screenshot 03) |
| 1.19 | Unicode/emoji/ZWJ name | PASS in `ls` (GUI rendering not seen: the tab was scrolled out of view) |
| 1.20 | Names with tab / newline / ESC / BEL / ^A | **FAIL, B-1** |
| 1.21 | Duplicate names → both created; `read`/`close` by name → "matches several tabs: id1, id2", exit 1 | Works as coded; O-2 |
| 1.22 | Name equal to another tab's id (`a8c7abb`) | Accepted; the id wins on lookup, so that tab can't be reached by name; O-2 |
| 1.23 | Shell metacharacters in names (`$(touch …)`, `` `id` ``, `;|`) → stored verbatim, nothing executed | PASS |
| 1.24 | cmd args with quotes, `;`, `*`, `$HOME`, a newline, an empty arg → passed verbatim as argv (`printf '[%s]'` shows each intact; no glob or expansion) | PASS |
| 1.25 | cmd as one string `'echo hi; touch …'` → not shell-parsed ("No such file"), nothing executed | Safe; see O-5 |
| 1.26 | Failing / non-existent command → error shown, tab stays as a shell | PASS |
| 1.27 | `--cwd ..`, `/tmp`, `~`, `/nonexistent`, a file, `sub/../../`, a symlink pointing out of the project → rejected, exit 1 | PASS |
| 1.28 | `--cwd` absolute inside the project, `''`, `./.`, `P/../hmux-qa-proj`, a dir with spaces, a symlink inside the project → accepted, correct `pwd` | PASS |
| 1.29 | `--cwd .` run from a subdirectory → resolves to the project root, not the caller's directory | O-8 |
| 1.30 | 50 tabs sequentially | PASS: 2.0 s, no failures |
| 1.31 | 30 concurrent `new` | PASS: 1.1 s, 30 created, unique ids |
| 1.32 | 40× rapid new+close loop | PASS: 1.9 s, 0 failures, no leftover sessions |
| 1.33 | `hmux` on PATH inside a CLI tab; nested `hmux term new` from a CLI tab | PASS (`HMUX_AGENT_ID` is the tab's own id) |
| 1.34 | Error output with `--json` | Plain text on stderr; O-9 |
| 1.35 | Raw socket: `v`=0/2 → `version` error; unknown op (unknown agent) → `unknown_agent`; no `args` field OK; no trailing newline OK; two requests on one connection → only the first answered | PASS / as designed |
| 1.36 | Raw socket: missing `agent_id`, string or negative `id`, garbage, `[1,2,3]`, NULs, invalid UTF-8, 5000-deep nesting → no reply; connection closed; app unaffected | Robust; O-10 |
| 1.37 | 1 MB agent id → answered in 0.26 s (the error echoes the whole 1 MB id back) | PASS; O-10 |
| 1.38 | 17 MB line → connection dropped after 2 s; app still answers | PASS |
| 1.39 | 200 concurrent requests → all answered, max latency 0.01 s | PASS |
| 1.40 | Idle (connected, silent) clients delay everyone else | **FAIL, B-4** |

### 2. Effort picker

| # | Case | Result |
|---|---|---|
| 2.1 | Pill appears right of the model pill when effort is reported ("Medium ⌃" on the owner's agents once the new prod hook was installed at 09:32; screenshot 01) | PASS (screenshot) |
| 2.2 | Simulated push `effort.level = xhigh` → pill reads "Extra high"; model pill "Default · Opus 5.5" (05-crop) | PASS |
| 2.3 | Simulated push for a model with no `effort` → pill hidden, model pill alone (06-crop) | PASS |
| 2.4 | Pill looks the same as the model pill (height, border, radius, chevron, spacing) in the closed state | PASS (screenshot only) |
| 2.5 | Panel: five rows, ✓ on the reported level, row height/highlight same as the model picker, ↑/↓/Enter/Esc, outside click, focus return | UNTESTED (needs GUI) |
| 2.6 | Picking types `/effort <level>` + Enter; rows disabled with the busy hint while working; dimmed pending label | UNTESTED (needs GUI). Code note O-11 |
| 2.7 | Restart keeps the level (`--effort` in `pane_start_command`) | UNTESTED (restart needs the GUI menu). Code risk: B-5 (unconfirmed) |
| 2.8 | Hidden on Terminal tabs | PASS by code (`showsEffort` requires a Claude tab); not seen on screen |

### 3. Model picker regression

| # | Case | Result |
|---|---|---|
| 3.1 | Closed pill unchanged ("Default · Sonnet 5.5 ⌃") | PASS (screenshot) |
| 3.2 | Panel: search field, Favorites / All models, ✓, busy hint | UNTESTED (needs GUI) |

### 4. Usage meter

| # | Case | Result |
|---|---|---|
| 4.1 | Title-bar rings show Session/Week % | PASS (screenshot: 13–14 % / 78 %) |
| 4.2 | Polls keep running while statusline pushes arrive (a push every 15 s from QA, plus the owner's sessions) | PASS for foreground: probes at 09:33:56, 09:35:36, 09:37:19, each on app activation more than 60 s after the previous poll, with pushes in between. Background (app inactive, 5 min): see §4.2b below |
| 4.3 | Poll process is the documented one (`claude -p --input-format stream-json … --strict-mcp-config --settings {"disableAllHooks":true}`) | PASS |
| 4.4 | Usage card, freshness footer, ↻ Refresh (30 s floor), "next check in …" | UNTESTED (needs GUI) |
| 4.5 | Settings toggles (title bar, background checks, interval 1/2/5) | UNTESTED in GUI; current values read from settings.json (`usageMeter` true, `usageBackground` true, `usagePollMins` 1) |
| 4.6 | Bad hook input (`not json`, empty, `rate_limits: null`, non-numeric %, unknown effort `ultracode`, dead socket) → `hmux-hook usage` exits 0 silently; app unaffected | PASS |

§4.2b background: PASS. The probe ran at 09:42:19, 5 min after the last one, with the app inactive and pushes arriving every 15 s (O-12).

### 5. Settings → Claude Code (dev)

| # | Case | Result |
|---|---|---|
| 5.1 | "Teach Claude about hmux terminals" disabled with dev note | UNTESTED in GUI. Code: switch `[disabled]="!!hooks()?.devBuild"` plus note; backend `claude_skill_setup::apply_at` refuses for the dev flavour (double guard) |
| 5.2 | "Use hmux statusline" disabled with dev note | UNTESTED in GUI. Code: same pattern; `statusline_setup` refuses for dev |

### 6. Regression sweep

| # | Case | Result |
|---|---|---|
| 6.1 | Tab bar with many tabs (109) | PARTIAL: no lag in the app (CPU 0.2 % idle, 12.9 % during the new/close loop; RSS 130 → 146 MB; thread count stable at 23–24), but see O-13 (overflow) |
| 6.2 | Long names truncated with an ellipsis | PASS (screenshot) |
| 6.3 | GUI create/rename/close of agent and Terminal tabs, project dropdown, ⌥⌘1–9, restart/stop, status dots/timers, window resize | UNTESTED (needs GUI) |
| 6.4 | Quit + relaunch with tabs persisting, tmux sessions surviving | **PASS** (one restart, approved by the owner, 09:44): see §6.4 below |
| 6.5 | Leaked tmux servers / processes after the tests | PASS for QA: all 107 CLI tabs closed, no `hmx-w7083f2-*` sessions left except the owner's `agent 1`, no extra tmux servers. See O-14 for pre-existing test-suite debris |

### §6.4 Quit + relaunch (done once, owner-approved)

Method: `osascript -e 'tell application id "com.hmux.app.dev" to quit'` at 09:44:04, then `open ".../hmux Dev.app"` at 09:44:13. Before and after I recorded `store.json`, `tmux -L hmux-dev list-sessions` and `list-panes` (pane pids). Prod hmux (pid 92593) was untouched throughout.

- Quit took 0.17 s. Log: `detach a8c7abb` / `exit: panes detached, tmux sessions left running`.
- While Dev was down, all 5 sessions were alive (now unattached). `hmux term ls` exited **2** ("Connection refused"), as specified. The stale socket file is left behind; the relaunch rebinds it without problems.
- Relaunch: `startup complete` after 0.82 s, CLI answering after 0.85 s, `reconciled 5 live session(s)`.
- **tmux:** same 5 sessions (same names and creation times) and **identical pane pids**, so no process was restarted. The `attach` came back for the focused agent only (`a8c7abb`, 144x36).
- **store.json:** no field changed for any agent. Tab order is the same in both projects, statuses (all idle), `status_changed_ms` (timers), model, effort, `selected_workspace_id` (hmux-qa-proj) and `last_agent_id` are all kept. The focused tab after relaunch is the one focused before (`a8c7abb`).
- Screenshot `08-after-restart.png`: the project and tab are correct and the rings show. **The effort pill was missing** until the first statusline push 50 s later (`09-crop.png` shows "Medium" again). See O-17.
- Not visible to me: the dots and timers of other tabs, and the agmen project's tabs (only the selected project is on screen).

## Bugs

### B-1 — Major — Control characters accepted in tab names: forged `ls` rows, raw escape sequences, forged event-log lines
- **Steps:** `hmux term new "$(printf 'r3\nFAKE\tshell\tidle')"`, then `hmux term ls | cat -vt`.
- **Expected:** names with control characters (`\n`, `\t`, ESC, BEL, other C0/C1) rejected with exit 1, or the characters stripped. `validate_name` already rejects empty and too-long names.
- **Actual:** accepted. `ls` prints
  ```
  ab99ff8^Ir3
  FAKE^Ishell^Iidle^Ishell^Iidle
  ```
  That is a fake row. The tab-separated format agents parse is broken by `\t` names (`tab<TAB>here` gives 5 columns). A name like `esc\e[31mRED\e[0m` puts a raw ANSI sequence into `ls` output (and into any terminal showing it) and into `events.log` (`term.new a57fbf5 'esc^[[31mRED^[[0m' by agent 1`). A newline name splits the log line: `events.log` lines 798–799 show `term.new a46ade4 'line1` / `line2' by agent 1`. How the tab bar renders these is not seen (scrolled out of view).
- **Frequency:** 2/2 (newline+tab), 1/1 for ESC/BEL.
- **Area:** `hmux_core::store::validate_name` (also used for renames and workspace names); `term_ops::new`; `render` in `crates/hmux-hook/src/bin/hmux.rs`.

### B-2 — Minor — `term read --tail N` returns N lines **plus the whole visible screen**; `--tail 0` is treated as 1
- **Steps:** `hmux term new flood -- seq 1 100000`, then `hmux term read flood --tail N` for N = 0, 1, 3, 10.
- **Expected:** the last N lines (spec: "Prints the last N lines").
- **Actual:** pane height 36 → 37, 37, 39, 46 lines. The default (200) returns 236 lines. `--tail 99999999` is silently capped at 10 000 (+36). `--tail 0` returns 37 lines. The CLI accepts 0 but the server clamps it to 1.
- **Frequency:** 5/5 values.
- **Area:** `Tmux::capture_pane` uses `-S -N`, which starts N lines *above the visible area*; it needs trimming to the last N lines (or `-S -N -E` on history only). Agents get up to 36 extra lines per read (token waste) and cannot ask for "just the last line".

### B-3 — Minor — `term send` fails for text over ~16–32 KB with "tmux send-keys failed: command too long"
- **Steps:** `hmux term send big -- "$(python3 -c "print('y'*32000)")"`.
- **Expected:** large text sent (chunked), or a documented limit with a clear message.
- **Actual:** 16 000 chars OK; 32 000, 60 000, 100 000, 150 000 and 200 000 chars → `hmux: tmux send-keys failed: command too long`, exit 1. Nothing is typed (good: no partial send).
- **Frequency:** 5/5 sizes ≥ 32 000.
- **Area:** `Tmux::send_literal` passes the whole text as one tmux argument.

### B-4 — Minor — Each idle socket client stalls the accept thread for ~25 ms, so silent connections delay all hooks and CLI replies
- **Steps:** open K Unix-socket connections to `hmux.sock` and send nothing (or a partial line), then send one valid request.
- **Expected:** the reply comes in milliseconds no matter how many idle clients there are.
- **Actual:** K=0 → 0.00 s; K=20 → 0.52 s; K=100 → 2.11 s, then 2.61 s. Linear at about 25 ms per idle client. With about 200 idle clients a CLI call would hit its 5 s deadline (exit 2). Each idle client also gets its own thread for 2 s: thread count went 24 → 97 and back to 23.
- **Frequency:** 2/2 runs.
- **Area:** `hmux_core::ipc::handle_conn`: the `INLINE_BUDGET` (25 ms) read runs on the accept thread. This is local and same-user only (socket is 0600), so the risk is a misbehaving or hung hook rather than an attacker.

### B-5 — Minor (unconfirmed, code reading only) — Restart passes `--effort <last level>` even after the agent moved to a model without effort
- **Steps (not run, restart needs the GUI):** I pushed `effort: xhigh`, then a Haiku statusline with no `effort`. The pill hid correctly (`clear_agent_effort_live`), but store.json still had `effort: "xhigh"` for `a8c7abb`. `CoreState::restart_args` uses `a.effort` (stored), not `live_effort()`, so a restart would launch `claude … --effort xhigh` on a model that has no effort setting.
- **Expected:** whatever the spec intends. It says "keeps the last *reported* level", but a model that reports none probably shouldn't get the flag.
- **Actual:** not verified at runtime; the Claude CLI may ignore it or error out.
- **Area:** `src-tauri/src/app_state.rs::restart_args`.
- I restored the simulated state with a Sonnet 5.5 / medium push afterwards. The real statusline overwrites it anyway.

## Observations / UX nits (not bugs)

- **O-1 Usage never decreases within a window, by design (`merge_window`).** A push of 12 % stayed at 13 % in `usage.json`. This guards against stale snapshots, but a single bad high value (from any source, or any same-user process writing to the socket) sticks until the window resets, with no way to correct it.
- **O-2 Duplicate names and id-shaped names are allowed.** Duplicates make name addressing fail ("matches several tabs"), and a tab named like another tab's id can't be reached by name. Agents will commonly re-run `term new dev`. Consider rejecting duplicates within a project, or returning the existing tab.
- **O-3 `close` works on any CLI-created tab in the project, not only the caller's.** `agent 1` closed `nested`, which `sh1` had created. The spec says "closes a terminal *it* created". With two Claude agents in one project, one can close the other's dev server.
- **O-4 `ls` status of terminal tabs is always `idle`.** It was `idle` even while `sleep 120` ran, so an agent can't tell running from finished.
- **O-5 `-- cmd…` is an argv, not a shell string, and is not run "in a login shell" as the spec says.** It runs through `/bin/sh "$@"` and only then execs a login shell. Aliases and functions aren't available and `'npm run dev && …'` as one string fails. Safe, but the wording ("runs cmd in a login shell") and agent expectations differ; document it ("use `-- sh -c '…'`").
- **O-6 Unknown or stale `HMUX_AGENT_ID` exits 1, not 2.** The spec maps "not in hmux" to 2. For a tab whose agent was removed, 2 ("you're not in a live hmux tab") may be the more useful code.
- **O-7 CLI nits:** no `--help`/`-h` (`hmux --help` → "expected a command"); `hmux foo` → "expected a command" instead of "unknown command foo"; error text "no terminal named or numbered 2" although numbers (tab positions) are not supported; `send t -foo` without `--` is "unknown option" (documented, but easy to trip on); names can't start with `-`.
- **O-8 `--cwd` relative paths resolve against the project root, not the caller's working directory.** Reasonable, but undocumented.
- **O-9 `--json` doesn't cover errors.** They are always plain text on stderr; only the exit code is machine-readable.
- **O-10 Socket protocol:** a request-shaped line that fails to parse (string `id`, missing `agent_id`) falls through to the catch-all `Usage` variant and is silently treated as an empty usage line. The client gets EOF and the CLI would print "cannot reach the hmux app" (exit 2), which is misleading. A 1 MB `agent_id` is echoed back whole in the error message.
- **O-11 Effort pending state (code only):** re-picking the reported level while a pick is pending creates a pending entry `{value: high, from: high}`. It stays dimmed for the full 30 s because only a *different* report clears it. The spec says an unconfirmed pick reverts "on the next statusline push", but the code reverts only on the 30 s timeout.
- **O-12 Background poll: PASS.** The app was inactive from 09:37:37 on (no `app_active=true` in events.log after that). The last poll was at 09:37:19, and the next probe started at **09:42:19**, exactly 5 min later. QA pushes were still arriving every 15 s. Pushes no longer suppress polls. Seen once in background and three times in foreground.
- **O-13 Tab overflow:** with 14 and with 109 tabs only 5 tabs are visible. The only cue is a thin horizontal scroll thumb under the first tab (screenshots 03/04): no count, overflow menu or fade. An agent creating tabs can bury the owner's tabs out of sight.
- **O-14 Test-suite debris, pre-existing, not from this QA:** `/private/tmp/tmux-501/` holds **2 606 stale `hmux-test-*` socket files** from `cargo test` runs, plus `hmuxprobe-a`/`hmuxprobe-k`. No live servers. The `Fx` drop kills the server but the socket file stays.
- **O-15 Effort pill depended on the prod hook:** before 09:32 the installed prod `hmux-hook` had no effort support (`strings | grep -c effort` = 0). All Dev agents reported `effort: None` while Claude showed "medium · /effort". After the owner installed the new prod build, effort was reported within 2 minutes. This is known and documented in dev-vs-prod.md, but worth a hint in the UI.
- **O-16 Title ring vs Claude's statusline:** the ring showed 13 % while Claude's own statusline showed `5h:12%` (and Week 78 % vs `wk:77%`). This comes from the never-decrease merge plus a fresher poll. Users comparing them may be confused.

- **O-17 Effort pill disappears after an app relaunch until the agent's next statusline push.** Seen once: 50 s here; with Claude's `refreshInterval: 60` it can be up to a minute, longer for an agent that sits idle. The level is still stored (`effort: "medium"` in store.json), but the "live" flag isn't persisted (`effort_live` is absent from store.json), so `live_effort()` is None after startup. This matches the spec's "hidden until reported" rule, but the pill flickers away on every relaunch. The model pill does not.
- **O-18 (capture artefact, not an app bug):** a screenshot of the Dev window while prod hmux covered it was blank grey (`07-before-restart.png`). WebKit stops painting occluded windows. I mention it only so nobody reads that screenshot as a crash.

## Not tested, and why

- **Everything that needs clicks, keys or hover**, because this session had no computer-use tools: effort and model picker panels (rows, ✓, keyboard, outside click, focus return, busy hint, pending dimming, `/effort` typing), the usage card (freshness footer, ↻ Refresh floor, "next check in"), Settings → Claude Code toggles and the interval select, GUI create/rename/close of tabs and projects, the project dropdown, ⌥⌘1–9, restart/stop agent (so `--effort` on relaunch, B-5), status dots/timers, window resize, the tab tooltip "created by", and how odd and emoji names render in the tab bar.
- **`close` refusing a GUI-created Terminal tab:** no owner-made Terminal tab existed in the throwaway project during testing; the code path (`created_by` is None → `forbidden`) is the same one as for the Claude agent, which was refused.
- **Real Claude effort switching:** deliberately not done, to avoid spending the owner's quota.

## Cleanup done

- Closed all 107 CLI-created tabs in `hmux-qa-proj` via `hmux term close <id>` (0 failures). `tmux -L hmux-dev ls` shows only the owner's `hmx-w7083f2-a8c7abb` for that project.
- Removed my test files from `/Users/sambailey/hmux-qa-proj` (`sub dir/`, `in-link`, `out-link`, `file.txt`); the folder is empty again.
- Deleted my scratch folder `…/scratchpad/qa-proj`.
- Background monitor scripts stopped (`pollmon.sh` ran to completion; `probemon.sh` was killed after it had its result). No QA processes are left running.
- No files created outside the scratchpad except this report. No owner agents were typed into, renamed, restarted or closed. The simulated model/effort was pushed only for `a8c7abb` and restored to Sonnet 5.5 / medium.
- **Left for the owner (needs the GUI):** remove the `hmux-qa-proj` project, which closes its Claude tab `agent 1`, then delete the empty `/Users/sambailey/hmux-qa-proj` folder. I left the folder in place because the live agent's working directory is inside it.
