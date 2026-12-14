# Git view: changed files first, diffs wide

Mock: `docs/design/git-files-mock.html` (direction A, picked by the owner).

## Why

The owner named two problems: it's hard to see which files changed, and hard to get into a file to see what changed. Today the 400px detail pane stacks every file's diff inline, so the file list gets lost and diffs are cramped (a diff line needs ~700px; the pane has ~380).

## Design

- **Detail pane = file list.** A commit (or stash) shows its header, then its changed files grouped by folder: status letter (M/A/D/R), name, +/−. No inline diffs.
- **Uncommitted uses the same list**, with a checkbox per file, per folder and for all; untracked files show as `A` and start unchecked. Message box and Commit stay under it.
- **Opening a file** (click or ↵) puts the Git screen in file mode: branches stay, the graph steps aside, the detail pane becomes a 300px rail on the left, and the diff fills the rest with old and new line numbers. ↑↓ walks files, Esc or ‹ History goes back to the graph with the same row picked.

## Approaches

- **A, diff over the graph (picked):** one screen, diff gets the graph's width, the list stays visible as a rail.
- B, three columns always: no mode switch, but the diff gets ~45% and subjects truncate.
- C, diff in its own workspace tab: widest, but a new tab kind and leaves the Git screen.

## Calls made while building

- The commit header keeps today's layout (subject, Commit/Parent/Author rows, ticket chip).
- Hunk breaks show as a quiet `⋯` row (the line diff has no `@@` headers).
- Tracked/Untracked headers go away; folder groups replace them.
