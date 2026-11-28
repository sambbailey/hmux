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

## Phase 2b

Phase 2b adds the app icon and tray glyph (`design/icon/`), the native agent menu, browser mock mode and styling round 2 (see the sections above). This section covers the design and code review that followed and what was done about it.

### Review outcome (all majors fixed, all minors addressed)

**Visual and contrast**
- "Needs you" in the pane header is amber again. The `.status.attn, .pane-status.attn` rule now comes after both base rules, and the header version is 500 weight.
- `--text-3` is now `#8b8f97` (AA on the sidebar and the pane). `--st-idle` keeps `#6f737b`. A status label on a selected row uses `--text-2`.
- Primary buttons use `--accent-fill: #2f6fde` (white text 4.72:1). `#4c8dff` stays for the focus ring, the running dot and icons.
- Text fields: `--field-border: #5c5f66` on a `#1a1a1c` field.
- The sidebar edge uses the macOS dark split-view style (a dark line plus an inner highlight). `--hairline` is now 0.09.
- The status dot no longer animates its colour, so it changes together with its label.
- The pane header no longer shows the workspace path, because the sidebar already shows it. At 480 px the name is kept and the status doesn't shrink.
- The + button is aligned to the status column (`.section` padding-right 10px). Pane body padding is now 8/12/8/16.
- "No agents yet" appears only in the main empty state, not in the sidebar too.
- The create-workspace card shows the app icon (`ui/public/icon.png`) and uses `text-wrap: pretty` on the lede.
- The version footer is gone. **About Agmen** in the native app menu now shows the version, with the git sha as the build number (`app_menu` in `lib.rs`).
- Terminal: the ANSI red, green, yellow and blue use the app's status colours. Foreground is `#d4d5d9`. brightBlack is `#868a92` (4.5:1; the reviewer's `#7d8189` measured only 4.27:1). Font stack is `ui-monospace, "SF Mono", Menlo, monospace`, and the pane re-fits after `document.fonts.ready`. `[session ended]` and the attach error use `--text-2` and `--danger`.
- Tray glyph: the mask knockout is removed, so the legs and chevron are now a solid overlap. Re-rendered at 18 and 36 px. resvg wasn't available and `npx` was blocked, so both were rendered with headless Chrome on a transparent background; the README describes how.

**Code**
- Capabilities: `core:default` and `core:menu:default` are replaced with explicit permissions: event listen/unlisten, start-dragging, internal-toggle-maximize (double-click on the title bar), menu new/popup, resources close, and dialog ask. tauri-build rejects unknown names, which I checked.
- The right-click menu now closes its Menu and item resources after each popup, using try/finally.
- Restart no longer patches the status to idle locally. Backend events are the only source of status. Test added.
- `attach_pane` returns an attach generation and `detach_pane(agentId, gen)` ignores a stale one, so the old pane's late detach during a restart remount can't close the new attach. A pane destroyed before its attach finished now detaches when the attach lands (before this fix, that attach leaked). Rust and UI regression tests added.
- A pane whose tmux client exits on its own (stop, or a session killed outside Agmen) removes its own `PaneEntry`, but only if it is still the current generation.
- stop and remove now read the session name under a short lock and run tmux without holding the store lock. Restart still holds the lock. tmux client commands now have a 10 s timeout (`Tmux::run` and `new_session`), so a hung tmux can't freeze the hook thread forever.
- Restart picks the command by agent kind (`restart_command`): Shell agents get `$SHELL -l`.
- Decision: if a restart kills the old session and the new one then fails to start, the agent is marked Stopped and the change is emitted before the error is returned. Before, it kept its old status until the 2 s reconcile. If the kill itself fails, nothing changes.
- New tests cover: an attached pane on remove, restart and stop (entry dropped, and no pane-exited after a deliberate detach); a stale detach; a replaced attach exiting; kill failure on remove and stop, using a stand-in tmux via `Tmux::with_bin`; new-session failure during restart; a repeated stop (it emits again, as documented); restart passing the agent kind; the tmux timeout; remove with confirm=false making no api call; and rename Enter then blur calling the api only once.
- Not unit-tested: CSS specificity and colours. jsdom doesn't resolve the cascade or `var()`, so these were checked in screenshots instead.
- Commits: one per area. The backend pane, lock and restart fixes share one commit because they change the same functions and the same test module.

### Screenshots (mock mode, headless Chrome)
- `/private/tmp/claude-501/-Users-sambailey-Development/c564adac-6e93-4677-9e62-69d0668d4c74/scratchpad/agmen-shots/p2b-main.png`: 1280x800. The header "Needs you" is amber, and the terminal uses the new palette.
- `/private/tmp/claude-501/-Users-sambailey-Development/c564adac-6e93-4677-9e62-69d0668d4c74/scratchpad/agmen-shots/p2b-narrow.png`: 480 px wide. The name is kept, with no path.
- `/private/tmp/claude-501/-Users-sambailey-Development/c564adac-6e93-4677-9e62-69d0668d4c74/scratchpad/agmen-shots/p2b-empty.png`: the empty workspace. "No agents yet" appears once, and the button uses the new fill.
- `/private/tmp/claude-501/-Users-sambailey-Development/c564adac-6e93-4677-9e62-69d0668d4c74/scratchpad/agmen-shots/p2b-new.png`: the first-run card with the icon and the visible field borders.
- `/private/tmp/claude-501/-Users-sambailey-Development/c564adac-6e93-4677-9e62-69d0668d4c74/scratchpad/agmen-shots/p2b-main2x.png`: 2x.

### Verification
`cargo test --workspace` and `npm --prefix ui test -- --watch=false` (57 tests) are green, and `npm run build` rebuilt the bundle. The app was relaunched at 16:58. `events.log` shows `startup complete` followed by `attach afbdc0a gen 1`, so the new generation-scoped attach is live.

### For the owner
- **Your agent `afbdc0a` was not running when the new build started** (`reconciled 0 live session(s)` at 16:58, then `pane exited`). Agmen had already exited at 16:48 ("tmux sessions left running"). One hook was spooled after that, so the session ended later, at some point before the relaunch. No agmen tmux server is running now. Tests in this phase used only private `agmen-test-*` sockets or stand-in tmux scripts. The agent now shows as Stopped.
- **Right-click it, then choose Restart.** That resumes its Claude session (`claude --resume`) and picks up the new terminal colours. The palette itself is applied by the new UI build. Restarting makes Claude Code redraw its whole screen with the new colours.
