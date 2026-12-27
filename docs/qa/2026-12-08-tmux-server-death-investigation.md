# Investigation: all agents died at once (tmux server death), 2026-12-06

Status: **cause of the 2026-12-27 death found (macOS Dock force quit, see below); not fixed**. The 2026-12-06 and 2026-12-16 deaths fit but their system logs have expired. Bug: B-13 in `docs/qa/QA.md`. Investigated 2026-12-08.

## Symptom (owner report)
"I had 6 agents running and I think the SDKs crashed."

## Evidence
Source: `~/Library/Application Support/hmux/events.log` (prod). Event at **2026-12-06T18:01:52Z**:

- `18:01:52.154`–`.213` every Claude tab's ACP host logs `host reports exit 0` (a64283e, ae767d5, aee4b94, a344c66, ab4f432, a488658).
- `18:01:52.179` six Claude Code terminal tabs go `idle → stopped (session gone)` in the same millisecond (a38591c, a70a39f, ab100d9, afbdc0a, aa955ab, af87641), followed by `SessionEnded { reason: "other" }` hooks.
- `18:01:52.220`–`.297` all six ACP adapters: `adapter exited gen N crashed true`, `→ stopped (adapter exited)`.
- The hmux app stayed up (log continues; owner restarted tabs from 18:02:08).
- The prod tmux server (`tmux -L hmux`) now running was started `Sun Dec 6 20:42:29`, i.e. replaced after the event.
- This is the **only** mass exit in the whole log (`grep 'crashed true'` → 6 lines, all this second; `stopped (session gone)` bursts ≥3 → only this one).

Reading: Claude tabs run their adapter inside a tmux host session (`hmc-…`) on the same `-L hmux` server as terminal tabs. Everything ending at once = **the shared tmux server went away**. The "crashed" status on Claude tabs is a consequence, not an SDK failure.

## Ruled out
- **Memory / load from 6 agents**: OOM or overload kills processes one by one, not ~20 processes in one ms; no jetsam evidence.
- **SDK / `claude-agent-acp` bug**: adapters exited cleanly (exit 0) because their host session died.
- **tmux segfault**: no `tmux*.ips` in `~/Library/Logs/DiagnosticReports` (or `Retired/`). Suggests it was stopped (signal / `kill-server`), not crashed. (Reports may rotate; not conclusive.)
- **hmux production code**: every `kill_server()` call site is in a test fixture on a private socket (`term_ops.rs`, `app_state.rs`, `acp_runtime/host.rs`, `acp_runtime/tests.rs`, `api/tests.rs`, `hmux-core/tests/*`, `hmux-daemon/tests/server.rs`, `qa_driver.rs`). `migrate.rs` tests use `-L hmux` but with `TMUX_TMPDIR` set to a temp dir, so isolated. The daemon test fixture at the time (`688f601`, 17:48) already used a private `hmux-test-daemon-*` socket.
- **Agent commands**: Claude transcripts (`~/.claude/projects/**/*.jsonl`) with timestamps 17:40–18:02 contain no `tmux`/`kill-server`/`pkill tmux`. Nearby: an agent ran `strings` on the Claude binary into `/tmp` (18:01:46); hmux-daemon work was being committed (17:46–18:46).
- macOS unified log for that window has expired (`log show` empty).

## Seen again: 2026-12-27 18:58:12Z
- Server pid 53608, up 6.3 days (540991 s), went away while 12 agents ran; its socket file was still there. ACP hosts report exit 0 from `18:58:12.384`. The app stayed up and recovery brought all 12 back by `18:58:15.611`.
- No tmux crash report. hmux's captured system log has only tmux's own "Retrieve User by ID" lines at `18:58:12.316`-`.318`, about 70 ms before the first exit.
- Agent transcripts from 18:56:30 to the death have no command naming tmux or `kill-server`.
- The agent's `kill 66712 66657` (issued `18:58:11.656`) was a coincidence: the system log shows who signalled tmux.
- Two agents also ended a turn at `18:58:12.267` and `.294`.

### Cause: Force Quit on Chrome in the Dock
From `/usr/bin/log show --info --debug` (plain `log` is a zsh builtin), 2026-12-27:

- `18:52:38.444` an agent (session 1ef44365) ran `open -a "Google Chrome" <mock>`; launchd started Chrome as pid 62652 at `.593`.
- `18:58:12.200` DockHelper: menu item chosen, "invocation type Mouse"; Dock: `Calling force quit asn=(0x0 0x7047040)` (Chrome 62652).
- `18:58:12.223` Dock: `"Google Chrome" (62652), coalition pids to consider killing:[… 53608 …]`. 53608 is the tmux server.
- `18:58:12.231` Dock: `killPID: pid=53608 hard=NO succeeded`, repeated 10 times until `.282`. `hard=NO` is SIGTERM, on which tmux exits cleanly: no crash report, and hosts report exit 0.

So Force Quit on an app an agent opened also ends processes macOS groups with it, including the tmux server and every agent.

How tmux got into Chrome's list (group ids are macOS coalitions; tmux and everything run in its panes were in 221046, the GUI Chrome in 261503):

- `18:58:07.370` an agent's headless Chrome, run directly from `/Applications/Google Chrome.app/Contents/MacOS/`, checked in with coalition 221046.
- `18:58:10.204` the GUI Chrome quit but left helper processes (crashpad, Helper), so loginwindow kept its icon in the Dock.
- `18:58:10.212`-`.217` loginwindow queried coalition 221046 for the GUI Chrome and listed its pids, 53608 included.
- `18:58:12.200` Force Quit was chosen on that leftover icon.

What linked the two is unknown. The headless Chrome was the first suspect, but the real Chrome test below did not confirm it.

### Reproduction attempt, 2026-12-27 19:04-19:08Z: link not reproduced
Dummy app opened from two throwaway tmux servers, one started by an app that then quit, one by launchd. Read from `lsappinfo list` and loginwindow's log:

- Opening the app from tmux: no link.
- Also running its binary directly inside tmux: no link.
- Same, with the app leaving a helper behind when it quits: icon stays in the Dock as Chrome's did, but tmux is not in its list.
- No Force Quit of a dummy was seen in the Dock log.

### Force Quit kills a tmux in the app's coalition: reproduced, 2026-12-27 19:11:41Z
A test app that started a tmux server the way hmux does was left open and Force Quit from the Dock. Dock listed `coalition pids to consider killing:[, 81247, 81250, 81251, 81252]` (81250 was the tmux server) and sent each SIGTERM (`hard=NO`). The server was gone, its socket file left behind, as in the incident.

What this means for Force Quit on hmux itself (not tried on prod):

- If the running hmux started the tmux server, the server is in hmux's coalition, as in this test, and should die. `lsappinfo list` shows this is the case since 18:58:14Z.
- If hmux was reopened after the server started, the outcome is unclear. macOS then shows the old coalition as "related" (`relatedCoalitionIDs`); reproduced with the test app. But Force Quit on `hmux QA` at 17:51:02Z did not list its older tmux server (30033), which survived.

### Real Chrome, 2026-12-27 19:16-19:18Z: link not reproduced
Chrome with a temporary profile was opened from a throwaway tmux whose host app had quit, headless Chrome was run in that tmux, then the GUI Chrome was quit normally. loginwindow never listed the tmux server:

- headless Chrome that finishes by itself: no link.
- headless Chrome with remote debugging, killed as the agent's script did, then a second run: no link. (The host app had also been reopened by then.)

So headless Chrome in the same tmux is not enough to cause the link. A separate headless browser for agents is not a proven fix, and neither is starting tmux from launchd for the Chrome route.

### Fix tested, 2026-12-27 20:47-20:52Z: a LaunchAgent survives Force Quit
Throwaway app, Force Quit from the Dock:

- The Dock signals every process in the group, so in the 18:58Z death the agents were signalled directly as well as tmux. Splitting agents over several tmux servers would not have helped.
- tmux started by the app dies, also when the app was reopened after tmux started. That answers the open question above: Force Quit on a reopened hmux should end its agents too.
- tmux started by a launchd job the app loaded from a temporary folder survives only if the app was reopened since. Otherwise the Dock unloads it ("Unloading one-shot jobs").
- tmux started by a job in `~/Library/LaunchAgents` survives in the same app session ("agent managed by BTM").
- tmux started by a hidden helper app that the app opened (21:01Z) dies, though the helper has its own group: the Dock looks at "children & related applications" and also quits "subordinate" hidden ones, with everything in their groups.

Design: `docs/superpowers/specs/2026-12-27-tmux-launchd-design.md`. It does not address the Chrome route.

### hmux-daemon as a local server: tested, 2026-12-27 21:06-21:08Z
The real `hmux-daemon` (debug build), with its own home, data and tmux socket, as a LaunchAgent loaded by a throwaway app. No Claude agent was run, only a shell agent. After a Dock Force Quit of that app, which stayed closed:

- The daemon, its tmux server and the agent kept running ("agent managed by BTM").
- Its tmux server was ended with SIGTERM: the daemon revived the agent in about 2 seconds.
- The daemon was ended with SIGKILL: launchd restarted it, and it found the same agent on the same tmux server.
- An overdue schedule created its ticket, once the test workspace was trusted. hmux holds schedules in untrusted workspaces.

macOS showed one "can run in the background" notice, when the item was first added, and none for the daemon's restart.

### Next time
Since `3a1c074` hmux saves the Force Quit, the whole kill list and the signal to the server in events.log when the server dies while hmux runs (`system log:` lines). That should name the app; it may not explain the link.

## Not yet checked / ideas for the next agent
- A shell or tool outside Claude transcripts (owner terminal, Xcode, scripts) running `tmux kill-server` with `$TMUX` pointing at hmux's socket: inside any hmux pane, plain `tmux kill-server` targets the hmux server.
- Any test or script run from inside an hmux pane that calls bare `tmux` (no `-L`/`-S`) and inherits `$TMUX`.
- Homebrew upgrade/cleanup of tmux at that time (current Cellar: `tmux/3.5a`, dated Jun 2025, so probably not).
- Disk full: hmux logged `No space left on device` on 2026-12-04 (not on 12-06; disk now 44 GiB free).

## Reproduction attempt (owner to run)
Run ~6 agents (mix of Claude tabs and Claude Code tabs) on prod for a long session. If they all stop at once again, immediately capture:
```sh
L="$HOME/Library/Application Support/hmux/events.log"; grep -nE 'session gone|crashed true' "$L" | tail
log show --last 10m --predicate 'process == "tmux" OR eventMessage CONTAINS[c] "tmux"' --style compact | tail -50
ls -lt ~/Library/Logs/DiagnosticReports | head
ps -axo pid,lstart,command | grep 'tmux -L hmux ' | grep -v grep
```

## Suggested follow-ups (not started)
1. **Log why the server died**: when reconcile sees all sessions gone at once, log "tmux server gone" with the server pid and whether its socket still exists; optionally record the server pid at start so the next event can be matched to `log show`.
2. **Single point of failure**: one tmux server hosts every agent, so one failure kills all. Options: a server per project or per Claude-tab host, or let `hmux-daemon` own PTYs.
3. **Leaked test tmux servers (B-14)**: 10 `tmux -L hmux-test-api-<pid>-1` servers left running on 2026-12-08 (fixture in `crates/hmux-runtime/src/api/tests.rs` kills on `Drop`; leaks when the test process is aborted/killed). Clean up: `for s in $(ps -axo command | grep -oE 'hmux-test-[a-z]+-[0-9]+-[0-9]+' | sort -u); do tmux -L "$s" kill-server; done`.

## Context
Came up while discussing a GPUI rewrite for performance. A UI rewrite would **not** have prevented this; it is a runtime/tmux issue.
