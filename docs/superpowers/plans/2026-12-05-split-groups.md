# Split Groups Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Let a project show up to 4 agent tabs side by side as saved "groups", built by dragging tabs.

**Architecture:** A group is a persisted layout tree (leaf = agent id, split = row/col + ratio) stored on `Workspace` in `hmux-core` and sent to the UI in `WorkspaceDto`. The UI keeps all tree logic in one pure module, extracts today's single-agent main area into a reusable `hmx-agent-cell`, and renders a group as nested flex boxes of cells. Drag/drop uses pointer events, not HTML5 DnD.

**Tech Stack:** Rust (`hmux-core`, `src-tauri`), Angular signals + vitest (`ng test`), Tauri commands/events.

**Spec:** `docs/superpowers/specs/2026-12-05-split-groups-design.md`

## Global Constraints

- A group has 2 to 4 leaves; a group of 1 dissolves.
- A tab is in at most one group, across all groups of a workspace.
- Only top-level tabs can be grouped (not subagent tabs; teammates are not tabs in `agents`).
- Opening a subagent shows it inside the lead's own cell with a back arrow; cell count never changes.
- Only the focused cell counts as "viewed": `ViewState.focused_agent` is set from the focused cell and the backend `ViewState` is not changed.
- Clicking a tab outside a group shows it full-screen and leaves the group intact; clicking a member shows the group with that cell focused.
- Hidden group members unmount (terminals reattach on return), as every tab switch does today.
- Name the new concept "cell". `focusedPane` in `app.component.ts` already means a tmux pane inside a team lead; do not reuse it.
- Old saved state without groups must load: `#[serde(default)] groups`.
- Dividers are mouse-only. No new keyboard shortcuts (⌥⌘←/→ is taken by teammate nav).
- Run `cargo test --workspace` and `npm --prefix ui test -- --watch=false` per task for the side it touches; the full `npm test` once at the end.

## Review Focus

- Agent removed (closed, workspace removed) while it is a leaf: group prunes or dissolves, and focus moves to the neighbour. Tested in Tasks 1 and 5.
- Saved groups mention an agent that no longer exists, or a stale/duplicate agent: load prunes them, never crashes. Task 1.
- Four terminals created at once: only the focused cell takes keyboard focus. Task 5.
- Restarting one member reattaches only that cell. Task 5.
- Dropping onto your own cell, a 5th tab, a subagent tab, or a tab from another workspace changes nothing. Task 3.

---

### Task 1: Group model, validation and pruning in `hmux-core`

**Files:**
- Modify: `crates/hmux-core/src/store.rs` (types near `Workspace`, ~line 213; `remove_agent` ~line 774; load/reconcile path)
- Test: tests module in the same file

**Interfaces:**
- Produces: `pub struct Group { pub id: String, pub tree: LayoutNode }`; `pub enum LayoutNode { Leaf { agent_id: AgentId }, Split { dir: SplitDir, ratio: f32, a: Box<LayoutNode>, b: Box<LayoutNode> } }`; `pub enum SplitDir { Row, Col }`. Serde: `LayoutNode` tagged by `type` (`leaf` / `split`), camelCase fields, `SplitDir` lowercase.
- Produces: `Workspace.groups: Vec<Group>` (`#[serde(default)]`); `Store::set_groups(&mut self, ws: &WorkspaceId, groups: Vec<Group>) -> anyhow::Result<()>`; `LayoutNode::leaves(&self) -> Vec<&AgentId>`; `LayoutNode::without(self, id: &AgentId) -> Option<LayoutNode>` (removes a leaf, collapsing its parent, `None` if the tree is empty).

- [ ] **Step 1: Write failing tests** in store.rs tests: `set_groups_rejects_more_than_four_leaves`, `set_groups_rejects_one_leaf_group`, `set_groups_rejects_agent_in_two_groups`, `set_groups_rejects_unknown_or_subagent`, `set_groups_rejects_ratio_outside_0_1_to_0_9` (ratio must be within 0.1..=0.9), `remove_agent_collapses_group_and_dissolves_pair`, `load_prunes_groups_naming_missing_agents`, `old_state_file_without_groups_loads`.
- [ ] **Step 2: Run** `cargo test -p hmux-core groups` → FAIL (types missing).
- [ ] **Step 3: Implement** the types above, `set_groups` (validate, then replace), `remove_agent` pruning via `without` and dropping groups under 2 leaves, and a `prune_groups(&mut self)` run wherever the store loads/reconciles (after load, before first use).
- [ ] **Step 4: Run** `cargo test -p hmux-core` → PASS.
- [ ] **Step 5: Commit** `feat(core): split groups model with validation and pruning`.

### Task 2: Backend command, DTO and UI API surface

**Files:**
- Modify: `src-tauri/src/app_state.rs` (next to `rename_workspace`, ~line 560), `src-tauri/src/commands.rs` (`WorkspaceDto` ~line 80 and `WorkspaceDto::of` ~line 195, new command near `reorder_workspaces`), `src-tauri/src/lib.rs` (register near line 517), `ui/src/app/api.service.ts` (`WorkspaceDto` ~line 279, method near `reorderWorkspaces` ~line 761), `ui/src/app/mock-api.ts` (near `reorderWorkspaces` ~line 606)
- Test: `app_state.rs` tests; `ui/src/app/api.service.spec.ts`

**Interfaces:**
- Consumes: Task 1 `Store::set_groups`, `Group`.
- Produces (Rust): `AppState::set_groups(&self, workspace_id: &str, groups: Vec<Group>, sink: &mut impl EventSink) -> anyhow::Result<()>` (persist, then `sink.workspaces_changed()`); command `set_groups(workspace_id: String, groups: Vec<Group>) -> CmdResult<()>`; `WorkspaceDto.groups: Vec<Group>` (camelCase).
- Produces (UI): `export type LayoutNode = { type: 'leaf'; agentId: string } | { type: 'split'; dir: 'row' | 'col'; ratio: number; a: LayoutNode; b: LayoutNode }`; `export interface GroupDto { id: string; tree: LayoutNode }`; `WorkspaceDto.groups: GroupDto[]`; `HmuxApi.setGroups(workspaceId: string, groups: GroupDto[]): Promise<void>` on the real service and the mock (mock validates nothing but stores and emits `workspaces-changed`).

- [ ] **Step 1: Write failing tests**: `set_groups_persists_and_emits_workspaces_changed` (app_state.rs), `workspace_dto_carries_groups`, and a spec in `api.service.spec.ts` that `setGroups` invokes `set_groups` with `{ workspaceId, groups }`.
- [ ] **Step 2: Run** `cargo test -p hmux set_groups` and `npm --prefix ui test -- --watch=false --include='**/api.service.spec.ts'` → FAIL.
- [ ] **Step 3: Implement** the signatures above, mirroring `rename_workspace`'s lock/save/emit pattern.
- [ ] **Step 4: Run** both suites → PASS.
- [ ] **Step 5: Commit** `feat: set_groups command and groups in WorkspaceDto`.

### Task 3: Pure layout module `group-layout.ts`

**Files:**
- Create: `ui/src/app/group-layout.ts`, `ui/src/app/group-layout.spec.ts`

**Interfaces:**
- Consumes: `LayoutNode`, `GroupDto` from Task 2.
- Produces (all pure, no Angular):
  - `type DropZone = 'left' | 'right' | 'top' | 'bottom' | 'center'`
  - `dropZone(rect: {left:number;top:number;width:number;height:number}, x: number, y: number): DropZone` (outer 25% band on each side is an edge zone; otherwise `center`; the nearest edge wins in corners).
  - `leaves(tree: LayoutNode): string[]`
  - `groupOf(groups: GroupDto[], agentId: string): GroupDto | null`
  - `MAX_CELLS = 4`
  - `applyDrop(groups: GroupDto[], drag: string, target: { agentId: string; zone: DropZone }, topLevel: (id: string) => boolean): GroupDto[] | null` — returns the new groups, or `null` for a refused drop. Rules from the spec: target solo + any zone makes a new 2-cell group (edge zone sets side and direction; `center` puts drag on the left); target in a group + edge splits that cell; `center` swaps drag and target (a displaced solo tab leaves the group); a drag from another group moves; refused (`null`) when the result would exceed `MAX_CELLS`, `drag === target.agentId`, or either id is not `topLevel`.
  - `removeFromGroups(groups: GroupDto[], agentId: string): GroupDto[]` (collapse, dissolve groups under 2).
  - `setRatio(tree: LayoutNode, path: ('a'|'b')[], ratio: number): LayoutNode` (clamp 0.1..0.9).
  - `neighbour(tree: LayoutNode, agentId: string): string | null` (the sibling-most leaf, used after a close).
  - `newGroupId(): string`.

- [ ] **Step 1: Write failing tests**, one per rule: `dropZone` edges, centre and corner; `applyDrop` solo+solo right edge gives `{row, a: target, b: drag}`; left edge reverses; top gives `col`; edge on a cell in a 3-leaf group splits only that leaf; `center` swap; swap displaces a solo tab; cross-group move prunes the source and dissolves it at 1; 5th leaf returns `null`; self-drop `null`; non-top-level `null`; `removeFromGroups` dissolves a pair; `setRatio` clamps; `neighbour` picks the sibling.
- [ ] **Step 2: Run** `npm --prefix ui test -- --watch=false --include='**/group-layout.spec.ts'` → FAIL.
- [ ] **Step 3: Implement** the signatures above; keep every function free of mutation.
- [ ] **Step 4: Run** → PASS.
- [ ] **Step 5: Commit** `feat(ui): pure split-group layout logic`.

### Task 4: Extract `hmx-agent-cell` (no behaviour change)

**Files:**
- Create: `ui/src/app/agent-cell.component.ts`, `ui/src/app/agent-cell.component.spec.ts`
- Modify: `ui/src/app/app.component.ts` (the main-area block, ~lines 459-517, and the status-line CSS)

**Interfaces:**
- Produces: `AgentCellComponent` (`selector: 'hmx-agent-cell'`) with inputs `agent: AgentDto` (required), `focused: boolean`, `paneKey: string`, `leadName`, `hasTeammates`, `fontSize`, `theme`, and outputs `login`, `focusCell` (user clicked or typed in the cell). It renders what the block renders today for one agent: per-cell status line (status text, elapsed, bg-tasks menu), then bg-task panel / subagent panel / chat pane / terminal pane, then the model/effort/context footer. The workspace path stays in `app.component.ts` as the one global bar.
- Produces: `focus(): void` on the cell (delegates to its terminal pane), used by the model and effort pickers' `(picked)` handlers.

- [ ] **Step 1: Write failing spec**: the cell renders a terminal pane for a shell agent, a chat pane for `kind: 'acp'`, the footer only when `showsModel(agent)`, and emits `focusCell` on pointerdown.
- [ ] **Step 2: Run** `npm --prefix ui test -- --watch=false --include='**/agent-cell.component.spec.ts'` → FAIL.
- [ ] **Step 3: Move** the markup and the helpers it needs (`showsModel`, `showsEffort`, `showsCtx`, `statusText`, `showDot`, `elapsed`, bg/sub open lookups) into the cell and have `app.component.ts` render one `<hmx-agent-cell>` for a solo selected tab. Keep `paneRef`-based `focusPane()` working through the cell.
- [ ] **Step 4: Run** the full UI suite (`npm --prefix ui test -- --watch=false`) → all existing specs still PASS.
- [ ] **Step 5: Commit** `refactor(ui): extract hmx-agent-cell from the main area`.

### Task 5: Group view, focus and restart wiring

**Files:**
- Create: `ui/src/app/group-view.component.ts`, `ui/src/app/group-view.component.spec.ts`
- Modify: `ui/src/app/app.component.ts`, `ui/src/app/terminal-pane.component.ts` (line ~270), `ui/src/app/terminal-pane.component.spec.ts`

**Interfaces:**
- Consumes: `LayoutNode`, `setRatio`, `leaves` (Task 3); `AgentCellComponent` (Task 4).
- Produces: `GroupViewComponent` (`selector: 'hmx-group-view'`), inputs `group: GroupDto`, `focusedId: string`, `agents: AgentDto[]`, `paneKey: (id: string) => string`; outputs `focusCell(agentId: string)`, `ratioChange({ path: ('a'|'b')[]; ratio: number })`. Dividers drag by pointer events with a 1px visible line and a 6px hit area, minimum cell 160px.
- Produces: `TerminalPaneComponent` input `active = input(true)`; when `false` it neither calls `term.focus()` nor `reportFocus()` on creation or on its focus event.
- `app.component.ts`: `focusedCell` is the existing `selectedId` (the focused member); selecting any member of a group renders `<hmx-group-view>` for it; selecting a non-member renders the solo cell. `api.setFocusedAgent` (existing call) is driven by the focused cell only. Restart bumps `paneGen` for that agent only, so only its cell's key changes.

- [ ] **Step 1: Write failing tests**: terminal pane with `active=false` does not call focus or report focus; group view renders one cell per leaf with the right nesting and `data-cell` attributes; divider drag emits `ratioChange` with a clamped value; with 4 cells only the focused one has `active=true`; app spec: selecting a member shows the group, selecting a non-member shows one cell and leaves `groups` unchanged; restarting a member changes only that member's key.
- [ ] **Step 2: Run** the three specs → FAIL.
- [ ] **Step 3: Implement**. Persist ratio changes through `api.setGroups` (debounced on pointer-up, not per move). Closing or removing a member refocuses `neighbour(tree, id)` before the group is pruned.
- [ ] **Step 4: Run** the full UI suite → PASS.
- [ ] **Step 5: Commit** `feat(ui): render groups as resizable split cells`.

### Task 6: Strip clusters and pointer drag/drop

**Files:**
- Create: `ui/src/app/tab-drag.ts`, `ui/src/app/tab-drag.spec.ts`
- Modify: `ui/src/app/app.component.ts` (tab strip template ~lines 118-260 and styles), `ui/src/app/group-view.component.ts` (data attributes and the drop overlay)

**Interfaces:**
- Consumes: `applyDrop`, `removeFromGroups`, `dropZone`, `groupOf` (Task 3); `api.setGroups` (Task 2).
- Produces: `TabDrag` (`ui/src/app/tab-drag.ts`, injectable, signals): `state(): { agentId: string; x: number; y: number } | null`; `start(agentId: string, ev: PointerEvent): void`; `hit(x: number, y: number): DragTarget` where `DragTarget = { kind: 'cell'; agentId: string; zone: DropZone } | { kind: 'tab'; agentId: string } | { kind: 'strip' } | { kind: 'none' }` (found with `document.elementsFromPoint` and `data-cell`, `data-tab`, `data-strip` attributes); `onDrop` callback receiving the final `DragTarget`. A drag begins after 6px of movement; Escape cancels.
- Strip: a group renders as one cluster element (dashed accent outline plus a small "group" label) around its members' existing tab markup; subagent trays keep rendering under their lead. `kind: 'tab'` drop is treated as `{agentId, zone: 'center'}` on a solo target and as an add-to-group on a grouped target. `kind: 'strip'` calls `removeFromGroups` for the dragged tab. Dropping is refused (no change) for subagent tabs, other-workspace tabs and `null` results from `applyDrop`.

- [ ] **Step 1: Write failing tests**: drag starts only after 6px; `hit` resolves cell, tab, strip, none from stubbed `elementsFromPoint`; Escape cancels with no `setGroups` call; dropping a tab on a solo tab calls `setGroups` with a 2-leaf group; dropping on strip space calls it without the tab; a refused drop makes no call; the strip renders a cluster element per group and none for solo tabs.
- [ ] **Step 2: Run** the new specs and the app spec → FAIL.
- [ ] **Step 3: Implement** with pointer capture on the tab button, a floating ghost label, edge highlights drawn over the hovered cell, and a cluster style that reads clearly different from the subagent tray in dark, light and Nord themes.
- [ ] **Step 4: Run** the full UI suite → PASS.
- [ ] **Step 5: Commit** `feat(ui): drag tabs into groups`.

### Task 7: Remaining single-pane paths and QA list

**Files:**
- Modify: `ui/src/app/app.component.ts` (`onFileDrop` ~line 1842, `focusPane` ~line 1869, ⌘-number/⌘K/`focusAgent`/Board `openTab`/⌘W handlers, `bg.open` note), `docs/qa/QA.md`
- Test: `ui/src/app/app.component.spec.ts`

**Interfaces:**
- Consumes: focused cell from Task 5; `neighbour`, `removeFromGroups` from Task 3.

- [ ] **Step 1: Write failing tests**: a Finder file drop writes to the focused cell's agent (Tauri's drop event carries no cursor position, so "cell under the cursor" from the spec is replaced by "focused cell"); model and effort pickers return keyboard focus to their own cell; ⌘1-9 or ⌘K on a grouped tab shows its group focused on that tab; the Board's `openTab` does the same; ⌘W on the focused cell closes that agent and focuses its neighbour while the group shrinks (dissolving a pair); switching project or opening Board/Git/Settings and coming back restores the group with the same focused cell (via `last_agent_id`).
- [ ] **Step 2: Run** `npm --prefix ui test -- --watch=false --include='**/app.component.spec.ts'` → FAIL.
- [ ] **Step 3: Implement** the handlers; leave `bg.open` global (one background-task panel at a time) and say so in the QA list.
- [ ] **Step 4: Add QA checks** to `docs/qa/QA.md`: build 1+2 and 2×2 layouts, drag-out, drop refusals (5th, subagent), restart one member, close focused member, subagent inside a cell, resize persistence across restart, terminal sizes correct after divider drag, file drop into the focused cell, notifications only for the focused cell.
- [ ] **Step 5: Run** full `npm test` once → PASS, then commit `feat(ui): route per-pane actions through the focused cell; QA checks`.
