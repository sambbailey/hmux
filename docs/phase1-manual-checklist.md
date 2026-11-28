# Phase 1 — Manual Checklist

`scripts/e2e-phase1.sh` covers everything that can be checked from a shell
(hook pipeline, status transitions, quit-leaves-agents-running, hook relaunch,
reattach, real Claude SessionStart). The steps below need a person at the Mac.

Build first: `npm run build` → `target/debug/bundle/macos/Agmen.app`.
To keep your real data separate while testing, launch with a throwaway data dir:

```sh
open target/debug/bundle/macos/Agmen.app --env AGMEN_DATA_DIR=/tmp/agmen-manual
```

(Without `AGMEN_CLAUDE_SETTINGS`, the app installs its hooks into your real
`~/.claude/settings.json`. It backs the file up first as
`settings.json.agmen-bak-<ms>` and keeps your existing hooks. The hook does
nothing in Claude sessions that Agmen did not start.)

## 1. Notification permission

- [ ] On first launch macOS asks whether Agmen may send notifications. Click **Allow**.
- [ ] If you missed the prompt or chose Don't Allow: System Settings → Notifications → Agmen → turn on *Allow notifications* and choose the *Banners* (or *Alerts*) style.
- [ ] `events.log` in the data dir shows `authorization granted=true` on the next launch.

## 2. Banner while in another app

- [ ] Create a workspace (any folder you trust) and click **New agent**. In the pane, run `claude` and give it a task that needs a permission (for example "run `ls` with Bash"), or one that finishes quickly.
- [ ] Switch to another app (Finder, browser) before Claude asks or finishes.
- [ ] A banner appears: title `<workspace> · <agent>`, body `Needs permission: Bash` or `Finished — <first line of reply>`.

## 3. Click the banner to focus

- [ ] Click the banner. Agmen comes to the front, even if its window was closed or hidden, with that agent selected and its pane showing.
- [ ] The agent's status dot updates (orange for needs_you, or green for done changing to idle once viewed).

## 4. No banner while you are watching

- [ ] With Agmen frontmost and the agent's pane focused, trigger another permission request or finish. **No** banner appears. `events.log` shows `banner suppressed <agentId> (pane focused)`.
- [ ] With the same pane selected but another app frontmost, a banner **does** appear.

## 5. Typing in the pane

- [ ] Type into the pane, including fast typing, arrow keys, Ctrl-C and pasting a long line. Characters echo without noticeable lag. Claude's TUI renders correctly (colours, box drawing, cursor).
- [ ] Resize the window. The pane reflows to the new size.

## 6. Quit and reopen

- [ ] With an agent running, quit with ⌘Q (or tray → **Quit Agmen**). The app quits.
- [ ] `tmux -L agmen ls` still lists the agent's session.
- [ ] Reopen Agmen. The same agent is listed and its pane re-attaches, showing the current screen of the still-running session.

## 7. Closing the window does not quit

- [ ] Close the main window (red button). The app keeps running in the tray/menu bar.
- [ ] Tray → **Open Agmen**, or clicking the Dock icon, brings the window back.

## 8. Relaunch from a hook

- [ ] Quit Agmen while a Claude agent is mid-task. When that agent next needs permission or finishes, Agmen relaunches in the background and posts the banner (the hook spooled the event while the app was down).
