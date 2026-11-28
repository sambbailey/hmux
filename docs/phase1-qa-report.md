# Phase 1 QA Report

## 1. Phase 1 status

Checked against "Phase 1 done when" in `docs/superpowers/plans/2026-11-28-agmen-phase1-prove-it-works.md`.

| Criterion | Status | Evidence |
|---|---|---|
| `npm test` green | Met | Re-run for this report. `cargo test --workspace` passes (20 app, 70 core, 8 pipeline_it, 16 tmux_it, 0 failures). `npm --prefix ui test -- --watch=false` passes (17/17). |
| `scripts/e2e-phase1.sh` exits 0, including the real-Claude smoke step | Partly met | The fixer's full run passed ("E2E PASSED with 1 warning"; the warning is notification authorization `granted=false`, see section 4). Re-verification then found the script flaky: step 6 ("app not relaunched within 10 s") failed on 3 of 6 reruns. I did not re-run the script for this report. See bug 13. |
| QA finds no open bug that blocks the Phase 1 goal | Met | The one blocker is fixed. The one open bug is a major test-script and relaunch race, not a core-flow failure. It is listed in section 2. |
| Manual checklist written for the notification-permission step | Met | `docs/phase1-manual-checklist.md` |

`git log` shows 14 fix commits (d615b88..bd90b77) after the Phase 1 build (d804b53), plus 7a661fe, which the fixer added for a regression its own focus fix caused.

## 2. Bugs found by QA

16 reports, deduped to 13 issues. Twelve are fixed, each with a test that failed before the fix. One is still open.

| # | Severity | Bug | Outcome |
|---|---|---|---|
| 1 | Blocker | Finder-launched app cannot find `claude`. `login_path()` and `agent_command()` ran a non-interactive login shell, so PATH entries set only in `~/.zshrc` (such as `~/.local/bin`) were missing. Every agent exited with 127. | Fixed (d615b88, 3c35487). Both now use `$SHELL -l -i`. |
| 2 | Major | Agent whose process exits is never marked Stopped. `remain-on-exit` keeps the dead tmux session listed, so reconcile never corrected it. | Fixed (99943a4). New `Tmux::live_sessions()` ignores dead panes. |
| 3 | Major | Externally killed tmux session leaves status stale (for example `needs_you`), so the tray/dock count never drops. The sidebar also stays stale. | Fixed (99943a4). Reconcile runs every 2 s and on pane exit, then recomputes the tray/dock count. |
| 4 | Major | `login_path()` hangs past its 3 s timeout when a shell profile leaves a background process holding stdout (20 s in the repro). | Fixed (d615b88). The read is bounded by the timeout. |
| 5 | Major | Hook drops any event whose stdin payload exceeds 1 MiB, including `PermissionRequest` and `Stop`. No alert is raised. Reported twice. | Fixed (1191ab5). The cap is 64 MiB, with a lenient-scan fallback for truncated JSON. `last_assistant_message` is trimmed to 4096 chars. |
| 6 | Major | Terminal never takes keyboard focus after a banner click or agent switch. Backend focus state goes stale, so banners are wrongly suppressed or fired. | Fixed (e5463d1). A side effect appeared: a pane in the hidden window marked Done as viewed. Fixed in 7a661fe. |
| 7 | Minor | Hook events for a Stopped agent produce ghost transitions and banners. | Fixed (1f1f381). |
| 8 | Minor | Spool append racing a drain lost up to about 3% of events. | Fixed (cfcf52b), using `flock` and an inode-change retry. |
| 9 | Minor | IPC server handled connections one at a time, so a stalled client delayed real events by about 1 s each. | Fixed (2674183). Each connection gets a 25 ms inline read, then its own thread with a 2 s deadline. |
| 10 | Minor | Agent spawns silently in `$HOME` when the workspace directory no longer exists. | Fixed (678b87f). Spawning now fails. |
| 11 | Minor | Installer removes foreign hook commands that share an entry with an Agmen command, or that merely contain "agmen-hook". | Fixed (4bb7bc5). It matches only the exact command Agmen writes. |
| 12 | Minor | Settings backup overwritten when two installs land in the same millisecond. Pane and create-form API errors were also unhandled rejections with a blank pane. | Fixed (1a3b321 for the backup, e5463d1 and 3324159 for the errors). |
| 13 | Major | `scripts/e2e-phase1.sh` is flaky. The first launch after a build failed once (the fixer added a 45 s wait and one retry in bd90b77). Step 6 relaunch now fails about half the time: `open` issued right after the old process exits is silently dropped, probably because LaunchServices still sees the quitting instance. Adding `sleep 2` after step 5 passed 6 of 6. | **Open.** The same race may affect the product's hook relaunch (`open -g -b com.agmen.app`). |

Notes on the fixes:
- The agent now starts in an interactive shell, so anything `~/.zshrc` prints appears in the agent pane. A `.zshrc` slower than 3 s makes `login_path()` fall back to the fallback PATH.
- The installer no longer recognises a hand-written bare `/x/agmen-hook Stop`. It treats that as foreign and leaves it in place.
- IPC ordering is guaranteed only for clients that finish within the 25 ms inline window, which covers normal hooks.
- The fixer worked alone in one session, with no parallel agents.

## 3. Suggestions for the owner

Suggestions the fixes already cover are left out, and so are duplicates. Numbering is for accept/reject replies.

Reliability
1. Fix bug 13 before calling Phase 1 closed. Retry `open` in the e2e script and in `agmen-hook`'s relaunch until a new instance appears, or wait until the old instance is deregistered. Why: a dropped relaunch leaves the event spooled until the next launch. Effort: small.
2. Re-drain the spool periodically or on each received hook message, and re-run reconcile after the startup drain. Why: a hook whose connect fails just before bind, but whose append lands after the startup drain, sits in `spool.jsonl` until the next launch. Effort: small.
3. Document that only attention events (`Stop`, `PermissionRequest`, ...) relaunch the app, and cap the spool size. Why: `PostToolUse` is spooled without relaunching, so the spool can grow without bound. Effort: small.
4. Cap IPC line length. Why: a client can send an unbounded line with no newline and the server allocates all of it. Effort: small.
5. Let the hook stop reading stdin once a complete JSON value has arrived, instead of waiting for EOF. Why: if the writer keeps the pipe open past 500 ms, a fully received event is dropped. Claude closes stdin, so this is unlikely. Effort: small.

Correctness and safety
6. Use the exact-match `=` prefix in `attach_argv` (`-t =name`). Why: `has_session` and `kill_session` already use it, but attach does not, so a prefix match could attach to the wrong session. Effort: small.
7. Make reconcile consider only sessions with the `agm-` prefix. Why: a foreign session on the `-L agmen` socket is counted and logged as live. This is cosmetic. Effort: small.
8. Create the data directory as 0700 and bind the socket inside it. Why: `bind()` chmods the socket to 0600 afterwards, which leaves a short window with umask-derived permissions. Effort: small.
9. In `HookServer::bind`, remove only stale sockets, not regular files. Give a clear error, or fall back to a short `/tmp` path, when the socket path exceeds the SUN_LEN limit (about 100 characters). Why: a deep `AGMEN_DATA_DIR` breaks the app today. Effort: small.
10. Installer hardening. Strip a BOM instead of rejecting the file. Preserve big integers and floats (serde_json `arbitrary_precision` and `preserve_order`). Surface the `hooks: null` and `event: null` errors in the UI. Prune old `.agmen-bak-*` files. Why: unusual settings files are re-serialised lossily, and every changed install leaves another backup. Effort: medium.
11. Show a clear "claude not found" error, probing for it before creating the session. Why: bug 1 showed a missing binary currently gives a silently dead pane. Effort: small.
12. Name the install command (`brew install tmux`) in the missing-tmux startup dialog and log it. Why: the dialog is the only feedback, because the window is created hidden. This path was not exercised in QA. Effort: small.

UI
13. Clear `channel.onmessage` and ignore late data after the pane is destroyed. Why: late chunks call `term.write` on a disposed terminal, and each attach leaves a small leak. Effort: small.
14. Handle WebGL context loss (`webgl.onContextLoss(() => webgl.dispose())`). Why: a GPU reset or sleep can leave a blank terminal. Effort: small.
15. Await the `pane-exited` listener registration before calling `attachPane`. Why: if the session is already gone, the event can fire before the listener exists and the pane never shows "[session ended]". Effort: small.
16. Release the `ptys` mutex before blocking `write_pane` and `resize_pane` (hold an `Arc<PtySession>`). Why: one stalled PTY write blocks every other pane command. Effort: medium.
17. Add UI for `stop_agent` and for re-attaching or restarting an ended agent. Why: `stop_agent` exists but nothing calls it, and an ended pane has no retry. Effort: medium.
18. Buffer a pending `focus-agent` event, or query the backend focused agent after `getState`. Why: a banner click on a cold start can fire before the Angular listeners exist, so the click is lost. Effort: medium.

Tooling
19. Log the current tray count in `refresh_counts`. Why: the tray title cannot be checked from the CLI, and a log line makes e2e assertions possible. Effort: small.

## 4. Needs the owner by hand

Full steps are in `docs/phase1-manual-checklist.md`. Build first with `npm run build`, then launch `target/debug/bundle/macos/Agmen.app` with a throwaway `AGMEN_DATA_DIR` so your real data stays separate.

1. **Click Allow on the macOS notification prompt** at first launch. The e2e run reported `granted=false` because no one could click it. Without it no banners appear. If you missed it, go to System Settings > Notifications > Agmen, turn on Allow notifications, and choose Banners or Alerts. The next launch should log `authorization granted=true` in `events.log`.
2. A banner appears while another app is frontmost (needs a real Claude permission request or a finished task).
3. Clicking the banner brings Agmen forward, even if the window was closed, with that agent selected.
4. No banner appears while the pane is focused and Agmen is frontmost. One does appear if another app is frontmost.
5. Typing, arrow keys, Ctrl-C, long paste and window resize all feel right in Claude's TUI. This is also the first check of the new keyboard-focus fix.
6. Quit with Cmd-Q, confirm `tmux -L agmen ls` still lists the session, then reopen and check the pane re-attaches.
7. Closing the window leaves the app in the tray. Tray "Open Agmen" or the Dock icon restores it.
8. Quit mid-task, then check that the next permission request or finish relaunches Agmen and posts the banner. Bug 13 may affect this step.

Heads-up: without `AGMEN_CLAUDE_SETTINGS`, the app installs hooks into your real `~/.claude/settings.json`. It backs the file up first.
