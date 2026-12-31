# Running hmux on a server

`hmux-daemon` runs the hmux runtime without a window, so agents keep working
24/7 on a server. Claude tabs set to run on [This Mac](#run-claude-on-this-mac), as
new remotes are, stop when it is away. The desktop app connects to it as a **Remote**
and shows its workspaces, tabs and terminals next to your local ones.

With the lid open, the desktop app keeps a Mac awake while its local agents or ticket board work.
Closing the lid still puts it to sleep: for that, run them on a server.

```
your Mac (hmux app) ──ssh -L──▶ server: hmux-daemon (127.0.0.1:7777) ──▶ tmux ──▶ agents
```

Nothing listens on the network. The daemon binds `127.0.0.1` only and refuses
anything else; the app reaches it through an SSH tunnel it starts for you, using
your own ssh keys. A token adds a second check on top of the tunnel.

## Install on the server

On the server (Linux or macOS, with `tmux`, `git`, `curl`):

```sh
curl -fsSL https://raw.githubusercontent.com/sambbailey/hmux/master/scripts/get-daemon.sh | sh
```

It downloads the newest release that has a build for the server's OS and CPU,
checks its SHA-256, and runs `scripts/install-daemon.sh`. Add `-s -- --port N` to
change the port, or set `HMUX_VERSION=0.4.8` to pin a release. Linux builds are
made on a glibc 2.34 baseline, so they run on RHEL/CentOS Stream 9, Ubuntu 22.04+
and Debian 12+.

To build from source instead (needs Rust):

```sh
cargo build --release -p hmux-daemon -p hmux-hook
scripts/install-daemon.sh            # --port N, --bin-dir DIR, --no-start
```

The installer copies the binaries to `~/.local/bin`, writes a per-user service
(systemd on Linux, launchd on macOS) that restarts the daemon if it exits, and on
Linux turns on *linger* so it runs at boot without anyone logged in (if that needs
root it tells you the `sudo loginctl enable-linger` line to run). It finishes by
printing the path of the token file.

Agents and terminals on the server have the `hmux` command (`hmux full-run`,
`hmux term`): the daemon links it to the installed `hmux-cli`. How many full runs may go at once, and the
build limits of this repo's checks, are set per machine:
[machine-settings.md](machine-settings.md). The server's chats are told to queue
full runs by default too; the Mac's two settings in Settings › General don't
change the server's.

Requirements: `tmux` (agents run in it), `git`, and the agent CLIs you use.

## Connect from the app

1. Read the token: `cat $(hmux-daemon token-path)` on the server.
2. In hmux: **Settings → Remotes → Add remote**. Give it a name, the SSH host
   (or an `~/.ssh/config` alias), an optional user, the port (7777) and paste the
   token. The token goes to the macOS Keychain, not to a file.
3. **Test** shows whether the daemon answers. The status chip next to the remote
   (and on its workspaces in the workspace menu) shows connected / reconnecting /
   offline, and says why when a link is refused.
4. Workspace menu → **Add workspace on <remote>…** browses the server's folders.

SSH must work without a prompt (a key, ssh-agent or a config alias): the tunnel
runs in the background and cannot ask for a password.

## Run Claude on this Mac

**Settings → Remotes → the remote → Run Claude on** picks whose Claude a Claude
chat tab on that remote uses. It is also in the **Add remote** dialog, where a new
remote starts on **This Mac**. Remotes saved by an older hmux stay on the remote.

| | **This Mac** | **the remote** |
|---|---|---|
| Claude account | the one signed in on this Mac | the one signed in on the remote |
| Claude runs | on this Mac | on the remote |
| Files, commands, builds | on the remote | on the remote |
| Without this Mac | the agent stops | the agent keeps working |

With **This Mac**, the tab, its history, approval cards, subagents and teammates
are kept by the remote's hmux, but only this Mac shows them and alerts for them: a
hmux window open on the remote itself leaves these tabs out. This Mac runs the Claude process, and reaches the
project through ssh, with file and command tools that run on the remote. Your Claude
login is not sent to the remote; changing the account here reloads these tabs.
This Mac needs Claude Code, signed in; the remote
needs neither Claude Code nor the adapter for these tabs. Both machines need a
version of hmux that has this setting: an older remote shows it switched off.

**Alerts** for a tab go to one Mac, whichever account it uses: the one you last
opened, messaged or answered it from. A tab nobody has used yet alerts where hmux was
last in front. If that Mac is not connected, the remote's own app alerts.

**Changing it** affects new tabs: a tab keeps the choice it was made with. Turning
it off also stops the Claudes running on this Mac for that remote, and the tabs
made while it was on cannot run until it is on again. A tab's Claude runs only on
the Mac that made the tab.

**Sleep, disconnect and quit.** When this Mac disconnects the remote or quits hmux,
its Claudes stop, the commands they were running on the remote are ended, and each
tab says it is waiting for this Mac. The next message carries the conversation on.
Messages Claude never got stay in the queue for you to send.

A Mac that sleeps or loses its network closes nothing, so it also sends a small
beat every 15 seconds while a Claude runs. A remote that hears nothing for 45
seconds does the same as on a disconnect: it ends the commands, and the tab waits.
A command that prints nothing for a long time is not affected.

**Limits**

- Only Claude chat tabs, and their subagents and teammates. Claude Code terminal
  tabs, Codex, Grok Build and terminals run on the remote.
- Ticket agents, reviewers and planners always run on the remote, with its account,
  so that the board works with no app connected. So do schedules.
- At most 32 at once on this Mac for each remote.
- Claude gets six tools on the remote: Read, Write, Edit, Grep, Glob and Bash. A
  command runs for up to 10 minutes; there are no background commands.
- A process a command leaves behind with its output redirected (`cmd >log &`)
  outlives a disconnect.
- No skills, plugins, hooks or MCP servers of yours load, from either machine. The
  project's `CLAUDE.md` does, in a trusted workspace.
- `/clear` is not available: open a new tab instead.
- Claude Code commands are limited to `/compact` and `/context`, and `@` does not
  attach a file.
- **Don't ask again** on a card is remembered by hmux on the remote: for that one tab
  and that one tool (Edit, Write or Bash, any file or command). It lasts through a
  disconnect, never applies in plan mode, and is forgotten when the permission mode
  changes, the tab closes or the remote's daemon restarts.
- A new tab starts in the same permission mode as a local one. With **Use default
  settings** on, that is the mode Claude Code starts in on this Mac, which may not
  ask before it acts.
- Claude knows your account's email address, so whoever controls the remote could
  ask it for it. Only use **This Mac** with a remote you trust that far.

## Workspaces: repo or folder

A workspace is a folder, local or on a remote. A git repo gets the board and the git
panel. A plain folder runs agents and terminals only (a server managing Podman or
Docker, say). The workspace menu marks which is which. A folder's context menu offers
**Enable Board (git init)…**, which asks first: hmux never runs `git init` on its own.

## Link a workspace

A git workspace on your Mac can be linked to the same project on a remote. Tickets
merged there then show in a title-bar pill, and **Bring in** puts them in your Mac's
master (your base branch). **Undo** takes them out again while that is safe.

To link: open the Mac workspace's menu → **Link to a remote…** (or Settings › Board),
choose the remote and its workspace (or **Pick a folder…**), then **Link**. The remote
must be connected and running a version of hmux that knows linking.

- The Mac needs SSH access without a prompt and git access to the folder on the
  remote; it fetches from there and sends your master back to it.
- The remote never pushes to GitHub. The Mac pushes only when you click **Push**, or
  if **Push master after bringing work in** is on (off by default).
- Uncommitted changes on either machine are never overwritten.
- A ticket merge on the remote makes a commit there, which fails where git has no
  name or email. Linking checks both on the remote (from any git config level) and
  sets a missing one from your Mac's git config, in that repo's own config only. A
  value that is already set is never changed. If your Mac has none either, the link
  still works and says what to set on the remote.
- The Mac's hmux has to be open to carry work across. With it closed the remote
  carries on, and nothing is lost.

To unlink: Settings › Board → **Unlink**. You get two workspaces again; nothing is
deleted. A ticket whose move was cut off stays held on the remote until that remote
next connects to the Mac; the Mac then finishes the move, so the ticket is on one
machine only.

## Schedules

A remote workspace's schedules run on the server, in the server's time zone, and keep
creating tickets while the app is disconnected. A time missed while the daemon was
down makes one ticket when it is back.

## Signing in to Claude and Cursor on the server

Tickets, schedules, and Claude tabs set to run on the remote use the server's own
sign-in (tabs set to [This Mac](#run-claude-on-this-mac) do not).
Sign in once, on the server, as the user the daemon runs as: run `claude` in a
terminal there and follow its sign-in; the same for the Cursor agent. The daemon
uses that user's credentials, so every agent it starts is signed in.

Claude (chat) and Codex tabs need `hmux-acp`, which holds both adapters, next to
the daemon. On Linux (x64 or arm64) the installer builds it with
`scripts/build-acp-adapters.sh` from pinned downloads whose hashes it checks, so
the server needs `curl` and `unzip`. The adapters drive the `claude` and `codex`
you installed on the server.

## Known limits

- **Attachments to a remote Claude tab.** Pasting or dropping an image saves it on
  your Mac, and the path is not readable on the server, so images do not reach a
  remote Claude tab yet. Text and terminal tabs are unaffected.
- **Usage meter and settings** are always this Mac's own; a remote's do not replace them.

## Alerts

When an agent on a remote finishes or needs you, the daemon raises the alert and the
app that is connected shows it as a native banner on your Mac. There is no
store-and-forward: an alert raised while no app is connected is not replayed, but
the agent's status is right when you reconnect.

## Usage limits

When Claude's session or weekly limit is hit, Claude chat tabs wait inside their
turn and carry on after the reset, even if that is days away. New tickets and
reviewers are held until then; you can still start a ticket by hand. A waiting tab
has a hollow dot and shows the reset time. Monthly spend limits are not waited out.

## Upgrade

```sh
scripts/install-daemon.sh --no-start   # replaces the binaries in place
systemctl --user restart hmux-daemon   # Linux (macOS: launchctl kickstart -k gui/$UID/com.hmux.daemon)
```

Agents live in tmux, not in the daemon, so a restart does not end them: the new
daemon re-adopts them. The app reconnects by itself.

## Alerts on your iPhone

Each machine sends its own alerts to Apple, so each needs your Apple push key,
once. It only works with the iPhone app signed by your own Apple account.

1. On developer.apple.com, as Account Holder or Admin: **Certificates,
   Identifiers & Profiles → Keys → +**. Name it, tick **Apple Push Notification
   service**, **Continue**, **Configure**. The environment must cover how the app
   was installed: **Sandbox** from your Mac, **Production** from TestFlight. One
   key can do for both if it covers both. Type **Team Scoped**. **Confirm**, then
   **Download**: Apple gives the file only once.
2. On the Mac and on each server, as the user hmux runs as:
   `hmux-daemon push-key AuthKey_XXXXXXXXXX.p8 --team <your team id>`
   (add `--testflight` for the app from TestFlight; a key used for both is stored
   twice, with and without it). On the Mac the command is in the
   app: `/Applications/hmux.app/Contents/MacOS/hmux-daemon`.
3. **Settings → Notifications → iPhone → Send test**.

To put the app on TestFlight: [testflight.md](testflight.md).

The key is kept in hmux's data folder in a file only your account can read.
Whoever has it can send alerts to your apps: keep the download safe, and revoke
the key on the same page if it gets out.

## Troubleshooting

- **"daemon speaks protocol N"**: the app and the daemon are different versions.
  Upgrade whichever is older. The chip stays offline until you do.
- **"wrong token"**: edit the remote and paste the token again (the file is
  `hmux-daemon token-path`; deleting it makes the daemon create a new one).
- **Offline, no message**: the tunnel cannot reach the server. Try
  `ssh <host>` by hand; check the port matches `--port`.
- **Logs**: `journalctl --user -u hmux-daemon` (Linux), `~/Library/Logs/hmux-daemon.log` (macOS).
