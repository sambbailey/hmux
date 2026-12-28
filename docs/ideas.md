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

## Speed and memory (from DeepSeek Harness GPUI)
*Seen in: [deepseek-harness-gpui](https://github.com/sloemo01/deepseek-harness-gpui), read 2026-12-27 (source only, not run). What hmux does today is not checked yet for any of these. In this order.*

- **Measured performance budgets**: targets for cold start, session-open time, idle memory, and memory growth with many agents over a long run, measured in the packaged app. Size: small. Do this first; it shows whether the next one is needed.
- **Bound what stays loaded**: cap transcript and scrollback memory in long Claude chats, and unload hidden tabs. Size: medium.
- **Type before the agent is ready**: a new Claude tab takes input while its adapter starts, and sends it once the session is live. Size: small–medium.

## Any ACP agent, set up in config (local models)
*Seen in: DeepSeek Harness, where model providers are config entries. Size: medium. Only if the test below goes well.*

- An agent is a **name, command and arguments** in Settings, instead of the fixed `"claude"` / `"cursor"` list in `spawn_acp_agent`.
- Opens OpenCode (`opencode acp`), and through it local models (Ollama, LM Studio). The model's URL lives in the agent's own config; hmux makes no model calls.
- The launch is the easy part. Model list, effort, permission mode names, session resume and login differ per agent; the usage meter is Claude only.
- **Test first**: run OpenCode with a local model in a Terminal tab on a few small real tasks. If it isn't worth keeping, drop this idea.
- Background: `docs/superpowers/specs/2026-12-04-multi-model-worker-reviewer-research.md`.

## Session forecast that learns your usual pace
*Size: small–medium. Not started.*

The 5-hour forecast only knows the current window's last hour (`session_verdict` in `usage_history/analysis.rs`), so a fast start reads as "runs out" even if you usually slow down.

- Look at past windows in `usage_samples`: from this far into a window, how much was usually added by the reset (median).
- Fall back to the current pace until there is enough history (about two weeks).
- Check first how long samples are kept, and whether past windows actually follow a pattern.
