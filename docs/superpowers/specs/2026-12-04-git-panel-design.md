# Git Panel (v1): Design

**Date:** 2026-12-04
**Status:** Short design for owner approval (updated: commit and push added to v1). No builder check.

## Intent

The owner does not push from hmux, so work piles up locally (today master is 18 commits ahead of `origin/master`). They want to see, from the main agent view, which branch the project's main checkout is on, how many commits it is ahead of (and behind) its upstream, what is uncommitted, and what those unpushed commits are. Inspired by a Changes / History source-control side panel (Tracked and Untracked groups, `+N −N` per file, commit list).

## Scope (v1)

- **Only the project's main checkout** (the workspace folder the main agent works in). Not agent worktrees, not board ticket branches.
- **Two actions only: commit and push.** No discard, stash, rebase, branch switch or force push.

## Goals

- A pill in the title bar, next to the usage pill, for the current workspace: `⎇ master ↑18` (branch, commits ahead; `↓N` appended when behind; a dot when there are uncommitted changes). Hidden when the folder is not a git repo.
- Clicking opens a **Git** overlay (same pattern as Settings and the usage History overlay) with two tabs:
  - **Changes (N):** uncommitted files in two groups, **Tracked** and **Untracked**, each row `name  dir  +added −removed` (untracked and binary files show no counts). Clicking a row shows its diff using the existing `lineDiff` view.
  - **History:** the commits ahead of the upstream (hash, subject, author, relative time), newest first; a note when there are none ("Up to date with origin/master"). Capped at 200 with "and N more".
- **Commit.** Each file row has a checkbox (as in the inspiration): tracked files start checked, untracked start unchecked, with a group checkbox per section. Below the list: a commit message box and a **Commit N files** button, disabled while the message is empty or nothing is checked. It stages the checked files (`git add -A -- <paths>`, which covers deletions) and commits only those paths (`git commit -m <message> -- <paths>`), so anything already staged outside the selection stays out and what you see is what is committed. The user's own git hooks and identity apply; a hook failure or missing identity shows git's message and changes nothing in the UI state. On success the list, counts and History refresh and the message box clears. First line is the subject; no AI help.
- **Push.** A **Push** button in the overlay header shows `Push ↑18` and is enabled when ahead > 0, or when there is no upstream (then it reads **Publish branch** and runs `git push -u origin <branch>`). It always asks first: a confirm card, "Push 18 commits from master to origin/master?", listing the first few subjects, with **Push** / **Cancel**. Runs `git push` (never `--force`), shows progress, then the git output on failure (rejected non-fast-forward, auth, no remote); on success refreshes counts. Push is blocked while a commit is running, and vice versa.
- Header line in the overlay: branch name, `↑ahead ↓behind` against the upstream, and the upstream's name.

## Non-goals

- Discard/revert, stash, rebase, branch switch, force push, amend, partial (hunk-level) staging. Next iteration.
- Worktrees, ticket branches, per-agent panels, multi-repo workspaces.
- AI-written commit messages, model picker, PR links.
- Full-history browsing beyond the unpushed commits.

## Approaches

| Approach | Verdict |
|---|---|
| **Shell out to `git -C <dir> …` on demand** (status, rev-list, log, diff) | **Chosen.** hmux already does this (`tickets/git.rs`, `acp_runtime/worktree.rs`); no new dependency; same behaviour as the user's own git. |
| `git2` / libgit2 crate | Rejected: new native dependency for a read-only v1. |
| Filesystem watcher for live updates | Rejected for v1: refresh on window focus, on opening the overlay, and every 30 s while visible instead. |

## Design

- **Where "ahead of main" is measured (my call):** against the branch's **upstream** (`@{upstream}`, e.g. `origin/master`), since that is what "not pushed" means. If the branch has no upstream, fall back to the repo's default branch (`origin/HEAD`, else local `main`/`master`) when the current branch differs from it; otherwise show the branch name alone with "no upstream".
- **Backend** (`src-tauri/src/git_panel.rs`, new; reuses the `git()` helper in `acp_runtime::worktree`): `git_status(workspace_id) -> GitStatusDto` (branch, upstream, ahead, behind, `dirty`, files with `status`, `added`, `removed`, `staged`: informational) and `git_log(workspace_id, limit) -> Vec<CommitDto>`, plus `git_commit(workspace_id, paths: Vec<String>, message: String) -> CmdResult<()>` and `git_push(workspace_id) -> CmdResult<PushResult>` (paths are validated to be inside the repo and to exist in the current status list; message trimmed and non-empty; push uses the branch's upstream or `-u origin <branch>`; both commands run `git` with a timeout and never panic); file diff reuses the existing blob/diff path pattern from the board (`tickets/git.rs` `changes`) with old and new text for `lineDiff`. Commands take a workspace id and resolve its folder server-side (no arbitrary paths from the UI). Failures return an error string; never panic. Detached HEAD shows `HEAD detached at <short>`.
- **Counts:** `git status --porcelain=v2 --branch -z` for branch, upstream, ahead/behind and file states; `git diff --numstat` for `+N −N` of tracked changes; untracked listed without counts. Large or binary diffs show "binary" / "too large" like the board does.
- **Refresh:** on app focus, on opening the overlay, every 30 s while the pill is visible; one in-flight call per workspace.
- **UI:** `hmx-git-pill` (title bar, modelled on `hmx-usage-meter`), `hmx-git-panel` overlay (modelled on Settings, Escape closes, content underneath `inert`), diff view reusing `lineDiff`. Theme tokens only (no hex literals: T-29 themes are in flight). Added/removed use existing status tokens (`--st-done`, `--danger`) and also show `+`/`−` signs (not colour alone). Keyboard reachable; screen-reader summary on the pill ("master, 18 commits ahead of origin/master, uncommitted changes").
- **Entry points:** the pill, and a command-palette entry "Git: Changes". Both absent when the workspace is not a git repo.

## Constraints

- The only writes are the commit and push actions below, each started by an explicit click (see Goals). No `git fetch`: ahead/behind reflects the last fetch. Never force push.
- Launching the app can quit a running prod hmux: ask the owner before `npm run dev`, `dev:app`, `qa:app` or e2e scripts.
- Run the full suite once at the end, before pushing.

## Left to the builder

Exact DTO field names, polling implementation, the pill's visual detail within existing pill styling, empty/error copy, how the two tabs are built (follow the Settings panel's tab pattern).

## Risks

- **Agents share this checkout.** Committing while an agent is editing can sweep half-finished files if the user checks them; the list refreshes just before the commit runs and the button label states the file count. (Not solved beyond that in v1.)
- **Pushing publishes work.** Hence the explicit confirm with the commit count; this also covers "how many commits go with a push".
- **Hooks and credentials** run exactly as in the user's terminal; hmux does not store credentials. If a push needs an interactive prompt it fails with git's message (no TTY).

## Next iteration (not built now)

Discard changes, amend, unstage per file, then the same panel for agent worktrees.
