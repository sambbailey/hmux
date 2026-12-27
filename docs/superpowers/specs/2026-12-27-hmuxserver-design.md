# hmuxserver: local agents run in a background server: design

Status: approved by the owner 2026-12-27. Approach 1 picked the same day; revised after a builder check and the owner's answers the same day.

## Intent

hmux should run agents 24/7 on the owner's Mac. Today the hmux app itself runs everything, so when it is quit, hung or force quit, schedules stop, tickets stop and nothing brings agents back after a tmux death (B-13). Force Quit also ends the agents. A background server should own all of it, and the app should be a window on it.

## Goals

- Agents, tickets, schedules, usage waits and recovery carry on with the app closed, hung or force quit.
- Opening the app shows where everything stands, with today's screens and behaviour.
- After a reboot the server starts when the owner logs in and recovers agents as hmux does today at startup.
- Existing workspaces, agents, boards and settings are kept, in the same data folder. No migration step for the owner.
- An app update also updates the server, without ending agents.
- One way to run on macOS.

## Non-goals

- Running before login, or with the lid closed.
- Access from another machine or a phone. The server listens on this Mac only.
- Changes to remotes or to `hmux-daemon` on Linux servers, beyond shared code.
- Preventing deaths through another app (Chrome, 2026-12-27). Recovery handles them, now also with the app closed.
- Replacing tmux.

## Anti-goals (a failure even if it "works")

- Two runtimes on one data folder. For an older app started by hand beside the server this can only be warned about, see "Going back".
- Agents ended by an update, a server restart or the first switch.
- Work going on with no way for the owner to see or stop it.
- The app showing an empty or stale screen as if all were well when the server is down.

## Approaches

| | Approach | Trade-off |
|---|---|---|
| **1 (picked)** | Always server: the app is a client | One way to run. Everyone switches at once; without a server hmux does nothing. |
| 2 | A setting, on by default later | A way back, but two ways to run for a while. |
| 3 | The server as a separate "remote" beside the app | Least work. Existing agents not covered, two sets of local workspaces. |

Starting only tmux from launchd (`2026-12-27-tmux-launchd-design.md`) was dropped: it protects agents from Force Quit, but schedules, tickets and recovery still stop with the app.

## What is known

Tested 2026-12-27 with the real `hmux-daemon` as a LaunchAgent loaded by a throwaway app (see the B-13 investigation): it survived a Dock Force Quit with tmux and a shell agent, revived the agent after tmux was ended, was restarted by launchd after SIGKILL and found the same agent, and ran an overdue schedule. macOS showed one background item notice.

From the code:

- The UI reaches a runtime through `Transport`. `WsTransport` already serves remotes, and `api_coverage.rs` tests that every command is either in the daemon's table or named app-only.
- App and daemon build the same runtime (`hmux-runtime`) from the same data folder layout. A daemon restart adopts running agents (`crates/hmux-daemon/tests/e2e.rs`).
- `HookServer::bind` refuses a second runtime while `hmux.sock` is live. But both `lib.rs` and `run.rs` load the store, reconcile it and open the board before that bind, so today it is not a safe guard.

## Design

### Shape

```
hmux.app: window, menu bar, Dock badge, alerts, mic, updater, SSH tunnels
   | WebSocket on 127.0.0.1 + token
hmuxserver: hmux-runtime (agents, board, schedules, recovery, usage, keep-awake)
   | tmux socket
agents
```

The server is `hmux-daemon`, shipped inside the app bundle and signed with it. Prod, dev and QA builds each have their own server, as they have their own data folder and tmux socket. `hmux-daemon` has no `dev` or `qa` feature today, so a QA build of it would open prod's data. **Adding them comes before anything else, including the first step below.**

The app has two connections to it: the UI's, and one held by the app's Rust side for the menu bar count, Dock badge, alerts and focus. The second one keeps those working when macOS slows down a hidden window.

### One owner of the data

- The runtime takes an exclusive lock on the data folder before it reads or writes anything there, and holds it until it exits. The system frees it on a crash.
- Binding `hmux.sock` also moves to before the store is loaded, so a server started while an older app runs refuses before touching anything.
- The other direction can't be fixed: an older app started beside a server loads the store, reconciles it and can end or take over Claude tabs before it finds `hmux.sock` taken. Updates replace the app in place, so this needs an older copy started by hand.
- The app never opens the store, the board or tmux itself on macOS.

### Starting

1. The app looks for a server on its data folder and checks the token, protocol and version.
2. If none answers, it registers and starts the LaunchAgent, then waits, showing "Starting hmux…".
3. If it still doesn't answer, the window shows a full-screen error with the reason, the log and Retry. There is no fallback to running agents in the app.

The LaunchAgent starts at login and is restarted if it exits unexpectedly.

### Updating

- The app and server come in one bundle. After an update, the app sees an older server and asks it to exit; launchd starts the new one. Agents stay in tmux and are adopted.
- Asking for the version and asking to exit work whatever protocol version either side speaks, with the token. Today a mismatch closes the connection first.
- The UI opens a fresh connection after such a restart: `WsTransport` treats a mismatch as final and otherwise backs off up to 15 s.
- The server is never unloaded from launchd to update it, since that may end tmux with it.
- An app that has a server but is older than the running one shows an error that says so, and does nothing else.

### Going back

To return to a version from before the server: choose "Stop hmux and all agents…", which also removes the LaunchAgent, then install the older version. It opens the same data folder. The release notes say this order matters. The store format therefore stays readable by the previous version.

### First start after the update

The old app has exited, leaving its agents in tmux. The server starts on the same data folder and adopts them as hmux does today on relaunch. The existing tmux server stays in the app's process group, so Force Quit still ends those agents until tmux next restarts (a reboot, for example). The release notes say so.

### Quitting and stopping

- Closing the window or quitting the app leaves the server and all agents running.
- The menu bar menu gets "Stop hmux and all agents…", with a confirmation that names how many agents are working. It stops agents, schedules and the server, and removes the LaunchAgent, so nothing starts until the owner opens the app again, also after a login.
- Opening hmux after that (owner's choice): agents stay stopped, with their conversations kept, and each is resumed by hand. Tickets that were in progress show as stopped by the owner and wait for Resume. Schedules run again, with at most one catch-up ticket each, as after any downtime.
- An agent that needs the owner while hmux is closed opens the app in the background, with its window hidden, and the alert is shown (owner's choice; it is what hmux does today). The server decides this now, not `hmux-hook`, for the same events as today plus tickets that need the owner. It opens the app only when none is connected and none is starting or restarting for an update, and never after "Stop hmux and all agents…".
- The alert is kept until the app has connected and shown it. If the agent no longer needs the owner by then, it is dropped.
- The first quit after the update shows one alert that agents and schedules keep running, and where to stop them.

### What moves, and where to

| Today in the app | After |
|---|---|
| Runtime, hooks, board, usage poller, session watch, recovery | Server |
| Claude Code hooks, status line, skill and CLI link setup | Server, pointing at the binaries in the app bundle |
| Old data and tmux migrations (Mavvy, Agmen) | Server, before it loads the store |
| Keep the Mac awake | Server, same rule and setting |
| Alerts and their sounds, in-app toast sounds | Server raises them, the app's Rust side shows and plays them. With no app open, one that needs the owner opens the app in the background; others are not shown |
| Menu bar count and Dock badge | App, from its Rust connection (today they read the store in the same process) |
| Whether the window is in front, and whether the usage card is open | App tells the server on every change and on connect. A dropped connection clears both, or the server would hold back alerts and keep polling usage at the fast rate |
| System dark mode, theme | App tells the server on connect and on change |
| Reveal in Finder, edit commands file, open ticket file | App, with the path from the server |
| Voice, clipboard, updater, window state, remotes | App, unchanged |
| QA driver (`qa.*` over `hmux.sock`) | Needs the window, so the QA server passes these on to the app |

### Connection

- A fixed port per build flavour, on 127.0.0.1 only, added to the app's CSP list. If another program has the port, the start error names it.
- The token file in the data folder, as for remotes. The app reads it directly.
- Usage, settings and voice events count as this Mac's own, as local ones do today.
- After a dropped connection the app reconnects and refetches, as for remotes, and shows that it is reconnecting.

## First step: prove the risky parts

Before the rest is built, in the QA build:

1. How to install the agent: `SMAppService` (plist inside the signed bundle; should show as hmux in Login Items) or a plist in `~/Library/LaunchAgents` (what was tested). Use `SMAppService` if it survives a Dock Force Quit in the session that registered it.
2. A real Claude agent under the server: signed in, able to use the keychain, and which app name macOS shows when it asks for folder access.
3. Updating the bundle in place while the server runs, then restarting the server: agents stay.
4. Logout and login.
5. Terminal typing and scrolling through the WebSocket feel the same as today.
6. Alerts arrive on time with the window hidden.

If 1, 2 or 3 fails, stop and go back to the owner.

## Risks

- **Everyone switches at once.** Mitigation: the first step, a long run in the QA build, then the owner's own Mac before a release. See "Going back".
- **New folder prompts.** Access given to hmux may not carry over to the server. An unanswered prompt can stall an agent.
- **The owner switches the background item off in Login Items.** The server can't start; the start error must say so.

## Calls I made (owner to check)

- No fallback to running agents in the app: two ways to run is what this approach avoids.
- "Stop hmux and all agents…" in the menu bar menu, and a one-time alert on first quit.
- An older app started by hand beside a server is a documented risk, not prevented.
- The menu bar item belongs to the app, so it is gone when the app is quit. Phone alerts are a separate project.
- Builds other than macOS keep running the runtime in the app.

## Left to the builder

- Lock file name and the order of startup steps.
- Port numbers.
- How the server is told to exit, and how "stopped until opened again" is stored.
- Wording, within the design system. New UI (start error, menu item, alert) needs a design canvas and the owner's pick first.

## Tests

- Two servers, or a server started while an older app runs: the second refuses before touching anything.
- Test runs with their own `HMUX_DATA_DIR` and `HMUX_TMUX_SOCKET` get their own server on them. launchd does not pass the app's environment on, so without this `e2e-qa.sh` would reach the real QA data.
- Going back: stop, then open the store with the previous version.
- App start: no server, older server, newer server, wrong token, port taken, item switched off.
- Every app-only command works with the runtime out of process.
- App closed: an agent that needs the owner opens the app hidden, once, and its alert is shown; a finished agent doesn't; nothing opens after Stop; a server restart alone never opens it.
- After Stop and reopening: no agent, ticket or missed schedule starts work by itself, except one catch-up ticket per schedule.
- Focus: an alert is held back when its agent is in front, and raised after a dropped connection.
- Server restart mid-turn: the turn carries on and the app catches up.
- By hand in QA: Dock Force Quit, quit and reopen, update, reboot, "Stop hmux and all agents", a day with the app closed and an hourly schedule.
