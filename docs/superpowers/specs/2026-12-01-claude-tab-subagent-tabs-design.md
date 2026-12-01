# Claude tab: subagents as chat tabs you can talk to

*2026-12-01 · status: design, awaiting owner approval*

## Intent

Claude Code lets you open a subagent and talk to it. The terminal tabs in hmux can only watch a subagent (chips plus a read-only transcript) because a subagent there is a loop inside the lead's process with no input channel. The new "Claude" tab (hmux as an ACP client over `claude-agent-acp`) has no tmux, no hooks and no transcript files, so none of that machinery exists for it either.

The owner wants: **when the lead in a Claude tab spawns a subagent, that subagent appears as its own tab, a normal chat with an input box, and the owner can type to it directly, exactly as they type to the lead.** The lead must always know what the owner told a subagent.

## Why this approach (what the spike of the docs showed)

The adapter has a native path: a client that declares `clientCapabilities.subagents` gets each Agent/Task subagent as a child ACP session with `subagent_update` state (`running`, `requires_action`, `idle`). It cannot be used for this goal. From `claude-agent-acp` v0.113.0 `docs/subagent-sessions.md`: *"A client cannot prompt or otherwise change a child: any other request that names a child fails with -32602"* (only `session/cancel` of a child is allowed). The only way to message a native child is the lead model calling `SendMessage`, which is a relay through a lead turn, not a direct chat.

So hmux owns the subagents.

## Goals

1. The lead can spawn a subagent. It shows as a chip on the Claude tab, and opens as its own tab with the same chat view, input box, permission cards, status dot, stop and Esc behaviour as the lead's tab.
2. The owner types to a subagent directly: Enter sends `session/prompt` to that subagent's own ACP session.
3. The lead always knows what the owner told a subagent, and what the subagent answered (see Lead awareness).
4. Several subagents can run at once. A subagent's permission requests appear in its own tab and feed the status model (Running / Needs you / Done) and banners like any tab, labelled with the Claude tab they belong to.
5. A finished subagent keeps its session, so it can be messaged again by the owner or by the lead.
6. Subagents come back after an app restart with their history (same `session/load` path the Claude tab already uses).

## Non-goals

- Agent teams (lead plus peer teammates) for Claude tabs. They need their own spike; the adapter's support is unknown.
- Nested subagents (a subagent spawning subagents). The first version gives subagents no spawn tools.
- Subagents for Claude Code (terminal) tabs. Unchanged.
- Other ACP agents.
- Matching Claude's built-in subagent types (Explore, Plan, custom `.claude/agents`). Claude tabs already skip `~/.claude` and project settings (`settingSources: []`), so those are not loaded today.

## Anti-goals

- No keystroke injection anywhere.
- hmux never touches credentials (unchanged rule). Subagent sessions use the same adapter, the same login, the same isolation `_meta` as the lead.
- A subagent feature must not change Claude Code tabs, and must not make a plain Claude tab (no subagents spawned) behave differently.
- Never log conversation text (existing rule), including the notes passed to the lead.
- A message the owner sends to a subagent that the lead never learns about is a failure, even if it technically worked.

## Constraints and facts

- Existing: one adapter process per Claude tab (`Conn` per `Tab`, keyed by agent id); `session/new` and `session/load` are sent with `"mcpServers": []` and an isolation `_meta` (`acp_runtime/mod.rs`, `isolation_meta()`); the adapter starts sessions in `auto` and hmux then calls `session/set_mode` with the remembered `settings.claude_mode` (so not necessarily "ask every time"); model and effort go through `session/set_config_option`, not `_meta`; the lead's turns can be `/compact`, auto-compact, handoff and rollover turns (`seed_prompt`), and a rollover kills and restarts the session; blocks flow through `acp_runtime/blocks.rs` into `hmx-transcript-blocks`; an `Agent` has `AgentKind::Acp` and `acp: Option<AcpAgentInfo>` (`crates/hmux-core/src/store.rs`).
- ACP lets a client pass `mcpServers` on `session/new` and `session/load`. The adapter forwards them to the SDK. **Unverified here:** that a client-supplied MCP server's tools reach the lead, how to turn the built-in Agent/Task tool off (the SDK's `disallowedTools`, passed through `_meta.claudeCode.options`, is the likely route), and whether one adapter process can host several concurrent sessions (the protocol allows it) or each subagent needs its own process.
- The v1 "background child output follows the prompt response" behaviour is about native Agent/Task children, which are disabled here. For hmux-owned subagents the equivalent is that hmux-generated wake prompts to the lead go through the existing mid-turn queue and the auto-compact check in `on_response(Prompt)`, which may send `/compact` first.
- The adapter forwards `session/cancel` per session.
- Dev and QA flavours stay isolated from prod. Never run app-launching scripts against the owner's prod hmux. Real runs spend subscription quota, so use Haiku and trivial prompts, and only with the owner's go-ahead.

## Approaches considered

1. **Native child sessions (`clientCapabilities.subagents`).** Least code, native subagents, but the owner cannot prompt a child (adapter rejects it). Any messaging is a relay through a lead turn. Dropped for the stated goal; it is still the right source if a read-only view is ever wanted.
2. **hmux-owned subagents through hmux's own MCP tools (picked by the owner).** hmux hosts an MCP server giving the lead `spawn_agent`, `message_agent` and `wait_agent`, and turns the built-in Agent/Task tool off. Each subagent is a session hmux owns, so direct prompting, tabs and status come from code hmux controls. Cost: more code, and the model sees hmux's tools rather than Claude's built-in ones.
3. **Native children now, own subagents later.** Considered; the owner chose to go straight to 2 because a relay does not meet the goal.

## Design

### Tools the lead gets (an MCP server hosted by hmux)

- `spawn_agent {name?, prompt, model?, background?}`: creates a subagent in the lead's project directory, sends `prompt` as its first turn. `background: false` (default, like Task) blocks until the subagent's turn ends and returns its final message. `background: true` returns an id immediately.
- `message_agent {agent, text}`: sends a prompt to an existing subagent (running: queued as its next turn; idle or finished: starts a new turn). Returns immediately.
- `wait_agent {agent}`: blocks until the subagent's current turn ends, returns its final message.

The server runs inside hmux (a local, user-only endpoint, with a per-lead-session credential so one Claude tab cannot drive another's subagents). The transport (stdio helper versus local HTTP) is left to the builder, subject to the spike.

### Subagent sessions

- A subagent is a new `Agent` of a new kind or flag (`parent_id` = the lead; project-level, like any tab). Reuse `AgentKind::Acp` with `acp.parent` set, if that keeps the 85-odd `AgentKind` matches simple. Builder's call.
- Same adapter, same `_meta` isolation. **Mode, model and effort are copied from the lead tab's current values at spawn** (not the global remembered picks). A pick made in a subagent tab applies to that subagent only and never writes the global remembered picks. `spawn_agent`'s `model` override goes through `session/set_config_option` with the adapter's values, as the existing model picker does.
- Subagents get neither the hmux spawn tools nor Claude's own Agent/Task, SendMessage or team tools (the same disabling option is passed on their `session/new` and `session/load`), so no nesting.
- hmux's own tools (`mcp__hmux__*`) are pre-approved through the adapter's allowed-tools option so they don't raise a card every call; everything else still follows the mode. The spike confirms the option works (designer's call).
- Persistence: the subagent's ACP session id is stored on its agent, like the lead's; relaunch uses `session/load` lazily (starts when first shown or messaged). A lead's `session/load` must re-pass `mcpServers` with a freshly issued credential (both existing call sites hardcode `[]`).

### Lead awareness (the owner's rule: the lead always knows)

Every subagent turn has an **origin**: *lead* (started by `spawn_agent` or `message_agent`) or *owner* (typed in the subagent tab). A message the owner types while a lead-origin turn is running is queued as the subagent's next turn, which is owner-origin. A turn's finish is routed by its origin.

- **Owner → subagent messages.** Each message the owner types to a subagent is recorded for the lead as a note, e.g. `[The user told subagent "tests": skip the integration suite]`, wrapped in an hmux marker so it can be parsed out again (see Replay).
  - hmux does not start a lead turn for it. Notes go in a per-lead queue that is **persisted in the store**, so a quit or crash never loses one.
  - Delivery, whichever comes first: (a) **any hmux tool call the lead makes** (`spawn_agent`, `message_agent`, `wait_agent`) returns pending notes in its result, and `message_agent` to a subagent with unflushed notes includes them, so a lead that is mid-turn cannot silently contradict the owner; (b) the lead's next ordinary prompt gets them prepended.
  - **Never prepended to** `/compact`, auto-compact, a handoff brief or a rollover `seed_prompt`: those turns skip the flush and the notes wait for the next ordinary turn. On a rollover, pending notes are carried into the seed brief as plain text. A compact that runs after a note was delivered may summarise it away, which is accepted.
  - Notes show in the lead's chat as a small muted line ("told subagent tests"). The text is the owner's words, never logged.
- **Subagent → lead replies, by origin of the turn that ended:**
  - *Lead-origin, lead blocked in `spawn_agent`/`wait_agent`:* final message plus pending notes in the tool result. No extra turn.
  - *Lead-origin, lead not blocked (background spawn, or `message_agent`):* hmux sends the lead a short prompt ("subagent X finished: …") once the lead is idle. This starts a lead turn, because the lead asked for the work. The wake is persisted until delivered, so a restart cannot drop it.
  - *Owner-origin:* final message queued as a note, `[Subagent "tests" replied: …]`. No lead turn.
- If a note is queued and the lead then has nothing else to do, nothing wakes it: it learns at its next prompt or hmux tool call. Deliberate cost trade-off; may be revisited.
- **Restart recovery.** A foreground `spawn_agent` that was in flight when the app quit is lost with the lead's turn; on relaunch it is treated as a background spawn, so the subagent's completion wakes the lead with its result.
- **Replay.** After `session/load` the notes come back inside the lead's `user_message_chunk`. The block mapper recognises the marker and renders them as the muted line, not as part of the owner's prompt, and keeps them out of `reply_since_last_prompt` and prompt blocks.

### UI

- Chips on the Claude tab for its subagents (name, status dot, elapsed), reusing `subagent-chips` and `team-tray` look where possible; they need a second data source (the new subagent agents, not hook events).
- A subagent tab is a `hmx-chat` view exactly like the Claude tab's, with a header "From <lead> · <name>", stop button, and a "told the lead" indicator on its own messages.
- Notes lines in the lead's chat as above.
- A subagent's permission request raises a needs-you banner naming the Claude tab and subagent; clicking opens the subagent tab.
- **Where they live.** A subagent is a normal project-level `Agent`: it appears in the tab strip right after its lead (grouped like the team tray), in the palette and in the agent list.
- **Close vs remove (same as other tabs).** Closing a subagent tab stops its process and hides the tab; the chip stays and the session is kept, so the lead's `message_agent`, or the owner via the chip, restarts it lazily. Remove deletes it; `message_agent` to a removed subagent errors. Closing or removing the lead removes all its subagents.
- **Status roll-up.** The lead's tab status is Running while it or any subagent runs, and Needs you while any subagent has a permission request open (its chip shows the amber mark; the banner names the subagent and opens its tab). The lead's Finished banner is suppressed while any of its subagents is running, following the existing "no banner while subagents run" rule, and fires when the last one ends.
- **Stop.** Esc or Stop on the lead while it is blocked in a foreground `spawn_agent`/`wait_agent` cancels the lead's turn and also the foreground subagent turn it is waiting on, so nothing is orphaned; background subagents are untouched. Esc or Stop in a subagent tab cancels only that subagent.

### Backend (Rust, `src-tauri/`)

- Extend `acp_runtime` to hold child tabs keyed under their lead, start them on demand, route `session/update`, permission requests and prompt results to the right tab, and expose the MCP server's calls (`spawn`, `message`, `wait`) as in-process operations.
- A note queue per lead; flush rules as above.
- New commands: spawn/stop/rename for subagents are internal (driven by the MCP tools and the UI's stop/close); UI uses the existing `acp_prompt`/`acp_cancel`/`acp_permission`/`acp_blocks` with the subagent's agent id.

## Step 0: spike (before any plan task)

In the QA flavour or a scripted client, on Haiku with trivial prompts, with the owner's go-ahead:
1. Pass an MCP server in `session/new`; does the lead call its tools, and does an MCP tool call that blocks for a minute (foreground `spawn_agent`) stay alive without the adapter or SDK timing out?
2. Which `_meta.claudeCode.options` setting disables the built-in Agent/Task tool, and does the model then use `spawn_agent` when told to?
3. Can one adapter process run several sessions concurrently, each with its own prompt and permission requests? If not, the design uses one process per subagent (more memory, same logic).
4. After a prompt turn ends, does a later `session/prompt` on the same session work, and does `session/load` replay it?
5. Do the pre-approve option (`mcp__hmux__*` allowed) and the disable option (Agent/Task, SendMessage, team tools) both work through `_meta.claudeCode.options` on `session/new` and `session/load`, including in Manual mode?

The plan branches on the answers; a failed answer 1 or 2 returns the design to the owner. If answer 3 is "one process per subagent", expect each subagent to cost the adapter plus its own `claude` process, which is the smaller code change (the runtime is one `Conn` per `Tab`) but heavier on memory; multi-session-per-process would mean reworking routing by `sessionId`.

## Testing

- Rust: unit tests for the note queue and flush rules, spawn/message/wait state machine, status roll-up, and persistence/lazy start, using the existing fake ACP agent extended to script several sessions; no real Claude in unit tests.
- Angular (vitest): subagent chips, subagent tab input/cancel/permission, note lines.
- End to end: the `hmux-qa` agent in the QA build with a real Claude tab: spawn two subagents, type to one, check the lead's next reply shows it knows, permission prompt in a subagent, stop, relaunch/resume, plain Claude tab and Claude Code tab unaffected. Only with the owner's go-ahead, never against prod.

## Left to the builder

MCP transport and endpoint security details; one process versus many (per spike); whether `AgentKind::Acp` gains a parent field or a new kind; chip and tab visual details within the existing style; note wording; how the final message is chosen when a turn ends without text.

## Calls made after the builder check (designer's calls, owner to check)

- Note queue and pending wakes are persisted; flush skips slash-command, handoff and rollover turns; rollover carries notes into the seed brief.
- Turn origin decides routing (lead-origin wakes or returns; owner-origin queues only). Any hmux tool result carries pending notes.
- Closing a subagent tab hides it and keeps the session; remove deletes it. Subagents sit in the tab strip after their lead.
- Lead status rolls up its subagents; Finished banner suppressed while any runs.
- Esc on a blocked lead also cancels the foreground subagent it waits on.
- hmux's own tools are pre-approved; all other tools follow the mode.
- Subagents copy the lead's current mode/model/effort and never write the global remembered picks.
- Subagents also lose Agent/Task, SendMessage and team tools.

## Open items for the owner

None. The "no wake-up for a queued note" trade-off above is the designer's call.
