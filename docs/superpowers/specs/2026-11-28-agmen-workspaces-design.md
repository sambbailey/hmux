# Agmen — Workspaces Side Rail (Phase 3) — Design

*Date: 2026-11-28 · Status: approved by owner · Parent spec: `2026-11-28-agmen-design.md`*

## 1. Intent

Agmen currently shows a single workspace (project). The UI is hard-wired to `workspaces[0]`, and once one exists there is no way to add another. The owner runs about 5 projects at once and wants **each project as its own separated area**: one project on screen at a time, a quick way to switch, and clear signals when another project needs attention.

**Success:** the owner keeps Remux, Scran, Census and others open in Agmen at once and switches between them instantly. They can see at a glance which projects are busy, which are waiting on them and which have finished, and they never lose track of an agent in a project they aren't looking at.

## 2. Goals, non-goals, anti-goals

**Goals**
- A **side rail**, a narrow vertical strip on the far left with one tile per workspace.
- **Active states** on each tile showing what that project's agents are doing (§5.2).
- Selecting a tile turns the sidebar and pane area into that project. Each workspace remembers its last-selected agent.
- Add a workspace with a native folder picker, from the rail's ＋ and from the first-run card.
- Right-click a tile for Rename, Reveal in Finder and Remove Project (with confirmation).
- **⌘1–⌘9** select the Nth agent (tab) in the current workspace (sidebar order). **⌥⌘1–⌥⌘9** switch to the Nth workspace (rail order) (swapped 2026-11-30 at owner's request: ⌘N picks tabs in the current workspace). Owner's choice (⌘⇧3/4/5 are macOS screenshot shortcuts).
- Drag tiles to reorder.
- Banner click switches to the right workspace and agent.

**Non-goals (this phase)**
- Split panes inside a workspace (next phase).
- A cross-workspace "Needs you" inbox panel. The rail badges cover this for now.
- Per-workspace settings: agent command, flags, colour picker, emoji.
- Showing two workspaces side by side.

**Anti-goals**
- Switching workspaces must never stop, restart or disturb agents. Their tmux sessions keep running untouched.
- An agent in a hidden workspace that needs the owner must never go unnoticed. The rail badge plus the banner must always show it.
- Removing a workspace must never touch the project's files on disk.

## 3. Constraints

Same stack and rules as the parent spec and Phase 1/2: Tauri 2 (Rust) + Angular 22 zoneless + xterm.js + tmux on the private `agmen` socket, with Claude Code hooks for status. Keep the current dark visual language (CSS tokens in `ui/src/styles.css`).

The backend already models many workspaces (`Store.workspaces`, per-workspace agent sessions `agm-<ws>-<agent>`). `create_workspace` exists.

## 4. Approaches

| Option | Trade-off | Decision |
|---|---|---|
| A. Tree sidebar (all projects and agents in one collapsible list) | Nothing hidden, but long and projects don't feel separate | Rejected |
| **B. Side rail switcher (one project on screen, rail of tiles)** | Projects feel separate, rail still signals other projects; can't see two projects at once | **Chosen by owner** |
| C. Project tabs across the top | Familiar, but cramped with 5+ projects × agents | Rejected |

Implementation approach: build on the existing multi-workspace backend. Add UI plus a few small commands. No data or tmux rework. This was the one sensible way.

## 5. Design

### 5.1 Layout

```
┌────┬──────────────┬─────────────────────────────┐
│ RX │ REMUX        │ ● agent 1  Idle             │
│ ●  │ ~/Dev/Remux  │                             │
│ SC │ AGENTS     + │   [ agent 1 terminal ]      │
│ ⚠2 │ ● agent 1    │                             │
│ CE │ ● agent 2    │                             │
│ ＋ │              │                             │
│    │ v0.1.0·sha   │                             │
└────┴──────────────┴─────────────────────────────┘
```

- Rail: about 56px wide, the same dark surface as the sidebar or slightly darker, full height. The top respects the macOS overlay title bar and traffic lights (the rail starts below them, or the traffic lights sit above the rail's first tile).
- Tile: a 36px rounded square showing the workspace's **initials**: the first letters of the first two words ("bailey wedding" → "BW"), or the first two letters of a single-word name ("Remux" → "Re"). The background colour is chosen deterministically from a hash of the workspace id, from a fixed palette of 8 muted hues that read on dark. Hover shows a tooltip with the full name.
- **Selected** tile: a brighter outline and a short vertical pill indicator at the rail's left edge (Slack/Discord style).
- ＋ tile at the end of the list adds a workspace.
- The sidebar shows the selected workspace (name, path, agents list, + New agent), as it does today.

### 5.2 Active states (per tile, aggregated over that workspace's agents)

| State | When | Visual |
|---|---|---|
| **Needs you** | ≥1 agent `needs_you` | Amber count badge at the top-right corner (e.g. "2"), with the gentle pulse already used for needs-you dots (respects reduced motion) |
| **Done (unseen)** | no needs-you, ≥1 agent `done` | Small green dot at the top-right corner |
| **Working** | no needs-you/done, ≥1 agent `running` | Subtle blue activity ring around the tile (slow rotating arc or soft glow; static under reduced motion) |
| **Quiet** | everything else (idle/stopped/no agents) | Plain tile |

Priority: Needs you > Done > Working > Quiet. The **selected** treatment combines with any of these. The rail also shows states for the selected workspace, for consistency. The tray and Dock badge stay as they are, a total needs-you count across all workspaces.

### 5.3 Behaviour

- **Shortcuts:** handled at the window level *before* xterm.js sees the key (xterm must not swallow them). ⌘1–9 → agent N in the current workspace. ⌥⌘1–9 → workspace N (swapped 2026-11-30 at owner's request: ⌘N picks tabs in the current workspace). Out-of-range numbers do nothing. Number keys are matched by physical key code (`Digit1`…`Digit9`) so ⌥ doesn't turn them into symbols (⌥1 = ¡ on US layouts).
- **Switch:** click a tile or press ⌥⌘N (N = 1–9, by rail order). The sidebar and pane switch to that workspace. Its last-selected agent re-attaches (the existing pane attach/detach logic). The previously shown pane detaches, and its tmux session keeps running.
- **Remembered selection:** per workspace, the last-selected agent id is kept in memory and persisted in the store (`Workspace.last_agent_id: Option<AgentId>`), so a relaunch restores it. The selected workspace is persisted too (`Store.selected_workspace_id`).
- **Banner click / `focus-agent` event:** switch to that agent's workspace, then select the agent.
- **Add workspace:** ＋ or first-run → native folder picker (`tauri-plugin-dialog` `open({directory:true})`). The name defaults to the folder's base name. Create it, then switch to it. If the folder is already a workspace, switch to the existing one instead of duplicating it.
- **Rename:** inline edit in the sidebar header (same pattern as agent rename), triggered from the tile's context menu. The name is trimmed, 1–40 characters.
- **Reveal in Finder:** opens the workspace folder (`tauri-plugin-opener` `revealItemInDir` or `open`).
- **Remove Project:** native confirm "Remove Scran from Agmen? Its N agents will be stopped. Files on disk are not touched." On confirm: stop and kill all its agents' tmux sessions, delete the workspace from the store, then select the next workspace (or show the first-run card if none remain).
- **Reorder:** drag a tile within the rail. The order is persisted (the store vector order).
- **Empty workspace:** the existing "No agents yet" empty state.

### 5.4 Backend additions

- Commands: `remove_workspace(workspace_id)`, `rename_workspace(workspace_id, name)`, `reorder_workspaces(ids: Vec<String>)`, `select_workspace(workspace_id)`, `set_last_agent(workspace_id, agent_id)` (or fold it into `set_focused_agent`).
- Events: `workspace-added`, `workspace-removed`, `workspace-updated` (rename/reorder), or one `state-changed` that makes the UI refetch `get_state`. That choice is left to the builder.
- `StateDto` gains `selectedWorkspaceId` and per-workspace `lastAgentId`.
- `create_workspace`: dedupe by canonical path.

### 5.5 Decisions from the builder review *(designer's calls unless marked)*

- **Focus and banners across workspaces.** "Focused agent" = the selected agent of the selected workspace, and nothing else. Switching workspace sets the backend focused agent to that workspace's last agent (or none). Agents in hidden workspaces are never focused, so their needs-you/done banners always fire, and the existing suppression rule (focused agent and app active) is unchanged. The tray and Dock count is already a total over the whole store.
- **"Done (unseen)" clears per agent**, only when that agent is viewed (the existing `on_viewed` rule). Selecting a workspace views only its last agent. A workspace's green dot stays until each of its done agents has been viewed.
- **Persistence:** `selected_workspace_id` and `last_agent_id` are saved on change (small JSON writes are fine). Both use `#[serde(default)]`. Stale ids (removed workspace or agent) fall back to the first workspace and its first agent.
- **Remove Project** is one backend command that, for each agent, does what `remove_agent` does (detach its pane, kill its tmux session, emit `agent-removed`), then deletes the workspace and emits `workspace-removed`. Session-kill failures are logged and don't block removal. The confirm text names the count, and when any agent is running or needs you, adds "N are still working."
- **Paths:** the picked folder is canonicalized (`std::fs::canonicalize`) and stored canonical. Dedupe compares canonical paths. The sidebar shows it with `~` for the home directory.
- **First-run card:** the typed name and path fields are replaced by a single **Choose folder…** button that opens the picker. The old form and its tests go.
- **Shortcuts implementation:** xterm's `attachCustomKeyEventHandler` returns false for these combos (so the terminal never consumes them), plus one window-level keydown handler. They fire everywhere except while a text input (inline rename) has focus.
- **Pane on switch:** the xterm pane is unmounted and remounted. tmux repaints the screen on attach, which is acceptable. No hidden live terminals.
- **Tile context menu** uses the native menu (same as `AgentMenuService`). The ＋ tile is not draggable.
- **Mock mode** gains 3 workspaces with mixed states, for screenshots.

## 6. Left to the builder

- Exact tile colour palette, initials algorithm details, ring animation style (within §5.1–5.2).
- Event granularity (§5.4).
- Drag-to-reorder implementation (CDK drag-drop or native HTML5 DnD).
- Whether the Reveal in Finder item uses the opener plugin or a shell `open -R`.
- Test strategy, following the existing patterns: Rust unit and integration tests on private tmux sockets, Vitest specs with mocked API, mock-mode screenshots for visual checks.
