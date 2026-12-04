# Git view: multi-select branch delete + real confirm modal

Status: draft, awaiting approval. Size: small change.

## Intent
Deleting branches in the Git view is slow (one at a time) and the inline
"Delete X?" box is cramped and repetitive. Make cleanup fast and make the
confirmation a proper modal, shown only when it matters.

## Goals
- Select several local branches and delete them in one action.
- Confirm in a small real modal (same chrome as Settings), not inline.
- No confirm for a single branch whose commits are all on the default branch.
- One Undo toast restores the whole batch.

## Non-goals (later)
Remote/ticket branch delete, rename, filter/search, merged badges, stash view,
tag list beyond 8.

## Anti-goals
Silent loss of unmerged work. Any delete that can drop unmerged commits must
go through the modal.

## Approaches
1. **Shared `hmx-confirm-dialog` reusing Settings modal chrome** (picked). Reusable
   for other destructive actions; consistent look; focus trap/Esc come free.
2. Bespoke modal inside git-view. Less code now, duplicates dialog plumbing.
3. Keep inline confirm, add multi-select only. Rejected: user dislikes it.

## Design
- **Confirm component**: inputs title, body, items[], confirmLabel, danger.
  Backdrop `.hmx-modal-backdrop`, small dialog, focus starts on Cancel, Esc and
  backdrop click cancel, Tab trapped (mirror `settings-panel.component.ts`).
- **Selection**: checkbox per Local row; shift-click range; current and default
  branches not selectable. Sticky "Delete N" bar when selection non-empty.
  "Select merged" selects branches with `ahead === 0` vs default branch.
- **When the modal shows**: selection of 2+, or any branch with `ahead > 0`.
  Single branch with `ahead === 0` deletes immediately. Modal lists names and,
  per unmerged branch, "N commits not on <default>".
- **Backend**: `git_delete_branches(names) -> Vec<{name, hash} | {name, error}>`
  in `git_panel.rs`, reusing `delete_branch` guards; failures (e.g. checked out
  in another worktree) reported per branch, rest continue. Tauri command in
  `commands.rs` + `lib.rs`, `api.service.ts`, `mock-api.ts`.
- **Undo**: `deleted` signal becomes a list; Undo calls `restore_branch` for each.
- **Remove** inline `.bconfirm` and `deleting` signal.

## Constraints
Angular OnPush + signals, existing git-view spec patterns. Working tree has
many unrelated uncommitted changes; implement on a branch, don't touch them.

## Left to the builder
Exact modal size/spacing, checkbox visuals, bar placement, keyboard shortcuts
for select-all, test layout.
