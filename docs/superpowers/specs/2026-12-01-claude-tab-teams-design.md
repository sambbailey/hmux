# Claude tab: agent teams (hmux-run) — Design

*Date: 2026-12-01 · Status: awaiting owner approval · Approach A picked by owner*

## Intent

The owner is rebuilding Claude Code's features inside hmux's own SDK ("Claude") tab, aiming to behave as close to Claude Code as possible. Subagents are done (`2026-12-01-claude-tab-subagent-tabs-design.md`). Teams are the next piece: long-lived teammates that coordinate with each other and a lead, where every teammate is a tab the owner can type into, and the lead always knows what the owner told them.

Why not Claude's own teams: in the SDK tab, Claude Code runs teammates in-process inside the lead's adapter. The adapter (`claude-agent-acp`) keeps no record of them, streams nothing for them, and refuses to prompt child sessions (read in adapter source, 2026-12-01; see also `docs/acp-subagent-spike.md`). Native teams would be invisible and unreachable. So hmux runs the team itself, on top of the subagent machinery.

## Goals

- A lead can start teammates that **stay alive** between tasks (no auto-tidy) and take more work.
- **Peer messaging**: any team member (lead or teammate) can message any other member by name.
- **Shared task list** per team: members add, list, claim and finish tasks.
- Each teammate is **its own tab** in the lead's tray; the owner can type to it; the lead hears about it (same `OwnerToSub` notes as subagents).
- The owner can see the task list.
- Behaviour mirrors Claude Code teams: the lead decides when to form a team (on the owner's ask or its own judgment), shuts teammates down when the work is done, never asks the owner "shall I close them?".

## Non-goals

- Native Claude Code teams in the SDK tab (`TeamCreate`, `SendMessage`, `TeamDelete` stay disallowed).
- Teams of teams: teammates cannot start teammates or subagents.
- Cross-project or cross-lead teams.
- Changing terminal (tmux) teams; they keep working as they do.
- Steering (mid-turn delivery); messages land at the next turn or tool result, as for subagents.
- Merging worktree branches back; the owner or lead does that with git.

## Anti-goals (failure even if it works)

- The lead or a teammate asking the owner whether to close teammates.
- Teammates silently burning tokens: an idle teammate must cost nothing (no turn runs unless a message or the owner wakes it).
- Message storms: two teammates replying to each other forever.
- The lead's chat filling up with note text (notes stay hidden in the view, as now).

## Constraints

- Same isolation as subagents: own `claude-agent-acp` process per teammate, `settingSources: []`, same `_meta`; `disallowedTools` [Agent, Task, SendMessage, TeamCreate, TeamDelete] on teammates.
- Tools go through the existing `hmux-hook mcp` bridge and request socket; token per agent (teammates get one too, since they call tools).
- Conversation text is never logged.
- Lock order stays tabs → store/roll/subs.
- Dev/QA builds only for testing; never touch prod.

## Approaches (considered)

- **A. hmux runs the team (picked).** Teammates are hmux ACP agents like subagents, long-lived, with peer messaging and a shared task list as hmux MCP tools. Every teammate is a real tab; builds on working code. Cost: our version of teams, not byte-for-byte Claude Code.
- B. Native teams + hmux watching `~/.claude/teams` files and writing inboxes. Exact Claude behaviour but undocumented file format, no live transcript for teammates, breaks on Claude Code updates. Rejected.
- C. SDK lead in tmux pane mode. The SDK tab has no tmux. Rejected.

## Design

### Model
- A **teammate** is an ACP agent with `parent_id = lead` and `role = Teammate` (subagents get `role = Subagent`; existing records default to Subagent). Stored in `AcpAgentInfo`, persisted like subagents.
- A **team** is implicit: the lead plus its teammates. No separate team object, except the task list stored on the lead (`team_tasks`).
- Teammates never auto-tidy. When the work is done the lead **shuts them down** (`stop_agent`, below): the process stops and the tab becomes a chip the owner can still open to read (owner's pick, 2026-12-01; same as a tidied subagent). Deleting for good is still `close_agent` or the owner's Remove; removing the lead cascades, as today.
- A stopped teammate restarts when the lead messages it (`message_agent`) or the owner types to it. A peer `team_message` to a stopped teammate fails with "alpha is stopped; ask the lead" (*my call*: only the lead brings members back).

### Tools (hmux MCP)
Lead gets (in addition to the subagent tools):
- `spawn_agent` gains `teammate: bool` (default false). With `teammate: true` the new agent is a teammate: long-lived, has team tools, is told its name and the team roster.
- `message_agent` works on teammates too (already on subagents), restarting a stopped one.
- `stop_agent(name)` (new): shut a teammate down, keep its tab as a chip. Works on subagents too.
- `close_agent` text stays "only to delete".

Every team member (lead and teammates) gets:
- `team_message(to, text)`: message another member by name (`"lead"` names the lead). Delivery: target idle → starts a turn with the message; target busy → queued note delivered at its next turn or tool result. Returns at once; never blocks.
- `team_tasks()`: list tasks (id, title, status open/claimed/done, owner, short note).
- `task_add(title, detail?)`, `task_claim(id)`, `task_done(id, note?)`. Claim fails if already claimed by someone else.
- `team_roster()`: names, roles, state (running/idle/needs you/stopped).

Teammates do **not** get `spawn_agent`, `wait_agent`, `close_agent`.

### Notes and wakes
- New `NoteKind::PeerMessage { from, to, text }`, rendered `[Teammate "alpha" says: …]` to the target.
- The **lead** also gets a one-line note for each peer message between teammates (`[alpha → beta: <first 200 chars>]`), queued, not waking, so it knows what the team said (Claude Code shows the lead peer DM summaries too).
- **Finish reports go to the lead only** (as Claude Code's idle notices do; *my call*). A teammate's finished turn becomes a note to the lead: it wakes the lead (as `SubReplied` does today) only when the lead started that work (`spawn_agent`/`message_agent`); otherwise it queues. Peers never receive automatic finish text; they get only explicit `team_message`s. So one peer message causes at most one turn in the target.
- **Busy target** (*my call*): a peer message to a busy member goes into that member's prompt queue (the same queue the owner's typed-ahead messages use, visible in its tab) and is sent when it goes idle; a stopped-by-restart member is started. Nothing waits forever.
- **Storm guard** (backstop): a member can wake another at most N=6 times without an owner or lead turn in between; after that, messages queue without waking and the lead gets a note `[Teammates alpha and beta are messaging in a loop; paused waking.]`.

### Processes (*my call*)
- An idle teammate keeps its adapter process while the app runs (memory only, no tokens), so replies are quick.
- After an app restart teammates are not relaunched up front; a teammate starts on its first wake (message, owner typing, or lead call), as the lead does today.

### Status roll-up
- Lead tray badge rolls up teammates the same way as subagents (needs-you wins, running next).
- Lead does not wait on teammates; `wait_agent` on a teammate is allowed for the lead (blocks up to timeout, same as subagents).

### UI
- Teammates show as tabs in the lead's tray, beside subagent tabs, with a small "team" marker (initial dot in the member colour). They never move to a chip on their own.
- A **Tasks** button on the lead tab head opens a popover listing the team's tasks (title, status, owner). Read-only for the owner in this round.
- Removing a teammate tab: context menu Remove (same as subagents), which tells the lead with a note.

### Preamble
Teammates get a preamble: their name, the lead's name, the roster, the tools, and the rules: keep the task list current, message peers with `team_message` rather than writing to the owner, end each turn with a short summary, never ask the owner about closing anyone. The lead's preamble gains a short "teams" section: when to use teammates vs subagents (teammates for long, parallel, coordinating work; subagents for one-off jobs), close teammates when the team's work is done.

### Settings (owner, 2026-12-01: "I don't want to force anything")
Nothing here is forced; both default off.
- **Agent teams** — the existing `agent_teams` switch (terminal tabs) now also covers the Claude tab. Off: the lead has subagents only (no `teammate` option, no team tools). On: teams as above. Teammates that already exist keep working when it is switched off; only new spawns are gated. Applies to new and restarted Claude tabs (tools are fixed at session start).
- **Agent folders** — new setting `agent_folders`, Settings → Agents → Claude Code section, three values:
  - `same` (default, today's behaviour): subagents and teammates work in the project folder.
  - `lead`: `spawn_agent` gets a `worktree: bool` option; the lead picks per agent (as Claude Code's `isolation: "worktree"`).
  - `always`: every new subagent and teammate gets its own git worktree.
  - A project that is not a git repo (or no `git`) falls back to the project folder silently, one eventlog line.
- **Worktrees** (*my calls*): created under hmux's data dir (`<data>/worktrees/<workspace id>/<slug>`, never inside the repo), on a new branch `hmux/<slug>` from the project's current `HEAD`. Kept while the agent exists (a stopped or tidied agent restarts in the same worktree). When the agent is deleted: no changes (clean, no commits past its base) → worktree and branch removed; changes → both kept and the lead gets a note `[Subagent "x" left changes on branch hmux/x (<path>)]`. Removing the lead or the workspace keeps changed worktrees the same way, without a note.

## What's left to the builder
- Exact tool JSON schemas and result texts.
- Where `team_tasks` lives in the store and its persistence format.
- Member colour assignment.
- The exact storm-guard counter reset rule, as long as it matches the text above.

Also left to the builder (*my calls*, from the builder check): the lead's ordinary subagents are not team members (no team tools, not in `team_roster`); a lead with no teammates still sees the team tools, which answer "no teammates yet".

## Open questions
None.
