# hmux daemon: run agents on a server, view them in the app

Status: draft for approval, 2026-12-06

## Intent

The owner wants agents running 24/7 on servers and wants to watch and drive them from
the hmux desktop app on their laptop. Closing the laptop must not stop the agents.
Reopening the app must show where everything stands.

## Goals

- `hmux serve` runs the whole hmux runtime headless on a Linux/macOS server: agent tabs
  (Claude, Cursor, terminals), subagents, tickets and board, git panel, usage.
- The desktop app can add a **remote** (a server) and use its workspaces with the same UI
  as local ones: chat, terminals, board, git.
- Agents keep running with no client connected. A client that connects gets the current
  state and then follows live.
- One code path: the app's local mode runs the same runtime as the daemon.
- Remote access rides SSH. No new auth system, no public port.

## Non-goals

- A web UI or phone client (option 3, rejected for now; the transport shouldn't rule it out).
- A terminal UI for the server.
- Multi-user servers or sharing one daemon between people.
- Syncing files or repos between laptop and server. Workspaces live on the server.
- Alerts (toast, sound) while no client is connected, same accepted cost as the tmux-hosted
  Claude tabs spec (2026-12-02).

## Anti-goals

- Forking the runtime into a "server version" and a "desktop version" that drift apart.
- A remote mode that works for terminal tabs only. That is just SSH.

## Constraints (found in the repo)

- `crates/hmux-core` (store, pty, tmux, ipc, usage, settings) has no Tauri dependency and
  is reusable as is.
- `crates/hmux-hook` is already a standalone binary (ACP host, MCP server, `hmux term`
  CLI) talking to the app over a Unix socket.
- The runtime (`src-tauri/src`, about 19k lines: `app_state`, `hooks_runtime`,
  `acp_runtime`, tickets, `subagents_runtime`, `git_panel`, `term_ops`, `commands`) is
  coupled to Tauri (`AppHandle`, events, `#[tauri::command]`, 97 commands).
- The UI reaches the backend through one class, `HmuxApi` (`ui/src/app/api.service.ts`):
  about 122 `invoke` calls, about 30 `on…` event subscriptions, and one `Channel` for
  pty bytes. The same file already has a swappable mock (`api.provider.ts`). This is the
  seam for the transport.
- Claude tabs already run in tmux and survive hmux quitting (2026-12-02 spec). The daemon
  builds on that.

## Approaches

1. **Daemon plus remote connect in the app (chosen).** Runtime extracted into a
   Tauri-free crate. `hmux serve` hosts it. The app talks to it through a transport; local
   mode uses the same runtime. Trades: biggest build, but the only option that gives the
   full app on a server.
2. **SSH plus tmux only.** Cheap. Loses Claude tabs, board, tickets, usage and git.
   Rejected: it is a terminal client, not hmux.
3. **Daemon plus web UI.** Reuses `ui/`, works from a phone. Needs its own auth and TLS,
   loses native app feel. Deferred; keep the transport neutral so it can be added.

Owner picked option 1 on 2026-12-06.

## Naming

A server the app connects to is a **Remote**, in the UI (Settings → Remotes, "Add remote") and in code (`remotes.rs`, `remotes.service.ts`). The built-in local machine is not a remote. `Host` is taken: it is the runtime trait.

## Workspace capabilities (repo vs plain folder)

A workspace is a folder, local or on a remote. What it offers follows from the folder:

- **Git repo:** agents, terminals, Claude tabs, the ticket board and the git panel.
- **Plain folder** (for example `/srv/ops` for a server running podman or docker): agents, terminals and Claude tabs only. No board, no git panel.

The board already reports `isGit` and can run `git init` (`board_git_init`). The workspace list shows a repo or folder marker. A plain folder shows the board as off with an "Enable board (git init)" button; hmux never creates a repo on its own. A remote can hold any mix. An "ops" tag that hides git UI on a repo is possible later, not now.

## Design

### Shape

```
laptop: hmux app (UI)                server: hmux serve
  HmuxApi ─ transport ──SSH tunnel──▶  RPC server
                                        └ hmux-runtime (extracted crate)
                                            agents in tmux, store, board, git
```

### Parts

1. **`hmux-runtime` crate.** Move `AppState`, hooks/ACP/subagent/teams runtimes, tickets,
   git panel, term ops and usage poller out of `src-tauri`. Replace `AppHandle` use with
   an event-sink trait (there is already an `EventSink` in `hooks_runtime`). Commands
   become plain functions on the runtime, not `#[tauri::command]`.
2. **RPC layer.** One request/response method per current command, plus a subscription
   stream for the events `HmuxApi` listens to, plus a binary stream per terminal for pty
   bytes (replaces the Tauri `Channel`). Wire format: JSON over WebSocket on a
   localhost-only port. The method list is generated from the command set so the two
   cannot drift.
3. **Daemon binary.** `hmux serve`: runs the runtime, binds the WebSocket to
   `127.0.0.1`, writes a token file readable only by the user. Runs as a systemd or
   launchd service. State directory as today (`paths.rs`).
4. **Transport in the UI.** `HmuxApi` gets two backends behind one interface: Tauri IPC
   (local) and WebSocket (remote). Each workspace/project belongs to a connection
   (local or a named remote). The mock backend stays.
5. **Connect UI.** Settings: add a remote (host, user, key from the SSH agent). The app
   opens `ssh -L` to the daemon port and connects with the token. Remotes appear in the
   workspace list with a connection state (connected, reconnecting, offline).
6. **Reconnect and catch-up.** On connect the client fetches full state (agents, status,
   conversation snapshots), then subscribes. On drop it reconnects with backoff and
   refetches.

### Phasing (each phase ships on its own)

1. Extract `hmux-runtime`; desktop app unchanged to the user. Biggest risk, done first.
2. Daemon and RPC server; a CLI client or test harness proves it end to end.
3. UI transport and connect UI.
4. Server operations: install script, service unit, update flow, docs.

### Server-side differences to handle

- File and folder pickers, "reveal in Finder", clipboard, notifications and the updater
  are client concerns. For a remote they must act on the laptop, or be hidden.
- Paths in the UI (add project, git panel) refer to the server filesystem for remote
  workspaces. A remote folder browser is needed since the native picker can't see it.
- Agent logins (Claude, Cursor) happen on the server. First-run needs a documented way
  to sign in there.

## Left to the builder (calls to confirm in the plan)

- Exact wire format and framing for pty streams.
- How `hmux term` and the MCP tools find the daemon (socket path) when it runs headless.
- Token handling details and rotation.
- Whether two clients can drive one agent at once. Proposed: allowed, last write wins;
  both see the same stream.

## Open questions for the owner

- Which OS are the servers (Linux assumed)? The pty and tmux code is Unix; Windows is out.
