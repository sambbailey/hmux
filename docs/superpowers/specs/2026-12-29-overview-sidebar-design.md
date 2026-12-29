# Overview: every agent in a sidebar, by workspace

Status: approved by the owner 2026-12-29 (option F).
Mock: [canvas](https://claude.ai/artifact/FRXrJy8gzjYg1fbjXPwBVb), boards [one workspace open](https://claude.ai/artifact/FRXrJy8gzjYg1fbjXPwBVb#artboard-F-open), [all folded](https://claude.ai/artifact/FRXrJy8gzjYg1fbjXPwBVb#artboard-F-folded), [collapsed](https://claude.ai/artifact/FRXrJy8gzjYg1fbjXPwBVb#artboard-F-collapsed), [no agents](https://claude.ai/artifact/FRXrJy8gzjYg1fbjXPwBVb#artboard-E-empty).

> **Changed by the owner, 2026-12-29, after using it.** Overview lists each workspace's tabs exactly as the workspace's own sidebar does: every tab, idle ones too, one line each, same order, Home like any other. Clicking the heading folds it; nothing folds, hides or moves by itself. So these parts below no longer hold: sorting by state, "N idle", Clear completed, the second line (last action, ticket number), workspaces folded while idle, and "No agents running".
>
> **Closing and keys, 2026-12-29.** A tab closes from Overview as in its workspace (× on hover, ⌘W for the open one, right-click menu with Rename) and Overview stays; the next tab of that workspace opens. ⌘1–9 pick a tab in the open agent's workspace, counted as there; ⌥⌘1–9 go to a workspace, on the agent last looked at in it.
>
> **Typing, 2026-12-29.** Opening an agent puts the keyboard in its message box or terminal. A terminal tab shows its workspace's own agent view (`hmx-agent-cell`), so it can be typed in; the "read-only terminals" and "typing in a terminal from Overview" parts below no longer hold. A window attaches a terminal once, so the pane underneath lets go of it meanwhile. Esc in a terminal is the program's; ⌥⌘0 leaves Overview, and ⌘O opens the agent in its workspace.
>
> **One tab, same shortcuts, 2026-12-29.** Overview draws its tabs with the workspace's own `hmx-side-tab`, so subagent dots show collapsed too. ⌘R, ⌥⌘←/→ and ⌘F in a terminal act on the agent open here; ⌘T, ⌘G, ⌘E, ⌘B and ⇧⌘G on its workspace. ⌥⌘0 opens on the agent the workspace was on, except in a narrow window, where the list comes first.
>
> **Same view as the workspace, 2026-12-29.** Overview shows every agent (chat, terminal, subagent) in the workspace's `hmx-agent-cell`. So its text can be selected, ⌘F finds in a chat too, a stored conversation loads when opened, and Esc stops a running Claude. Esc never closes Overview; ⌥⌘0 does. In a narrow window it still goes back to the list.
>
> **Tabs stay, the rest is the workspace's, 2026-12-29.** A new agent or terminal (⌘T, +, a saved command, a login) and an agent picked in ⌘K, a notification or a toast open in Overview, and become the selected tab of their workspace underneath. Files, Git, the board, tickets and simulators open in the workspace of the agent shown, on that agent. ⌘O, the arrow and a double-click on a tab leave Overview for it.
>
> **Splits, 2026-12-29.** An agent that is part of a split shows with the whole split, in the workspace's own `hmx-group-view`. Tabs drag onto an agent or another tab to split, as in the workspace; between tabs takes one out. It is the workspace's split: a change here is a change there, and it never spans two workspaces.
Replaces the wall in `2026-12-28-overview-design.md`. What that spec says about safe answers and read-only terminals still holds.

## Intent

The owner does not like the wall of workspace boxes. Overview should be the place to see every running agent, the ones that just completed and the ones that need the owner, with their tickets.

## Goals

1. Agents from all workspaces and connected machines in one sidebar.
2. An agent on a ticket shows the ticket's ID and title.
3. Answer simple questions in the sidebar. Read and message an agent beside it.
4. Fold a workspace away without losing sight of its state.

Not in this work: the normal workspace sidebar, the iPhone app, typing in a terminal from Overview.

It has failed if an answer reaches the wrong question, folding hides a question, or a row moves away under the pointer.

## Approaches

| | Approach | Trade-off |
|---|---|---|
| A | Full-width list by state | Most agents at once; reflows when a chat opens |
| B | Three lanes by state | All groups in view; tall cards, tight beside a chat |
| C | Inbox with one-line questions | Compact; no answering in the list |
| D | The list inside the workspace sidebar | Always visible; not what the owner wants Overview to be |
| E | Own view, sidebar grouped by state | All running agents in one list; nothing can be folded away |
| **F (picked)** | E, with agents under workspaces that fold, after Zed | Seeing everything running means unfolding the workspaces |

## Design

### The view

- Opened and closed as today: ⌥⌘0, the workspace menu, ⌘K. Esc does not close it. Open when hmux quits, it is open again at the next launch, on the same agent.
- The sidebar runs to the top of the window and holds the window buttons and "Search agents…". 320px, draggable, width remembered.
- The bar on the right shows the open agent's workspace, its branch if it is on a ticket, name and ticket ID, then Open ticket, Open in workspace (an arrow icon, ⌘O) and usage per account. Update, Reconnecting and ⌘K stay there. The workspace name opens the workspace menu.
- The state filters go. Search matches agent, ticket and workspace names, in folded workspaces too.
- It opens on whoever has waited longest. If nobody waits, on the last agent viewed in Overview, else the first row.
- Below 900px the sidebar fills the window and an opened agent covers it.

### The sidebar

1. **Needs you**, across all workspaces, longest wait first. Never folded. When empty it is the line "Nothing needs you".
2. **Workspaces**, in the saved order. State never moves one.

- A workspace's heading has its letter tile, name, machine if remote, and counts of quiet, running and completed agents. One with none of these is greyed.
- A click anywhere on the heading, tile included, folds or unfolds it. Folds are remembered. The first time, workspaces with something running or completed are open.
- Hovering a heading shows + (new agent there) and ⋯ (Open workspace, Clear completed).
- Inside: quiet agents, then running with the longest first, then just completed with the newest first, then "2 idle", which shows the idle and stopped ones.
- One row per piece of work. A ticket, its agent and its reviewer are one row, titled by the ticket. An epic's lead has a row, and so does each sub-task at work.
- An agent without a ticket is titled by its tab name. Teammates have rows; plain subagents stay the lead's burner dots.
- A row's second line is the last action, the ticket's status or the result. Icons and state marks are the app's own `hmx-agent-icon`.
- What needs you is only in Needs you, not repeated under its workspace.
- While the pointer is in the sidebar, or a row has keyboard focus, rows keep their order. New ones join the end and the order settles afterwards.

### Question cards

- The answers offered are those of today's `offerFor`, and the "Already answered" and double-click guards stay.
- A ticket in Review that waits for your merge is a card too, with its diff size, Approve and Request changes…. Approve merges, so it asks first in the shared confirm dialog: "Merge T-95 into master?". Request changes… opens the ticket. A sub-task never asks: its epic's lead merges it.
- A terminal's own prompt offers Open, which goes to its tab.

### Just completed

- Agents that are Done and not yet viewed, and tickets merged in the last 24 hours.
- Opening a finished agent counts as viewing it, as today. Its row stays until you open another one.
- Clear completed marks the agents viewed and hides the merged tickets from Overview. Nothing is deleted or archived.
- Overview lists only what the workspace's own sidebar lists (owner, 2026-12-29). A ticket whose tab is gone has no row, whatever its state; one that waits for the owner is still a card.

### Collapsed

- ⌘\ or the button at the bottom. 52px, remembered separately from the workspace sidebar. The bar becomes full width again and holds the window buttons.
- Agents that need you on top, a line, then the workspace tiles. An open workspace and its agents' icons sit in one tray.
- **A click on a tile folds or unfolds it**, and shares its state with the wide sidebar.
- A folded tile's corner shows its most urgent state: quiet, running, completed. The rail label shows the name and counts, or an agent's name and state.
- Questions are answered on the right.

### No agents

- None at all: "No agents yet", the added agent kinds, Terminal, and a workspace picker.
- All idle: the same with "No agents running". The workspaces stay in the sidebar.

## What has to change

- **UI:** `ui/src/app/overview/`. A new grouping function replaces `wall.ts`; `overview.component.ts` is rewritten; the panel, question service and terminal text are kept. The workspace tile exists three times today and becomes one shared piece.
- **Title bar:** `app.component` has to give Overview the whole window, with room for the macOS window buttons and a draggable area in the sidebar's head.
- **Server, one new read-only call:** the tickets in progress, blocked, in review or merged in the last 24 hours, for every workspace: ID, title, state, status words, agent and reviewer ids, epic, diff size, times. The UI cannot get this today without loading every workspace's whole board.
- **Why not `open_questions`:** it lists only tickets blocked on a question, not tickets waiting for a merge. The iPhone app reads it too, so its meaning stays as it is.
- **Marking agents viewed for Clear completed:** a small new call; today only focusing an agent does it.
- **Older remotes** lack both calls: their agents show without tickets, and Clear completed hides their rows in this window only.
- **`docs/design/DESIGN.md`:** the Overview entry is rewritten, and the mock is saved in `docs/design/`.

## Stages

1. The new ticket call, and the grouping with its tests.
2. The window layout, sidebar, folding, question cards and right side.
3. Collapsed, empty states, Clear completed.

## Tests

- Grouping: a ticket with agent and reviewer is one row; an agent and its ticket both asking; a ticket whose tab is gone (no row); quiet, limited, command and epic cases.
- Folding: a question in a folded workspace still shows; folds survive a restart and are shared by both widths; search finds folded agents.
- Answers: two asked at once each get their own; one already answered elsewhere; Approve merges only after the confirm, and says so if the ticket has moved on.
- Order holds under the pointer. Opening a finished agent keeps its row until the next one.
- An older remote, and one that disconnects.
- In the running app: window buttons and dragging, wide, 900px and narrow windows, collapsed, 0, 1 and 30 agents, 20 workspaces, Dark, Light and one other theme.

## Calls I made (owner to check)

- A ticket waiting for your merge is in Needs you. Its Approve asks once more before it merges, because the sidebar does not show the changes.
- Merged tickets stay for 24 hours or until cleared, while their tab is there.
- New agent and Clear completed are per workspace, on the heading. The mock has one New agent button at the bottom, which goes.
- Idle agents sit inside their workspace, not in one list at the bottom.
- Collapsed, a tile click only folds. Opening the workspace itself is in the wide sidebar's ⋯.
