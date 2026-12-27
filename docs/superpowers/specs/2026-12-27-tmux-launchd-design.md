# Start tmux from launchd (B-13): design

Status: not approved. Running local agents through `hmux-daemon` as a LaunchAgent is being considered instead; it passed a first test the same day (see the B-13 investigation). Approach picked by the owner 2026-12-27; the login item variant was tested with their go-ahead. Revised the same day after an independent review.

## Intent

hmux should run agents 24/7. On a Mac, Force Quit on hmux in the Dock ends every agent, because macOS counts the tmux server and everything in it as part of the app. Agents should survive it, as they survive a normal quit.

How much this buys: no death so far is known to come from Force Quit on hmux; the one with a proven cause came through Chrome. But hmux dies with the agents here, so nothing recovers them until someone reopens it.

## Goals

- Force Quit on hmux leaves the tmux server and all agents running, also in the hmux session that started the server.
- If launchd can't start the server, hmux starts it the way it does today.

## Non-goals

- Force Quit on another app that macOS has linked to the agents (Chrome, 2026-12-27). The link was not reproduced. Recovery covers it, at the cost of the turn in flight.
- Linux, and `hmux-daemon` on a Mac: no Dock app owns their tmux.
- Moving a running server. The change applies the next time the server starts.

## Anti-goals

- hmux ending a running server, for example by reloading the job to update its file.
- A second server beside a living one.
- Losing the protection without the owner knowing.
- Secrets from the app's environment written to the job file.
- Tests or QA scripts leaving login items behind.
- An empty tmux started at every login.

## Approaches

| | Approach | Trade-off |
|---|---|---|
| **A (picked)** | A LaunchAgent in `~/Library/LaunchAgents` starts tmux | Small. Shows as a background item. Folder prompts come from tmux instead of hmux. |
| B | Each agent in its own launchd job | Should also contain the Chrome case. Needs a new layer between tmux and terminal agents. |
| C | No change; 24/7 work on a Linux server | Agents on the Mac stay exposed. |
| D | A hidden helper app inside hmux starts tmux | No login item, steadier folder permissions. **Ruled out by test:** the Dock also quits hidden apps that the app opened. |

One tmux server per project does not help: Force Quit signals every process in the group, not only tmux.

iTerm2's way (source read 2026-12-27, `92f5f02`) does not help either: its server is a child process in its own session (`setsid`) that ignores `SIGHUP`. tmux already detaches like that, and the Dock still ended it in our tests.

## What the tests showed (2026-12-27, throwaway app, Dock Force Quit)

| Server started by | App reopened since | Same app session |
|---|---|---|
| the app, as today | dies | dies |
| a job loaded from a temporary folder | survives | dies: the Dock unloads "one-shot jobs" the app loaded |
| a job in `~/Library/LaunchAgents` | not tested | **survives** ("agent managed by BTM") |
| a hidden helper app the app opened | not tested | dies ("killing subordinate non-foreground non-visible application") |

Claude was still signed in under the launchd server. macOS asked for folder access on behalf of `tmux`.

## Design

- **Job file:** one per tmux socket, so prod, dev and QA builds stay apart. It runs `tmux -D -L <socket> -f <conf>` (`-D` stays in the foreground) as an interactive process.
- **Environment in the file:** only the identity variables, `PATH`, `SHELL`, and `TMUX_TMPDIR` if set. `SSH_AUTH_SOCK` is left to launchd.
- **No start at login, no keep-alive:** hmux starts the job when it needs a server. Restarts stay with the recovery code and its brake.
- **Starting:** one function makes sure a server runs, before any caller takes the store lock, and one start at a time. It writes the file if missing, loads the job ("already loaded" is success), starts it and waits until tmux answers.
- **Is a server alive?** `is_no_server` also matches a living server whose socket file is gone. So hmux never unloads the job and never falls back while the job has a pid or the recorded server process lives. It sends `SIGUSR1` as recovery does today.
- **Only this path starts servers:** every other tmux client, including attach, gets `-N` (never start a server). Without it, opening a tab just after a death could start one inside hmux's group.
- **Updating the file:** its contents should not change between versions. If they must, only when no server lives by the rule above.
- **Fallback:** if launchd can't start the server and none lives, hmux starts tmux as today, writes the reason to `events.log` and shows one banner that agents are not protected from Force Quit. Every server start logs which way it started.
- **Off switch:** `tmuxLaunchAgent` in `settings.json`, on by default, not in the Settings window (like `keepAwake`). It applies at the next server start.
- **Scope in code:** opt-in on `Tmux`, switched on by the macOS desktop app only. Tests and the daemon keep today's path.

### First step: who macOS asks for

Homebrew's tmux is ad hoc signed, so folder access given to it may be asked again after an upgrade, and an unanswered prompt could stall an agent overnight. Before the rest is built, try the job running a small command in the signed `hmux-hook`, which starts `tmux -D` and stays its parent. If macOS then names hmux's binary and the server still survives a Dock Force Quit, use that. Otherwise the job runs tmux directly.

## What the owner will notice

- A background item in System Settings, General, Login Items, and probably a notice when it is added.
- New prompts for folders such as Documents and Downloads, shown as "tmux" unless the first step finds better. Access given to hmux probably does not carry over.
- Agents already running stay exposed until the tmux server next starts.
- Switching the background item off may stop the running agents. `tmuxLaunchAgent` is the safe way.

## Calls I made (owner to check)

- A hidden setting to turn it off, and a banner when the fallback is used.
- No start at login.

## Left to the builder

- Label and file name, and whether `AssociatedBundleIdentifiers` makes the item show as hmux.
- How long to wait for the server before falling back. It must not hold the store lock for long.

## Tests

- Job file contents, including paths with spaces and `&`, and no variable outside the list.
- With a fake `launchctl`: a living server is never unloaded, restarted or doubled, also when its socket file is gone; two starts at once give one server; "already loaded" works; each failing step falls back, is logged and shows one banner.
- Every client except the fallback carries `-N`.
- By hand in the QA build, with a Dock Force Quit: in the session that started the server, and after reopening hmux. The earlier test had a job that started on load; this covers starting on demand.
- By hand: normal quit, logout and login, app update, a restart within 10 seconds of a death (launchd may delay it), and the background item switched off while an agent runs.
- QA job files are removed afterwards.
