# Git View Phase 1 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Make the Git view a place to live: visible ways to branch and switch, stashes and tags in the sidebar, Undo/Redo in the bar, and one place for every message, on the existing backend.

**Architecture:** One small backend change (`switch_branch` gains an optional start point). The UI work splits the over-budget `git-view.component.ts` by moving the sidebar into its own component, adds a shared feedback strip and a new-branch popover driven by `GitViewService`, then builds the sidebar sections, switching gestures and the regrouped top bar on top of them.

**Tech Stack:** Angular (signals, standalone, OnPush), Vitest via `ng test`, Rust (`hmux-runtime` git_panel + api, Tauri commands).

**Spec:** `docs/superpowers/specs/2026-12-14-git-view-cleanup-proposal.md` (§2 layout, §3 interactions, §4 cleanup, §5 Phase 1, §6 decisions). Screenshots of today's view: `docs/screenshots/git-audit/`.

## Global Constraints

- Read `docs/design/DESIGN.md` before any UI change. Theme tokens only (`var(--text-3)`), never raw hex; `npm test` lints this.
- Accent (`--accent`) only for focus rings and drop targets. Selection and focus shown by contrast (fills, dimming), not outlines.
- Reuse `.hmx-gbtn`, `.hmx-pop`, `.hmx-pill`, `.hmx-tag`, `.mono`. Shared CSS goes in `ui/src/styles.css`. Each component's styles must stay under the 7 kB warning budget (`angular.json` `anyComponentStyle`).
- Phase 1 calls (spec §6): merge and switch confirms stay as they are; no new keyboard shortcuts beyond Enter / double-click on rows; main checkout only.
- Buttons never reflow the bar: disable with a reason tooltip instead of hiding (exception: Pull still shows only when behind).
- Never run `scripts/e2e-phase1.sh` or anything that launches/quits the real hmux app. Look at UI with `cd ui && npx ng serve` → `http://localhost:4200/?mock=1`, stop the server after.
- Test commands: UI `cd ui && npx ng test --include <spec>`; full UI `cd ui && npm test`; Rust `cargo test -p hmux-runtime git`.

## Review Focus

1. Switching when uncommitted changes conflict: git refuses, the strip shows git's message, the view stays open, HEAD unchanged. (Task 6 test `switch refusal shows in the strip and keeps the view`.)
2. Double-click on a branch row also fires two `click`s: it must not toggle multi-select or leave a pick set; double-click on the current branch does nothing. (Task 6 tests.)
3. Remote rows: `origin/feat/x` switches to `feat/x` (git creates the tracking branch, or switches to the existing local one); `origin/HEAD` never offered. (Task 6 test.)
4. Strip timing: a newer message replaces an older one, and the older one's auto-clear timer must not clear the newer one; errors stay until dismissed. (Task 2 test `a stale timer does not clear a newer note`.)
5. Stash apply with conflicts: stash kept, conflicted files listed in the strip, view stays. (Task 5 test.)

---

### Task 1: Branch from any start point (backend)

**Files:**
- Modify: `crates/hmux-runtime/src/git_panel.rs:880-903` (`switch_branch`) and its tests near `:2325`
- Modify: `crates/hmux-runtime/src/api/git.rs:392-410` (`GitSwitchBranchArgs`, `git_switch_branch`), `crates/hmux-runtime/src/api/tests.rs` (`git_switch_branch_creates_and_switches`)
- Modify: `src-tauri/src/commands.rs:436-455`
- Modify: `ui/src/app/api.service.ts` (`gitSwitchBranch`), `ui/src/app/mock-api.ts` (`gitSwitchBranch`)

**Interfaces:**
- Produces: Rust `pub fn switch_branch(dir: &Path, name: &str, create: bool, start: Option<&str>) -> Result<(), String>`; `GitSwitchBranchArgs { workspace_id, name, create, #[serde(default)] start: Option<String> }`; TS `gitSwitchBranch(workspaceId: string, name: string, create: boolean, start?: string | null): Promise<void>` (sends `start: start ?? null`).

- [ ] **Step 1: Write failing Rust test** `create_branch_from_start_point` in git_panel tests: in a repo with commits on `master`, create `a` with one extra commit, switch back to master, `switch_branch(d, "from-a", true, Some("a"))` → current branch `from-a` and `rev-parse HEAD == rev-parse a`; `switch_branch(d, "x", true, Some("-bad"))` is `Err`; `switch_branch(d, "y", true, Some("nope"))` is `Err`.
- [ ] **Step 2: Run** `cargo test -p hmux-runtime create_branch_from_start_point` → FAIL (arity).
- [ ] **Step 3: Implement.** `start` used only when `create`; reject a start that is empty after trim or begins with `-`; args become `switch --quiet -c <name> <start>`. Update every existing caller to pass `None`. Thread `start` through `GitSwitchBranchArgs` (serde default so old callers without the key still deserialize), the api fn, and the Tauri command (`start: Option<String>`). Extend the api test with a `"start"` case.
- [ ] **Step 4: Update TS** `gitSwitchBranch` signature above; mock ignores `start`.
- [ ] **Step 5: Run** `cargo test -p hmux-runtime git` and `cd ui && npx ng test --include src/app/api.service.spec.ts` → PASS.
- [ ] **Step 6: Commit** `feat(git): create a branch from any branch or commit`.

### Task 2: One feedback strip

**Files:**
- Modify: `ui/src/app/git/git-view.service.ts`
- Create: `ui/src/app/git/git-strip.component.ts`, `ui/src/app/git/git-strip.component.spec.ts`
- Modify: `ui/src/app/git/git-view.component.ts` (grid gets a 3rd row; render `<hmx-git-strip>` spanning all columns; drop `.error` above the log and the `.btoast` in the sidebar, routing both to the strip)
- Modify: `ui/src/app/git/git-bar.component.ts` (drop `notice`/`error` signals and `.line` rows), `ui/src/app/git/git-changes.component.ts` (drop `notice`/`error` `.line` rows and the "Undid … Redo" toast)
- Test: existing bar/changes/view specs updated to assert on the strip text instead of `.line`

**Interfaces:**
- Produces on `GitViewService`:
  - `interface GitNote { text: string; kind: 'ok' | 'err'; action?: { label: string; run: () => void } }`
  - `readonly note = signal<GitNote | null>(null)`
  - `say(text: string, action?: GitNote['action']): void` — kind `ok`, auto-clears after `NOTE_MS = 8000` unless replaced.
  - `fail(text: string): void` — kind `err`, stays until `dismiss()` or replaced.
  - `dismiss(): void`
  - `hide()` also clears the note.
- Strip: 32px row, `border-top: 1px solid var(--hairline)`, text `--text-2` (ok) / `--danger` (err), action as a link-style button, × on errors. `role="status"` for ok, `role="alert"` for err. Long git messages: single line with ellipsis, full text in `title`.
- Copy moves verbatim: `Pulled N commit(s).` / `Already up to date.` / `Pushed N commit(s) to <upstream>.` / `Committed N file(s).` / `Amended <short>.` / `Committed and pushed …`; undo → `Undid <short>. N file(s) back to uncommitted.` with action `Redo`; branch delete → `Deleted <label>.` with action `Undo`.

- [ ] **Step 1: Failing tests** in `git-strip.component.spec.ts`: `say shows the text and clears after 8 s` (fake timers); `fail stays until dismissed via ×`; `a stale timer does not clear a newer note` (say A, advance 5 s, say B, advance 4 s → B still shown); `the action button runs and clears the note`.
- [ ] **Step 2: Run** → FAIL (no component).
- [ ] **Step 3: Implement** service methods and `GitStripComponent` (`selector: 'hmx-git-strip'`). Keep a single timer handle; clear it on every `say`/`fail`/`dismiss`.
- [ ] **Step 4: Migrate** bar, changes, view to `svc.say`/`svc.fail`; delete their `.line`, `.ok`, `.err`, `.btoast`, toast CSS. Update the three existing specs to read `hmx-git-strip`.
- [ ] **Step 5: Run** `cd ui && npx ng test --include 'src/app/git/**'` → PASS.
- [ ] **Step 6: Commit** `feat(git): one feedback strip for every git result`.

### Task 3: Extract the sidebar component (refactor, no behavior change)

**Files:**
- Create: `ui/src/app/git/git-sidebar.component.ts`, `ui/src/app/git/git-sidebar.component.spec.ts`
- Modify: `ui/src/app/git/git-view.component.ts`, `ui/src/app/git/git-view.component.spec.ts`

**Interfaces:**
- Produces `GitSidebarComponent` (`selector: 'hmx-git-sidebar'`):
  - inputs: `workspaceId: string`, `graph: GraphDto | null`, `status: GitStatusDto | null`, `tickets: TicketDto[]`, `selectedBranch: string | null`, `colors: Map<string, string>` (branch name → lane color, from the view's existing computed)
  - outputs: `pickBranch: BranchDto`, `changed: void` (after rename/delete/merge/switch so the view reloads)
  - owns: filter, multi-select (`picked`), rename, delete + confirm + Undo (via `svc.say` action), merge preview/confirm/conflicts/abort, the branch context menu.
- Produces on `GitViewService`: `switchBranch(ws: string, name: string, create: boolean, start?: string | null): Promise<boolean>` — sets `busy('switch')`, calls `gitSwitchBranch`, clears `undone`, bumps `tick`, says `Switched to <name>.` (or `Created and switched to <name>.` when `create`) / fails with git's message; resolves `true` on success. Moved out of the view's `switchTo`; every switch in later tasks goes through it.
- The view keeps: graph rows, commit selection, detail pane, commit context menu, `reload()`.

- [ ] **Step 1:** Move the branch-related specs from `git-view.component.spec.ts` into `git-sidebar.component.spec.ts` unchanged except for the fixture (they still render through the view if simpler — the point is they keep passing).
- [ ] **Step 2:** Move template, logic and CSS. The view's own styles must drop under 7 kB; check with `cd ui && npx ng build 2>&1 | grep -i budget` → no warning for `git-view` or `git-sidebar`.
- [ ] **Step 3: Run** `cd ui && npx ng test --include 'src/app/git/**'` → PASS, same test count as before the move.
- [ ] **Step 4: Commit** `refactor(git): sidebar in its own component`.

### Task 4: Sidebar sections, + and the new-branch popover

**Files:**
- Modify: `ui/src/app/git/git-sidebar.component.ts` (+ spec)
- Modify: `ui/src/app/git/git-view.service.ts` (new-branch request)
- Create: `ui/src/app/git/git-new-branch.component.ts` (+ spec)
- Modify: `ui/src/app/git/git-view.component.ts` (renders the popover; commit menu gains "Create branch here…" and "Copy SHA")
- Modify: `ui/src/app/mock-api.ts` (graph: add 2 more local branches incl. `feat/long-branch-name-for-overflow-checks`, a second remote `origin/hmux/t-35`, `origin/HEAD`, a second tag)

**Interfaces:**
- Produces on `GitViewService`: `readonly newBranch = signal<{ from: string | null; x: number; y: number } | null>(null)`; `askNewBranch(from: string | null, anchor: HTMLElement): void` (positions under the anchor's bottom-left). `from === null` means HEAD.
- `GitNewBranchComponent` (`hmx-git-new-branch`): `.hmx-pop` with a `mono` name input (placeholder `New branch name`), a line `from <ref>` (`HEAD` / branch name / short SHA), Enter → `svc.switchBranch(ws, name, true, from)`; on `true` emits `done`; Esc or outside click closes; git error → `svc.fail`, popover stays with the name kept.
- Sidebar layout (spec §2): filter always shown at top; sections `Local`, `Remote`, `Tags` (Stashes added in Task 5) each a header row: name, `mono` count, collapse chevron, and a hover `+` on Local (→ `askNewBranch(null, btn)`). Remote collapsed by default, `origin/HEAD` hidden. Collapse state kept per section in the service for the session. Tags: read-only rows (◇ glyph, name, `mono` short SHA); click → `pickBranch`-style selection of that commit (emit `pickTag: TagDto`, view selects `tag.hash`).
- Branch rows: name + ↑/↓ counts only; drop the `merged`/`unmerged` pill — merged branches render with `color: var(--text-3)` and title `Merged into <default>`. Ticket rows keep `T-n` + state.
- Branch context menu: "New branch from here…" on every local and remote branch → `askNewBranch(b.name, row)`. Remove the `creating` inline input and its code.

- [ ] **Step 1: Failing tests:** `sections show counts and Local has a +`; `+ opens the new-branch popover from HEAD`; `remote section starts collapsed and hides origin/HEAD`; `tags list and clicking one selects its commit`; `merged branches are dimmed, no merge pill`; popover: `enter creates from the given start and says so`, `git error keeps the popover and the name`; view: `commit menu offers Create branch here and Copy SHA on any commit`.
- [ ] **Step 2: Run** → FAIL.
- [ ] **Step 3: Implement.** Update the old view test `no tabs, tags or stashes` to the new section list.
- [ ] **Step 4: Run** git specs → PASS.
- [ ] **Step 5: Commit** `feat(git): sidebar sections with counts, + new branch, tags`.

### Task 5: Stashes section

**Files:**
- Modify: `ui/src/app/git/git-sidebar.component.ts` (+ spec), `ui/src/app/git/git-view.component.ts` (+ spec), `ui/src/app/mock-api.ts` (`gitStashList` returns 2 stashes)

**Interfaces:**
- Consumes: `gitStashList`, `gitStashApply(ws, hash, pop)`, `gitStashDrop`, `gitCommitFiles(ws, stash.hash)`.
- Sidebar loads stashes on `workspaceId`/`svc.tick` change; section `Stashes` with count, rows `▣ <message>` (`branch` dimmed, `when` right). No `+` in Phase 1 (no stash-create command yet).
- Click → output `pickStash: StashDto`; the view clears commit selection and the detail shows: header (message, `stash@{n}` mono, `on <branch> · <ago> ago`), action row `Apply` · `Pop` · `Drop`, then `hmx-file-diffs` of `gitCommitFiles`.
- Double-click a stash row → Apply. Right-click → Apply / Pop / Drop.
- Drop asks first with `hmx-confirm-dialog` (danger, title `Drop stash@{n}?`, body `Its changes are lost.`).
- Result: success → `svc.say('Applied stash@{n}.')` / `Popped …` / `Dropped …`, tick bump; conflicts → `svc.fail('Applied with conflicts: <files joined ", ">. The stash is kept.')`.

- [ ] **Step 1: Failing tests:** `lists stashes with a count`; `clicking a stash shows its files in the detail`; `double-click applies and says so`; `pop with conflicts keeps the stash and lists the files`; `drop asks first`.
- [ ] **Step 2: Run** → FAIL. **Step 3: Implement.** **Step 4: Run** git specs → PASS.
- [ ] **Step 5: Commit** `feat(git): stashes in the sidebar: view, apply, pop, drop`.

### Task 6: Switch by double-click, Enter and remote rows

**Files:**
- Modify: `ui/src/app/git/git-sidebar.component.ts` (+ spec)

**Interfaces:**
- Consumes `svc.switchBranch` (Task 3).
- Local / ticket row: `(dblclick)` → `svc.switchBranch(ws, b.name, false)` unless `b.current`; `keydown.enter` on a focused row does the same. Double-click clears `picked` and does not toggle selection.
- Remote row: `(dblclick)` / Enter → `svc.switchBranch(ws, localName, false)` where `localName` strips the first `/`-segment (`origin/feat/x` → `feat/x`); git's DWIM creates the tracking branch or switches to the existing local.
- While switching, the row shows `busy` dimming; messages come from `svc.switchBranch`; on refusal the view stays (fix in `git-pill.component.ts` already guarantees this).
- Right-click on a row must not leave a focus ring: `:focus-visible` only (no `:focus` styles), and `contextmenu` handlers do not call `.focus()`.

- [ ] **Step 1: Failing tests:** `double-click a local branch switches to it`; `double-click the current branch does nothing`; `double-click does not leave a multi-select`; `Enter on a focused row switches`; `double-click origin/feat/x switches to feat/x`; `switch refusal shows in the strip and keeps the view`.
- [ ] **Step 2: Run** → FAIL. **Step 3: Implement.** **Step 4: Run** → PASS.
- [ ] **Step 5: Commit** `feat(git): double-click or Enter switches branch; remote rows check out`.

### Task 7: Top bar regroup: switcher, Branch, Undo/Redo, busy line

**Files:**
- Modify: `ui/src/app/git/git-bar.component.ts` (+ spec), `ui/src/app/git/git-view.service.ts`, `ui/src/app/git/git-changes.component.ts` (+ spec)
- Create: `ui/src/app/git/git-switcher.component.ts` (+ spec)

**Interfaces:**
- Move undo/redo into the service: `undoLast(ws: string): Promise<UndoDto | null>` (reads `gitLastCommit`, only if `undoable`; sets `undone`; says `Undid <short>. …` with action Redo) and `redo(ws: string): Promise<void>`. The changes pane's "Last: …" row calls these and listens to `svc.undone` to restore message/selection as today.
- Service gains `readonly lastCommit = signal<LastCommitDto | null>(null)` refreshed on tick, so the bar can enable Undo.
- Bar, left → right (spec §2): branch name button `⎇ <branch> ▾` (opens `hmx-git-switcher`), counts, upstream text; spacer; group *history* `↶ Undo` (disabled unless `lastCommit()?.undoable`, title says why) `↷ Redo` (disabled unless `undone()`); hairline; group *work* `Branch` (→ `askNewBranch(null, btn)`); hairline; group *sync* Fetch (icon ⟳ + `fetched …` as its title), Pull (only when behind, as today), Push (primary, confirm card as today); ×.
- `GitSwitcherComponent`: `.hmx-pop` under the branch button; filter input focused; list of local branches (current first, marked), ↑/↓ move, Enter switches via `svc.switchBranch`, ⌘Enter creates `<typed>` from HEAD, Esc closes. Empty filter result row: `Create branch "<typed>" ⌘↩`.
- Busy: replace per-button `Pushing…`/`Pulling…`/`Fetching…` text swaps with a 2px indeterminate line under the bar while `svc.busy()` or `svc.fetching()` (color `var(--text-3)`, not accent); button labels stay fixed width.

- [ ] **Step 1: Failing tests:** bar `Undo is disabled with a reason when the last commit is pushed`; `Undo then Redo round-trips through the strip`; `Branch opens the new-branch popover`; `buttons keep their labels while busy and the busy line shows`; switcher `filters, arrows and Enter switch`, `cmd+Enter creates the typed name from HEAD`, `Esc closes`.
- [ ] **Step 2: Run** → FAIL. **Step 3: Implement.** **Step 4: Run** git specs → PASS.
- [ ] **Step 5: Commit** `feat(git): top bar with branch switcher, Branch, Undo/Redo and a busy line`.

### Task 8: Rough edges, look, full suite

**Files:**
- Modify: `ui/src/app/git/git-view.component.ts`, `ui/src/app/git/git-sidebar.component.ts`, `ui/src/app/git/git-changes.component.ts` (+ specs)

**Interfaces:** none new.

- Detail header: drop the `Changes: N files` row; parents render as `.hmx-tag mono` chips.
- One loading state: the log shows 8 skeleton rows (`--hover` fill blocks) instead of `Loading…`; detail and changes reuse `muted` "Loading…" only after 300 ms.
- Clean tree: changes pane hides the message box and commit button and shows `Nothing to commit` above the Last row.
- Delete copy: single branch body says "this branch", not "these branches".
- Remove the unused `gitDeleteBranch` (singular) call sites in the view if any remain.

- [ ] **Step 1: Failing tests** for each bullet (`detail has no Changes row and parents are chips`, `log shows skeleton rows while loading`, `clean tree hides the commit form`, `single delete says this branch`).
- [ ] **Step 2: Run** → FAIL. **Step 3: Implement.** **Step 4: Run** `cd ui && npm test` → all pass, no budget warnings in `npx ng build`.
- [ ] **Step 5: Look.** `cd ui && npx ng serve`, open `http://localhost:4200/?mock=1`, open Git (⌘G). Screenshot the open view, the switcher, the new-branch popover, a stash in the detail, the strip with an Undo action, and the 1000px-wide layout into `docs/screenshots/git-audit/after-*.png`. Compare with the before shots and spec §2; fix anything off. Stop the server.
- [ ] **Step 6: Commit** `fix(git): detail, loading and empty-state cleanup`.
