# Git view: cleanup proposal (make it a place to live)

Status: proposal, awaiting owner. Date: 2026-12-14. No product code written.
Scope: `ui/src/app/git/*`, `git-graph.ts`, `git-pill.component.ts`, backend `crates/hmux-runtime/src/git_panel.rs`.
Screens: `docs/screenshots/git-audit/` (dev server, `?mock=1&git=<kind>`, 1440×860 unless noted).

Goal: GitKraken's *speed* for the daily loop (branch, commit, sync, tidy), in hmux's quiet look. Every common action is one click, one double-click or one key away; nothing common hides only in a right-click.

---

## 1. What feels undone today (worst first)

| # | Issue | Why it hurts daily | Shot |
|---|---|---|---|
| 1 | **No visible way to create a branch.** Only right-click the *current* branch → "New branch from here…"; the input appears under that row. Can't branch from any other branch or commit. | The most common git action is hidden and limited to HEAD. | `03`, `05` |
| 2 | **Commits have no actions.** Right-click a commit does nothing except on HEAD ("Undo commit"); detail pane has no buttons. No checkout, branch here, cherry-pick, revert, reset, copy SHA, tag. | The graph is read-only; you leave hmux to act on history. | `02` |
| 3 | **Switching branches is buried and fragile.** Right-click → Switch to; no double-click. With dirty files git refuses and the raw error lands in a red line; no "stash and switch". Remote-only branches can't be checked out at all (remote menu has only Delete). | Branch hopping is constant; every hop is 3 clicks or a failure. | `04` |
| 4 | **Stashes vanished.** `gitStashList/Apply/Drop` exist (api + Rust) but no UI since the T-89 rewrite; and there is no *create* stash in the backend. | No safe way to park work. | — |
| 5 | **Feedback is scattered in 4 places.** Bar line (pull/push/fetch, green "Already up to date." that shifts the whole layout down and never clears), main-column error line, sidebar "Deleted … Undo" toast wedged between Local and Origin, changes-pane line + "Undid … Redo" footer. | You look in the wrong place; layout jumps. | `15`, `18`, `19` |
| 6 | **Pull is offered when it can't work.** Pull is ff-only; when ahead *and* behind (`↑2 ↓4`) the button shows, then fails with "would need a merge". No rebase/merge choice. | A visible button that errors erodes trust. | `19` |
| 7 | **Undo is in two hidden places.** "Undo" at the very bottom of the changes pane (only on the WIP row) and right-click on HEAD. No toolbar Undo/Redo. | GitKraken's #1 safety net is out of sight. | `01`, `18` |
| 8 | **Sidebar is thin.** No section counts, no collapse, no Tags (graph already returns them), no Stashes, filter only appears past 12 branches, long names truncate to `hmux/t…` because badge + counts crowd a 224px column. "unmerged" badge on every unmerged branch is noise. | Can't scan; can't find. | `01`, `14` |
| 9 | **No commit search / no keyboard flow.** Log handles ↑/↓ only. No Enter to checkout, no `/` search, no shortcuts for branch, stash, pull, push. | Mouse-only for a power tool. | — |
| 10 | **Changes pane is whole-file only.** Checkbox per file picks paths for `gitCommit`; no hunk/line selection, no discard, no "stage" concept. "Commit 0 files" button and message box stay when clean. | Can't split a commit or throw a change away. | `09`, `state-no-upstream` |
| 11 | Small rough edges: delete confirm says "these branches" for one branch; right-click leaves an accent focus ring on the row (`14`); merge confirm for a 1-commit fast-forward feels heavy; `Changes: 1 file` duplicates the file list; non-repo folder gives no Git entry at all (no "Init"). | Polish. | `13`, `14` |

What already works well and should stay: three-column layout, lane graph with WIP node on top, push confirm card listing commits, merge preview modal, multi-select delete with batch Undo, inline rename, ✻ Write-with-Claude, Commit split button (commit / commit+push / amend), background fetch.

---

## 2. Proposed layout

```
┌───────────────────────────────────────────────────────────────────────────────────────────────┐
│ ⎇ master ▾  ↑3 ↓1 · origin/master     ↶ Undo  ↷ Redo │ ⎇+ Branch  ▣ Stash  ▣↑ Pop │ ⟳  ↓ Pull ▾  ↑ Push ▾  × │
├───────────────────┬───────────────────────────────────────────────────┬───────────────────────┤
│ ⌕ Filter     ⌘F   │ ⌕ Search commits (message, sha, author)   /      │  (WIP selected)       │
│                   │ ◌  ┆ 4 changed files                         now  │  Unstaged  3   Stage all│
│ LOCAL  4      +   │ ●  │ fix(runtime): clear clippy… [master]  53c7 2h │   ▸ api.service.ts +30−2│
│  ⎇ master   HEAD  │ ●  │ chore: keep detector config          bb82 3h │     ↳ hunk  [Stage] [⌫] │
│  ⎇ T-86 review ↑2 │ │● │ fix(ui): plan-open …         [T-86]  a95f 5h │  Staged  1   Unstage all│
│  ⎇ fix-clippy     │ ●  │ chore: build-dmg.sh --open           c02b 1d │   ▸ styles.css   +2     │
│ REMOTE  3     ▸   │ ●  │ feat(commands): tasks.json  ◇v0.4.5  d173 1d │  ─────────────────────  │
│ STASHES 2     +   │    │ …                                           │  Message           ✻    │
│  ▣ WIP on T-86    │                                                   │  [ Commit 1 file  ▾ ]   │
│ TAGS  8       +   │                                                   │                         │
│  ◇ v0.4.10        │                                                   │                         │
├───────────────────┴───────────────────────────────────────────────────┴───────────────────────┤
│ status line: "Pushed 3 commits to origin/master."  · Undo                       (one place) │
└───────────────────────────────────────────────────────────────────────────────────────────────┘
```

- **Top bar** (left→right): branch name is a button (▾ = quick switcher popover, type-to-filter, Enter switches, ⌘Enter creates). Ahead/behind + upstream. Then three quiet icon+label groups separated by hairlines: *history* (Undo, Redo), *work* (Branch, Stash, Pop), *sync* (Fetch ⟳ icon-only with "fetched 2m" tooltip, Pull ▾, Push ▾ primary). Buttons reuse `.hmx-gbtn`; disabled rather than hidden when not applicable, with a reason tooltip — the bar never reflows.
- **Sidebar**: sections Local / Remote / Stashes / Tags, each a header row with mono count, collapse chevron, and a `+` on hover (Local: new branch; Stashes: stash now; Tags: tag HEAD). Remote collapsed by default, grouped by remote, with nested folders for `a/b` names. Filter always shown (one line, `⌘F`). Row shows name + ↑/↓ only; merged state as dimmed text, not a badge.
- **Graph column**: commit search field on top (`/`), filters rows in place and highlights matches; Enter jumps. WIP row stays first.
- **Detail column**: WIP → Unstaged / Staged lists with per-file and per-hunk Stage/Unstage/Discard on hover, message, commit button. Commit → header with action row (Checkout · Branch here · Cherry-pick · Revert · ⋯) above the existing file diffs.
- **One feedback strip** at the bottom of the view (32px, `hairline` top): latest result/error, optional Undo action, auto-clears after ~8s (errors stay until dismissed). Replaces all four current spots.

---

## 3. Interactions

Backend: **✓** exists, **~** exists but needs a tweak, **new** = new Tauri command + `git_panel.rs` fn.

| Action | Where | Backend |
|---|---|---|
| Switch branch | Double-click branch row; Enter on focused row; branch-name ▾ switcher; right-click → Switch | ✓ `git_switch_branch` |
| Switch with dirty tree | On refusal, inline choice in strip: "Stash and switch" / "Bring changes" | new `git_stash_push` (+ `switch --merge` opt) |
| Checkout remote branch | Double-click remote row → creates tracking local (or switches if exists) | ~ `switch_branch(name, create)` with `--track origin/x` |
| New branch | `+` on Local; top-bar Branch; ⌘⇧N; right-click any branch/commit → "Branch here…" | ~ `switch_branch` needs a `start` point |
| Rename branch | Right-click → Rename; F2 on focused row | ✓ |
| Delete branch(es) | Right-click → Delete; ⌫ on focused/selected rows; multi-select as today | ✓ |
| Delete remote branch | Right-click remote → Delete from remote | ✓ |
| Merge into current | Drag branch onto current branch (accent drop target); right-click → Merge into X | ✓ preview + merge |
| Rebase current onto | Right-click branch → Rebase current onto X | new |
| Fetch | Top-bar ⟳; ⌘⇧F; auto every 5 min (as now) | ✓ |
| Pull | Top-bar Pull; ▾ = Fast-forward only / Merge / Rebase (default remembered) | ~ `pull` ff-only today; add mode |
| Push | Top-bar Push (confirm card as today); ▾ = Push · Force with lease (danger, confirm) | ✓ / new force-with-lease |
| Push any branch | Right-click local branch → Push / Set upstream | new (`push <branch>`) |
| Undo / Redo | Top-bar ↶ ↷; ⌘Z / ⌘⇧Z when graph focused. Covers: commit, branch delete, merge (ff), switch | ✓ undo/redo commit, restore branch; others new (op log in UI) |
| Commit | Message + ⌘Enter; split ▾ as today | ✓ |
| Amend | Split ▾ → Amend | ✓ |
| Stage / unstage file | Hover buttons on file row; Space on focused file; drag between lists | new (`git add`/`restore --staged`); today commit takes paths |
| Stage / unstage hunk | Hover button on hunk header in inline diff | new (`apply --cached`) |
| Discard file / hunk | Hover ⌫ → confirm (lists files); Undo via auto-stash | new |
| Stash | Top-bar Stash; `+` on Stashes; ⌘⇧S. Optional message popover | new `git_stash_push` |
| Pop / apply / drop stash | Top-bar Pop (latest); stash row double-click = apply; right-click → Apply / Pop / Drop (confirm) | ✓ |
| View stash | Click stash row → detail shows its files | ✓ `gitCommitFiles(hash)` |
| Commit: checkout (detached) | Right-click / detail action row | ~ `switch --detach` |
| Commit: create branch here | Right-click / detail row | ~ (same as New branch with start) |
| Commit: cherry-pick | Right-click / detail row; or drag commit onto a branch | new |
| Commit: revert | Right-click / detail row | new |
| Commit: reset current to here | Right-click → Reset ▸ Soft / Mixed / Hard (hard = danger, confirm) | new |
| Commit: copy SHA / message | Right-click; ⌘C on focused row | UI only |
| Tag | Right-click commit → Tag…; `+` on Tags (HEAD) ; tag row → Push tag / Delete | new (list ✓ in `graph.tags`) |
| Search commits | `/` in graph; matches subject, sha prefix, author | UI only (over loaded page; "search all" later = new `git log --grep`) |
| Filter branches | Sidebar field, always visible, ⌘F | ✓ UI |
| Jump to HEAD | `H` / click branch name in bar | UI only |
| Keyboard | ↑↓ rows, ←/→ move between columns, Enter = primary action of row, Esc closes menus → view | UI only |

Destructive actions follow the existing rule: confirm only when work can be lost (hard reset, discard, drop stash, force push, unmerged delete); everything else acts immediately with Undo in the strip.

---

## 4. Rough-edge cleanup (no new features)

1. **One feedback strip** (§2). Remove `.line.ok/.err` in bar and changes pane, `.error` in main, `.btoast` in sidebar, Undid/Redo footer. Success auto-clears; error persists with ×.
2. **No layout shift**: nothing inserts rows above the columns. Push confirm stays a `.hmx-pop` card.
3. **Pull button**: show when behind; if also ahead, label `Pull ↓4 (diverged)` and default to the remembered merge/rebase mode instead of failing.
4. **Empty states**: WIP clean → hide message box + commit button, show "Nothing to commit" with last commit + Undo; "Loading…" in three places → one skeleton for rows; not-a-repo → Git entry still opens with "Not a git repository · Initialize" (new `git init`, optional).
5. **Sidebar rows**: drop "unmerged" pill (dim merged names + a `merged` tooltip instead); ticket branches keep `T-n state`; full name on hover; 240px column, resizable later.
6. **Focus**: right-click must not leave `:focus-visible` ring (blur or use `:focus-visible` only after keyboard). Accent stays focus/drop only.
7. **Copy**: single-branch delete body says "this branch"; merge confirm skipped for fast-forward ≤ N commits (Undo covers it) — owner call (Q3).
8. **Detail header**: drop "Changes: N files" row (list already shows it); add action row; parents as chips.
9. **Busy states**: one `svc.busy` drives a thin progress line under the bar rather than per-button "…ing" text swaps that change widths.
10. **Stale code**: remove the `creating` inline-under-current-branch path once `+`/popover exists; `gitDeleteBranch` (singular) unused in view.

---

## 5. Phased build order

Each phase = one implementer, one board ticket (epic per plan).

**Phase 1 — Daily wins on the existing backend (UI only).**
Top-bar regroup with Branch button + branch-name switcher popover; `+` on Local; double-click / Enter to switch; double-click remote to track (tiny `--track` tweak); Stashes section (list / apply / pop / drop / view) using existing API; Tags section (read-only, from `graph.tags`); section counts + collapse; always-on filter; top-bar Undo/Redo wired to existing undo/redo commit + branch restore; single feedback strip; §4 items 2, 4 (minus Init), 5, 6, 7, 8.
Small backend: `switch_branch` gains optional `start` (branch from any branch/commit) — few lines.

**Phase 2 — Commit actions + stash create.**
New commands: `git_stash_push(message, include_untracked)`, `git_cherry_pick`, `git_revert`, `git_reset(mode)`, `git_checkout_detached`, `git_tag_create/delete/push`. UI: commit context menu + detail action row, top-bar Stash/Pop, "Stash and switch" recovery, copy SHA, commit search (loaded page), keyboard map.

**Phase 3 — Real staging.**
Index-aware status (staged vs unstaged per file), `git_stage/unstage(paths)`, `git_stage_hunk/unstage_hunk(patch)`, `git_discard(paths|hunk)` with auto-stash for Undo. Changes pane becomes Unstaged / Staged; commit commits the index. Biggest change: today's commit-by-paths model and ✻ suggest-message input must switch to the index.

**Phase 4 — Sync & graph power.**
Pull modes (merge / rebase), push any branch / set upstream, force-with-lease, rebase-onto, drag-to-merge and drag-commit-to-cherry-pick (accent drop targets), full-history search (`git log --grep/-S`), op-log Undo for merge/reset/switch.

---

## 6. Decisions (2026-12-14)

- **Owner approved:** build Phase 1 now. **Q1 answered:** real staging (index, Stage/Unstage per file and hunk) is the plan for Phase 3.
- **Calls for Phase 1 (not yet owner-confirmed, kept conservative):** merge and switch confirms stay as they are (Q3 deferred); no new keyboard shortcuts beyond Enter/double-click on rows (Q5 deferred); main checkout only (Q4 deferred). Q2 only matters in Phase 4.

## 7. Open questions for the owner

1. **Staging model**: move to a real index (Stage/Unstage, hunks — GitKraken style), or keep today's "tick files, commit those" and add only hunk ticking + discard?
2. **Pull default** when diverged: merge or rebase? (ff-only stays the safe default otherwise.)
3. **Confirm vs Undo**: OK to drop confirms for fast-forward merges and plain switches, relying on the strip's Undo?
4. **Which worktree**: the view acts on the workspace's main checkout only. Should ticket worktrees appear (e.g. a Worktrees section) so you can act on them here?
5. **Keyboard shortcuts**: claim ⌘Z/⌘⇧Z, ⌘F, ⌘⇧N, ⌘⇧S inside the Git view, or keep hmux-global meanings?
