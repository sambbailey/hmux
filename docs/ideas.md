# Ideas backlog

Saved for later; not designed or planned yet. Source: similar-apps research, 2026-12-01.

## Worktree finish flow: Create PR, Checks, merge, archive
*Seen in: Conductor, Claude Squad, Crystal/Nimbalyst. Size: medium (Checks tab alone small–medium).*

hmux can now give subagents and teammates their own git worktrees ("Agent folders"), but nothing helps finish them. Ideas:
- One-click **Create PR** from an agent's worktree branch, with an editable per-project "Create PR" prompt (Conductor).
- A **Checks** view per worktree: git status, CI status, PR comments, todos.
- **Merge / rebase**, then **archive** (removes the worktree, keeps or deletes the branch).
- Pairs with the kept-branch note hmux already sends the lead when a changed worktree is left behind.

## Per-project setup and run scripts, file copy, ports
*Seen in: Conductor, Superset. Size: small–medium.*

Stops worktrees feeling broken:
- **Setup script** run when a worktree is created (e.g. `npm install`).
- **Files to copy** into each new worktree, for gitignored files like `.env.local`.
- A **unique port per worktree** exposed as an env var (Conductor's `CONDUCTOR_PORT`), so several agents can run dev servers at once.
- A **Run** button with saved commands per project.

## Git view follow-ups (after T-40 lands)
*Size: small each. Same files (git-view.component.ts, git_panel.rs, commands.rs, api.service.ts), so build one at a time, in this order.*

- **Merged / unmerged badges** on local branch rows (`ahead === 0` vs default); tooltip with count; feeds T-40's "Select merged".
- **Stash list and actions**: list, view diff, apply / pop / drop (drop confirmed in the shared modal).
- **Merge branch into current**: confirm modal, conflict file list, Abort.
- Commit actions on the graph: branch from commit, cherry-pick, revert, reset, copy hash, tag create/delete.
- Discard changes and per-hunk staging on the Changes tab.
- Commit search; per-file history / blame; compare two branches.
- Worktree list; PR / CI status (see Checks idea above).
