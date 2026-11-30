---
name: hmux-terminals
description: Open, read, type into and close terminal tabs in the current hmux project with the `hmux term` command. Use when asked to start a dev server, run tests or watch logs in a separate terminal, or to check what a terminal is printing, while running inside hmux.
---

# hmux terminals

You are inside hmux when `HMUX_AGENT_ID` is set. `hmux term` manages terminal
tabs in **this project only**; the user sees every tab you open.

| Command | Does |
|---|---|
| `hmux term new <name> [--cwd DIR] [-- cmd…]` | New tab named `<name>` running `cmd` (stays open after it exits), or a shell. Prints its id. Does not steal focus. |
| `hmux term ls [--json]` | Lists the project's tabs: id, name, kind, status. |
| `hmux term read <name\|id> [--tail N]` | Prints the last N lines (default 200) of a tab. |
| `hmux term send <name\|id> [--enter] [--] <text…>` | Types text; `--enter` presses Enter. Put `--` before text that starts with `-`. |
| `hmux term close <name\|id>` | Closes a tab you opened. Claude agents and the user's own tabs cannot be closed. |

Add `--json` for machine-readable output. `--cwd` must be inside the project.

Exit codes: 0 ok, 1 error (a name matching several tabs is an error: use the
id), 2 not inside hmux or the app is not running, 3 no such tab.

Tips: name tabs by purpose (`dev`, `tests`, `logs`); read a tab before typing
into it; check `hmux term ls` before opening a duplicate.
