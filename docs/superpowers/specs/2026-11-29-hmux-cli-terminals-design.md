# hmux — agents create terminals (`hmux` CLI, simple version) — Design

*Date: 2026-11-29 · Status: agreed direction, queued (after agent teams spike) · Owner: "plan a simple version"*

## Intent
Let the owner ask a Claude agent "set up terminals for this" and have it open named terminal tabs (dev server, tests, logs, ssh…) in the **same project** the agent lives in — visible to the owner, readable by the agent.

## How an agent knows its workspace
hmux already injects `HMUX_AGENT_ID` + `HMUX_SOCKET` into every agent/terminal session it starts (status hooks use them). The CLI sends `{agent_id, request}` over that socket; the app maps agent → workspace and acts there. No env → "not inside hmux" (exit 2) unless `--project <name|path>` is given.

## Simple version (v1) — commands
`hmux` = a second binary (or `hmux-hook` multi-call) shipped in the app bundle. hmux adds the bundle's `Contents/MacOS` dir to every session's `PATH`, so `hmux` just works inside hmux sessions.

| Command | Does |
|---|---|
| `hmux term new <name> [--cwd DIR] [-- cmd…]` | New Terminal tab named `<name>` in the caller's project; runs `cmd` (in a login shell, stays open after it exits) or just a shell. Prints the new id. Doesn't steal focus. |
| `hmux term ls` | Lists the project's terminals/agents: id, name, kind, status (`--json`). |
| `hmux term read <name\|id> [--tail N]` | Prints the last N lines of that tab's screen/scrollback (tmux `capture-pane`). |
| `hmux term send <name\|id> <text>` | Types text (+Enter with `--enter`). |
| `hmux term close <name\|id>` | Closes a terminal it created (agents can't close Claude agents in v1). |

Output: plain text by default, `--json` for agents. Exit codes: 0 ok, 2 not in hmux / app down, 3 not found.

## Teaching Claude about it
hmux ships a tiny Claude Code skill / CLAUDE.md snippet (installed into the user's Claude config only with the user's opt-in toggle in Settings, prod only, like the statusline): "Inside hmux you can open terminals with `hmux term new …`, read them with `hmux term read …`". Owner then just asks in plain English.

## Saved setups (v1.1, small)
"Save current terminals as this project's setup" → `.hmux.json` in the repo root (`terminals: [{name, cmd, cwd}]`). Project dropdown → "Open setup" (⌘⇧O) recreates them. `hmux term new` can be scripted from it too.

## Safety
- Socket is user-only (0600) as today; requests carry the caller's agent id; unknown ids rejected.
- v1 never deletes Claude agents, never touches other projects without `--project`.
- New tabs are visible immediately (no hidden processes); a small "created by <agent>" note in the tab tooltip.

## Non-goals (v1)
Agent-spawned *Claude* agents (`hmux spawn`, `wait`) — that's the agent-teams track; cross-machine; permissions UI.

## Build order
1. Socket request/response protocol (hook IPC is one-way today → add request/reply).
2. `hmux term new/ls/read/send/close` + PATH injection + tests (private tmux sockets).
3. UI: tabs appear live; tooltip "created by".
4. Opt-in Claude skill/snippet.
5. Saved setups `.hmux.json`.


> Part of the linked track: `2026-11-29-hmux-agents-track.md` (shared two-way socket, caller identity, pane model, tray component).
