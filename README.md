# hmux

A macOS desktop app for running many [Claude Code](https://claude.com/claude-code) agents at once. Each project gets its own set of tabs, every agent has a live status, and you get a notification when one finishes or needs you.

hmux is built with [Tauri 2](https://tauri.app) (Rust backend) and Angular (UI). Terminal tabs run inside [tmux](https://github.com/tmux/tmux), so your agents keep running when the app quits, crashes or updates.

![A Claude tab working while a Claude Code agent waits for permission](docs/screenshots/agents-at-work.png)

## What it does

### Projects and tabs

- A **project** is a folder. The project dropdown in the title bar switches between projects, and a **Home** project (`~`) is always pinned at the top.
- Each project has any number of **tabs**. There are three kinds (from the `+` menu or the shortcuts below):
  - **Claude Code**: runs the `claude` CLI in a tmux session and shows it as a terminal.
  - **Claude**: a chat view driven directly over the [Agent Client Protocol](https://agentclientprotocol.com) through the `claude-agent-acp` adapter, using your existing Claude login. It shows the conversation, tool calls and permission cards, has a `/` command menu and a `⋯` actions menu, and lets hmux own subagents and teammates.
  - **Terminal**: a plain shell in the project folder (dev server, tests, logs, ssh).
- Tabs, history and Claude sessions are restored when you reopen the app.

![A Claude tab with its summary of the changes it made](docs/screenshots/claude-tab.png)

### Know which agent needs you

- Every tab shows a live status: running, **needs you**, done or idle. Status for Claude Code tabs comes from Claude Code hooks (see [How it works](#how-it-works)).
- When an agent finishes or asks for permission you get a macOS banner, and a bar at the bottom of the window points at the agent that needs you. Clicking either jumps to that agent.
- Banners and sound can be switched off in Settings.

![A Claude Code agent asking before it creates a file](docs/screenshots/claude-code-permission.png)

### Agent teams and subagents

- When a lead agent starts teammates, hmux shows them as grouped tabs next to the lead, each with its own status, so you can watch one and answer its prompts.
- Subagents appear as chips you can open to read a live transcript of what they are doing.
- Subagents and teammates can be given their own git worktrees ("agent folders").

### Ticket board

- Each project has a **board** (`⌘B`, the title bar button or the palette): Backlog, In Progress, Review, Done. Add a ticket and hmux starts a Claude agent for it, up to the concurrency limit; the rest wait in Backlog.
- Each ticket gets its own Claude tab, git worktree and branch, cut from the base branch. Agents report through the `ticket_get`, `ticket_progress`, `ticket_ask` (scored against your ask threshold; see below), `ticket_submit_for_review` and `ticket_create` tools; a stalled or blocked agent shows as **Blocked** ("needs you").
- Before a ticket reaches Review, your check command (tests, build) must pass. Failing checks go back to the agent, up to a retry limit.
- In Review, see the diff, checks and the agent's summary. **Approve & merge** merges locally into the base branch and archives the tab; **Send back** sends your notes to the same agent. Drag Backlog → In Progress to start a ticket, Review → Done to approve, or any card back to Backlog to reset. Other drags are refused.
- **Plan with Claude:** in a Claude tab, Claude can read and edit its own project's board (`board_list`, `board_get`, `board_changes`, `board_create`, `board_update`, `board_reorder`, `board_answer`). Tickets it creates wait in Backlog, marked "proposed · from chat", until you start them. Starting, resuming, moving, sending back, resetting or deleting a ticket first shows an Allow/Deny card in that tab (the tab shows "needs you"); approving and merging is always yours. Ticket agents, subagents and teammates never get these tools. Terminal Claude Code tabs get the same tools (they launch with hmux's `--mcp-config`; a tab started before this needs a restart), and their Allow/Deny card floats over the terminal.
- Settings → Board sets the defaults for every project; each project's board header overrides them. Keys you haven't changed show "Inherited"; changed keys have "Reset". Agents run in accept-edits mode by default: they edit files freely and ask before running commands, so an unattended ticket shows Blocked until you answer. Bypass permissions is a choice you make in the settings, with a warning.
- Ticket data lives in `hmux.db` in the app data folder, never in your repo.

### Advisor, Haiku explorers and asking less

Settings → Claude has three choices that apply to new and restarted Claude Code and Claude tabs:

- **Advisor**: Claude Code's advisor (`--advisor`), Opus 5.5 or Fable 5.2. The agent's own model does the work and consults the advisor before it locks a plan, when the same error shows up twice, and before it calls a task done. Pair it with a cheaper default model, such as Sonnet 5.5. The advisor must rank at or above the main model, and it counts against your plan's usage.
- **Explore on Haiku**: read-only subagents that map the repo, find call sites and read docs run on Haiku 5.5. A Claude tab whose subagents are hmux tabs is told to start them with `model: haiku` instead.
- **Ask me above** (1–10, default 4): agents rate each question for you on a fixed scale and ask only above the threshold:

  | Score | Meaning |
  | --- | --- |
  | 1–2 | Cosmetic, with an obvious default (naming, wording) |
  | 3–4 | A sensible default that is cheap to change later |
  | 5–6 | Changes what users see or the scope; undoable with rework |
  | 7–8 | Hard or costly to undo (schema, public API, deleting things, security, money) |
  | 9–10 | Irreversible or reaches outside the repo (data loss, push, deploy, sending, privacy) |

  Below the threshold the agent goes with its best guess and says what it assumed. On the board this is enforced, not just asked for: `ticket_ask` requires an `importance` and a `default`, and a question at or below the threshold isn't shown to you. The agent is told to use its default, and the ticket's timeline records "Didn't ask" with the question, the score and the default, so you can check the calls before raising the threshold. Plan-change approvals always reach you. Permission prompts are separate and unaffected.

### Usage and context

- Ring meters in the title bar show your Claude plan's session and weekly usage, and a per-tab meter shows context used.
- Usage updates from Claude Code's status line and by polling Claude Code itself, so hmux never handles your tokens.
- Model and effort pickers sit in the footer of a tab.

<img src="docs/screenshots/usage.png" alt="The usage card: session and weekly usage with reset times" width="300">

### Other

- **Command palette** (`⌘K`): jump to any agent in any project, switch project, or run an action.
- **`hmux` CLI**: inside an hmux tab, `hmux term new|ls|read|send|close` lets an agent (or you) open, read and type into named terminal tabs in the same project. An opt-in Claude skill teaches Claude about it.
- Opt-in hmux status line for Claude Code, auto-updates, and a menu bar item.

![The command palette filtered to one project](docs/screenshots/command-palette.png)

### Keyboard shortcuts

| Shortcut | Action |
| --- | --- |
| `⌘K` | Command palette |
| `⌘,` | Settings |
| `⌘T` / `⇧⌘T` / `⌥⌘T` | New Claude Code agent / Terminal / Claude tab |
| `⌘1`–`⌘9` | Switch to tab N in the current project |
| `⌥⌘1`–`⌥⌘9` | Switch to project N |
| `⌘W` | Close the selected tab |

## How it works

| Part | Where | Role |
| --- | --- | --- |
| App backend | `src-tauri/` | Tauri app: tabs, tmux sessions, status, notifications, usage polling, ACP runtime (`src-tauri/src/acp_runtime/`) |
| Core library | `crates/hmux-core/` | Shared logic |
| Hook and CLI binary | `crates/hmux-hook/` | The `hmux-hook` command Claude Code runs on every event, and the `hmux` CLI. It sends events to the app over a Unix socket and spools them if the app is down |
| UI | `ui/` | Angular front end |
| ACP adapter | `claude-agent-acp` (bundled) | Runs Claude behind the Agent SDK for Claude tabs |

Every Claude Code and Terminal tab is a tmux session on hmux's own socket (`tmux -L hmux`), so agents survive the app. hmux installs hooks into `~/.claude/settings.json` so each agent reports its status; the hook finds the app through `HMUX_SOCKET` and relaunches it if it has quit.

User data lives in `~/Library/Application Support/hmux`.

## Requirements

- macOS (Linux is partly supported in the backend but macOS is the target)
- [tmux](https://github.com/tmux/tmux) (`brew install tmux`)
- [Claude Code](https://claude.com/claude-code), installed and logged in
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

The QA build can be driven from a script with `hmux qa …` (click, read text, add projects, open tabs, and so on). It is not present in prod or dev builds.

### Tests

```sh
npm test   # cargo workspace tests, app tests (dev and qa features), UI tests
```

## Browser mock mode

To work on the UI without the app, run `npm --prefix ui start` and open `http://localhost:4200/?mock=1`. Add `&still=1` to freeze status changes, `&scenario=empty|new` for the empty states, and `&usage=hot|stale|none` for usage variants.

## Docs

- [docs/superpowers/specs/](docs/superpowers/specs/): design documents for each feature
- [docs/ideas.md](docs/ideas.md): planned ideas, not yet built (for example a worktree finish flow with Create PR)
- [docs/qa/](docs/qa/): QA tracker and reports

## Status

Version 0.3.x. License: [MIT](LICENSE).
