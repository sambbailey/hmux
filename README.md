# hmux

A macOS desktop app for running many [Claude Code](https://claude.com/claude-code) agents at once. Each workspace gets its own set of tabs, every agent has a live status, and you get a notification when one finishes or needs you.

hmux is built with [Tauri 2](https://tauri.app) (Rust backend) and Angular (UI). Terminal tabs run inside [tmux](https://github.com/tmux/tmux), so your agents keep running when the app quits, crashes or updates.

![A Claude tab working while a Claude Code agent waits for permission](docs/screenshots/agents-at-work.png)

## What it does

The main features are below. The full list is in [docs/features.md](docs/features.md).

### Workspaces and tabs

- A **workspace** is a folder. The workspace dropdown in the title bar switches between workspaces, and a **Home** workspace (`~`) is always pinned at the top.
- A workspace can also be on a server you reach over ssh, where agents keep working while your Mac is off ([Running hmux on a server](docs/remote-daemon.md)). A Claude tab there can instead [run Claude on your Mac](docs/remote-daemon.md#run-claude-on-this-mac), with your Mac's account, while files and commands stay on the server.
- Each workspace has any number of **tabs**. The main kinds (from the `+` menu or the shortcuts below):
  - **Claude**: a chat view driven directly over the [Agent Client Protocol](https://agentclientprotocol.com) through the `claude-agent-acp` adapter, using your existing Claude login. It shows the conversation, tool calls and permission cards, has a `/` command menu and a `⋯` actions menu, and lets hmux own subagents and teammates.
  - **Terminal**: a plain shell in the workspace folder (dev server, tests, logs, ssh). Run `claude` in one to use the Claude Code CLI.
  - **Codex** and **Grok Build**: chat tabs on your own installs.
  - **Local**: a private chat with an Ollama model on your Mac, through OpenCode.
- With Xcode installed, an **iOS simulator** opens as a tab too (`+` menu or `⌘K`), beside a terminal or chat: watch it, tap, scroll and type. Settings › Simulators picks the ones each workspace uses.
- **Link a terminal to a Claude tab** (⋯ › Link to agent…) and Claude can see it and type in it: a local shell, an SSH session, a full-screen program. In **Drive** it types, in **Guide** you do and it watches. Take over at any time; passwords are always yours to type, and hmux doesn't show them to the agent.
- **Overview** (`⌥⌘0`) shows every workspace and its agents in one view, where you can open and answer them.
- **Linked workspaces** show the same project on your Mac and a server as one, and bring tickets merged on the server into your Mac's base branch ([Link a workspace](docs/remote-daemon.md#link-a-workspace)).
- Tabs, history and Claude sessions are restored when you reopen the app.

![A Claude tab with its summary of the changes it made](docs/screenshots/claude-tab.png)

### Know which agent needs you

- Every tab shows a live status: running, **needs you**, done or idle. Status for Claude Code tabs comes from Claude Code hooks (see [How it works](#how-it-works)).
- When an agent finishes or asks for permission you get a macOS banner, and a bar at the bottom of the window points at the agent that needs you. Clicking either jumps to that agent.
- Banners and sound can be switched off in Settings.
- An **iPhone app** lists open questions, lets you answer them, and alerts you when you are away from the Mac. You sign it with your own Apple account ([Alerts on your iPhone](docs/remote-daemon.md#alerts-on-your-iphone)).

![A Claude Code agent asking before it creates a file](docs/screenshots/claude-code-permission.png)

### Agent teams and subagents

- When a lead agent starts teammates, hmux shows them as grouped tabs next to the lead, each with its own status, so you can watch one and answer its prompts.
- Subagents appear as chips you can open to read a live transcript of what they are doing.
- Subagents and teammates can be given their own git worktrees ("agent folders").

### Ticket board

- Each workspace has a **board** (`⌘B`, the title bar button or the palette): Backlog, In Progress, Review, Done. Add a ticket and hmux starts a Claude agent for it, up to the concurrency limit; the rest wait in Backlog.
- Each ticket gets its own Claude tab, git worktree and branch, cut from the base branch. Agents report through the `ticket_get`, `ticket_progress`, `ticket_ask`, `ticket_submit_for_review` and `ticket_create` tools; a stalled or blocked agent shows as **Blocked** ("needs you"). Agents rate each question from 1 to 11 and settle the ones up to **Agents decide up to** in Board settings (6 to start, 10 at most); harder ones come to you, and must-ask questions (level 11) always do, such as passwords, money or anything that interrupts you.
- Before a ticket reaches Review, your check command (tests, build) must pass. Failing checks go back to the agent, up to a retry limit.
- In Review, see the diff, checks and the agent's summary. **Approve & merge** merges locally into the base branch and archives the tab; **Send back** sends your notes to the same agent. Drag Backlog → In Progress to start a ticket, Review → Done to approve, or any card back to Backlog to reset. Other drags are refused.
- **Plan with Claude:** in a Claude tab, Claude can read and edit its own workspace's board (`board_list`, `board_get`, `board_changes`, `board_create`, `board_update`, `board_reorder`, `board_answer`, `board_approve_plan`, `board_message`). In a workspace linked to another machine, every board tool also takes `machine` to use the board there. Tickets it creates start by themselves when a slot is free; set **Tickets agents create** to **Hold for me** in Board settings to keep them in Backlog until you start them. hmux plans each ticket before it starts, unless you already planned it with Claude in that chat (`planned_with_user`). A ticket can wait for another one (`after`), and a sub-task waits for the one before it unless Claude marks it parallel. Starting, resuming, moving, sending back, resetting or deleting a ticket first shows an Allow/Deny card in that tab (the tab shows "needs you"); so does approving and merging one. Ticket agents, subagents and teammates never get these tools. Terminal Claude Code tabs get the same tools (they launch with hmux's `--mcp-config`; a tab started before this needs a restart), and their Allow/Deny card floats over the terminal.
- Settings → Board sets the defaults for every workspace; each workspace's board header overrides them. Keys you haven't changed show "Inherited"; changed keys have "Reset". Agents run in accept-edits mode by default: they edit files freely and ask before running commands, so an unattended ticket shows Blocked until you answer. Bypass permissions is a choice you make in the settings, with a warning.
- **Schedules** (the board header's Schedules button) create tickets by themselves: every N hours, every day, weekdays or chosen days, in the time zone of the machine that runs the board. The ticket goes through the board like any other. Schedules run only while hmux (or, for a remote, its daemon) is running; times missed meanwhile make one ticket. A due time is skipped while the schedule's last ticket isn't Done. A scheduled ticket that finds nothing to change closes itself: its worktree and branch are deleted and it is hidden from the board. With Bypass permissions and auto-merge both on, a schedule changes your base branch with nobody watching.
- Ticket data lives in `hmux.db` in the app data folder, never in your repo.
- **More agents**: an optional **reviewer** checks each change before you do, a **merger** settles conflicts hmux can't combine, and an **epic** has a lead agent that splits the work into sub-tasks.
- **Merging without you** is off by default. It happens only if you turn on the reviewer's auto-merge or **Unattended** in Board settings.
- **What you approve is what lands**: a commit added to a ticket after it was submitted is not merged; the checks run again and the ticket waits for another approve.

### Usage and context

- Ring meters in the title bar show your Claude plan's session and weekly usage, and a per-tab meter shows context used.
- Usage updates from Claude Code's status line and by polling Claude Code itself, so hmux never handles your tokens.
- Model and effort pickers sit in the footer of a tab.

<img src="docs/screenshots/usage.png" alt="The usage card: session and weekly usage with reset times" width="300">

### Other

- **Git** (`⌘G`): changes, commits, history, branches, merges and stashes. **Files** (`⌘E`): browse and edit the workspace's files.
- **Voice**: hold `⌥Space` to dictate into a chat or terminal. Speech is recognised on your Mac.
- **Command palette** (`⌘K`): jump to any agent in any workspace, switch workspace, or run an action.
- **`hmux` CLI**: inside an hmux tab, `hmux term new|ls|read|send|close` lets an agent open terminal tabs in its workspace, and read and type into those and the ones you linked to it; in a plain terminal you can use it on any of them. An opt-in Claude skill teaches Claude about it.
- **About you:** agents can suggest rules about how you work, you approve each one, and Settings > Agents > Claude > About you lists them.
- Opt-in hmux status line for Claude Code, auto-updates, and a menu bar item.

![The command palette filtered to one workspace](docs/screenshots/command-palette.png)

### Keyboard shortcuts

| Shortcut | Action |
| --- | --- |
| `⌘K` | Command palette |
| `⌘,` | Settings |
| `⌘T` / `⇧⌘T` | New Claude tab / Terminal |
| `⌥⌘C` / `⌥⌘G` | New Codex / Grok Build tab |
| `⌘1`–`⌘9` | Switch to tab N in the current workspace |
| `⌥⌘1`–`⌥⌘9` | Switch to workspace N |
| `⌘W` | Close the selected tab |
| `⌘F` | Find in the focused Claude chat or terminal; Enter goes to older matches |
| `⌘J` | Go to the agent or ticket of the newest alert; press again for the next one |

## How it works

| Part | Where | Role |
| --- | --- | --- |
| App backend | `src-tauri/` | Tauri app: tabs, tmux sessions, status, notifications, usage polling, ACP runtime (`src-tauri/src/acp_runtime/`) |
| Core library | `crates/hmux-core/` | Shared logic |
| Hook and CLI binary | `crates/hmux-hook/` | The `hmux-hook` command Claude Code runs on every event, and the `hmux` CLI. It sends events to the app over a Unix socket and spools them if the app is down |
| UI | `ui/` | Angular front end |
| Claude adapter | `claude-agent-acp` (bundled, in `hmux-acp`) | Runs Claude behind the Agent SDK for Claude tabs |
| Codex adapter | `codex-acp` (bundled, in `hmux-acp`) | Runs your own Codex (0.166 or newer, from the CLI, the ChatGPT app or the Codex app) for Codex tabs |
| Grok Build | `grok` | Your own Grok Build install, for Grok Build tabs |

Every Claude Code and Terminal tab is a tmux session on hmux's own socket (`tmux -L hmux`), so agents survive the app. hmux installs hooks into `~/.claude/settings.json` so each agent reports its status; the hook finds the app through `HMUX_SOCKET` and relaunches it if it has quit.

hmux reads each terminal through tmux's control mode and keeps the scrollback (10,000 lines) and the selection itself, so scrolling and selecting don't go through tmux. This needs tmux 3.2 or newer. With an older tmux, or a remote `hmux-daemon` from before this feature, a terminal uses a plain `tmux attach` instead. To turn it off everywhere, add `"nativeTerminal": false` to `settings.json` in the data folder and reopen hmux.

User data lives in `~/Library/Application Support/hmux`.

### Workspace trust

When you add a workspace, hmux asks whether you trust its folder. A folder's git settings can name programs for git to run, so until you say yes hmux runs no git there: Git and the ticket board stay off (tabs and Files work), and a **Not trusted** button in the title bar asks again. Workspaces you have trusted in Claude Code, and those already in hmux before it asked, count as trusted.

The same answer covers Claude settings. Claude tabs load a workspace's own `.claude` settings, hooks, skills and `CLAUDE.md` only in a trusted workspace. In any other workspace they load just your own settings, and a permission mode set by the workspace is replaced with Manual (a tab in Plan stays in Plan). Restart a Claude tab that was open before you trusted the workspace.

## Requirements

- macOS (Linux is partly supported in the backend but macOS is the target)
- [tmux](https://github.com/tmux/tmux) (`brew install tmux`)
- [Claude Code](https://claude.com/claude-code), installed and logged in
- Optional: Xcode, for simulator tabs (macOS 13.3 or later)
- To build: Rust (stable), Node.js and npm

## Build and install

```sh
npm install && npm --prefix ui install

npm run install:prod   # release build, installs /Applications/hmux.app
npm run build:dmg      # a .dmg instead
```

`install:prod` does not quit or launch the app. Quit hmux and reopen it to update; your agents keep running in tmux.

### Flavours

hmux builds as three apps that run side by side, each with its own bundle id, data folder and tmux socket, so you can use a stable copy while working on the code. See [docs/dev-vs-prod.md](docs/dev-vs-prod.md).

| Flavour | Command | Data folder |
| --- | --- | --- |
| hmux (prod) | `npm run build:prod` | `hmux` |
| hmux Dev | `npm run dev:app` (or `npm run dev` for hot reload) | `hmux-dev` |
| hmux QA | `npm run qa:app` | `hmux-qa` |

The QA build can be driven from a script with `hmux qa …` (click, read text, add workspaces, open tabs, and so on). It is not present in prod or dev builds.

### Tests

```sh
npm test   # cargo workspace tests, app tests (dev and qa features), UI tests
```

## Browser mock mode

To work on the UI without the app, run `npm --prefix ui start` and open `http://localhost:4200/?mock=1`. Add `&still=1` to freeze status changes, `&scenario=empty|new` for the empty states, and `&usage=hot|stale|none` for usage variants.

## Docs

- [docs/features.md](docs/features.md): everything hmux does
- [docs/superpowers/specs/](docs/superpowers/specs/): design documents for each feature
- [docs/ideas.md](docs/ideas.md): planned ideas, not yet built (for example a worktree finish flow with Create PR)
- [docs/qa/](docs/qa/): QA tracker and reports

## Status

Version 0.5.x. License: [MIT](LICENSE). File and folder icons: [vscode-icons](https://github.com/vscode-icons/vscode-icons), [CC BY-SA 4.0](ui/public/file-icons/LICENSE.md).
