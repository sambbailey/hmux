# Agmen — Design

*Date: 2026-11-28 · Status: draft for approval*
*Name: "Agmen" — Latin for a column of troops on the march (many agents moving together). Chosen by the owner.*

## 1. Intent

A desktop agent-manager for running many Claude Code agents across several projects at once, replacing herdr for daily use.

**Why:** herdr's notifications don't work on macOS — the user hears a sound but no banner appears (herdr runs inside a terminal and falls back to terminal bell / non-permitted OS delivery). Managing agents across workspaces is also harder than it should be: there is no single place showing who needs attention across all projects.

**Success:** the user runs ~5 projects (sometimes 1), each with several Claude Code agents side by side, plus SSH sessions to local servers, entirely in Agmen — and never misses an agent that finished or is waiting for input.

## 2. Goals, non-goals, anti-goals

**Goals (v1)**
- Workspaces = projects (a folder). Unlimited agents per workspace.
- Agents shown in **split panes**, several visible side by side.
- Exact agent status: running / needs you / done / idle.
- **Real OS notification banners** when an agent finishes or needs input; clicking one jumps to that agent.
- Cross-workspace "Needs you" inbox, in-window and in the menu bar / tray.
- **Agents keep running** when the app quits, crashes or updates (tmux).
- Saved SSH servers, opened in one click as panes.
- macOS first; Linux desktop supported.

**Non-goals (v1)**
- Agents other than Claude Code (Codex, Cursor, etc.). Design must not preclude adding them.
- Per-agent git worktrees / file isolation — agents in a workspace share the project folder.
- Pop-out inbox window for a second monitor (later).
- Plugins, scripting API, remote-machine agent management beyond plain SSH panes.
- Windows. iOS/mobile app. Teams, accounts, sync, telemetry.

**Anti-goals (failure even if it "works")**
- A missed or silent notification. Notifications are the #1 reason this exists.
- Agents dying because the app quit or crashed.
- Status shown as "unknown" or guessed wrong.
- Typing lag or sluggish panes with 10+ agents streaming output.
- tmux-style prefix-key shortcuts as the primary interaction (top herdr complaint). Use normal desktop shortcuts and the mouse.

## 3. Constraints

- Platforms: macOS (Apple Silicon, current macOS) primary; Linux desktop secondary.
- **Linux scope for v1 (owner's call): builds and runs, polish later.** Core features must work (panes, tmux, hooks, notifications via libnotify, in-window inbox). Tray icon may be missing on stock GNOME/Wayland — acceptable in v1; the in-window inbox covers it. No Linux-specific UX polish or packaging beyond one AppImage. Keep platform code behind small Rust traits so Linux polish slots in later.
- Agent: Claude Code CLI (`claude`) installed and logged in on the machine.
- tmux required at runtime (Homebrew on macOS, package manager on Linux). App detects absence and tells the user how to install.
- Personal-use app first. macOS build must be a properly bundled, signed app so notifications are permitted (dev builds may need a signed bundle to test banners).
- Owner's preference: scale-ready frameworks, not throwaway hacks. Default git branch `master`.

## 4. Approaches considered

**Framework**

| Option | Trade-off | Decision |
|---|---|---|
| Swift (SwiftUI + AppKit + SwiftTerm) | Most native, notifications/menu bar free; Mac only | Rejected — user wants Linux sometimes |
| **Tauri 2 (Rust core) + Angular UI + xterm.js** | Mac + Linux from one codebase; xterm.js is mature/GPU-fast; slightly less native; notifications need care | **Chosen** |
| gpui (Zed's Rust UI) | All-Rust, GPU, cross-platform; young, thin docs, custom bridges for notifications/tray | Rejected — maturity |
| Electron | Heavy memory with many panes | Rejected |

User chose Angular for the UI (they asked; it's a supported Tauri template).

**Persistence (agents survive app quit)**

| Option | Trade-off | Decision |
|---|---|---|
| **A. One tmux session per agent; app draws native panes, each attached to its session** | Simplest; survives quit/crash; agents reachable via `tmux attach` from anywhere (incl. phone via SSH); scrollback goes through tmux | **Chosen by user** |
| B. tmux control mode (`-CC`, iTerm2-style) | Native scrollback/search; much harder, fiddly protocol | Deferred — possible later upgrade |
| C. Own background daemon owning PTYs | Full control; biggest build, re-implements what tmux gives free | Rejected |

## 5. What the user decided

- Workspaces are projects; unlimited agents each; agents share the project folder.
- Split panes with multiple agents side by side.
- Layout **A**: left sidebar tree (workspaces → agents with status dots, then SSH servers) + split-pane area.
- Plus a **collapsible "Needs you" inbox** on the right of the main window, and a **menu bar / tray icon** with a count and the same list. No separate inbox window in v1.
- Real OS banners; click jumps to agent.
- Agents must keep running in the background — tmux, approach A.
- Tauri + Angular + xterm.js; Mac first, Linux too.

## 6. Design

### 6.1 Architecture

```
┌──────────── Tauri app ────────────────────────────────┐
│  Angular UI (webview)                                  │
│   sidebar · split panes (xterm.js) · inbox · dialogs   │
│        ▲ commands (invoke)     ▲ events / byte channels │
│  Rust core                                             │
│   WorkspaceStore   TmuxManager   PtyBridge             │
│   StatusEngine     HookServer    Notifier  Tray/Badge  │
└────────▲──────────────────▲────────────────────────────┘
         │ PTY: `tmux attach`│ unix socket
   ┌─────┴──────────┐   ┌───┴──────────────┐
   │ tmux server     │   │ agmen-hook (CLI) │◄── Claude Code hooks
   │ (-L agmen)     │   └──────────────────┘
   │  session/agent  │
   │   └ claude      │
   └────────────────┘
```

- **tmux server** on a dedicated socket (`tmux -L agmen`) with Agmen's own config file, so it never touches the user's personal tmux. Config: status bar off, prefix effectively disabled, `mouse on`, large `history-limit`, `escape-time 0`, true-colour, `set-titles` off, `remain-on-exit` on (so a crashed `claude` leaves its pane visible rather than vanishing), `window-size latest` with Agmen re-asserting its pane size when a pane regains focus (so attaching from a phone over SSH doesn't permanently shrink the desktop pane). *(Designer's call.)*
- **One tmux session per agent** (and per SSH/shell pane). Session name = stable ID, e.g. `agm-<workspaceId>-<agentId>`. Started with `tmux -L agmen new-session -d -s <id> -c <project dir> -e AGMEN_AGENT_ID=<id> -e AGMEN_SOCKET=<path> claude [flags]`.
- **PtyBridge (Rust):** for each *visible* pane, spawns a PTY (`portable-pty`) running `tmux -L agmen attach -t <id>`, streams output bytes to the UI over a Tauri channel, writes keystrokes back, propagates resize. Hidden panes are detached (tmux keeps the process running); re-attaching repaints the screen.
- **Angular UI:** zoneless, standalone components, signals. Terminal bytes go Rust → xterm.js directly, never through Angular change detection. xterm.js with WebGL renderer (fallback canvas), fit addon, web-links addon, search addon.

### 6.2 Data model

Stored by Rust core as JSON (or SQLite — builder's call) in the app data dir (`~/Library/Application Support/Agmen`, `~/.local/share/agmen`).

- **Workspace:** id, name, project path, colour/emoji (optional), default agent command + flags, pane layout tree, order.
- **Agent:** id, workspace id, display name, kind (`claude` | `shell` | `ssh`), command, tmux session name, last Claude session id (from hooks, for `--resume`), status, last-status-change time, "seen" flag.
- **SSH host:** id, name, `ssh` target (alias from `~/.ssh/config` or user@host[:port]). Import list from `~/.ssh/config` offered on first run.
- **Layout tree:** per workspace, a binary split tree (horizontal/vertical, ratio) whose leaves are agent ids.

On launch the store is **reconciled** with `tmux -L agmen list-sessions`: sessions with no record are offered for adoption or kill; records with no session are shown as "stopped" with a one-click restart (using `claude --resume <session id>` when known).

### 6.3 Status

Statuses: **running** (blue), **needs you** (amber — permission prompt or question), **done** (green — finished, not yet looked at), **idle** (grey — finished and seen, or fresh), **stopped** (red/hollow — tmux session gone or process exited).

**Source of truth = Claude Code hooks**, not screen-scraping.
- On first run (and via Settings) Agmen installs hooks into the **user-level** `~/.claude/settings.json`, merged non-destructively and with a backup. Each hook runs `agmen-hook <event>`; the hook command **no-ops immediately if `AGMEN_AGENT_ID` is unset**, so agents started outside Agmen are unaffected.
- Events used: `SessionStart` (record Claude session id → idle), `UserPromptSubmit` (→ running), `PreToolUse` (→ running; clears needs-you after a permission is granted), `Notification` (permission request / idle-waiting → needs you, carries message text), `Stop` (→ done, or idle if pane is focused and app active), `SessionEnd` (→ stopped/idle).
- `agmen-hook` is a tiny bundled binary (Rust, same workspace). It sends `{agentId, event, payload, ts}` to the app's unix socket (`AGMEN_SOCKET`). If the app isn't running, it appends to a spool file **and, for needs-you / done events, relaunches Agmen in the background** (macOS: `open -g -b <bundle id>`; Linux: spawn the app binary with a `--background` flag). The app drains the spool on launch and fires the pending banners — so no event is ever silent, even when the app was quit. *(Owner chose this, option b.)*
- `PreToolUse` for Claude's ask-the-user tool (`AskUserQuestion`) → **needs you**, not running. *(Designer's call.)*
- `Notification` events are classified by type: permission prompts and questions → needs you; the idle "still waiting for your input" reminder that fires ~60s after `Stop` is **ignored** — one banner per event, no repeat nudges. *(Designer's call.)*
- A turn that ends with a plain-text question fires `Stop` → **done**; the done banner still alerts the user. **No screen-scraping**, not even as fallback. *(Designer's call.)*
- Fallback: tmux `pane-died` / session-closed detection → stopped.
- "done" becomes "idle" when the user views that pane while the app is focused.

### 6.4 Notifications

Fired by the Rust core on transitions into **needs you** and **done**.
- Banner text: title `"<Workspace> · <agent name>"`, body `"Needs permission: <tool>"` / `"Waiting for your reply"` / `"Finished"` (+ first line of the hook message when available).
- **Suppressed** when that agent's pane is visible, focused, and the app is frontmost.
- **Click → bring app forward, switch to workspace, focus the agent's pane.**
- macOS: must appear as Agmen in System Settings → Notifications with banners allowed. Requests permission on first run. If permission is denied, show a persistent warning in the app with a button to open the settings.
- Linux: freedesktop notifications (libnotify / D-Bus), with click action where the desktop supports it.
- Optional sound per event type (setting), default on for needs-you.
- **Risk:** `tauri-plugin-notification`'s desktop click handling is limited. Builder must verify click-to-focus works on macOS early; if not, implement a small native module (macOS `UNUserNotificationCenter` delegate via `objc2`; Linux via `notify-rust` actions). This is the first thing to prove (see §8).

### 6.5 Main window

```
┌ Agmen ───────────────────────────────────────────────────────────┐
│ ▾ Scran          │ ┌ agent 1 · running ──┐┌ agent 2 · needs you ┐ │ Needs you (3) │
│   ● agent 1      │ │ > refactoring…       ││ Allow edit? (y/n)   │ │ ● Scran·a2    │
│   ● agent 2      │ │                      │└─────────────────────┘ │ ● Census·a1   │
│   ● agent 3      │ │                      │┌ agent 3 · done ─────┐ │ ● Tandem·a4   │
│ ▸ Census   (1)   │ │                      ││ ✓ tests pass        │ │               │
│ ▸ Rove           │ └──────────────────────┘└─────────────────────┘ │               │
│ — SSH —          │                                                 │               │
│   ⌁ nas.local    │                                                 │               │
└──────────────────┴─────────────────────────────────────────────────┴───────────────┘
```

- **Sidebar:** workspaces (collapsible), each listing agents with status dot; collapsed workspaces show a count badge of needs-you agents. Then SSH hosts. Drag to reorder. Right-click: rename, restart, stop, kill.
- **Pane area:** the selected workspace's split layout. Each pane has a thin header (status dot, name, kind) and focus ring. Drag pane headers to rearrange; drag dividers to resize; double-click header to zoom.
- **Inbox (right, collapsible):** every needs-you and done agent across all workspaces, newest first; click to jump. Done items clear when viewed.
- SSH panes live in the workspace they're opened from, or in a built-in "Servers" workspace if opened from the sidebar SSH list.

### 6.6 Menu bar / tray

- Icon with count of needs-you agents (macOS menu bar text/badge; Linux tray icon via appindicator).
- Click → dropdown listing needs-you and done agents (same as inbox) + "Open Agmen". Click item → jump. v1 may use the native tray menu; a custom popover window is a builder's call if the native menu is too limited.
- Dock badge (macOS) = needs-you count.
- Closing the main window keeps the app running in the tray (agents run in tmux regardless). Quit actually exits the app — agents keep running, and the hook relaunches Agmen in the background when an agent next needs attention (§6.3).
- **Launch at login** on by default (macOS login item; Linux XDG autostart), toggle in Settings. Background launches start with no window, tray only.

### 6.7 Agents: lifecycle and actions

- **New agent** (⌘T): in current workspace, optional name and optional first prompt; runs the workspace's default command (`claude` + flags such as `--model`, `--permission-mode`, configurable per workspace). New pane splits from the focused pane.
- **New shell** (⇧⌘T): plain `$SHELL` in project folder, in tmux too.
- **Close pane** (⌘W): asks *Hide (keep running)* vs *Stop agent*. Hidden agents stay in sidebar; clicking one re-opens its pane.
- **Restart:** kills and relaunches with `--resume <last session id>`.
- **Stop:** sends Ctrl-C then kills the tmux session after a timeout.

### 6.8 Keyboard (desktop-style; Ctrl on Linux where ⌘ shown)

| Action | Key |
|---|---|
| New agent / new shell | ⌘T / ⇧⌘T |
| Split right / split down | ⌘D / ⇧⌘D |
| Close pane | ⌘W |
| Move focus between panes | ⌥⌘ + arrows |
| Switch workspace 1–9 | ⌘1…⌘9 |
| **Jump to next agent needing you** | ⌘J |
| Toggle inbox / sidebar | ⌘I / ⌘B |
| Zoom pane | ⇧⌘↩ |
| Quick switcher (fuzzy find agent/workspace/host) | ⌘K |

Terminal keys (Ctrl-C, arrows, etc.) pass straight to the agent. Copy/paste: ⌘C/⌘V on macOS, Ctrl-Shift-C/V on Linux.

### 6.9 Scrollback

tmux owns history. Mouse wheel over a pane enters tmux copy-mode and scrolls; typing exits it. Agmen's tmux config makes this feel close to native (wheel scrolls 3 lines, no prefix needed, selection copies to system clipboard via OSC 52 / `pbcopy`/`wl-copy`). Full native scrollback is the motivation for a later move to control mode (approach B).

### 6.10 Settings

Default agent command/flags · notification sounds · hook install status (install / repair / remove) · tmux path · font, font size, theme (light/dark, follows OS) · import SSH hosts.

## 7. Left to the builder

- Angular pane-layout library (`angular-split` or custom), state shape, routing (likely none).
- JSON vs SQLite store; IPC message formats; exact tmux config values.
- Whether tray dropdown is native menu or custom window.
- Theming/visual polish within "looks at home on macOS, fine on Linux".
- Packaging: macOS `.app`/`.dmg` signed (Developer ID or personal team); Linux AppImage and/or `.deb`.
- Test strategy (Rust unit tests for store/status/hook parsing; integration tests against a real tmux; Angular component tests).
- Auto-update: optional, not required for v1.

## 8. Build order (owner's direction)

**Functionality first, minimal styling.** Plain, default-looking UI until the core is proven working end-to-end. No theming, icons or visual polish in the early plans.

1. **Prove it works:** one workspace, one Claude agent in tmux, shown in an xterm.js pane; hooks drive status; a real macOS banner fires and clicking it focuses the pane. Quit app → agent survives → reopen re-attaches. Hook relaunches the quit app. Each of these verified by hand and by tests before moving on.
2. Multiple workspaces, multiple agents, split panes, sidebar, inbox, tray, keyboard shortcuts.
3. SSH hosts, settings, restart/resume, reconciliation.
4. Styling and polish; Linux polish.

## 9. Risks / prove first

1. **Notification click-to-focus on macOS** from a Tauri app — the core reason for the project. Spike it before anything else.
2. **Hook coverage:** confirm the `Notification` hook fires for every "needs you" case (permission prompts, questions, idle waits) in the current Claude Code version.
3. **Typing latency** through PTY → tmux attach → Tauri channel → xterm.js with 10+ busy panes.
4. **Linux webview (WebKitGTK)** performance/glitches with xterm.js WebGL — fallback to canvas renderer.
