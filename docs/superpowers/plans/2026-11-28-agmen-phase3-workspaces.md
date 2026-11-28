# Agmen Phase 3 — Workspaces Side Rail — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Multiple workspaces as separated areas: a side rail of project tiles with active states, switching with ⌘1–9, agent switching with ⌥⌘1–9, add via folder picker, and rename/reveal/remove via right-click.

**Architecture:** The store gains selection, per-workspace last-agent, path dedupe and workspace mutations. Tauri gets the matching commands and events. The UI adds a `WorkspaceRailComponent` (pure state helpers plus native context menu), a keyboard-shortcut matcher wired before xterm, and app-level workspace selection. Agents and tmux are untouched by switching.

**Tech Stack:** existing: Rust/Tauri 2.12, Angular 22 zoneless + Vitest, xterm.js 6, tmux. New: `tauri-plugin-opener` 2 (reveal in Finder). `tauri-plugin-dialog` (already present) is used for `open({directory:true})`.

**Spec:** `docs/superpowers/specs/2026-11-28-agmen-workspaces-design.md` (approved). Parent: `docs/superpowers/specs/2026-11-28-agmen-design.md`.

## Global Constraints

- Switching workspaces never stops, restarts or signals agents. Only the pane attach/detach happens.
- "Focused agent" = the selected agent of the selected workspace only. Banner suppression rule is unchanged.
- Tray and Dock count = total needs-you across all workspaces (unchanged).
- Removing a workspace never touches files on disk.
- Shortcuts: ⌘1–9 → workspace N. ⌥⌘1–9 → agent N in the current workspace. Match on `KeyboardEvent.code` `Digit1`…`Digit9`. They don't fire while a text input/textarea other than xterm's helper textarea has focus.
- Rail tile states, by priority: `needs_you` (amber count badge) > `done` (green dot) > `working` (blue ring) > `quiet`. Reduced motion → no animation.
- Names are trimmed, 1–40 characters (same rule as agent rename).
- Tests never use the real `agmen` tmux socket or the real `~/.claude/settings.json`. Commit messages end with a blank line and `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## Review Focus

1. **A stale `selected_workspace_id` or `last_agent_id`** after a removal or a hand-edited store must fall back to the first workspace and agent, never a blank screen. Test: Task 1 `resolve_selection_falls_back`.
2. **Adding the same folder twice** (including via a symlink or trailing slash) switches to the existing workspace, with no duplicate. Test: Task 1 `add_dedupes_canonical_path`.
3. **Removing the workspace currently on screen** detaches its pane, kills its sessions, emits `agent-removed` per agent, and selects the next workspace (or the first-run card). Tests: Task 2 `remove_selected_workspace_selects_next`, and Task 4 spec `removing_current_workspace_selects_next`.
4. **A banner click for an agent in a hidden workspace** switches workspace and then selects that agent. Test: Task 4 `focus_event_switches_workspace`.
5. **⌘/⌥⌘ digits while typing in the terminal** switch, with the terminal never receiving the keystroke. Typing digits without modifiers still reaches the terminal. Tests: Task 3 `matchShortcut` table, Task 4 `terminal_ignores_shortcut_keys`.

---

## File Structure

```
crates/agmen-core/src/store.rs            # + selection, last_agent, dedupe, workspace mutations
src-tauri/src/commands.rs                 # + workspace commands, DTO fields
src-tauri/src/app_state.rs                # + remove_workspace / select_workspace logic, tests
src-tauri/src/hooks_runtime.rs            # EventSink + workspace_removed / workspaces_changed
src-tauri/Cargo.toml, capabilities/default.json, lib.rs   # opener plugin + permissions
ui/src/app/rail.ts (+ rail.spec.ts)       # pure: railState, initials, tileColour
ui/src/app/workspace-rail.component.ts (+ spec)
ui/src/app/workspace-menu.service.ts      # native tile context menu + remove confirm
ui/src/app/shortcuts.ts (+ spec)          # matchShortcut
ui/src/app/api.service.ts, mock-api.ts    # new methods/events; 3 mock workspaces
ui/src/app/app.component.ts (+ spec)      # selection, switching, first-run picker, rename, remove
ui/src/app/terminal-pane.component.ts     # xterm custom key handler uses matchShortcut
```

---

### Task 1: Store — selection, last agent, dedupe, mutations

**Files:** `crates/agmen-core/src/store.rs` (+ its tests)

**Interfaces — Produces:**
- `Workspace.last_agent_id: Option<AgentId>` (`#[serde(default)]`). `StoreFile.selected_workspace_id: Option<WorkspaceId>` (`#[serde(default)]`), exposed as `Store.selected_workspace_id`.
- `pub fn add_workspace(&mut self, name: &str, path: &Path) -> anyhow::Result<(WorkspaceId, bool)>`: canonicalizes `path`, and returns the existing id with `false` if any workspace's canonical path matches, otherwise creates it (stores the canonical path) and returns `true`. **The signature change ripples to callers. Update them.**
- `pub fn remove_workspace(&mut self, id: &WorkspaceId) -> Option<Workspace>`. If it was selected, `selected_workspace_id` becomes the next workspace at the same index, else the previous one, else `None`.
- `pub fn rename_workspace(&mut self, id: &WorkspaceId, name: &str) -> anyhow::Result<()>` uses the same trim and 1–40 character rule as agent rename (reuse that validator).
- `pub fn reorder_workspaces(&mut self, ids: &[WorkspaceId]) -> anyhow::Result<()>` fails unless `ids` is exactly a permutation of the current ids.
- `pub fn select_workspace(&mut self, id: &WorkspaceId) -> anyhow::Result<()>`. `pub fn set_last_agent(&mut self, ws: &WorkspaceId, agent: Option<&AgentId>)`.
- `pub fn resolve_selection(&self) -> (Option<WorkspaceId>, Option<AgentId>)` returns the selected workspace if it exists, else the first workspace. The agent is its `last_agent_id` if that agent still exists in it, else the first agent, else `None`.
- `remove_agent` also clears `last_agent_id` when it points at the removed agent.

- [ ] **Step 1: Failing tests:** `add_dedupes_canonical_path` (same dir via `dir`, `dir/`, and a symlink → one workspace; second call returns `false`), `add_stores_canonical_path`, `remove_workspace_moves_selection` (select middle of 3 → remove → next selected; remove last → previous; remove only → None), `rename_workspace_validates` (`""`/41 chars → Err; `"  X "` → `"X"`), `reorder_requires_permutation`, `resolve_selection_falls_back` (stale selected id → first workspace; stale last agent → first agent; empty → (None, None)), `remove_agent_clears_last_agent`, `old_store_file_loads` (JSON without new fields loads with defaults).
- [ ] **Step 2:** `cargo test -p agmen-core store` → FAIL. **Step 3:** Implement and fix callers. **Step 4:** `cargo test --workspace` → PASS.
- [ ] **Step 5: Commit** `feat(core): workspace selection, dedupe and mutations`

---

### Task 2: Tauri commands, events, opener plugin

**Files:** `src-tauri/src/{commands.rs, app_state.rs, hooks_runtime.rs, lib.rs}`, `src-tauri/Cargo.toml`, `src-tauri/capabilities/default.json`

**Interfaces:**
- Consumes: Task 1.
- Produces (names exact — the UI depends on them):
  - `WorkspaceDto` + `lastAgentId: Option<String>`. `StateDto` + `selectedWorkspaceId: Option<String>`, filled from `resolve_selection()` (so both are always valid).
  - `create_workspace(name, path) -> WorkspaceDto`: if `name` is empty, it uses the folder base name. On a dedupe hit it returns the existing workspace. It always selects the result and emits `workspaces-changed`.
  - `select_workspace(workspace_id)`: persists, sets the backend focused agent to `resolve_selection().1` (marking that agent viewed via the existing focus path), emits `workspaces-changed`.
  - `set_focused_agent(agent_id)` (existing): additionally records `last_agent_id` for that agent's workspace (persisted).
  - `rename_workspace(workspace_id, name) -> WorkspaceDto`, `reorder_workspaces(ids: Vec<String>)`: persist, emit `workspaces-changed`.
  - `remove_workspace(workspace_id)`: under one store lock, for each agent detach its pane, `kill_session_if_exists` (log failures, continue), `sink.agent_removed(id)`. Then remove the workspace, persist, `sink.workspace_removed(id)`, and emit `workspaces-changed`. Tray and Dock counts refresh.
  - `reveal_workspace(workspace_id)` uses `tauri-plugin-opener` `reveal_item_in_dir(path)`.
  - `EventSink` gains `fn workspace_removed(&mut self, _id: &str) {}` and `fn workspaces_changed(&mut self) {}`. `AppSink` emits `workspace-removed {workspaceId}` and `workspaces-changed {}`.
  - Capabilities: add `opener:allow-reveal-item-in-dir` and `dialog:allow-open`.

- [ ] **Step 1: Failing tests** (`app_state.rs` actions module, private tmux socket, `RecSink` extended): `remove_workspace_kills_sessions_and_emits` (2 agents with live sessions → sessions gone, `Removed(a1)`, `Removed(a2)`, `WorkspaceRemoved(w)` in order), `remove_selected_workspace_selects_next`, `remove_workspace_survives_kill_failure` (session already gone → still removed), `select_workspace_focuses_last_agent` (Done last agent becomes Idle after select with app active), `set_focused_agent_records_last_agent`, `create_workspace_dedupe_returns_existing`, `state_dto_has_valid_selection`.
- [ ] **Step 2:** FAIL. **Step 3:** Implement and register commands and the plugin. **Step 4:** `cargo test --workspace` PASS.
- [ ] **Step 5: Commit** `feat(app): workspace commands and events`

---

### Task 3: Rail helpers, shortcut matcher, rail component, tile menu

**Files:** `ui/src/app/rail.ts`, `shortcuts.ts`, `workspace-rail.component.ts`, `workspace-menu.service.ts` (+ specs). UI only. Uses Task 2 names via `AgmenApi` (add the methods in Task 4; mock them in specs here).

**Interfaces — Produces:**
- `rail.ts`: `type RailState = 'needs_you' | 'done' | 'working' | 'quiet'`. `railState(agents: AgentDto[]): { state: RailState; needsCount: number }`. `initials(name: string): string` (first letters of the first two words, upper-cased; a single word gives its first two letters, first upper and second lower, so "Remux" → "Re"; empty → "?"). `tileColour(id: string): string` (stable FNV-style hash → one of 8 fixed muted hexes readable on `#1b1c1f`).
- `shortcuts.ts`: `matchShortcut(e: Pick<KeyboardEvent,'code'|'metaKey'|'altKey'|'ctrlKey'|'shiftKey'>): { kind: 'workspace' | 'agent'; index: number } | null`. ⌘+DigitN (no alt/ctrl/shift) → workspace N-1. ⌘+⌥+DigitN (no ctrl/shift) → agent N-1. Otherwise null.
- `<agm-workspace-rail [workspaces] [selectedId] (select)="…" (add)="…" (reorder)="ids" (contextMenu)="ws">`: one tile per workspace (initials, `tileColour`, `title` = full name, `aria-label` with name and state). Selected → left pill indicator and outline. The state visuals follow the spec (amber count badge, green dot, blue ring with a slow rotating arc, all static under `prefers-reduced-motion`). A ＋ tile at the end is not draggable. HTML5 drag-and-drop between workspace tiles emits `reorder` with the new id order.
- `WorkspaceMenuService.open(ws, handlers: { rename(): void; reveal(): void; remove(): void })`: a native `Menu` with "Rename…", "Reveal in Finder", separator, "Remove Project…". `confirmRemove(ws, agents): Promise<boolean>` uses dialog `ask` with "Remove {name} from Agmen? Its {n} agent(s) will be stopped. Files on disk are not touched." plus " {k} are still working." when any agent is running or needs_you. Kind warning. Close menu resources after the popup (same pattern as `AgentMenuService`).

- [ ] **Step 1: Failing specs:** `railState` priority table (needs_you beats done beats running, count of needs_you, empty → quiet). `initials` ("Remux"→"Re", "bailey wedding"→"BW", "  "→"?"). `tileColour` stable for the same id and within the palette. `matchShortcut` table (⌘1 → ws 0, ⌥⌘3 → agent 2, ⌘⇧1 → null, plain Digit1 → null, ⌃⌘1 → null, KeyA → null). Rail component: renders tiles and ＋, the selected class, the badge text "2", a click emits select, a contextmenu emits contextMenu, the ＋ emits add. Menu service: the confirm copy with and without the "still working" suffix.
- [ ] **Step 2:** `npm --prefix ui test -- --watch=false` FAIL. **Step 3:** Implement. **Step 4:** PASS.
- [ ] **Step 5: Commit** `feat(ui): workspace rail, tile menu and shortcut matcher`

---

### Task 4: App integration

**Files:** `ui/src/app/app.component.ts` (+ spec), `api.service.ts`, `mock-api.ts`, `terminal-pane.component.ts` (+ spec)

**Interfaces:**
- Consumes: Tasks 2 and 3.
- `AgmenApi` adds `selectWorkspace(id)`, `renameWorkspace(id, name)`, `reorderWorkspaces(ids)`, `removeWorkspace(id)`, `revealWorkspace(id)`, `pickFolder(): Promise<string | null>` (dialog `open({directory: true, multiple: false})`), `onWorkspacesChanged(cb)`, `onWorkspaceRemoved(cb)`. `createWorkspace(name, path)` stays (name may be `''`).
- App: `selectedWorkspaceId` signal (initialised from `StateDto.selectedWorkspaceId`). `workspace` = the selected workspace. Agent selection initialises from `lastAgentId` (else the first agent). Switching calls `api.selectWorkspace` and re-keys the pane (existing unmount/remount). `workspaces-changed` → refetch `getState` and keep the current selection if it still exists. `focus-agent` → find the agent's workspace, switch if different, select the agent.
- Layout: the rail sits left of the existing sidebar. The rail's top padding clears the overlay title bar/traffic lights (`--titlebar-h`).
- First-run card: the name/path inputs are replaced by a **Choose folder…** button → `pickFolder()` → `createWorkspace('', path)` → select. Cancel does nothing.
- Rail ＋ uses the same flow. Rename: menu "Rename…" → inline edit of the sidebar header name (Enter/blur save, Esc cancel) → `renameWorkspace`. Reveal → `revealWorkspace`. Remove → `confirmRemove` → `removeWorkspace`.
- Shortcuts: a window `keydown` listener (capture phase) → `matchShortcut`. It ignores the event when `document.activeElement` is an `input` or a `textarea` that is not `.xterm-helper-textarea`. On a match it calls `preventDefault()`, then for a workspace index it switches if it exists, and for an agent index it selects the Nth agent of the current workspace if it exists.
- `TerminalPaneComponent`: `term.attachCustomKeyEventHandler(e => matchShortcut(e) === null)` so xterm never consumes shortcut keys.
- Mock mode: 3 workspaces ("Remux" with mixed statuses including needs_you×2, "Scran" with 1 done, "Census" with 1 running), selection and last-agent behaviour, all new methods.

- [ ] **Step 1: Failing specs:** `rail_shows_all_workspaces`, `switching_workspace_shows_its_agents_and_last_agent`, `focus_event_switches_workspace`, `cmd_digit_switches_workspace`, `alt_cmd_digit_selects_agent`, `shortcuts_ignored_while_renaming`, `first_run_choose_folder_creates_and_selects` (pickFolder → path → createWorkspace('', path)), `choose_folder_cancel_does_nothing`, `removing_current_workspace_selects_next`, `rename_workspace_inline`, `terminal_ignores_shortcut_keys` (the custom key handler returns false for ⌘1 and true for plain `a`). Delete specs for the old typed first-run form.
- [ ] **Step 2:** FAIL. **Step 3:** Implement. **Step 4:** `npm --prefix ui test -- --watch=false` and `npm --prefix ui run build` PASS.
- [ ] **Step 5: Commit** `feat(ui): multiple workspaces with side rail and shortcuts`

---

### Task 5: End-to-end check and relaunch

- [ ] **Step 1:** `cargo test --workspace`, the UI tests and `SKIP_REAL_CLAUDE=1 scripts/e2e-phase1.sh` all pass. Update the e2e script only if Phase 3 changed something it asserts.
- [ ] **Step 2:** Mock-mode screenshots (`npm --prefix ui start -- --port 4300`, headless Chrome `?mock=1`, 1280×800 and narrow 900×600), saved to the scratch dir `agmen-shots/p3-*.png`, and inspected: rail states legible, selection clear, no overlap with traffic lights.
- [ ] **Step 3:** `npm run build`, then quit Agmen (`osascript -e 'quit app "Agmen"'`) and reopen the bundle. `events.log` shows startup plus re-attach. The owner's existing Remux workspace and agent are intact (store migrated, agent still running).
- [ ] **Step 4:** Append a "Phase 3" section to `docs/phase2-notes.md` (or create `docs/phase3-notes.md`) listing what shipped and the screenshot paths. **Commit** `docs: phase 3 notes`.
