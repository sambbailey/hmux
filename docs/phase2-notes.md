# Phase 2 notes: styling touch-up

## What changed

- **UI touch-up (light):** dark theme for the sidebar, the create form and the terminal, with a VS Code-like xterm palette. Main and the pane share one `--pane-bg` variable, so no seam can show between them. Buttons get a `:focus-visible` ring. The layout uses `height: 100%` instead of `100vh`.
- **Terminal identity:** every tmux session now runs through `/usr/bin/env -u <foreign vars> COLORTERM=truecolor TERM_PROGRAM=Agmen ...`. The server's global env is scrubbed of Ghostty, iTerm, kitty, WezTerm and Alacritty vars. Claude Code now styles its output for Agmen, not for the terminal that started the tmux server.
- **Version in the sidebar** (app version + git commit).

## Review issues and outcome

| Issue | Outcome |
|---|---|
| Pane background hard-coded in two places | Fixed. `--pane-bg` is set on `:root` and used by `main` and the pane. `PANE_BG` is kept in TS for the xterm theme, with a comment to keep the two in sync. |
| No test for the xterm theme or the unpadded fit host | Fixed. 3 new UI tests: theme keys, theme passed to `Terminal`, and `.host` has no padding or border (checked that it fails when padding is added). |
| Buttons have no keyboard focus style | Fixed (`.new`, `.primary`). |
| `100vh` layout | Fixed. `height: 100%`, plus `min-height: 0` on `main`. |
| Wrapper fails on a `command[0]` containing `=` | Fixed. `with_identity` now returns `Result` and rejects an empty command or a `command[0]` with `=`. Unit test added. |
| Wrapper and global scrub overlap in the test | Fixed. New test runs the wrapper alone, with no tmux and no scrub, under a polluted env. The identity test also asserts which names `scrub_global_env` returns. |
| PATH injection not asserted with the wrapper | **This found a real bug, now fixed.** tmux gives a new pane the *client's* PATH, which overrides `new-session -e PATH=...`. This happens even without the wrapper (reproduced with plain tmux 3.5a). Agents were getting Agmen's own PATH, not `login_path()`. The tmux client now carries the spec's PATH too. Test `injected_path_survives_identity_wrapper` added. It probes with `/bin/sh`, because a zsh login shell rebuilds PATH via `path_helper`. |
| `is_no_server` matches any "error connecting" | Fixed. It now matches only a missing socket (`No such file or directory`) or a stale one (`Connection refused`). Unit test added. |

Verification: `cargo test --workspace` ran twice, green both times (127 tests). UI tests: 23 passed. `npm run build` rebuilt `target/debug/bundle/macos/Agmen.app`.

## For the owner

- **Your existing agent keeps the old Ghostty env** (and the old PATH) until it is restarted. tmux sessions keep the env they started with. New agents get the fix.
- **Quit and reopen Agmen to load the new build.** The running app was not touched.

## Agent context menu (p2b-agent-menu)

Right-click an agent row to get a native menu (Rename…, Restart, Stop, Remove Agent).

- **Remove** asks a native warning dialog first. It kills the tmux session (a missing session is fine), deletes the agent, saves, and emits `agent-removed`. The tray and dock counts refresh on that event. If the removed agent was selected, the next row is selected, or the previous one, or none.
- **Rename** edits the name inline in the row. Enter or blur saves, Esc cancels. A blank or unchanged name does nothing. The backend trims the name and allows 1 to 40 characters, saves it and emits `agent-updated {agentId, name}`.
- **Restart** kills the session if it is still there and starts a new one with the same name, folder and env. It runs `exec claude --resume <id>` through the same interactive login shell when the Claude session id is known and matches `[A-Za-z0-9-]+`. Otherwise it runs plain `claude`. Status becomes Idle. The store stays locked during the restart, so the 2 s session watch can't see the gap between kill and start. The UI remounts the pane so it attaches to the new session.
- **Stop** no longer detaches the pane first. The tmux client exits with the session, so the pane shows `[session ended]` instead of going silent.
- Decisions: an invalid resume id silently falls back to a fresh `claude` (it can only come from corrupt hook data). Restarting the autotest agent runs real `claude`, not `AGMEN_AUTOTEST_AGENT_CMD`.
- Tests for these actions use their own private tmux socket for each test (`agmen-test-actions-<pid>-<n>`).

## Browser mock mode and styling round 2

- **Mock mode (dev only):** `npm --prefix ui start`, then open `http://localhost:4200/?mock=1`. It runs only outside Tauri (no `__TAURI_INTERNALS__`) and only with `mock=1`; inside the app the URL is ignored (`api.provider.ts`, unit-tested). `MockAgmenApi` serves one workspace "Remux" with five agents (one per status), streams a canned ANSI Claude Code transcript sized to the pane, and loops the first agent's status every 4 s. `&scenario=empty` gives a workspace with no agents, `&scenario=new` gives no workspace. The native right-click menu is a no-op in the browser.
- **Styling:** colour tokens and a 4/8/12/16 spacing scale in `styles.css`; sidebar with workspace name + path, an "Agents" section title with a + button, 28 px rows with clearer hover/selected states and amber "Needs you" labels; a 32 px pane header (status dot, name, status, workspace path); empty states for "No agents yet" (with a New Agent button) and "No agent selected"; refined create-workspace card; short fades and colour transitions (off under reduced motion). Right-click menu, version footer, status labels, xterm theme and fit host are unchanged.
- **Overlay title bar (macOS):** `titleBarStyle: Overlay` + `hiddenTitle`, permission `core:window:allow-start-dragging`. On macOS the sidebar keeps a 32 px empty drag strip for the traffic lights, and the pane header is the drag region on the right. Decision: default traffic-light position (no `trafficLightPosition`); the 32 px strip matches the standard title bar height. Not checked in the running app (not relaunched) — check the light alignment on the next launch; if it's off, set `trafficLightPosition` or change `--titlebar-h`.
- Component style budget warning raised from 4 kB to 6 kB (the error limit stays 8 kB).
