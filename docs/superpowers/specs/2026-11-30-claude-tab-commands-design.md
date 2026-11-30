# Claude tab: `/` command menu and `⋯` actions menu

Status: draft for approval. Part A of two; part B (per-tab accounts) gets
its own design after this ships.

## Why

The owner switches between a Team and a personal Claude account and wants
to do it from the Claude tab, not by dropping into a terminal. More
broadly, the Claude tab has no way to reach commands or tab actions from
the keyboard or from the tab itself. Zed's agent panel (`⋯` menu) and
Claude Code's `/` menu are the references.

## Goals

- Typing `/` in the message box opens a filtered command menu.
- A `⋯` button on the Claude tab opens an actions menu with sections.
- Log in, switch account and log out are reachable from both.
- One action registry backs `/`, `⋯` and (where it overlaps) the agent
  row's right-click menu, so an action is defined once.

## Non-goals

- Per-tab / per-workspace accounts (part B).
- Claude Code's interactive commands the adapter doesn't advertise
  (`/config`, `/resume`, …).
- "Open as Markdown" and MCP management: slots in the menu, not built now.

## Anti-goals

- Switching account silently leaves running Claude tabs on stale
  credentials with no sign. The menu must say which account is active, and
  running tabs must be reloaded (or told to) after a switch.
- Two different menus that drift apart: the `/` and `⋯` popovers share one
  component and one look.

## What exists

- The adapter sends `available_commands_update` (session commands: skills,
  custom commands, some built-ins). hmux ignores it today
  (`acp_runtime/blocks.rs`, unknown updates are dropped). Sending
  `/name args` as prompt text already runs them.
- `acp_login` opens a Terminal tab running `claude` so the user can
  `/login` (`app_state.rs` `claude_login_command`).
- Claude Code's CLI has `claude auth login [--email] [--sso] [--console]`,
  `claude auth logout`, `claude auth status --json`.
- Agent row right-click menu: native Tauri menu in `agent-menu.service.ts`
  (Rename, Restart, Stop, Remove, Model ▸).
- Footer pickers share `picker-styles.ts` / `.hmx-pop`.

## Approaches

1. Native macOS menu for `⋯`, reusing the row menu. Cheapest, native.
2. **Custom HTML popover (chosen).** Section headings, shortcut hints, an
   account line, same look as the `/` menu. More code; differs from the
   row's native menu, but the actions behind them are shared.

Chosen by the owner: 2.

## Design

**Shared popover component** (`hmx-command-menu`): a list of sections,
each with a heading and rows (label, optional description, optional
shortcut hint, enabled flag). Keyboard: ↑/↓, Enter, Esc; optional filter
text. Styled from `.hmx-pop` / `picker-styles.ts`. Used by both menus.

**Action registry** (UI): each action has an id, label, section, whether
it shows in `/` (and its slash name), whether it shows in `⋯`, an
`enabled(agent)` check and a `run(agent, args)`.

**`/` menu**: opens when the message box text starts with `/` and the
caret is in the first word; filters by prefix, then substring. Rows: hmux
actions with a slash name (`/login`, `/logout`), then the adapter's
advertised commands with their descriptions. Picking an hmux action runs
it and clears the box; picking an adapter command fills `/name ` into the
box for arguments. Enter with the menu closed sends as today.

**`⋯` menu**: button floating top-right of the chat pane (the tab has no
header bar).

```
Account
  sam@… · Team            (claude auth status; plain text, not clickable)
  Log In… / Switch Account…
  Log Out
Agent
  Reload Agent             (restart adapter, resume conversation)
```

(Model ▸ dropped: Claude tabs have no model switching yet.)

**Backend**:
- Store the latest `available_commands_update` per Claude tab; expose it
  to the UI with the tab's state (event on change).
- `acp_auth_status` → parsed `claude auth status --json` (email, plan /
  org, logged in or not). Cached, refreshed when a menu opens.
- `acp_auth_login` → runs `claude auth login` (opens the browser). If it
  can't complete without a terminal, fall back to the existing login
  Terminal tab. Verify which in the plan's first task.
- `acp_auth_logout` → `claude auth logout`.
- After login/logout succeeds: reload every running Claude tab (adapter
  restart + resume) so none keep the old account; idle/stopped tabs pick
  it up on next start.

## Left to the builder

- Exact popover placement/size, shortcut hints (none required now).
- How to show "reloading after account switch" (a notice line is enough).
- Test split: unit tests for the registry, filtering and keyboard; Rust
  tests for the commands-update store and auth status parsing.
