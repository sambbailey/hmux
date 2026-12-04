# Ticket board: Kanban that agents work

Date: 2026-12-03. Status: draft for approval.

## Intent

hmux becomes agentic software, not just a place to watch agents. You add a ticket to
a project's board; hmux starts a Claude agent whose only goal is to finish that
ticket. The agent moves the ticket through the board, may use subagents or a team,
and hands the work back for review. You review, then approve (merge into base) or
send it back with notes.

The owner is still tuning how agents should work, so every knob that shapes a run
must be configurable without code changes, and every run must leave a record that
explains what happened. A reviewer agent will come later; the design leaves a slot
for it.

## Goals

- A **Board** view per project: Backlog → In Progress → Review → Done, plus a
  Blocked state.
- Adding a ticket to Backlog (with auto-start on) starts an agent for it, up to a
  concurrency limit; the rest wait in Backlog in order.
- One ticket = one Claude tab + one git worktree + one branch, cut from the
  project's base branch. Tickets never share a checkout.
- The agent reports through hmux tools (progress, blocked question, submit for
  review). hmux, not the agent, decides board moves.
- Before a ticket reaches Review, a configured **check command** (tests/build)
  must pass in its worktree. Failing checks go back to the agent automatically,
  up to a retry limit.
- Review shows the ticket's diff against base, check results, agent summary, and
  buttons: **Approve & merge**, **Send back** (with notes), **Open tab**.
- Approve merges the ticket branch into the base branch locally, removes the
  worktree, archives the agent tab, and moves the ticket to Done.
- After a merge, other tickets in Review/In Progress that are now behind base are
  flagged; their agents are told to rebase and re-run checks. You re-review only
  what changed.
- Per-project board config, editable in the UI, used by the next run.
- Full event history per ticket (state moves, runs, check results, notes).

## Non-goals (this version)

- Reviewer agent (slot only; see "Later").
- Planner agent that splits big tickets into subtickets.
- GitHub PRs, remote push, CI. Everything is local.
- Ticket dependencies, priorities beyond Backlog order, due dates, assignees.
- Syncing with Jira/Linear.
- Board view for Claude Code (terminal) tabs. Tickets always run in Claude
  (ACP) tabs, because hmux needs the tool surface and structured state.

## Anti-goals

- A ticket shown as Done/Review that isn't true (agent claimed done, checks never
  ran, merge never happened). Board state must follow real state.
- Agents silently stalled on a permission card with the board saying
  "In Progress". A stalled agent must show as Blocked.
- Anything touching the user's main checkout except the explicit Approve merge.
- Ticket data leaking into the repo's git history.

## How it works today (what this builds on)

- **Claude tabs** run over ACP (`src-tauri/src/acp_runtime/`). `AcpRuntime` has
  `prompt`, `cancel`, `stop`, `answer_permission`, `set_config` (model, effort,
  mode), `last_reply`.
- **hmux tools for agents**: `acp_runtime/mcp.rs` serves `acp.*` ops over the
  hmux socket, authorised per tab token and caller role (lead/teammate). Today:
  `spawn_agent`, `message_agent`, `wait_agent`, `list_agents`, `stop_agent`,
  `close_agent`, and six team tools.
- **Worktrees**: `acp_runtime/worktree.rs` creates `<root>/<slug>` on branch
  `hmux/<slug>` **from HEAD**, records `AgentWorktree { path, branch, base, subdir }`,
  and keeps worktrees with changes on release.
- **State**: JSON store in `hmux-core` (`store.rs`, `Workspace`, `Agent`).
  No database yet.
- **UI**: Angular, one pane per tab; settings in `settings-panel.component.ts`.

## Approaches considered

1. **Rust ticket engine, one Claude tab per ticket (chosen).** A scheduler in
   the Rust backend owns tickets in SQLite, creates worktrees, starts tabs with a
   ticket prompt, and moves cards. Agents report through new `ticket.*` tools.
   Board state is decided by code, so it stays true even if an agent misbehaves.
   Reuses ACP runtime, subagents, teams, worktrees. Most new Rust code.
2. **Orchestrator agent.** One long-lived lead Claude owns the board and spawns
   workers with existing tools. Least code, but board truth depends on LLM
   behaviour, the lead's context fills up, and it's hard to tune. Rejected.
3. **Hybrid**: (1) plus an optional planner agent that splits tickets. Deferred;
   it sits on top of (1) later.

Review flow: **merge one ticket at a time into base, rebase the rest** (chosen,
by owner) over an integration branch (bad ticket blocks others, review a blob)
or GitHub PRs (needs remote, slower to iterate). Merge is **local, into the base
branch** (owner's decision).

Storage: **SQLite** (`rusqlite`, bundled) for tickets (my call). JSON files per
ticket were considered: diffable, but no atomic moves, and they'd sit in the repo.

## Design

### Ticket states

```
Backlog ──start──▶ In Progress ──submit + checks pass──▶ Review ──approve──▶ Done
   ▲                   │  ▲                                │
   │                   │  └──────── send back (notes) ─────┘
   │                   ▼
   └──── reset ──── Blocked (agent asked / permission waiting / crashed / checks gave up)
```

- **Backlog**: ordered list. Drag to reorder. With auto-start on, the engine
  starts the top ticket whenever running tickets < `max_concurrent`.
- **In Progress**: an agent run exists and is working. Sub-status shown on the
  card: working / running checks / rebasing.
- **Blocked**: needs you. Reasons: agent called `ticket.ask`; a permission card
  has been open longer than `blocked_after_secs`; the tab crashed or the adapter
  died; checks failed `max_check_retries` times; merge or rebase conflict it
  couldn't resolve. Answering (in the card or the tab) returns it to In Progress.
- **Review**: checks passed, waiting for you. Badge "behind base" when base moved.
- **Done**: merged. Worktree removed, tab archived (closed but transcript kept
  per existing tab history).
- **Reset to Backlog** (manual): stops the agent, removes the worktree and
  branch after confirm, keeps history.
- Delete ticket: only from Backlog or Done, or after reset.

Manual drag between columns is allowed only where it maps to an action above
(e.g. drag Review → Done = Approve with confirm). Other drags are refused.

### Ticket engine (Rust, new module `src-tauri/src/tickets/`)

- `store.rs`: SQLite access. `engine.rs`: scheduler + state machine.
  `git.rs`: base-branch worktree, diff, merge, rebase checks. `tools.rs`:
  `ticket.*` socket ops. `prompt.rs`: renders the ticket prompt.
- The engine is event driven, not polling LLM output: triggers are ticket
  created/reordered, config changed, agent turn ended, permission card
  opened/closed, tab exited, tool call received, check finished, merge done,
  app start.
- **Every state move is one SQLite transaction** that writes the new state and a
  `ticket_events` row. Side effects (create worktree, start tab, run checks)
  happen after commit and report back as events. On failure the ticket goes to
  Blocked with the error.
- **Start a ticket**: create worktree from `base_branch` (not HEAD; extend
  `worktree::create` to take a start point), branch `hmux/t-<id>-<slug>`; create a
  Claude tab in that worktree named `T-<id> <title>`; apply config (model, effort,
  mode); send the rendered prompt; move to In Progress.
- **Submit**: agent calls `ticket.submit_for_review(summary)`. Engine requires
  committed work (no uncommitted changes; else tell the agent to commit) and at
  least one commit past base. Then runs `check_command` in the worktree with a
  timeout, capturing output to the run record. Pass → Review. Fail → prompt the
  agent with the tail of the output ("checks failed, fix and resubmit"); after
  `max_check_retries` failures → Blocked.
- **Turn ended without submit**: if the agent's turn ends and it neither
  submitted nor asked, the engine sends `nudge_prompt`, up to `max_nudges`
  times; after that → Blocked ("agent stopped without finishing").
- **Send back**: your notes are sent as a prompt to the same tab (same session,
  so it keeps its context); ticket moves to In Progress.
- **Approve & merge** (see Merge below). On success: Done, then flag others.
- **App restart reconcile**: on start, for every In Progress/Review/Blocked
  ticket, check the tab and worktree still exist. Tab gone or not resumable →
  Blocked ("hmux restarted; resume or reset"). Resume uses the existing ACP
  `resume`.

### Agent tools (`ticket.*`, served next to `acp.*`)

Only the ticket's lead tab may call them (checked by tab token + ticket run
lookup, the same way `acp.*` checks caller role). Subagents and teammates don't
get them; they report to the lead.

| Tool | Effect |
|------|--------|
| `ticket.get` | Title, description, acceptance criteria, notes from previous send-backs, base branch, check command. |
| `ticket.progress(text)` | Short status line shown on the card; logged. |
| `ticket.ask(question)` | Moves to Blocked with the question; your answer comes back as the tool result (blocks like `wait_agent`, with timeout → returns "still waiting, stop and end your turn"). |
| `ticket.submit_for_review(summary)` | Starts the submit flow above. Returns check result. |
| `ticket.create(title, description, acceptance)` | Adds a new ticket (owner's decision: agents may create tickets), e.g. follow-up work or a bug spotted out of scope. Returns `T-<n>`. |

**Agent-created tickets** go to the bottom of Backlog with a "from T-<n>" badge
and an event linking them to the creating ticket. Config
`agent_ticket_mode`: **auto** (default; they start like any Backlog ticket) or
**hold** (they sit in Backlog flagged "proposed" and never auto-start until you
press Start). Guard against runaway: at most `max_created_per_run` (default 5)
per run; beyond that the tool returns an error telling the agent to mention the
rest in its summary. Tickets created by an agent created by an agent are
allowed; the badge chain shows lineage.

### Ticket prompt

Rendered from a per-project template (config). Default template tells the agent:
its single goal is this ticket; work only in this worktree; commit as it goes
with clear messages; write or update tests; run the check command itself before
submitting; call `ticket.ask` instead of guessing on real ambiguity; may use
`spawn_agent` / teams if `allow_subagents` / `allow_teams`; finish by calling
`ticket.submit_for_review` with a summary of what changed and how it was
verified. Template variables: `{{title}}`, `{{description}}`,
`{{acceptance}}`, `{{notes}}`, `{{base_branch}}`, `{{check_command}}`,
`{{branch}}`, `{{screenshots}}` (the owner's screenshot paths, one per line; a
line using it is dropped when there are none — the images themselves are
attached to the first prompt either way).

### Merge (Approve)

The base branch may be checked out in the user's main checkout. Rules:

1. Ticket branch must contain current base (else: status "behind base", Approve
   button becomes "Rebase first" and sends the agent the rebase prompt).
2. Re-run `check_command` on the ticket branch if base moved since last pass.
3. Merge with `--no-ff` and message `T-<id>: <title>`, so each ticket is one
   revertable merge commit.
   - Base not checked out anywhere: merge without a checkout
     (`git merge-tree --write-tree` + `commit-tree` + `update-ref`, with the
     old sha as the expected value).
   - Base checked out in the main checkout and it's clean: run the merge there.
   - Base checked out and dirty: refuse with "commit or stash in <path> first".
4. Any failure leaves base untouched and the ticket in Review with the error.

### Behind base / rebase

After each merge, every ticket In Progress or Review whose branch lacks the new
base commit is marked "behind base". Review tickets: the agent is prompted to
rebase onto base, resolve conflicts, re-run checks and resubmit; ticket goes to
In Progress while it does. In Progress tickets: the note is queued to the agent
(existing ACP queue) and delivered at the end of its turn. Review then shows the
diff since your last review as well as the full diff.

### Permissions for unattended runs

Agents run without you watching, so permission cards stall them. Config
`permission_mode` maps to the ACP mode option the tab already exposes
(e.g. default / acceptEdits / bypassPermissions). Default for tickets:
**bypassPermissions** (owner's decision: fully trusted, no prompts), changeable
per project in board settings. When a stricter mode is chosen, a card open
longer than `blocked_after_secs` moves the ticket to Blocked with the command
shown on the card, and you can answer from the board.

### Config (per project, stored in SQLite `board_config`, edited in UI)

| Key | Default | Notes |
|-----|---------|-------|
| `auto_start` | on | Off = tickets wait until you press Start. |
| `max_concurrent` | 2 | Running tickets (In Progress, not Blocked/Review). |
| `base_branch` | repo's current branch at board creation | |
| `check_command` | empty (= no checks, warn on card) | e.g. `cargo test && npm test` |
| `check_timeout_secs` | 900 | |
| `max_check_retries` | 3 | |
| `model`, `effort` | project defaults | |
| `permission_mode` | bypassPermissions | Owner's default; stricter modes available. |
| `blocked_after_secs` | 120 | Permission card open this long → Blocked. |
| `allow_subagents`, `allow_teams` | on, off | Fed into prompt; teams off by default while tuning. |
| `prompt_template` | built-in default | Editable text; "reset to default". |
| `agent_ticket_mode` | auto | auto = agent-created tickets auto-start; hold = wait for you. |
| `max_created_per_run` | 5 | Tickets one run may create. |
| `setup_command` | empty | Run in new worktree before agent starts (e.g. `npm install`). |

**Rule: everything is configurable** (owner's decision). No behaviour constant,
prompt text, or limit is hard-coded; each lives in config with a default and a
"reset to default". Beyond the table above:

| Key | Default | Notes |
|-----|---------|-------|
| `max_nudges` | 1 | Turn ends without submit/ask → nudge this many times, then Blocked. |
| `nudge_prompt`, `checks_failed_prompt`, `rebase_prompt`, `send_back_prompt` | built-in | Editable templates, same variables as `prompt_template` plus `{{output}}` / `{{notes}}`. |
| `ask_timeout_secs` | 600 | How long `ticket.ask` waits before telling the agent to end its turn. |
| `branch_template` | `hmux/t-{{id}}-{{slug}}` | |
| `worktree_root` | existing agent-folder root | |
| `merge_style` | no-ff | no-ff / squash / ff-only. |
| `merge_message_template` | `T-{{id}}: {{title}}` | |
| `rerun_checks_before_merge` | when base moved | always / when base moved / never. |
| `auto_rebase_on_behind` | on | Off = only flag "behind base". |
| `delete_branch_on_merge` | on | |
| `archive_tab_on_done` | on | |
| `on_restart` | block | block / auto-resume. |
| `require_commits_to_submit` | on | |
| `notify_on` | blocked, review | Which states raise banners/sound. |
| `columns` | Backlog, In Progress, Review, Done | Rename only; states fixed. |

**Two levels**: global defaults in hmux Settings → Board; each project's board
settings override any key (shown as "inherited" until changed). Stored as JSON
in `board_config` (global row with `project_id` NULL).

Config changes apply to the next run; running tickets keep the config they
started with (stored on the run, so history shows what each run used).

### Data (SQLite, one file `hmux.db` in hmux's app data dir)

- `tickets(id, project_id, title, description, acceptance, state, sub_status,
  position, blocked_reason, created_by (user | ticket id), proposed (bool),
  created_ms, updated_ms)`
- `ticket_runs(id, ticket_id, agent_id, branch, worktree_path, base_sha,
  config_json, started_ms, ended_ms, outcome)`
- `ticket_checks(id, run_id, command, exit_code, output_tail, started_ms,
  ended_ms)`
- `ticket_events(id, ticket_id, run_id, ms, kind, payload_json)` — append only:
  state moves, progress, asks/answers, send-back notes, merges, errors.
- `board_config(project_id, json, updated_ms)`
- `schema_version` with forward-only migrations.

Project id = existing `WorkspaceId`. WAL mode. Ticket ids are per-project
integers shown as `T-<n>`.

### UI (Angular)

- **Board** entry per project (title bar or rail button + shortcut), opens a
  board pane in place of tabs.
- Columns: Backlog, In Progress, Review, Done; Blocked cards sit in In Progress
  with a red "needs you" state and also raise the existing "needs you" bar and
  notification.
- **New ticket** form: title, description (markdown, images via existing paste
  support), acceptance criteria.
- Card: `T-n`, title, live agent status (reuse status dot), progress line,
  elapsed, diff size, badges (behind base, checks failing, retries n/3).
- **Ticket detail drawer**: description, history timeline (from events), check
  output, Blocked question with answer box, Open tab, Reset.
- **Review drawer**: diff vs base (and since last review), file list, check
  result, agent summary, Approve & merge, Send back with notes.
- **Board settings** panel with the config table above.

## Later (slots kept, not built)

- **Reviewer agent**: built; see
  `2026-12-04-ticket-reviewer-agent-design.md`. A ticket passing checks waits in
  Review as `reviewing` while a read-only reviewer tab passes it, sends it back
  or raises follow-up tickets. Off by default.
- Planner agent for splitting tickets; dependencies between tickets.
- Create PR instead of local merge.
- Per-worktree ports and file copy (from `docs/ideas.md`).

## Left to the builder

- Exact SQLite crate setup, migration mechanism, module boundaries inside
  `tickets/`.
- How the board pane is routed in the Angular shell.
- Diff rendering (reuse `diff.ts` if it fits).
- Wording of the default prompt template and nudges.
- Test strategy: engine state machine as pure functions with fixture events;
  git operations against temp repos (as `worktree.rs` tests do); UI specs with
  `mock-api.ts`.
