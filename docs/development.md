# How hmux works, and how to build it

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

## Build and install

You need Rust (stable), Node.js and npm, plus [tmux](https://github.com/tmux/tmux).

```sh
npm install && npm --prefix ui install

npm run install:prod   # release build, installs /Applications/hmux.app
npm run build:dmg      # a .dmg instead
```

`install:prod` does not quit or launch the app. Quit hmux and reopen it to update; your agents keep running in tmux.

### Flavours

hmux builds as three apps that run side by side, each with its own bundle id, data folder and tmux socket, so you can use a stable copy while working on the code. See [docs/dev-vs-prod.md](dev-vs-prod.md).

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
