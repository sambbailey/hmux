# tmux server recovery (B-13 hardening)

*2026-12-23 · Bug: B-13 (and B-14) in `docs/qa/QA.md` · Investigation: `docs/qa/2026-12-08-tmux-server-death-investigation.md`*

## Why

hmux should run agents 24/7, unattended (local app or `hmux-daemon` on a server). Today one tmux server (`tmux -L hmux`) hosts every Claude Code pane and every Claude-tab adapter host. When it dies, every agent goes Stopped and stays Stopped until the owner notices.

It has happened twice, cause unknown:

- **2026-12-06 18:01:52Z**: 6 Claude tabs + 6 Claude Code tabs, same ms.
- **2026-12-16 15:03:11Z**: ~10 agents within 300 ms, all idle, app in background, nothing logged for 3 h before (`events.log` line ~79307).

Also live: 79 leaked `hmux-test-*` tmux servers from cargo tests (B-14), some from 2026-12-09.

## Goal

When the hmux tmux server dies, whether hmux is running at the time or not, hmux brings back every agent that was running, from its saved conversation, and logs why as best it can. The turn in flight is lost; the agent carries on. Owner decided (2026-12-23): recovering is enough; agents do not need to be uninterrupted.

## Goals

1. **Detect** a server death while hmux runs, as one event, not N unrelated "session gone" transitions.
2. **Recover at startup** too: agents that were running when the app/daemon last saw them, and whose sessions are gone at boot (reboot, crash, upgrade), are revived.
3. **Diagnose**: one log record per death with enough to find the cause next time.
4. **Revive** every agent that was running: Claude Code tabs, shell tabs running Claude Code, Claude and Cursor tabs (ACP, including their subagents and teammates), plain terminal tabs and project-command tabs.
5. **Continue work**: an agent that was mid-turn is told its turn was cut off and continues; a ticket run whose agent was revived carries on.
6. **Brake**: repeated deaths do not loop forever.
7. **Close likely causes**: an agent running a bare `tmux kill-server` inside an hmux pane can't take the server down; test servers stop leaking.
8. Same behaviour in the desktop app and `hmux-daemon` (shared runtime code).

## Non-goals

- One tmux server per project, or hmux owning PTYs (approaches B and C below). Revisit only if deaths keep happening after this ships and the new logs point there.
- Saving or replaying the interrupted turn's partial output.
- Remote (daemon) agents shown in the desktop app: the daemon revives its own agents; the app reconnects streams as it does today.

## Anti-goals (a failure even if it "works")

- Reviving an agent the owner stopped, closed or reset.
- Reviving into a loop (server dies again, revive, dies again…) that burns usage or spams the owner.
- Starting a duplicate of an agent that is in fact still alive (two `claude --resume` on one session, e.g. when the server is alive but unreachable).
- A revived agent re-asking the owner something already approved, or carrying on past a question the owner hasn't answered (see zero-intervention tickets, T-90).

## Approaches considered

| | Approach | Trade-off |
|---|---|---|
| **A (picked)** | Detect, log, bring back. Watchdog on the existing session watch plus a boot pass; revive with `--resume` / ACP resume; shim blocks `kill-server` from agents. | A few days. Handles any cause. One death still interrupts everyone briefly. |
| B | A + one tmux server per project | Smaller blast radius; every tmux call, attach and daemon stream must learn which server an agent lives on. A few more days. Only worth it if A's logs show deaths continue. |
| C | Drop tmux, hmux owns PTYs | Removes the failure class; rewrite of the terminal layer. Out of scope. |

Owner picked A on 2026-12-23.

## How it works today (what this touches)

- `boot::start_session_watch` runs `AppState::reconcile_sessions` every 2 s; a pane exit (`api/terminals.rs:78`) also calls it.
- `reconcile_sessions` → `tmux.live_sessions()` → `AppCore::reconcile_live` marks every non-Stopped tmux agent whose session is missing Stopped ("session gone"). Note: `live_sessions()` returns `Ok(vec![])` when no server runs (it does not error), and it omits sessions whose pane is dead.
- At boot, `boot::reconcile_store` marks agents without a session Stopped.
- Claude/Cursor tabs: each adapter runs inside its own tmux session on the same server (`acp_runtime/host.rs`), and starts lazily (a non-Stopped Claude tab may have no host session). On adapter exit, `reconnect.rs` (its own thread, not the 2 s watch) sets Stopped ("adapter exited", crashed true) and sends the ticket engine `TabExited`.
- Status: `Status::Running` means mid-turn; `NeedsYou` means waiting on the owner (permission, question, `ticket_ask`). `claude_active` marks a *shell* tab that is running Claude Code (idle or not).
- `AppState::restart_agent(agent_id, command, sink)` restarts a terminal tab in place; `tmux::resume_command(shell, id)` builds `claude --resume <id>`; `AcpRuntime::resume(agent_id)` reloads a Claude/Cursor tab's conversation (returns false for a Claude tab with no session yet).
- Ticket engine: `TabExited` input; `reconcile.rs::restart_dead_tab` resumes on hmux restart only when `on_restart == AutoResume` (default `Block`, `tickets/config.rs:206`).
- Agent panes get `$TMUX` (Claude Code agent teams split panes with it, so it can't be removed). `<data_dir>/bin` is put first on `PATH`, but panes run a login shell, and macOS `path_helper` / rc files reorder `PATH`, so it does not stay first.

## Design

### 1. Knowing whether the server is alive

Record the server's identity whenever hmux starts it and at boot: `pid` and start time (`tmux display -p -F '#{pid} #{start_time}'` on hmux's socket). Store it in memory and in the store (for §3).

A server **death** is detected when either:

- a tmux call on hmux's socket reports no server (`is_no_server` on stderr: check this directly, e.g. a `display -p '#{pid}'` probe, since `live_sessions()` hides it), or
- the probe answers with a **different pid** than recorded (the server died and something started a new one).

A merely-empty session list is **not** a death. One agent exiting is not a death (unchanged path).

**Server alive but unreachable**: probe fails but the recorded pid still exists (`kill -0`). Do **not** revive (it would duplicate live agents). Log `tmux server unreachable pid=<pid> socket_exists=<bool>`, mark nothing, raise the loud banner (§5), and stop the recovery path until the next app/daemon start.

The 2 s session watch runs the probe first each tick, before `reconcile_live`.

### 2. The revive set

hmux keeps, per agent, a persisted flag **`was_running`**: true while the agent is in any status other than Stopped, set false whenever the owner stops, closes, resets or removes it, or it exits on its own while the server is alive (normal `reconcile_live` "session gone" with server alive, an ACP adapter exiting while the server is alive). It is **not** cleared by transitions caused by a server death. Persist it with the store (it must survive an app crash).

Also persist per agent its last **pre-death status** (Running / NeedsYou / Idle) at the moment of the death, for §4.

The revive set = agents with `was_running` true whose session (or ACP host session) is gone.

ACP adapter exits race the watch (their own threads). Fix: when an adapter exits, `reconnect.rs` probes the server (§1) before deciding. Server gone or pid changed → treat as part of a death: keep `was_running`, don't send `TabExited`, and kick the recovery path. Server alive → today's behaviour.

### 3. When recovery runs

- **Live**: the watch (or an adapter exit) detects a death → recovery.
- **Boot**: after `reconcile_store` at app/daemon start, if any agent has `was_running` true and its session is gone, run recovery for them. (Covers reboot, crash, upgrade.) The boot path logs the record in §6 with "at boot" and the recorded pid from the store.

### 4. Reviving

1. Wait 2 s (live only), then start the server again through the same boot step that creates it today (conf, `scrub_global_env`), and record the new pid/start time.
2. For each agent in the revive set, in store order:
   - **Claude Code tab**: `restart_agent` with `resume_command(shell, claude_session_id)` (no id → fresh `claude`, same as manual Restart).
   - **Shell tab with `claude_active`** and a known `claude_session_id`: restart running `claude --resume <id>`; without an id, an empty shell.
   - **Plain terminal / project-command tab**: `restart_agent` (project commands rerun as saved; shells come back empty).
   - **Claude / Cursor tab (ACP)**, including subagent and teammate tabs: `AcpRuntime::resume(agent_id)`. A Claude tab with no session yet just goes back to Idle (nothing to load). Leads are resumed before their children.
   - Claude Code teammates (panes inside a lead's session) die with it, as on any lead restart; they are not revived separately.
3. Log `revived <id> <kind>` or `revive failed <id>: <error>` for each. A failure marks that agent Stopped (as `restart_agent` does today) and clears `was_running`.
4. **Messages after revive**, by pre-death status:
   - **Running** (mid-turn): send once, when the agent is ready: `hmux restarted your terminal and your last turn was cut off. Check where you got to and continue.` ACP: `AcpRuntime::prompt` (queues until the adapter is up). Claude Code: `send_literal` + enter once the session's `SessionStart` hook arrives.
   - **NeedsYou**: no message. The agent is revived Idle; the pending ticket `ask`/approval is already stored by the ticket engine and stays shown. A plain permission prompt from a terminal tab is lost; the owner sees a banner (§5) listing such agents.
   - **Idle**: no message.
5. **Tickets** (owner decision): a ticket run whose agent was revived **always carries on**, whatever `on_restart` says. `on_restart` keeps meaning only "hmux itself restarted with the server alive". Mid-turn ticket agents get the continue message like any other; NeedsYou ticket runs stay waiting on their stored ask.

### 5. Brake and banners

Keep the death times, persisted (so a crash loop across restarts counts too). If this is the **3rd death within 60 minutes**, don't revive: agents end Stopped (as today), `was_running` stays true (so the owner's next app start, or a manual "Resume all", can still revive them; builder may defer "Resume all" to a later ticket), log `tmux recovery paused: 3 deaths in 60 min`, and raise a banner through the existing `notify` path: title "Agents stopped", body "tmux died 3 times in an hour; hmux stopped reviving agents. See events.log." The brake clears after 60 minutes with no death.

Each recovery raises one quiet banner: "tmux restarted; N agents resumed" (plus ", M were waiting on you" when NeedsYou agents lost a terminal permission prompt). The app already shows daemon banners locally.

### 6. Diagnosis record

On each death (live or at boot) write one `events.log` line, prefix `tmux server gone`, with:

- recorded pid, start time and uptime; whether that pid still exists; whether the socket file still exists (`Tmux::socket_path`); the new pid if one answered;
- size and kinds of the revive set;
- seconds since the previous `events.log` line (shows an idle app);
- any shim refusal (§7) in the last minute;
- "live" or "at boot".

Only `events.log` is written; nothing goes into the repo.

### 7. Shim: agents can't kill the server

Add `<data_dir>/bin/tmux`, installed by the same step that installs `<data_dir>/bin/hmux`. A small shell script:

- If the arguments contain `kill-server` and the target is hmux's server (no `-L`/`-S` and `$TMUX` points at hmux's socket, or `-L hmux`, or `-S <hmux socket>`): print `hmux: refusing tmux kill-server on hmux's server (it runs every agent)` to stderr, append `shim refused kill-server ppid=<ppid> cmd=<parent command>` to `events.log`, exit 1.
- Otherwise `exec` the real tmux (resolved like `tmux::resolve_bin`, skipping the shim's dir).

Because login shells reorder `PATH`, the shim dir must be put first **after** the shell's rc files run: prepend it inside the `-c` command string hmux builds (`export PATH=<bin>:$PATH; exec claude …` in `agent_command_with` / `resume_command_with` / `shell_command`), and in the env of ACP adapter launches. Test that a pane's `command -v tmux` is the shim.

hmux's own runtime never uses the shim: it calls tmux by absolute path.

`kill-session` is **not** blocked (agents legitimately manage their team panes; one session dying is not B-13).

### 8. B-14: leaked test servers

- Every test fixture that starts a tmux server names its socket `hmux-test-<kind>-<pid>-<n>` (some in `crates/hmux-core/tests` use a random hex only; change them).
- A sweep at the start of each such test binary kills any `hmux-test-*` server whose `<pid>` no longer exists.
- Do **not** use `destroy-unattached` (it would kill the tests' detached sessions).

## Constraints

- Shared runtime code (`crates/hmux-runtime`, `crates/hmux-core`) so the daemon gets it for free; no Tauri-only paths.
- tmux calls stay bounded by `Tmux` timeouts; recovery never holds the store lock across more than one agent's `restart_agent`.
- Lock order: never call the ACP runtime with the store locked (`acp_forget` rule).
- No UI changes beyond banners through the existing banner path (no new components, so no mock needed).
- Store schema change (`was_running`, pre-death status, server pid/start, death times) must load old stores (defaults: `was_running` = status != Stopped at first load).
- Tests: unit tests with fake tmux (`Tmux::with_bin`) for detection (no server, new pid, unreachable-but-alive), revive set (owner-stopped not revived; exited-on-its-own not revived), brake, boot recovery and the ticket carry-on; one integration test on a private socket that kills the server and sees agents return; shim tested as a script against a private socket, including from a login shell.

## Decided by the owner

- Approach A. Recovery with an interrupted turn is acceptable.
- Ticket runs always carry on after a tmux death, whatever `on_restart` says.
- Recovery also runs at app/daemon startup for agents that were running.

## Calls I made (owner to check)

- Death = no server or a changed pid; an empty session list alone is not a death. Server unreachable but its pid alive → no revive, loud banner.
- Revive delay 2 s; brake at 3 deaths / 60 min, persisted.
- Mid-turn (Running) agents get the "turn was cut off, continue" message; NeedsYou and Idle agents don't.
- Shell tabs running Claude Code come back as `claude --resume`.
- ACP subagents/teammates are revived too, leads first.
- Shim blocks only `kill-server`, injected into `PATH` after the login shell's rc files.
- Quiet banner on every recovery, loud banner when the brake trips or the server is unreachable.

## Left to the builder

- Exact storage of `was_running`, pre-death status, server identity and death times.
- How the Claude Code continue message detects readiness if `SessionStart` doesn't arrive (fallback delay).
- Whether "Resume all" after the brake ships now or later.
- Exact shim install step and fixture changes for B-14.

## As built (2026-12-23)

Where the build differs from the design above, and why:

- **No PATH shim (§7).** Claude Code's own shells rebuild `PATH`, so a wrapper could still be bypassed. The server itself now aliases `kill-server` to a refusal (`command-alias` in hmux's tmux config, set on running servers at startup). It logs the calling session to `events.log`. hmux ends its test servers with the abbreviation `kill-serv`. `pkill tmux` and signals are not blocked.
- **The server stays up when empty** (`exit-empty off`). Before, closing the last tab ended the server, which looked the same as a death.
- **No `was_running` flag (§2).** Each look at the living server notes who runs. At startup, the saved statuses say it: owner-stopped agents are saved as Stopped. At startup only Claude and Cursor tabs that were busy or waiting are started; idle ones start when opened or messaged, as after any restart.
- **The continue message is an argument** (`claude --resume <id> '<message>'`), not typed into the terminal, so there is no readiness to detect.
- **Deleted socket:** if the server lives but its socket file is gone, hmux sends it `SIGUSR1`, which makes tmux recreate the socket. The banner shows only if that fails.
- **After the brake trips** agents stay stopped until restarted by hand; the next app start does not revive them.
- **Diagnosis (§6):** the record leaves out the idle time and shim refusals, which are the neighbouring lines of the same log. On macOS it adds the system log's last 2 minutes about tmux, which macOS otherwise drops within hours.
- **UI:** a new `pane-restarted` event makes an open terminal attach to the new session. Nothing looks different.
- **Ticket agents always get the continue message**, also one that was waiting for a permission or for its own background command: both are lost with the server and nothing else would wake it. It asks for the permission again. An agent whose ticket waits on a `ticket_ask` or on its checks gets none. A reviewer at work counts as a ticket agent.
- **A second death during a recovery** is counted and handled right after that recovery, so the brake also stops a server that keeps dying mid-recovery.
- **An agent already running on the new server is never restarted**, for example when hmux itself ended in the middle of a recovery.
