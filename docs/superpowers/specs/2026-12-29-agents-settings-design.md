# Agents in Settings: add only the ones you use

Status: approved by the owner, 2026-12-29.
Mock: [hmux agents settings](https://claude.ai/artifact/LQmGKbfk3ZTyHaMmdYxNgb), layout A, icon 1 (robot).

## Why

Settings has a page each for Claude, Codex and Grok Build, and the + menu offers all three whether or not you use them. The owner wants one Agents category where you install the agents you want, and to see only those.

## What the owner decided

- One **Agents** category replaces the Claude, Codex and Grok Build pages.
- Layout A: a list of agents, and a page per agent behind it.
- The robot icon.

Everything below that isn't in this list is a proposal.

## Goals

- Add, install, sign in to and remove an agent from Settings › Agents.
- An agent you haven't added appears nowhere you start one.
- Updating hmux takes nothing away from people who already use an agent.

## Not in this change

- Agents other than these three (OpenCode and local models stay in `docs/ideas.md`).
- Installing on a remote machine. Install acts on this Mac. A tab in a remote workspace keeps today's "isn't installed" screen when that machine lacks the agent.
- Uninstalling a CLI. Remove only takes it out of hmux.
- Cursor: existing Cursor tabs keep running, and it isn't listed.

## The page

**List.** Added agents on top, then "Available". A click on an added agent opens its page. With none added: "No agents yet. Add one below. Terminals work without any."

| State | Line | Button |
| --- | --- | --- |
| Found, not added | Already on this Mac | Add |
| Not found | Not on this Mac yet | Install |
| Installing | Installing… | Cancel |
| Not signed in | Installed. Sign in to finish | Sign in |
| Codex below 0.166 | Too old for hmux. Needs 0.166 or newer | Update |
| Install failed | The reason in a few words; the output's last lines on demand | Try again |
| Added and ready | Ready | opens its page |

An agent moves up to the added list the first time it is ready. If it is signed out or goes missing later, it stays there with an amber dot and the matching button.

**Agent page.** "‹ Agents", the name and its state, today's settings for that agent unchanged, then Remove. Every Claude setting moves over, including hooks, usage and About you. Saved values stay when an agent is removed.

**Remove** asks first with `hmx-confirm-dialog`. Open tabs keep running.

## Everywhere else

- **+ menu, empty workspace and Overview** (all `hmx-agent-kind-list`): added agents, Terminal, then "Add agent…" while any is left to add. "Claude" covers both the Claude and Claude Code rows.
- **⌘K**: the New … rows follow the same list, plus "Add agent…".
- **Shortcuts** (⌘T, ⌥⌘T, ⌥⌘C, ⌥⌘G) of an agent that isn't added open Settings › Agents.
- **Usage meter**: agents that aren't added are left out of "Other agents".
- **Claude not added**: the board, commit messages written by Claude and Find rules all run on Claude. Each shows "Needs Claude" with "Add Claude" instead of failing. Tickets already running carry on.

## How it works

**Setting.** `agents: Option<Vec<AgentId>>` in `hmux-core` `settings.rs`, ids `claude`, `codex`, `grok`; unknown ids are dropped on load. `None` means never chosen: at startup hmux fills it with every agent found on this Mac, plus any that has an open tab. New users get the same rule.

**Finding and sign-in state.** Reuse `find_claude`, `codex::find` and `grok::find`, and the existing status checks. Codex's `find` skips old versions silently, so it needs a variant that reports "too old". One new call returns the state of all three. It runs when Agents opens, when hmux regains focus with Agents open, and after an install or login; never on a timer.

**Install.** Fixed commands in the Rust code, never taken from settings or the UI, started only by a click:

| Agent | Install |
| --- | --- |
| Claude | `curl -fsSL https://claude.ai/install.sh \| bash` |
| Codex | `curl -fsSL https://chatgpt.com/codex/install.sh \| sh` |
| Grok Build | `curl -fsSL https://x.ai/cli/unified/install.sh \| bash` |

These come from the vendors' docs, read 2026-12-29. Download the script to a temporary file first and run it only if the download succeeded, so a dropped connection can't run half a script. Run it as a background process group with no input and a time limit; Cancel ends the group. It outlives closing Settings. Success means `find` now finds the agent, not only exit code 0. The button's tooltip says which site the installer comes from.

**Update.** Codex has no documented update command, so Update runs its installer again. If the old copy still comes first on `PATH`, say so with its path.

**Sign in.** The existing `acp_login` opens a Terminal tab running the agent's own login. Settings closes to show it. With no local workspace open, use Home.

## Approaches considered

1. **Install in the background, state on the row (proposed).** Matches the mock and keeps you in Settings. Costs an install runner, and a script that insists on a question fails.
2. **Install in a Terminal tab, as sign-in does.** Least code and handles questions, but throws you out of Settings and hmux can't show progress well.
3. **Only show the command to copy.** Safest and simplest, but it isn't installing from Settings.

## To check first when building

- Each installer run with no input, on a Mac account without that CLI: does it finish, and where does the binary land? Codex's location isn't documented.
- Grok's own product page gives a different URL (`grok.com/product/build/install.sh`) from its docs. Confirm the docs' one gives the `grok` that hmux supports.
- `codex login status` and `grok whoami` aren't fully documented; hmux already relies on both.

If an installer can't run without questions, that agent uses approach 2.

## Tests

- Rust: filling `agents` on first start, unknown ids, too-old Codex, and the install runner against fake scripts (success, failure, cancel, time-out, exit 0 with nothing installed).
- UI: every row state, add and remove, the + menu, ⌘K and shortcuts with one, some and no agents, and the Needs Claude states.
- By eye: the real app in dark and light, and in a narrow window.
- `DESIGN.md` gets an Agents settings entry.

## What the installers do

Read and run on 2026-12-29, each in an empty temporary home folder with no input and a bare `PATH`. All three finished without questions, so background installs work.

| Agent | Took | Binary | Also changes |
| --- | --- | --- | --- |
| Claude 2.1.358 | 10 s | `~/.local/bin/claude` | `~/.claude.json` |
| Codex 0.180.0 | 8 s | `~/.local/bin/codex`, a link into `~/.codex/packages/standalone` | adds `~/.local/bin` to `PATH` in `~/.zprofile` |
| Grok Build 2.0.31 | 13 s | `~/.grok/bin/grok`, linked from `~/.local/bin` | `~/.grok/config.toml`; adds `~/.local/bin` to `PATH` in `~/.zshrc`; the names `agent`, `gork` and, if free, `cursor-agent` in `~/.local/bin` |

- hmux already looks in all three folders.
- Codex's script asks questions on a terminal (remove another Codex, start Codex now). hmux sets `CODEX_NON_INTERACTIVE=1` so it never does.
- Grok's `cursor-agent` is Grok, not Cursor. hmux must not take it for Cursor.
- The new Grok answers `grok whoami` ("Not logged in") and `initialize` over `grok agent stdio`.
