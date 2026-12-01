# Home Workspace Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** hmux always has a built-in **Home** workspace at `~`, first in the project list, that can't be renamed, removed or moved.

**Architecture:** Home is detected by path. `Store` learns the home dir (not persisted) via `ensure_home`, which runs at startup: it adopts an existing `~` workspace or creates one, renames it "Home" and moves it to index 0. Store and AppState guards refuse rename, remove and reorder-away. `WorkspaceDto.isHome` drives the UI: a house tile in the project dropdown and the palette, and a Reveal-only menu.

**Tech Stack:** Rust (`hmux-core` crate, Tauri 2 `src-tauri`), Angular 22 zoneless + Vitest (`ui/`).

**Spec:** `docs/superpowers/specs/2026-12-01-hmux-home-workspace-design.md`

## Global Constraints

- The Home workspace name is exactly `"Home"`.
- Home is identified only by canonical path == canonical home dir. No persisted flag; `store.json` format unchanged.
- An adopted `~` workspace keeps its `id`, `agents` and `last_agent_id`.
- Startup must not fail if Home can't be ensured. Log it and continue (the first-run card remains the fallback).
- Never kill an agent's tmux session as part of a refused Home removal.
- Tests never read the real home dir: pass a tempdir to `ensure_home`.
- Rust tests: `cargo test -p hmux-core` / `cargo test -p hmux` (src-tauri). UI tests: `cd ui && npx vitest run <file>`.

## Review Focus

1. **Remove Home while its agents run.** Expect an error before any session is killed, with agents untouched. Pinned in Task 2 (`remove_home_refused_keeps_agents`).
2. **Startup with an old store whose `~` workspace sits in the middle and is named "sambailey".** Expect it to become "Home" at index 0 with the same id and agents. Pinned in Task 1 (`ensure_home_adopts_existing`).
3. **A stored `~` path that isn't canonical** (e.g. a symlinked home or a trailing slash in old data). It must still be adopted, not duplicated. Pinned in Task 1 (`ensure_home_adopts_symlinked_path`).
4. **The UI sends a reorder with Home not first.** Expect Home forced back to index 0, and the rest in the given order. Pinned in Task 1 (`reorder_keeps_home_first`).
5. **Relaunch with Home already first.** `ensure_home` makes no change and doesn't save. Pinned in Task 1 (`ensure_home_idempotent`).

---

### Task 1: Store — `ensure_home`, `is_home`, guards

**Files:**
- Modify: `crates/hmux-core/src/store.rs` (`Store` struct ~L116, `add_workspace` ~L225, `rename_workspace` ~L273, `reorder_workspaces` ~L283; tests module)

**Interfaces:**
- Produces:
  - `pub const HOME_WORKSPACE_NAME: &str = "Home";`
  - `Store` gains a private field `home_dir: Option<PathBuf>` (canonical; `None` until `ensure_home`). `Store::load` sets it to `None`.
  - `pub fn ensure_home(&mut self, home: &Path) -> anyhow::Result<bool>`: true when the store changed.
  - `pub fn is_home(&self, ws: &Workspace) -> bool`: false when `home_dir` is `None`.
  - `pub fn home_id(&self) -> Option<WorkspaceId>`
  - `rename_workspace` errors on Home with the message `"the Home workspace can't be renamed"`.
  - `reorder_workspaces` keeps Home at index 0 after applying the permutation.

- [ ] **Step 1: Write failing tests** in the `store.rs` tests module (use the existing `tempfile`/`Store::load` helpers):

```rust
#[test] fn ensure_home_creates() {
    // empty store; ensure_home(home) -> Ok(true); 1 workspace, name "Home",
    // path == canonicalize(home), is_home(&ws[0]) true, home_id() == Some(ws[0].id)
}
#[test] fn ensure_home_adopts_existing() {
    // add "proj" (dir A), then "sambailey" (home dir) with one agent, then "other" (dir B),
    // last_agent_id set on the home one; ensure_home(home) -> Ok(true);
    // workspaces[0].id == old home id, name == "Home", agents.len() == 1,
    // last_agent_id kept; remaining order is proj, other; len == 3
}
#[test] fn ensure_home_adopts_symlinked_path() {
    // home = tempdir/real; link = tempdir/link -> real (std::os::unix::fs::symlink);
    // push a Workspace with path = link directly (simulating old non-canonical data);
    // ensure_home(&real) -> workspaces.len() == 1, is_home(&ws[0])
}
#[test] fn ensure_home_idempotent() {
    // ensure_home twice -> first Ok(true), second Ok(false)
}
#[test] fn rename_home_errors() {
    // after ensure_home: rename_workspace(home_id, "X") is Err containing "can't be renamed";
    // name still "Home"; renaming a non-home workspace still works
}
#[test] fn reorder_keeps_home_first() {
    // ensure_home + add A, B; reorder_workspaces(&[B, home, A]) -> order == [home, B, A]
}
#[test] fn is_home_false_before_ensure() {
    // add a workspace at the home dir without ensure_home -> is_home false, home_id None
}
```

- [ ] **Step 2: Run them, expect FAIL** (missing functions).

Run: `cargo test -p hmux-core store::tests::ensure_home store::tests::rename_home store::tests::reorder_keeps store::tests::is_home`
Expected: compile errors for `ensure_home` / `is_home` / `home_id`.

- [ ] **Step 3: Implement.**
  - Pull the "same canonical path" lookup out of `add_workspace` into `fn position_by_path(&self, canon: &Path) -> Option<usize>` and use it in both places.
  - `ensure_home`: canonicalize `home` (error if that fails), store it in `home_dir`, find or push the workspace (push uses `HOME_WORKSPACE_NAME`), set the name to `HOME_WORKSPACE_NAME`, and move it to index 0 (`remove` + `insert(0, …)`). Return whether the name, position or count changed.
  - `is_home`: `w.path == home || canonicalize(&w.path) == home`.
  - The guard in `rename_workspace` runs before validation.
  - In `reorder_workspaces`, after the push loop, move the Home workspace to the front if it isn't there.

- [ ] **Step 4: Run, expect PASS.** `cargo test -p hmux-core` — all store tests green.

- [ ] **Step 5: Commit** `feat(store): Home workspace at ~ (ensure_home, guards)`

---

### Task 2: Backend wiring — startup, remove guard, DTO

**Files:**
- Modify: `src-tauri/src/lib.rs` (~L119, after `Store::load` + reconcile)
- Modify: `src-tauri/src/app_state.rs` (`remove_workspace` ~L702; tests module ~L1028)
- Modify: `src-tauri/src/commands.rs` (`WorkspaceDto` ~L70, `state_dto` ~L127, `workspace_dto` ~L219; tests)

**Interfaces:**
- Consumes: `Store::ensure_home`, `Store::is_home`, `Store::home_id` (Task 1).
- Produces:
  - `WorkspaceDto.is_home: bool` (serde camelCase → `isHome`).
  - `AppState::remove_workspace` returns `Err("the Home workspace can't be removed")` for Home.

- [ ] **Step 1: Write failing tests.**
  - `app_state.rs`: `remove_home_refused_keeps_agents`. Build a core on a tempdir store and call `ensure_home(tempdir_home)`. Add an agent to Home and remove the workspace. Assert `Err` containing "can't be removed", that the workspace and its agent still exist, and that no `agent-removed` / `workspace-removed` event reached the sink. Follow the existing remove_workspace test's sink and tmux setup.
  - `commands.rs`: `state_dto_marks_home`. A store with `ensure_home(dir)` plus one other workspace gives `state_dto(&store).workspaces[0].is_home == true` and `[1].is_home == false`.

- [ ] **Step 2: Run, expect FAIL.** `cargo test -p hmux remove_home_refused state_dto_marks_home`

- [ ] **Step 3: Implement.**
  - `WorkspaceDto` gets `is_home`. Replace the `From<&Workspace>` uses in `state_dto` and `workspace_dto` with a constructor that takes `is_home` from `store.is_home(w)`. Keep `From` only if other callers need it, with `is_home: false`.
  - The guard in `AppState::remove_workspace` goes at the top, inside the first store lock and before any detach or kill.
  - `lib.rs`: after the reconcile block, `if let Some(home) = dirs::home_dir()` call `store.ensure_home(&home)`. On `Ok(true)` save and log `"home workspace ensured"`. On `Err` log `"home workspace skipped: {e:#}"` and continue.

- [ ] **Step 4: Run, expect PASS.** `cargo test -p hmux` — whole src-tauri suite green. Fix any test that constructs `WorkspaceDto` literals by adding `is_home: false`.

- [ ] **Step 5: Commit** `feat: ensure Home at startup; refuse removing it; isHome in DTO`

---

### Task 3: UI — house tile, Reveal-only menu, palette, mock

**Files:**
- Modify: `ui/src/app/api.service.ts` (`WorkspaceDto` ~L187)
- Modify: `ui/src/app/project-menu.component.ts` (row template ~L67–113, `Row`, `rows`)
- Modify: `ui/src/app/workspace-menu.service.ts` (`open`)
- Modify: `ui/src/app/command-palette.component.ts` (`icon` union ~L22 and its `@switch`)
- Modify: `ui/src/app/app.component.ts` (palette `projects` ~L682)
- Modify: `ui/src/app/mock-api.ts` (`initialState`, `renameWorkspace`, `removeWorkspace`, `reorderWorkspaces`)
- Test: `ui/src/app/project-menu.component.spec.ts`, `ui/src/app/workspace-menu.service.spec.ts`, `ui/src/app/app.component.spec.ts`

**Interfaces:**
- Consumes: `isHome` on `WorkspaceDto` (Task 2).
- Produces: `WorkspaceDto.isHome?: boolean`; palette icon `'home'`.

- [ ] **Step 1: Write failing tests.**
  - `project-menu.component.spec.ts`, `home row shows house tile and separator`. With workspaces `[{…, isHome: true, name: 'Home'}, {…, name: 'Remux'}]`, open the panel. The first row's `.tile` has class `home`, contains an `svg` and has no text "Ho". A `.sep.home-sep` element sits directly after the first row. The second row's tile text is `Re`. Also: with only Home, there is no `.home-sep`.
  - `workspace-menu.service.spec.ts`, `home menu offers Reveal only`. `open({…, isHome: true}, handlers)` builds exactly one `MenuItem` with id `reveal` and no separator. Mirror the existing "builds Rename, Reveal…" test's Menu mocks.
  - `app.component.spec.ts`, `palette shows Home with the home icon`. The palette project entry for an `isHome` workspace has `icon: 'home'` and no `tile`.

- [ ] **Step 2: Run, expect FAIL.**
`cd ui && npx vitest run src/app/project-menu.component.spec.ts src/app/workspace-menu.service.spec.ts src/app/app.component.spec.ts`

- [ ] **Step 3: Implement.**
  - `Row.home: boolean`. The template renders `<span class="tile home">` with a house SVG (24×24 viewBox, stroke style matching the existing tile SVGs) when `r.home`, and adds `<div class="sep home-sep" role="presentation">` after that row when more rows follow.
  - The "…" button `title` is `"Reveal in Finder"` for Home.
  - `WorkspaceMenuService.open`: when `ws.isHome`, the items are `[reveal]` only.
  - The palette: add `'home'` to the icon union plus its SVG case. Projects map `w.isHome ? { icon: 'home' } : { tile: … }`.
  - Mock: in the `default` and `empty` scenarios, put `{ id: 'home', name: 'Home', path: '/Users/you', isHome: true, agents: [], lastAgentId: null }` first. The `'new'` scenario stays empty (it exercises the first-run fallback). Mock `renameWorkspace` and `removeWorkspace` throw for `isHome`. `reorderWorkspaces` moves Home first.

- [ ] **Step 4: Run, expect PASS.** `cd ui && npx vitest run` — the full UI suite. Existing specs that assume `workspaces[0]` is Remux in the mock may need their index or fixture adjusted. Fix the fixtures, not the behaviour.

- [ ] **Step 5: Visual check.** Run mock mode (per `docs/qa/AGENT.md` / the existing mock-screenshot pattern) and open the project dropdown. Expect Home on top with the house tile and the separator, then Remux etc. with ⌥⌘2+.

- [ ] **Step 6: Commit** `feat(ui): Home workspace — house tile, Reveal-only menu`

---

### Task 4: Full suite

- [ ] **Step 1:** `cargo test --workspace` and `cd ui && npx vitest run`. All green.
- [ ] **Step 2:** Don't run `scripts/e2e-phase1.sh` without asking the owner first (it quits the running hmux). Flag that its workspace-index assumptions may shift now that Home is first.
