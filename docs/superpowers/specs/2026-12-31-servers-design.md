# Servers: design

Status: approved by the owner 2026-12-31 (option A).

Mock: `docs/design/servers-mock.html` (option A, the pane states, Settings › Servers).

## Intent

The owner saves the servers they work on. hmux keeps an SSH connection to each one open, so a terminal there opens at the prompt, without connecting or signing in first.

A server is not a remote. A remote runs `hmux-daemon` and has workspaces; a server is any machine reached with SSH, and nothing is installed on it.

## Goals

- Open a shell on a saved server in two clicks, or from ⌘K.
- Sign in at most once per connection, however many shells are opened.
- See which servers are connected, need a sign-in or are offline before opening one.
- Always see which machine a terminal is on.
- Servers are saved once and offered in every workspace on this Mac.

## Non-goals

- Keeping a shell alive through a lost connection. The owner accepted that it ends.
- Saving passwords, managing keys, or editing `~/.ssh/config`.
- File transfer, port forwarding, or agents running on a server.
- Remote workspaces: their terminals run on the remote, which has its own SSH config and keys. The arrow and the ⌘K entries are absent there.
- The iPhone app.

## Anti-goals

- A command going to a different machine than the owner thinks.
- Repeated failed sign-ins that get this Mac blocked by a server.
- A host key check skipped or answered by hmux.

## Approaches

Where servers live (picked by the owner):

| | Approach | Trade-off |
|---|---|---|
| **A (picked)** | An arrow beside the Terminals + | Quiet sidebar, two clicks |
| B | Their own sidebar group | One click, a row per server in every workspace |
| C | ⌘K only | Smallest, but easy to forget |

How the connection is kept (my call):

| | Approach | Trade-off |
|---|---|---|
| **1 (picked)** | OpenSSH connection sharing: one held `ssh` per server, and each shell joins it through a control socket | Uses the owner's config, keys, jump hosts and `known_hosts` as they are. One sign-in serves every shell. |
| 2 | Keep a spare shell open on each server and hand it out | Instant, but each new shell needs its own sign-in, and idle shells sit on the server. |
| 3 | An SSH library in hmux | Full control, but would have to repeat OpenSSH's config, agent and Keychain handling. |

## Design

### Saved servers

- `servers.json` in hmux's data folder: id, name, host, optional user, optional start folder, stay connected (`always` or `afterFirstUse`). No secrets.
- Host and user follow the rules in `ssh_tunnel::validate`. Ports, keys and jump hosts come from the SSH config; for a machine on another port, the owner adds it there.
- Names are unique. Hosts in `~/.ssh/config` that are not saved yet are offered under Available, as for remotes.

### The connection

- The connections outlive hmux's window and an hmux restart or update, as terminals do. hmux finds them again when it starts.
- The held connection never prompts (`BatchMode`) and uses the Keychain options that remotes use. It clears port forwards from the SSH config, which would otherwise stay taken all day.
- Control sockets are in a folder only the owner can read (0700). The path must stay under macOS's limit of 104 bytes, including the suffix ssh adds while creating it.
- A socket is named after the server's id and address, so a connection to an earlier address is never reused. Connections no saved server has are ended when hmux starts.
- A sign-in that has not finished after 20 seconds, such as a key waiting for approval, counts as sign-in needed and is not retried by itself.
- `always` connects when hmux starts. `afterFirstUse` connects when the first shell is opened. Both then stay connected until Stop all or until the server is removed.
- States: connecting, connected, sign-in needed, offline.
- After a network failure: retry with growing waits, 5 s up to 5 min, and at once after the Mac wakes or on Try again.
- After a refused sign-in or an unknown host key: **no** retry until the owner acts.
- A changed host key is shown with ssh's own message. hmux offers no way around it.

### Signing in

- Opening a server that needs a sign-in opens its terminal with ssh's own prompt: a password, a code, or whether to trust a new host key. The owner answers in the terminal; hmux doesn't read or save it.
- That sign-in becomes the shared connection and stays after its tab closes.
- When it ends, the server needs a sign-in again.

### The tab

- An ordinary terminal tab under Terminals, named after the server, then "web-1 2" and so on; `ssh` in mono at the right. It can be split, renamed and linked to an agent like any other terminal.
- The tab remembers its server, so Restart opens a new shell there, also after an app relaunch.
- Its dot is the connection's state. The line under the terminal has the dot, the server's name and its address. It names the server hmux connected to; it can't know about an `ssh` typed inside that shell.
- Start folder: the shell starts there, or in the home folder if it is missing.
- Connection lost: a spinner and "Connection lost. Reconnecting…". Once back: "web-1 is back. This shell ended." and New shell, which reuses the tab.
- `exit` ends the shell and leaves the same line with New shell.
- Closing a tab never closes the shared connection.
- A server may limit shells per connection (often 10). Beyond that, the shell connects by itself and may ask for a sign-in.

### Where servers show

- **Terminals heading:** the arrow is there once a server is saved or the SSH config has a host. The heading then shows even with no terminal open. It lists the servers with their state or address, then "Add server…". + still opens a local terminal. On the collapsed rail the arrow is under the +.
- **⌘K:** a Servers group; Enter opens a shell.
- **Settings › Servers:** the list, page and Add form in the mock, built from the shared `.hmx-set-*` rows.
- Changing the address or removing a server ends its shells, so hmux asks first when some are open.

### Security

While a server is connected, any program running as the owner on this Mac can open a shell there without a password. That includes agents, which have a shell of their own. For servers with a password this is new. For servers with a key it mostly is not, except where the key asks for a touch or passphrase each time. The Add form says so in one line. `afterFirstUse` limits it to servers that have been used.

## Testing

- Unit: state changes, retry waits, no retry after a refused sign-in, the ssh arguments, the socket path's length, loading `servers.json`.
- Integration, with a fake `ssh` like the remotes tests: opening, losing and regaining a connection, Restart, removal.
- By hand, once, in the QA build against a real server: key, password, unknown host key, Wi-Fi off and on, sleep.
- UI: component tests, then a look in the real app, open and collapsed, wide and narrow.

## Left to the builder

- Settled in the plan: `docs/superpowers/plans/2026-12-31-servers.md`.
- To check first: that ssh connects by itself when the server refuses another shell on the shared connection.
