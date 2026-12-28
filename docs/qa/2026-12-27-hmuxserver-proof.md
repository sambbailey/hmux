# hmuxserver: the hands-on checks

Six checks, done by the owner with the lead. Run all commands from the
`feat/hmuxserver` worktree (`.worktrees/hmuxserver`).

## What this uses

- Only hmux QA (`com.hmux.app.qa`).
- The QA data folder: `~/Library/Application Support/hmux-qa`.
- The QA tmux server (socket `hmux-qa`) and port 47602.
- A copy of the app at `~/Applications/hmux QA.app`.

Your normal hmux (prod) and hmux Dev are not touched. One exception: check 4
logs you out, which ends everything, prod's agents included. Do it when that is
fine.

## Before you start

1. Quit hmux QA if it is open. Leave your normal hmux as it is.
2. Do not run `scripts/build-qa.sh --open` or `scripts/e2e-qa.sh` during the checks.
3. Build and install:

   ```bash
   HMUX_QA_BUILD=one scripts/build-qa.sh
   scripts/qa-server.sh install
   scripts/qa-server.sh status
   ```

4. `status` should say the server is not installed. It may list QA agents left
   from earlier QA runs. "Start clean" below ends them.

For every check, run `scripts/qa-server.sh status` before and after, and keep
both outputs. `sw_vers -productVersion` gives the macOS version and
`git rev-parse --short HEAD` the commit.

In every `status`, check the `binary:` path: it must be in
`~/Applications/hmux QA.app`. There are two copies of hmux QA (that one and the
one in `target/`), and macOS may open either. If `status` says **WRONG COPY**,
that run does not count.

## Start clean

Do this where a check says so. It stops an agent left by an earlier run from
passing the check. **It ends every hmux QA tab, and whatever runs in it.** Your
normal hmux and hmux Dev are not touched.

1. Quit hmux QA.
2. `scripts/qa-server.sh remove`
3. `scripts/qa-server.sh close-tabs`. It ends every hmux QA tab and the QA tmux
   server.
4. `scripts/qa-server.sh status`. Under `tmux` it must say `no server`.

In later `status` outputs, tmux must be **LATER than the server**, except after
a server restart or an update (check 3, extra checks e and g).

In hmux QA, **+** in the title bar makes a new tab: **Terminal** is a shell
agent, **Claude** is a Claude agent.

## The plist method

`plist` is now for test runs only (`HMUX_DATA_DIR`), and
`scripts/qa-server.sh open plist` refuses. The checks below that used it were
run before that and can't be repeated. Their results stay as recorded.

## Check 1: Force Quit

It was done twice: with `smapp`, then with `plist` (now for test runs only, so
that run can't be repeated). **Start clean** first.

1. `scripts/qa-server.sh open smapp`
2. Wait for the window to show your workspaces. Add a Terminal tab.
3. `scripts/qa-server.sh status`. Note the server pid, tmux pid and pane pid.
4. Open System Settings > General > Login Items & Extensions. Write down the
   name shown for hmux QA under "Allow in the Background".
5. In the Dock, Option-right-click **hmux QA** (not hmux) and pick **Force Quit**.
6. `scripts/qa-server.sh status`.
7. `scripts/qa-server.sh open smapp` again. The Terminal tab should still work.
8. The repeat of steps 1 to 7 with `plist` can't be done again (test runs only).

Passes when: tmux is later than the server, and the server, tmux and the agent
keep the same pids across the Force Quit.

## Check 2: a Claude agent under the server

Use the method that passed check 1 (`smapp` if both did). Use it for all later
checks. `<method>` below means that word.

1. **Start clean**.
2. `mkdir -p ~/Documents/hmux-qa-proof && echo hello > ~/Documents/hmux-qa-proof/in.txt`
3. `scripts/qa-server.sh open <method>`
4. Add workspace `~/Documents/hmux-qa-proof` (workspace menu > Add workspace…).
5. New **Claude** tab. Ask: `Read in.txt and write its text in capitals to out.txt.`
6. Allow what it asks. Write down every macOS prompt and the app name it shows.

Passes when: the turn finishes without signing in again.

## Check 3: update in place

1. Build the second version first, so the turn does not end while it builds:

   ```bash
   HMUX_QA_BUILD=two scripts/build-qa.sh
   ```

2. Keep the Claude tab from check 2. Ask: `Run "sleep 240" with a 10 minute timeout, then write done to three.txt.`
   Allow the command.
3. While the sleep runs:

   ```bash
   scripts/qa-server.sh status
   scripts/qa-server.sh install --in-place
   scripts/qa-server.sh status
   scripts/qa-server.sh restart
   scripts/qa-server.sh status
   ```

4. Wait for the turn to end.

Passes when all of these hold:

- `sleep` is listed under the agent in the `status` just before the restart and
  in the one just after it.
- The agent's and tmux's pids are the same throughout, and the turn finishes.
- `build:` says `one` before the restart and `two` after it, with a new server pid.
- The `binary:` lines say "OLDER file" after the install and "the file on disk"
  after the restart.

After the restart tmux is **EARLIER than the server**. That is right here.

## Check 4: log out and in

1. Leave the Claude tab open. Quit hmux QA (menu bar icon > Quit hmux QA).
2. `scripts/qa-server.sh status`.
3. Apple menu > Log Out. Untick "Reopen windows when logging back in".
4. Log in. Do **not** open hmux QA. Wait a minute.
5. `scripts/qa-server.sh status`.

Passes when: the server runs without hmux QA ("app: not running") and the agent
is back. Then `scripts/qa-server.sh open <method>` and look at the tab.

## Check 5: does it feel the same

1. Open hmux QA beside your normal hmux, each with a Terminal tab.
2. In both: type, paste 200 lines (`seq 200 | pbcopy`, then ⌘V), and scroll.

Passes when: you say it feels the same.

## Check 6: banner from a hidden window

1. Allow notifications for hmux QA if asked (System Settings > Notifications).
2. In the Claude tab, make sure it asks before running commands. Ask:
   `Run "sleep 300" with a 10 minute timeout, then the same sleep again, then "touch six.txt".`
   Allow the sleeps. Do not allow "always" for `touch`.
3. After you allow the second sleep or see it start, close the window (red
   button). The app hides.
4. Wait at least 10 minutes. If it asks before then, allow it and ask again
   with one more sleep.
5. When the banner comes, note the time. Compare:

   ```bash
   D=~/Library/Application\ Support/hmux-qa
   grep "→ needs_you" "$D/events.log" | tail -5
   grep -E "banner posted|badge" "$D/app.log" | tail -10
   ```

Passes when: the banner and the Dock badge show within 5 s of the ask.

## Extra checks

Note the answer for each.

| # | Check | How | Expected |
|---|---|---|---|
| a | Starting twice keeps the server | Can't be repeated (`plist` is for test runs only). Was: `remove`; with `plist`: open, `status`, quit hmux QA, open again, `status` | Same server pid |
| b | Switching plist to smapp | Can't be repeated (`plist` is for test runs only). Was: `remove`; open with `plist`, quit, `scripts/qa-server.sh open smapp`, `status` | The window shows your workspaces; no plist in `status` |
| c | Banners once | During check 6 | One banner per ask, not two |
| d | A normal start is refused beside the server | With the server installed, quit hmux QA, then `scripts/qa-server.sh open off` | A dialog says "another hmux is using …" or "another hmux is running". OK closes the app. Then open with your method again |
| e | "Could not load workspaces" goes away | Quit hmux QA, `scripts/qa-server.sh restart` and open it at once. If the message never shows, note that | Once the server is up, the workspaces show and the message is gone |
| f | Switched off in Login Items | With `smapp`: switch hmux QA off in Login Items, quit hmux QA, open it | Write down the exact error. It should say where to switch it on. Then switch it on |
| g | Server killed | `scripts/qa-server.sh kill-server`, wait 10 s, `status` | New server pid, same agent pids, the window reconnects |

(f) with `plist` can't be run: it is for test runs only.

## Known gaps while hmux QA is a client

These are planned for stage 2. They are not failures.

- The `hmux qa` driver does not work.
- No `hmux` command link is set up, so agents in a fresh data folder have no
  `hmux` on their path.
- No start error screen. A server that can never be reached is retried every
  2 s; after the first load nothing on screen says so.
- `HMUX_QA_SERVER=off` leaves the server installed. Use `remove`.

## Results

| Check | Date and time | macOS | Commit | `status` before | `status` after | Result |
|---|---|---|---|---|---|---|
| 1 smapp | 2026-12-27 22:55-22:57Z | 27.0 | 526ca5f | server 23186, tmux 23217, 6 agents | same pids, app gone | PASS. Tab worked after reopening |
| 1 plist | 2026-12-27 22:57-22:59Z | 27.0 | 526ca5f | server 25831, tmux 25870, 6 agents | same pids, app gone | PASS. Force Quit seen in the system log |
| 2 | 2026-12-27 23:02Z | 27.0 | 526ca5f | server 29679, tmux 29733 | same | PASS (smapp). No sign-in |
| 3 | 2026-12-27 23:03-23:07Z | 27.0 | 526ca5f | server 29679, build one, `sleep` running | server 33335, build two, same tmux, agent and `sleep` | PASS (smapp). Server away for about 1 s, turn finished |
| 4 | | | | | | Not run yet |
| 5 | 2026-12-27 23:09Z | 27.0 | 526ca5f | | | PASS. The finished dot stayed green, fixed in 7f68ee5 |
| 6 | 2026-12-27 23:10Z | 27.0 | 526ca5f | | | PARTIAL. Banners arrive after about 10 s. Not tested: 10 minutes hidden, a permission ask, the Dock badge |
| 6 again | 2026-12-28 12:25-12:34Z | 27.0 | 706533f | | | PASS (smapp). Window closed for 9 min 34 s, then the agent asked a question: banner posted 24 ms and badge 1 shown 53 ms after `needs_you`; the owner saw it work. Not tried: a permission ask (the same `needs_you` path), a longer time hidden |
| a | 2026-12-27 23:13Z | 27.0 | 526ca5f | server 39649 | server 39649 | PASS |
| b | 2026-12-27 23:13Z | 27.0 | 526ca5f | server 39649 | no server | FAIL. macOS said Enabled with no job in launchd. Fixed in 0671db2 |
| b again | 2026-12-27 23:17Z | 27.0 | 0671db2 | server 45238 | server 45439, same agents | PASS, also smapp to plist, and `remove` after either |
| c | | | | | | Log only: one `banner posted` per finished turn |
| d | 2026-12-27 23:13Z | 27.0 | 526ca5f | server 40576 | server 40576 | PASS. "another hmux is using ...", OK closes the app |
| e | 2026-12-27 23:12Z | 27.0 | 526ca5f | | server up at once | The message was not seen, so not shown to clear |
| f | 2026-12-27 23:18Z | 27.0 | 0671db2 | server off, 3 agents still running | server 47072, same agents | PASS (smapp). "Could not load workspaces: hmux QA is switched off in System Settings > Login Items", on the first-run screen. Switched on again, the server came up by itself. Not noted: whether the open window recovered. Not run with plist |
| g | 2026-12-27 23:12Z | 27.0 | 526ca5f | server 33335 | server 39245, same agents | PASS. Back in 0.5 s |
| focus | 2026-12-28 10:40Z | 27.0 | 7f68ee5 | server 7780, build focus | server 8268, same tmux and agents | PASS (smapp). The owner reports the sound, notification and green dot fixed, also after a server restart. Permission ask on screen: not noted |
| Quit, then an ask | 2026-12-28 13:48-13:49Z | 27.0 | 60b0c46 | app quit with ⌘Q | app hidden, badge 1 | PASS. The note about agents showed once. hmux QA opened 0.4 s after the ask, banner 1 s after it; the click opened the chat |
| Stop everything | 2026-12-28 13:51Z | 27.0 | 60b0c46 | 7 tabs, 1 working | all stopped, no server | PASS. Took 0.9 s. After reopening nothing started by itself; a message to one chat carried on its conversation |

Login Items name: "hmux QA" with its own icon (smapp). With plist the owner saw
nothing new.

Prompts seen (and the app name on each): one, for the Documents folder, when the
workspace was opened. macOS logged it for `com.hmux.app.qa`. The agent did not
cause another.

## Switched off in Login Items (2026-12-28, build stop1)

PASS. The owner quit with Cmd-Q, switched hmux QA off and opened it: the card
"hmux QA is switched off in Login Items" showed. After switching it on and Try
again, the server was up in about a second. The one running agent was kept and
reconnected, and its chat came back.

## Another program on the port (2026-12-28, build stop1)

PASS. After Stop, a small Python listener held port 47602. hmux QA showed
"Another program is in the way" and named Python and the port, but only after
the full 15 s wait (since shortened). With the listener gone, Try again brought
the server and the chats back, all stopped.

## Check 4 result (2026-12-28, 0.5.0, build v050)

PASS. The owner quit hmux QA at 14:12:55 and logged out and in (14:13:10). The
server started by itself at 14:13:22; the app was opened later, at 14:14:16. The
agent was never ended: tmux and its processes outlived the logout, and the
server reconnected to it. The chat remembered its conversation.

Not tested: a full restart of the Mac, which does end tmux and the agents.

## Deciding

- Check 1: use `SMAppService` if it passed, otherwise the plist if that passed.
- Check 1 fails both ways, or check 2 or 3 fails: stop, write down what
  happened, and go back to the owner.
- Check 4, 5 or 6 fails: write it down as work for stage 2.

## Cleaning up

1. Quit hmux QA.
2. `scripts/qa-server.sh remove`. It removes both methods.
3. `scripts/qa-server.sh close-tabs`. This ends every hmux QA tab. Do not skip
   it: agents left running would open hmux QA as a normal app when they need you.
4. `scripts/qa-server.sh status`. Under `tmux` it must say `no server`.
5. `rm -rf ~/Applications/hmux\ QA.app ~/Documents/hmux-qa-proof`

The QA data stays.
