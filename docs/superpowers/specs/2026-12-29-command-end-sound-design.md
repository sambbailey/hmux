# A sound for commands that end

**Why:** the owner runs commands such as "Build and install" from ⌘K and wants to hear when one has completed, with a sound different from the agent alerts. Today a command's end only changes its tab's mark.

## What it does

- A saved command (⌘K, `.hmux/commands.json`, Zed tasks) that ends on its own raises an alert: a toast when hmux is in front, a macOS banner otherwise, and a notification center entry. A click opens its tab.
- Text: the command's name, then "Finished in 4m 12s" or "Failed (exit 1) after 3s".
- It plays "Blip up" (picked by the owner from five samples). Success and failure share it; a failure has a red mark.
- No alert for a command the owner stopped (exit 130 or 143, or its tab closed), or whose tab is on screen.
- Show banners, Play sound and the once-per-burst rule apply as for agents.

**Not included:** commands typed by hand in a terminal tab (hmux does not see them end); a setting to pick this sound; iPhone alerts; commands that ended while hmux's backend was not running.

## Approaches

1. **Raise it in the runtime, where a command's end is recorded (chosen).** `note_run_ends` already has the exit code and duration, and the alert path already handles banners, toasts and bursts.
2. Play it from the UI on `agent-status` with `runEnd`: less code, but no banner and it bypasses the burst rule.
3. A sound in `install-prod.sh`: covers one command only.

## How

- `note_run_ends` returns the commands that just ended; `tmux_recovery::tick` alerts for them. The boot call does not.
- Toasts and banners carry which sound to play (agent or command), and so does the server's message to the app (`LinkEvent::Sound` and the remote banner). A missing value means the agent sound, so older peers keep working.
- The command sound is always the bundled file, also when the agent sound is set to macOS.
- New file `src-tauri/sounds/hmux-command.wav`, listed in `tauri.conf.json` resources. 44.1 kHz mono 16-bit, 0.35 s, same peak as Pop: a sine gliding 440 to 704 Hz over 90 ms, 90 ms decay, with a faint octave above. Sample: `/tmp/hmux-sounds/5-blip-up.wav`.
- Settings › Notifications: only the two notes change, to mention commands.
