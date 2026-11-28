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
