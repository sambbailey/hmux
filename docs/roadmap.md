# Roadmap: ordered plan of upcoming work

Date: 2026-12-09. Ticket: T-83. Plan only; no code changed.
Status was checked against the code and `git log` on master (2a601d5), not just the specs.

## Sources surveyed

- `docs/superpowers/specs/` (40 specs), `docs/superpowers/plans/` (38 plans).
- `docs/ideas.md` backlog.
- Board (`hmux.db`, read-only): this project has no backlog tickets. 85 Done, T-83 In Progress. The two backlog tickets in the DB (T-3, T-4, iOS Picture in Picture subtitles) belong to other projects, so they are out of scope.
- The untracked draft `2026-12-07-project-commands-design.md` sits only in the main checkout, not in git.

## Item inventory

Status: built / part-built / not started. Size: S under a day, M a few days, L a week or more.

| # | Item | Source | Status | Size | Depends on |
|---|------|--------|--------|------|------------|
| 1 | Claude tab picker shortcuts (⇧Tab, ⌥E/P/M, palette entries) | spec 2026-12-08 | built (commits 1dc0dc6, 5be3795, 11da6ab, 2536a75) | n/a | none |
| 2 | Remote project trigger in title bar | spec 2026-12-08 | built (5b70de4, ab343cc) | n/a | none |
| 3 | hmux remote daemon | spec 2026-12-06 | built (merge 585b862, installer, Remotes UI, `docs/remote-daemon.md`). Open questions in the spec are answered by the build. | n/a | none |
| 4 | Epic pipeline Part 1: epics, sub-tasks, lead | spec 2026-12-08 | built (kind/parent, epic_* tools, UI, integrating) | n/a | none |
| 5 | Ticket quick look, ticket tabs, plan with AI | plans 2026-12-09 | built (2699f3a and the commits before it) | n/a | none |
| 6 | Epic pipeline Part 2: planning modes (`together`, `approve`, `auto`), plan doc import, `epic_plan_prompt` | spec build order | not started (no `plan_mode` in code) | M | Part 1 |
| 7 | Epic pipeline Part 3: QA stage (`qa_mode`, QA agent and tools, `me` sign-off) | spec build order | not started (no `qa_mode`) | M–L | Part 1; best after Part 2 so planning and QA share the mode settings |
| 8 | Project commands (`.hmux/commands.json`, ⌘K run, MCP `list/run/logs/stop`) | untracked draft spec 2026-12-07; ideas "Run button" | not started; spec is a draft and the owner has not confirmed its "my calls" | M | Owner approval of the draft. Runner reuses PTYs; the ⌘K palette is built |
| 9 | Per-project setup script on worktree create | ideas.md | not started | S–M | Ideally shares the per-project config file with item 8 |
| 10 | Files to copy into new worktrees (`.env.local`) | ideas.md | not started | S | Same config as item 9 |
| 11 | Unique port per worktree as an env var | ideas.md | not started | S | Item 9 (same worktree-create hook); project-commands lists it as a non-goal and a separate item |
| 12 | Git view: merged / unmerged badges on branch rows | ideas.md follow-up | built (`mergeBadge` in `git-view.component.ts`) | n/a | none |
| 13 | Git view: stash list and actions | ideas.md follow-up | part-built (stash rows and pick exist; apply / pop / drop and diff unverified) | S | none |
| 14 | Git view: merge branch into current | ideas.md follow-up | built (merge dialog, conflicts list, Abort) | n/a | none |
| 15 | Git view: commit actions (branch from commit, cherry-pick, revert, reset, copy hash, tag) | ideas.md follow-up | not started | M | none |
| 16 | Git view: discard changes and per-hunk staging | ideas.md follow-up | not started | M | none |
| 17 | Git view: commit search, per-file history / blame, compare branches | ideas.md follow-up | not started | M each | none |
| 18 | Worktree finish flow: Create PR, Checks view, merge / rebase, archive | ideas.md | not started (no PR code) | L | Needs `gh` or a git host API; Checks view needs PR / CI status (also an ideas.md git item). Epic merge-to-base already covers merge and archive for board tickets only |
| 19 | Worktree list and PR / CI status in the git view | ideas.md follow-up | not started | M | Item 18 (shares the PR / CI status source) |

Notes on status:

- Items 12–14 are marked built or part-built from a code scan. Whoever picks up item 13 should open the git view and confirm what stash actions already exist before scoping.
- The `ideas.md` heading "Git view follow-ups (after T-40 lands)" is stale: T-40 has landed, and badges and merge came with it. Trim that list when item 13 is done.
- B-13 (all agents died at once) and B-14 (leaked test tmux servers) in `docs/qa/` are investigations, not features. They are a risk to the daemon and ticket pipeline and are tracked in `docs/qa/QA.md`, so they are not ranked here.

## Ordered plan

Rule used: unblock the owner's own workflow first, then finish started pipelines, then small wins, then large new surface. Each position is the order to start work, one at a time.

1. **Housekeeping (S): approve or revise the project-commands draft, commit it, and tidy `ideas.md`.** Reason: the draft is untracked and can be lost, and items 8–11 hang on its decisions. Trim items 12 and 14 from the ideas git list.
2. **Setup script, files to copy and port env var (items 9, 10, 11; S–M together).** Reason: smallest change that stops agent worktrees feeling broken (no `node_modules`, no `.env.local`), and it fixes the per-project config file shape that project commands then reuses.
3. **Project commands (item 8; M).** Reason: the owner asked for it and the draft is the only fully written spec not yet built; it follows item 2 so both share one config location instead of two.
4. **Git view stash actions (item 13; S).** Reason: smallest leftover from the git follow-ups and the code is already partly there; one build at a time because these items touch the same four files.
5. **Epic pipeline Part 2: planning modes (item 6; M).** Reason: Part 1 shipped yesterday; planning modes complete the "type one prompt" flow and the plan-with-AI work already exists to build on.
6. **Git view commit actions (item 15; M).** Reason: next in `ideas.md` order and the most-used git actions still missing (cherry-pick, revert, branch from commit).
7. **Git view discard and per-hunk staging (item 16; M).** Reason: touches the same files as position 6, so it follows it rather than running beside it.
8. **Epic pipeline Part 3: QA stage (item 7; M–L).** Reason: optional by design and it builds on the settings that Part 2 adds, so it waits for item 5.
9. **Worktree finish flow: Create PR, Checks, merge, archive (item 18; L), then PR / CI status and worktree list (item 19; M).** Reason: highest value for non-board agents but the largest item, and it needs a host API decision (`gh` or REST); do it once the small wins are cleared.
10. **Git view commit search, file history / blame, compare branches (item 17; M each).** Reason: nice to have and independent, so last; take them one at a time as time allows.

## Open decisions for the owner

- Approve the project-commands draft and its "my calls" (file path `.hmux/commands.json`, agent tools in the first version).
- Whether item 9 to 11 get one shared per-project config file with item 8 (assumed yes in the order above).
- For item 18: use the `gh` CLI or call the GitHub API directly.
