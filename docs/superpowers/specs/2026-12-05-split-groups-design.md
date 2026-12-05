# Split groups: agents side by side

Status: draft for approval. Date: 2026-12-05.

## Intent

Today the main area shows one agent at a time. The owner wants several agents
visible at once (for example one on the left and two on the right, or a 2×2),
and wants to build that layout by dragging tabs into place. The workflow has to
feel good: building a layout, leaving it, and coming back to it should take
one drag and one click.

## Goals

- Drag a tab onto another tab or onto a pane to form a **group**. A group is a
  saved split view.
- A project can have several groups at the same time (for example A+B on one
  task, C+D on another).
- Any tab kind can be a member: Claude Code terminals, SDK chat ("Claude")
  tabs, Cursor tabs, plain shells.
- Layouts are free-form up to 4 panes: 1+1, 1 left + 2 right, 2×2, 3 stacked,
  and so on. Dividers drag to resize.
- Groups and their layouts survive a restart, per project.

## Non-goals

- More than 4 panes in one group.
- A tab in two groups at once.
- Splitting the Board, Git or Settings views.
- Detaching panes into separate OS windows.
- Changing how teammates work (they stay tabs, never tmux splits).

## Anti-goals

- Clicking a tab must never silently rearrange or destroy a group.
- A split must never make a terminal unusable (wrong size, lost scrollback,
  dead input).
- No new modal "split mode" the user has to enter or leave.

## Behaviour (decided with the owner)

**Making a group.** Drag tab A onto tab B in the strip, or onto B's pane, and
they become a group. Dragging a tab onto a pane's edge splits that side.
Dropping on the center of a pane swaps that pane's tab for the dragged one
(the displaced tab stays open as a solo tab).

**Strip.** A group shows as one cluster in the strip, styled differently from
the subagent tray (dashed outline in the mockup; exact styling is the
builder's call, but it must be distinguishable at a glance). Members keep
their status dots, names, close buttons and subagent trays.

**Navigation.**
- Click a tab inside a group: the group's split shows, that member's pane is
  focused.
- Click a tab outside the group: that tab shows full-screen. The group stays
  intact in the strip. Clicking any member brings the split back. (Owner
  chose this over "replace the focused pane".)

**Membership.** A tab is in at most one group. Dragging a tab out of a group
(onto the strip, or onto a solo tab) removes it. Closing a tab removes it. A
group down to one member dissolves.

**Subagents.** A member keeps its subagent tray exactly as today. Opening a
subagent shows its transcript inside that member's own pane, with a back arrow
to the lead. The pane count never changes. (Owner chose this over giving each
subagent its own pane, after seeing both mocked up.)

**Focus.** One pane per visible group is focused (accent border). The tab
strip highlight, ⌘-shortcuts, model/effort/context footer and status line all
follow the focused pane. Each pane shows its own status line and footer.

## More decisions (owner, from the Opus review)

- **Seen / Done / notifications:** only the focused pane counts as "viewed".
  The backend's single `ViewState.focused_agent` (`app_state.rs`) stays as is
  and is set from the focused pane. Visible but unfocused panes do not clear
  Done or suppress notifications.
- **Teammates and subagents cannot be grouped on their own.** Only top-level
  tabs can be dragged into a group. A lead's teammates and subagents open
  inside the lead's pane (back arrow to the lead), as decided above.
- **Drag edge cases:**
  - A drop that would make a 5th pane is refused.
  - Dropping a tab on a pane in another group moves it there (subject to the
    cap).
  - Dragging a group member onto a solo tab adds that tab to the group.
  - Drag out of a group by dropping on empty strip space.
  - Closing the focused pane focuses its neighbour.
  - Dropping a tab from another workspace is not allowed.
- **Hidden members (my call, owner did not answer):** when the group is not
  showing (solo tab, other project, Board/Git/Settings), its terminals are
  unmounted and reattach on return, exactly as every tab switch works today.
  Revisit only if return is visibly slow.

## Constraints from the current code

- `app.component.ts` (around line 460) renders one `selectedAgent()`. Panes
  are `hmx-terminal-pane` or `hmx-chat-pane`, with `selectedId` as one signal,
  and the status line and footer hang off that agent. All of that has to
  become per-cell.
- A terminal pane is recreated because the selected agent changes. `paneKey`
  (`id:gen`) only changes on restart. Per cell, both must keep working: a
  restarted member bumps only its own cell's key so it reattaches.
- Terminals attach to tmux sessions, so several attached at once should work.
  Each must refit (FitAddon) on window resize and divider drag.
- `terminal-pane.component.ts` focuses itself and reports focus to the backend
  on creation. With 2 to 4 panes created together the last one would win. Add
  an input so only the focused cell focuses and reports focus.
- `focusedPane` in `app.component.ts` already means "which tmux pane inside a
  Claude Code team lead is shown". Name the new concept differently ("cell").
- Workspaces are stored in `crates/hmux-core/src/store.rs` (`Workspace`, with
  `last_agent_id`), not `app_state.rs`. Add `#[serde(default)] groups` so old
  saved state loads. `last_agent_id` restores the group plus its focused cell.
  Prune stale members and dissolve groups under 2 on load and on every agent
  removal.
- **Single-pane code paths to make per-cell or focused-cell:**
  - the status line (the workspace path and overlay `inert` stay global; the
    status text, elapsed time and bg-tasks menu move into each cell)
  - file drops (go to the focused cell; Tauri's drop event has no cursor position)
  - the single `paneRef` viewChild
  - `focusPane()` calls from the model and effort pickers
  - ⌘-number shortcuts and ⌘K agent switch (select a tab; if it is in a
    group, show the group focused on it)
  - the Board's `openTab` and `focusAgent`
  - the account check
  - `bg.open` is one global value, so one background-task panel at a time
    across all cells (acceptable; note in the QA list).
  - Fallbacks like `pickAgent(parentId)` when a subagent tab closes route
    through the lead's cell.

## Approaches considered

1. **Layout tree, all panes mounted (chosen).** A group stores a nested split
   tree rendered as nested flex boxes. Any shape works, drop-on-edge is
   natural, and the layout is plain data that is easy to persist. Most work:
   drop zones, resize, per-pane footer.
2. **Fixed layouts with slots.** Pick one of a few shapes and drag tabs into
   slots. Faster, but cannot make arbitrary shapes and feels less like
   dragging tabs into place. Rejected.
3. **Native window management in Rust/Tauri.** Heavy and fights the web UI.
   Rejected without prototyping.

## Design

**Data.** A group is `{ id, tree }` where `tree` is either a leaf
`{ agentId }` or a split `{ dir: 'row' | 'col', ratio, a, b }`. Per project:
`groups: Group[]`. Invariants: leaves ≤ 4, each agent in at most one leaf
across all groups, a group has ≥ 2 leaves. Pure functions on the tree (insert
at edge, swap, remove, normalize, serialize) live in their own module with
unit tests; no Angular in them.

**Persistence.** Stored on the `Workspace` in `hmux-core` and sent to the UI with
the workspace DTO. UI changes go through a command and emit
`workspaces-changed` like renames do. Agents that no longer exist are pruned
on load.

**UI.**
- A `GroupViewComponent` renders the tree. Each leaf hosts the existing
  terminal or chat pane for its agent, plus a per-pane status line and
  footer.
- `app.component.ts` keeps a `focusedCell` signal. Anything that read
  `selectedAgent()` for pane-level behaviour reads the focused cell's agent
  instead; solo tabs behave as today.
- Drag and drop on tabs and panes shows drop zones (edge highlights, center
  swap). Dragging a tab out of a cluster onto the strip ungroups it.
- Dividers are draggable (mouse only for now); panes refit on change.

**Out of scope but noted for later.** Keyboard shortcuts to move focus
between panes, a "group all open tabs" command, and layout presets.

## Left to the builder

- Strip styling for the group cluster.
- Divider and drop-zone visuals, and the minimum pane size.
- Reattach polish if returning to a group feels slow.
- Keyboard shortcuts for pane focus (suggest ⌘⌥+arrows, check conflicts in
  `shortcuts.ts`).
- Test plan: unit tests for the tree module; component tests for drag/drop;
  a QA checklist entry in `docs/qa/QA.md`.
