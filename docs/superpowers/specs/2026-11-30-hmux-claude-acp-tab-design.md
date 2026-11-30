# "Claude" tab: hmux as an ACP client

*2026-11-30 · status: design, awaiting owner approval*

## Intent

Today every Claude tab runs the `claude` CLI in tmux, and hmux can only reach it by typing keystrokes and reading hooks. That is why subagents can't be messaged (they are loops inside the lead's process with no input channel), and why switching model typed into a half-written prompt.

Add a new tab type, **"Claude"**, that hmux drives directly, using the **Agent Client Protocol (ACP)**. hmux becomes an ACP client; Claude runs behind Zed's `claude-agent-acp` adapter, which is built on the Claude Agent SDK. hmux talks to it in structured JSON-RPC: send a prompt, stream replies and tool calls, answer permission requests, cancel. This round is the foundation. Owning subagents and messaging them is the next round, and this design must leave room for it.

Names (owner's decision): the new tab is **"Claude"**; today's terminal tab stays **"Claude Code"**.

## Goals

1. New-tab menu offers **Claude** alongside Claude Code and Terminal.
2. A Claude tab shows a chat view: the conversation (prompts, text, thinking, grouped tool calls) plus an input box. Typing and pressing Enter sends a prompt, and the reply streams in.
3. The tab status works like other tabs: Running while a turn is in progress; Needs you while a permission request waits; Done/Idle after the turn ends, with the same rules for focus, banners and sound.
4. Permission requests appear as a card in the chat with the options the agent offers (e.g. Allow once / Always / Reject). Picking one answers the agent.
5. Stop (Esc or a button) cancels the turn in progress.
6. It runs on the owner's existing Claude login (Max), the same way Zed does. hmux never sees or stores a credential.
7. Restarting the app brings the tab back with its history, resuming the session if the adapter supports that.

## Non-goals (this round)

- Owning subagents and messaging them (next round: hmux gives the agent its own `spawn_agent` / `message_agent` / `wait_agent` MCP tools; each spawned agent is another ACP session hmux owns).
- Other ACP agents (Codex, Gemini…). The code should not hard-code Claude where it doesn't need to (the agent's command line lives in one config spot), but only Claude is offered and tested.
- Multiple Claude accounts (separate design; per-session `CLAUDE_CONFIG_DIR`).
- Model and effort pickers, plan/permission-mode switching, slash commands, @-mentions, images, diff review UI, file-tree follow-along.
- Advertising client file-system or terminal capabilities to the agent (the agent uses its own tools).
- Agent teams in a Claude tab.

## Anti-goals

- No keystroke injection anywhere in this path.
- hmux must not collect, store or forward Claude credentials or tokens (Anthropic's terms forbid it). If the adapter reports it isn't logged in, show "Run `claude` in a terminal and `/login`" and stop.
- A Claude tab must not degrade Claude Code tabs: no shared state, no change to their hooks or behaviour.
- Never log conversation text (existing privacy rule for transcripts).

## Constraints and facts

- **Policy (checked 2026-11-30):** Anthropic's support article [Use the Claude Agent SDK with your Claude plan](https://support.claude.com/en/articles/15036540-use-the-claude-agent-sdk-with-your-claude-plan) says Agent SDK and third-party app usage draw from subscription limits. The adapter runs the `claude` CLI underneath, which reads the owner's existing login.
- **ACP:** JSON-RPC 2.0, newline-delimited, over the agent subprocess's stdio; stderr is logs. Official Rust crate `agent-client-protocol` (1.0, powers Zed): the client implements its `Client` trait. Docs: https://agentclientprotocol.com/libraries/rust.md , https://docs.rs/agent-client-protocol . Spec: https://agentclientprotocol.com .
- **Adapter:** `claude-agent-acp` (repo https://github.com/agentclientprotocol/claude-agent-acp, previously zed-industries/claude-code-acp). Ships as an npm package and as standalone binaries that bundle the `claude` CLI; `CLAUDE_CODE_EXECUTABLE` makes it use an installed CLI instead. The owner has Node 22 and `claude` 2.1.332 installed.
- **hmux today:** `AgentKind { Claude, Shell }` (`crates/hmux-core/src/store.rs`). Every agent has a tmux `session`; `AgentKind::` is matched about 85 times, mostly in `store.rs`, `app_state.rs`, `commands.rs`, `tmux.rs`. Status model: `Status { Idle, Running, NeedsYou, Done, Stopped }` plus alerts (`crates/hmux-core/src/status.rs`). The structured chat rendering already exists for subagents: `transcript-blocks.component.ts` (prompt pinned, text, collapsed thinking, grouped tool calls, show more).
- Dev and QA flavours must stay isolated from prod (`docs/dev-vs-prod.md`). Never launch app-opening scripts against the owner's prod hmux.

## Approaches considered

1. **Own Node sidecar on the Agent SDK.** hmux writes a small Node program that calls `query()` and speaks a private JSON protocol. Full control, but we write and maintain the protocol, the permission flow and the event mapping ourselves, for Claude only.
2. **ACP client in Rust + `claude-agent-acp` (picked by the owner).** Standard protocol, official Rust crate, adapter maintained by Zed and the ACP project, and other agents come for free later. We get only what the adapter exposes.
3. **Drive `claude -p --output-format stream-json`.** No extra dependency, but it's one process per prompt with no live permission round-trip, and no clean way to own subagents later.

Picked 2: least code we own, the same path Zed uses with subscription login, and ACP sessions plus client-supplied MCP servers are exactly the hooks the subagent-messaging round needs.

## Design

### Backend (Rust, `src-tauri/`)

- **Agent kind.** Add `AgentKind::Acp` with an agent id (`"claude"` for now) stored on the `Agent`. ACP agents have no tmux session. Every place that matches `AgentKind` gets an explicit ACP branch: no attach, no restart via tmux, no tmux hooks or status line. The builder decides whether `Agent.session` becomes optional or holds a sentinel.
- **Agent registry.** One config entry for "claude": the command to launch the adapter and the label "Claude". The command is the standalone adapter binary bundled in the app (see Owner's answers), with a dev-only override path for testing other versions. No network access at launch.
- **Process and connection.** One adapter process per Claude tab, started in the project's directory, with hmux's environment minus `CLAUDE*`, `ANTHROPIC*`, `HMUX_*` and `TMUX*` variables (the teams spike found leaked parent env). Then `initialize`, then `session/new` with the project's cwd (or `session/load` with the stored session id; see Persistence). A new module, e.g. `acp_runtime.rs`, owns the connections and implements the crate's `Client` trait.
- **Events to the UI.** Map `session/update` notifications (agent message chunks, thought chunks, tool calls and their updates, plan) into the same block model the subagent transcript view uses: prompt, text, thinking, tool_use, tool_result. Emit them as a Tauri event (`acp-update {agentId, blocks…}`), and keep the session's blocks in memory so the view can re-fetch on tab switch.
- **Commands:** `acp_prompt(agent_id, text)`, `acp_cancel(agent_id)`, `acp_permission(agent_id, request_id, option_id)`, `acp_blocks(agent_id, from)`.
- **Status.** Prompt sent → Running. `request_permission` waiting → NeedsYou (with the existing needs-you banner). Prompt response returned → Done (or Idle if focused), with the existing Finished banner rules, including the new "no banner while subagents/teammates run" rule where it applies. Adapter process exits unexpectedly → Stopped, with its stderr tail shown in the tab.
- **Not logged in.** The adapter's auth error (ACP `authenticate` / auth-required error) → a clear message in the tab; never start an auth flow that hands hmux a token.
- **Persistence.** Store the ACP session id on the agent. On relaunch, `session/load` if the adapter advertises it (it replays history as updates); otherwise start a new session and show a "previous conversation not restored" note. History is not written to hmux's own store this round.
- **Stop / close / remove** kill the adapter process. Restart = kill, then start and load the session.

### Frontend (Angular, `ui/src/app/`)

- New-tab menu and command palette: **Claude** entry (logo icon; Claude Code tabs get a small `>_` corner mark to tell them apart).
- A Claude tab body is a `hmx-chat` view: `hmx-transcript-blocks` for the conversation (reused; the live, still-running tool call stays expanded as it is for subagents) and an input box pinned at the bottom (Enter sends, Shift+Enter for a newline, disabled while a turn runs, Esc cancels).
- Permission card inline at the end of the conversation, one button per option, keyboard reachable.
- Status line reused from the subagent view (verb, elapsed time, tokens if reported).
- `api.service.ts` and `mock-api.ts` get the new commands and event.

## Testing

- Rust: unit tests for the update→block mapping and the status transitions, using a fake ACP agent (a small test binary or in-process `Agent` impl from the crate) that scripts updates, a permission request, cancel, crash and auth error. No real Claude in unit tests.
- Angular (vitest): chat view input, sending, disabled-while-running, cancel, permission card, crash and not-logged-in states.
- End to end: the `hmux-qa` agent in the QA build with a real Claude tab (Haiku or Sonnet, trivial prompts), covering a reply, a tool call, a permission prompt, cancel, relaunch/resume and a Claude Code tab unaffected. Real runs spend subscription quota, so only with the owner's go-ahead, and never against prod hmux.

## Owner's answers after the builder check

- **Separate from the owner's Claude Code setup; ask every time.** A Claude tab does not load `~/.claude/settings.json`, project `.claude/` settings, CLAUDE.md, skills or plugins, and starts in the ask-before-acting permission mode, so every tool use goes through the permission card. "Always allow" must not write into the owner's Claude Code settings: keep it to the session, or store it in hmux's own data dir. Constraint: the tab must still use the owner's existing login, so isolation cannot simply point `CLAUDE_CONFIG_DIR` at a fresh folder, because that would also hide the login. The spike must find how the adapter controls which settings load (e.g. the SDK's `settingSources` option, or an adapter flag or env) while still reading the login.
- **hmux ships to other people, who may not have Node.** Bundle `claude-agent-acp`'s standalone binary for each macOS architecture inside the app, pinned to a version per hmux release. It carries its own `claude` CLI, so no Node or Claude Code install is needed. Login: if the user isn't logged in, the tab offers **Log in**, which opens a Terminal tab running the bundled `claude` so the user does `/login` in the unmodified CLI. hmux never touches the credential. The spike checks that the bundled CLI and an installed Claude Code share the same login. **Owner to check before shipping:** that redistributing the adapter's bundled `claude` binary inside hmux is allowed (adapter licence, Claude Code licence and terms).

## Calls made after the builder check (designer's calls, owner to check)

- **Spike is step 0 of the plan.** The plan starts with the four spike questions below, run in the QA flavour with trivial prompts, and branches on their answers: load supported → replay path with a "loading history" state, else a "not restored" note; the logged-out error shape decides where it is detected. Updates carry an optional parent id from the start, so round 2 doesn't reshape the block model.
- **Lazy start.** A restored Claude tab starts no process at app launch. It shows Idle and its last known title, and the adapter starts when the tab is first shown or sent a prompt, with a "Starting…" state (the existing connecting dot flash). Crash → Stopped, with Restart.
- **Same tab as any other.** A Claude tab is project-level and lives in the same tab strip, palette and agent list, with rename, reorder, close and remove. Agent teams, subagent chips, the effort and model pills, the usage meter feed and the statusline are no-ops for it this round. Every `AgentKind` match gets an explicit `Acp` arm; the plan lists which arms do real work.

## Left to the builder

- Exact `agent-client-protocol` crate API usage and version, and the adapter package name or version to pin (verify both from their docs and repos; don't assume from this document).
- How the adapter gets installed or cached and found at launch.
- Whether `Agent.session` becomes optional or a sentinel, and how `AgentKind::Acp` stores its agent id.
- Event payload shapes and whether updates are batched.
- Chat view layout details, within the existing app style.

## Open questions for the spike before the plan

- Does `claude-agent-acp` pick up the owner's existing Claude login on this machine with no extra step, and what error does it give when logged out?
- Does it support `session/load` (resume after relaunch)?
- Which permission options does it offer, how is the starting permission mode set, and where does "Always allow" persist?
- How to stop it loading the user's Claude Code settings, CLAUDE.md, skills and plugins while still using their login.
- Do the bundled standalone `claude` and an installed Claude Code share one login?
- Does a subagent the agent spawns show up in `session/update` at all? This tells the next round how much it must build itself.
