# Claude tabs keep running when hmux quits (tmux-hosted adapters)

Status: draft for approval, 2026-12-02

## Intent

A Claude tab (the SDK/ACP tab) is an adapter process (`claude-agent-acp`) that hmux starts
as a child and talks to over stdin/stdout. Quitting hmux ends every adapter
(`AcpRuntime::stop_all`), so a Claude tab, its subagents and teammates stop mid-turn.

The main case: the owner quits hmux to install an update in the middle of a run, and the
run dies. They want Claude tabs to **run in tmux** (like terminal tabs) so the work keeps
going while hmux is closed, and hmux shows it again, and follows it live, when it reopens.

This is the deliberately smaller version (option 2). The full "catch up on everything you
missed and replay it as if you'd been there" version was rejected as too big for the need.

## Goals

- A Claude tab's adapter, and everything it started, survives hmux quitting.
- On relaunch hmux reconnects to each still-running adapter, shows the whole
  conversation as it stands (including what happened while closed), and follows it live
  from then on.
- Works across an hmux update.
- Subagents and teammates are Claude tabs too, so they get the same.

## Non-goals (accepted costs of the smaller version)

- **Alerts for things that happened while hmux was closed don't fire:** no Done banner or
  toast, no sound. The work is done and visible; hmux just doesn't announce it after the fact.
  Lead reports do survive: each subagent turn hmux starts is saved (who started it, its
  prompt id) until its end is handled, so a turn still running at reconnect, or one that
  ended while hmux was closed, reaches the lead once, as it would have live (wake or note,
  then auto-tidy).
- A reconnected lead keeps its subagent tools: its tool key is read back from the
  `session/new` / `session/load` hmux sent (in the host's log). Only a lead whose key can't
  be recovered gets "hmux restarted; restart this tab to use subagents again".
- While hmux is closed those tools answer "hmux is closed; try again when it is open".
- Messages queued during a turn are dropped at quit, as today.
- Changing how terminal tabs work.

## Anti-goals

- A corrupted or half-delivered protocol message.
- Alerts, wakes or reports firing twice for something hmux already handled.
- An adapter left running after Stop, Remove, or subagent auto-tidy.
- A slower or flakier Claude tab while hmux is open.

## Approaches

| | How | Trade-off |
|---|---|---|
| **A. tmux runs a relay (chosen)** | A tmux session per Claude tab runs `hmux-hook acp-host`, which starts the adapter on clean pipes, logs both directions, and serves hmux on a unix socket. | Clean byte stream, simple reconnect. Costs a small relay. |
| B. tmux + FIFOs, no relay | `adapter < in.fifo >> out.log` in tmux. | Adapter gets EOF when the writer closes; no notion of "connected"; fragile. |
| C. adapter straight in a tmux pane | Like terminal tabs. | Rejected: a terminal echoes and wraps the JSON messages; large prompts break. |

Scope: the owner picked the smaller version (above) over the full catch-up design.

## Design

### The relay: `hmux-hook acp-host`

A new subcommand of the bundled `hmux-hook` binary.

```
hmux-hook acp-host --dir <tab dir> -- <adapter program> <args…>
```

- Starts the adapter with piped stdin/stdout/stderr in its own process group (as
  `spawn_adapter` does today, so killing the group ends `claude` and its tools).
- **Log (`<tab dir>/log.jsonl`):** every line in either direction, in the order the relay
  saw it, each prefixed with its direction: `>` adapter→hmux, `<` hmux→adapter. Flushed
  before forwarding. stderr goes to `<tab dir>/stderr.log`.
- **Socket (`<tab dir>/host.sock`):** one client at a time; a new connection replaces the
  old one. Handshake: client sends `{"hello":1}`; host answers `{"hello":1,"pid":…}` then
  streams the whole log (both directions, with prefixes) followed by a marker line
  `{"live":true}`, then live adapter lines (prefixed `>`). Nothing is lost or duplicated
  across the marker.
- Lines the client writes after the handshake go to the adapter's stdin (and the log).
- **Client gone:** the adapter keeps running, the log keeps growing.
- **Adapter exits:** host sends `{"exited":code}`, exits; the tmux session ends.
- **Killed** (tmux kill-session → SIGHUP/SIGTERM): ends the adapter's process group, exits.
- The handshake carries a version; a newer hmux must accept an older relay's version.

### tmux side

- One tmux session per Claude tab on hmux's existing per-flavor socket, running only the
  relay. Its own name prefix so the terminal-tab reconcile and orphan check ignore it
  (ACP agents keep `has_tmux() == false`).
- Tab dir `<data dir>/acp/<agent id>/`; keep socket paths under the macOS 104-byte limit.
- Launch environment passed through exactly as `adapter_spec` builds it today.

### hmux side

- **Launch:** a new `Launcher` (the `Launcher` → `Spawned` seam already exists). Creates
  the tab dir (clearing any old log) and tmux session, waits for `host.sock`, connects,
  returns the socket as stdin/stdout. `kill` = kill the tmux session. Tests keep the fake
  launcher.
- **Quit:** `stop_all` becomes disconnect-all: close the sockets, kill nothing.
- **Relaunch:** for each Claude tab whose relay session is live, connect and feed the log
  through the normal message handling in **quiet mode** up to `{"live":true}`:
  - `>` lines rebuild everything as usual: conversation, state, config, commands,
    permission cards still open.
  - `<` lines rebuild what hmux sent: prompt blocks, outstanding request ids and kinds
    (so a later answer is recognised), permission answers and cancels.
  - Quiet = no hooks/status alerts, banners, toasts, sounds, wakes, lead reports, tidy,
    queue sends, auto-compact.
  After the marker, normal live handling. Status is set from the rebuilt state
  (Running if a turn is in progress, Needs you if a card is open, else Idle).
- A tab whose relay session is gone falls back to today's path (`session/load` from
  Claude's own saved history when the owner opens it).
- **Stop / Restart / Remove / auto-tidy:** kill the tmux session.
- **Crash** (connection lost without `exited`, session gone) → Crashed, stderr tail from
  `stderr.log`.
- **Lead tool key after relaunch:** a reconnected lead has no key hmux recognises; its
  tool calls get "hmux restarted; restart this tab to use subagents again". Restart issues
  a new key as today.

## Constraints

- macOS first; Linux uses the same tmux path.
- No conversation text in `events.log`.
- The relay is tiny and stable: an old install leaves it running across an update.
- Log is one file per adapter lifetime; removed when the session is killed or a fresh
  adapter starts for the tab.

## Left to the builder

- Session-name prefix, file layout, how to wait for the socket.
- How quiet mode threads through `on_message` / `send` (flag vs separate path).
- A setting to restore "quit stops Claude tabs" (default: keep running) — optional.
- Old-launcher tabs running at update time stop on that last quit, as today.
