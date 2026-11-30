# hmux and hmux Dev

hmux builds in two flavours, so you can use a stable **prod** app every day
while you work on a **dev** app next to it. The flavour is chosen at compile
time with the cargo feature `dev` on `src-tauri`. Without the feature you get
prod, which behaves as hmux always has.

|                                 | prod (`hmux`)                           | dev (`hmux Dev`)                         |
| ------------------------------- | --------------------------------------- | ---------------------------------------- |
| Bundle id                       | `com.hmux.app`                          | `com.hmux.app.dev`                       |
| App, window title               | hmux                                    | hmux Dev, with a DEV tag by the project dropdown |
| Icon                            | `src-tauri/icons/`                      | `src-tauri/icons-dev/` (amber DEV badge) |
| Data dir                        | `~/Library/Application Support/hmux`    | `~/Library/Application Support/hmux-dev` |
| tmux socket (`tmux -L`)         | `hmux`                                  | `hmux-dev`                               |
| Agmen/Mavvy → hmux migration    | runs                                    | never runs                               |
| Claude hooks in `~/.claude/settings.json` | installs and repairs them     | never touches them; Settings → Claude Code says so, and Reinstall is disabled |
| hmux statusline (`statusLine`, opt-in) | Settings → Claude Code → "Use hmux statusline" installs it (your own is saved to `<data dir>/statusline-backup.json` and restored when you turn it off); startup repairs its path | never touches it; the toggle is disabled |

`HMUX_DATA_DIR` and `HMUX_TMUX_SOCKET` still override the data dir and tmux
socket in either flavour. The e2e script uses them.

## How dev agents get status without their own hooks

Claude Code runs the hook command in `~/.claude/settings.json`, which is prod's
`/Applications/hmux.app/Contents/MacOS/hmux-hook`. The hook doesn't care which
app it belongs to. It sends each event to `HMUX_SOCKET` (or spools it to
`HMUX_SPOOL`), and every agent inherits those from the app that started it.
Events from dev agents therefore go to hmux Dev, and events from prod agents go
to hmux.

When the app is down, the hook relaunches it with
`open -g -b $HMUX_APP_ID --args --background`. Each flavour puts its own bundle
id in `HMUX_APP_ID` for its agents, so a dev agent relaunches hmux Dev and
never prod. If `HMUX_APP_ID` is missing, as it is for agents started by older
builds, the hook falls back to `com.hmux.app`.

So dev needs prod installed once, from a build that includes this change. Until
you do that, the old prod hook relaunches prod even for dev agents.

## hmux QA (third flavour)

`hmux QA` (`com.hmux.app.qa`, cargo feature `qa`, overlay `src-tauri/tauri.qa.conf.json`)
is a third copy for testers. It has its own data dir
(`~/Library/Application Support/hmux-qa`), tmux socket (`hmux-qa`) and bundle
id, so it runs beside prod and dev (the app allows one running copy per bundle
id). It behaves like dev: never touches Claude Code's settings, never migrates.
The title bar shows a QA tag. `npm run build:qa` builds it; `npm run qa:app`
builds and opens it, quitting only a running hmux QA. `HMUX_DATA_DIR` and
`HMUX_TMUX_SOCKET` still override its data dir and socket, so a tester can give
each run a throwaway one. It reuses the dev icon for now.

### QA driver (`hmux qa`, QA build only)

Only the QA build can be operated from a script, over its own request socket
(`<data dir>/hmux.sock`, mode 0600). Prod and dev builds contain none of this
code. `hmux qa …` (the `hmux-cli` binary; the QA app links it as
`<data dir>/bin/hmux`) finds the socket with `--socket PATH`, else
`HMUX_QA_SOCKET`, else `HMUX_SOCKET`, else `~/Library/Application
Support/hmux-qa/hmux.sock`. Add `--json` for JSON output; exit codes are 0 ok,
1 error, 2 app unreachable, 3 nothing matched.

| Command | Does |
|---|---|
| `hmux qa eval '<js>'` | Runs JS in the window and prints its (JSON) result; 10 s timeout |
| `hmux qa click '<css>' [--index N]` | Clicks the Nth match |
| `hmux qa text '<css>'` | Text, title, aria-label/selected/expanded, class and disabled of each match |
| `hmux qa key <key> [--ctrl --alt --shift --meta] [--selector '<css>']` | Sends keydown/keyup to the element (default: the focused one) |
| `hmux qa state` | Projects, agents, statuses, model, effort (what the UI loads) |
| `hmux qa add-project <path> [--name N]` | Adds and selects a project (use instead of the folder picker) |
| `hmux qa new-agent <project id> [--kind claude\|shell] [--name N]` | Opens a tab |
| `hmux qa restart-agent <id>`, `select-agent <id>`, `quit` | App-level actions |

Example: `hmux qa add-project /tmp/proj && hmux qa click '.effort-btn' && hmux qa text '.effort-btn + .panel .row'`.
`scripts/qa-smoke.sh` runs a short check against a running hmux QA. Screenshots
stay with the shell (`screencapture -l <window id>`). Not covered: native menus
and dialogs, and OS-level mouse or keyboard input.

## Commands (repo root)

| Command                 | What it does |
| ----------------------- | ------------ |
| `npm run build:prod`    | Release build of prod (`tauri build`, release `hmux-hook`). Prints `target/release/bundle/macos/hmux.app`. |
| `npm run install:prod`  | Runs `build:prod`, then installs the app to `/Applications/hmux.app` and re-registers it with `lsregister`. It stages the new copy with `ditto` and swaps it in with two renames, so the running app is never overwritten in place. **It doesn't quit or launch hmux.** Your agents keep running in tmux. Quit hmux and reopen it to update. |
| `npm run build:dev`     | Debug build of dev: `--features dev --config src-tauri/tauri.dev.conf.json`. Output: `target/debug/bundle/macos/hmux Dev.app`. |
| `npm run dev:app`       | Runs `build:dev`, quits a running hmux Dev (never prod), and opens the new build. |
| `npm run dev`           | `tauri dev` (hot reload) of the **dev** flavour. It used to be prod, which rewrote prod's hooks to point at `target/debug`. |
| `npm run build`         | Debug build of prod, as before. `scripts/e2e-phase1.sh` (`npm run e2e`) uses it. |
| `npm test`              | `cargo test --workspace`, the app crate again with `--features dev`, and the UI tests. |

## Typical flow

1. Once, and after each change you want to use day to day: run
   `npm run install:prod`, then quit hmux and reopen it.
2. While developing, run `npm run dev:app` (or `npm run dev`). hmux Dev has its
   own projects, settings and tmux server, so it doesn't touch prod's live
   agents.
3. To see dev's agents from a terminal, run `tmux -L hmux-dev ls`.
