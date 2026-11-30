# Subagent transcript view: design

Date: 2026-11-30. Builds on `2026-11-30-hmux-subagent-tabs-research.md` and the subagent-tabs plan in `docs/superpowers/plans/`.

## Intent

Opening a subagent chip shows a live, readable transcript of that subagent inside the tab, laid out like Claude Code's own subagent view, and lets the user talk to it. The owner wants to (1) read what it is doing, (2) see why it is stuck, and (3) message it directly, without keystroke injection into the lead's terminal.

Today `subagent-panel.component.ts` polls once a second and shows flat "kind / text" rows, read-only, with a "Message via lead" button that only prefills the lead's prompt.

## Goals

- Prompt block: the first user record, clipped with expand.
- Tool activity grouped like the TUI: a collapsed group reads "Searched for 1 pattern, ran 6 shell commands"; expanded, each call is `● Name("arg")` with an indented `⎿` result line (`Did 1 search in 5s`). The active (last, unresolved) group stays expanded. Thinking is collapsed by default. Text renders as markdown.
- Status line while running: `<verb>… (<elapsed> · ↓ <tokens>)`; when finished: `Done in 40s · 77.1k tokens`. Header: `From main · <label>`.
- "Why is it stuck": show the current tool and how long it has been running, and an idle/stale indicator when the transcript file has not changed for a while.
- Tests at three levels (see Testing).

**Scope decision (owner, after the builder check): this round is the view only.** No inbox writing and no new input box. The existing "Message via lead" button stays exactly as it is. Direct messaging to a subagent is a separate later piece of work that the owner wants to do properly; the research on it is kept below for that.

## Non-goals and anti-goals

- No keystroke injection into the lead's TUI. The owner dislikes forced control; a feature that works only by typing into the lead's terminal is a failure even if it technically works.
- No attempt to embed a real terminal attached to the subagent (not possible: a subagent is an async loop inside the lead's process, with no pane, PID or socket).
- No exact match of the TUI's token counter. Streaming partials are not in the file, so the count steps up per assistant message.
- Not in this round: any inbox write or other direct-delivery path, a new input box, the teammate-detection plumbing and `messageRoute` DTO field, delivery state; diffs for Edit calls, nested subagents via `parentAgentId`, stop/kill from the panel, in-transcript search, teammate (agent-team pane) transcripts.

## Constraints

- Transcript files are `~/.claude/projects/<proj>/<session>/subagents/agent-<id>.jsonl` plus `agent-<id>.meta.json`. The format is undocumented and can change between CLI versions: parse defensively and fall back to plain rows for unknown record shapes.
- Transcripts can reach about 9 MiB: stream in chunks by byte offset (existing `read_rows(path, from_offset, max_rows)`), cap blocks and virtualise the list.
- Privacy: transcript text goes to the window only and is never logged (existing rule).
- The panel already replaces the pane body in the tab (`app.component.ts:303-309`); the `openSub` signal (`:969`, `openSubagent` `:978`) stays as is.
- `hmux-hook` and hook attribution are being hardened separately (commit `f504cf6`); this work must not depend on hook payload contents beyond what exists.

## Approaches

- **A. Native render (chosen).** Backend parses JSONL to blocks; Angular renders components. Robust, selectable text, themed. Cost: we own the formatting rules; format drift risk.
- **B. Drive the real TUI view with `tmux send-keys`.** Exact look and real messaging (verified on 2.1.332), but fragile and it is exactly the forced control the owner rejected. Dropped.
- **C. Native view plus an input box (chosen for messaging).** Same view as A.

Chosen: A with C's input. The owner confirmed all three needs (read, diagnose, talk), so the input box is in scope.

## Design

### Backend (`src-tauri/src/subagent_transcript.rs`, `commands.rs`)

- Replace flat `Row` with a `Block` enum: `Prompt{text}`, `Thinking{text}`, `Text{md}`, `Tool{id, name, args_summary, result: Option<{ok, summary, lines}>, started_ms, ended_ms}`, `Message{from, text}`. Keep the existing offset tailing and the skip list (`api-request*`, `data-flow*`, `attachment`) and the 2000-char clip.
- Join `tool_use` to `tool_result` by `tool_use_id`. Results always follow their call, so the reader may carry unresolved calls forward between chunks, or the frontend merges by id; builder's call.
- Per-tool argument summarizer replaces `tool_summary` (`:36`): `WebSearch("query")`, `Bash(cmd)`, `Read(path)`, `Grep(pattern)`. Result one-liners from `toolUseResult` (stdout line count, files found) with the duration from timestamps, falling back to the first line of the result.
- `Chunk` gains `stats {first_ts, last_ts, out_tokens, tool_count}`: elapsed = last minus first timestamp (now minus first while running); tokens = sum of `message.usage.output_tokens` over assistant records.
- Live update: shorten the poll to about 500 ms in this round. A file-system watcher pushing a `subagent-rows` event is a later step.
- Detect a user record that is a message from the lead (e.g. a "Message from @team-lead" shape) and emit `Message`; fall back to a plain user text block if the shape is not recognised.

### Frontend (`ui/src/app/`)

- `subagent-panel.component.ts` becomes the container: signals `blocks`, `offset`, `stats`, `stickToBottom`, `expanded: Set<id>`.
- New components: `prompt-block`, `tool-group`, `tool-call`, `text-block`, plus a status line and header. Group consecutive tool calls with no assistant text between them into one group; category labels: Grep/Glob "searched for N patterns", Read "read N files", Bash "ran N shell commands", Edit/Write "edited N files", WebSearch/WebFetch "searched the web".
- Expanded results capped at 2000 characters with a "show more" action. Virtualised list, 1000-block cap.
- "Stuck" indicator: current unresolved tool name with elapsed time; a muted "no activity for Ns" when the file mtime is stale (reuse `STALE_MS` semantics from `subagents_runtime.rs`).
- Update `mock-api.ts` and `api.service.ts` types.

### Messaging: DEFERRED, not part of this round

Kept as research for the later messaging work. Nothing in this section is built now. The view must not preclude it: leave room at the bottom of the panel for an input area later.

Two paths, chosen per subagent, neither injecting keystrokes:

1. **Named subagent (in-process teammate)** when agent teams are enabled: write an entry to `~/.claude/teams/session-<first 8 chars of the lead's session id>/inboxes/<agent-name>.json`. Verified format (Claude Code 2.1.332): JSON array of `{"from":"team-lead","text","summary","timestamp":"<ISO8601 Z>","msgV":1,"msg_id":"<uuid>","type":"message","read":false}`. Write atomically (temp file then rename), create `inboxes/` if missing, append to the existing array. Verified behaviour: a teammate in the middle of a long run does not see it until it goes idle, then wakes for a new turn containing it. The UI must say so ("delivered when it next goes idle") and show delivery state (queued, read).
2. **Plain unnamed subagent:** no external channel exists. Keep the existing lead-relay fallback (prefill the lead's prompt with the message, user sends it) and label it plainly as relayed through the lead.

Deliberately deferred: a hook-based queue (hmux's existing `PreToolUse`/`PostToolUse` hook returning `additionalContext` keyed by `agent_id`) would give mid-run delivery for any subagent, but it is untested; a short spike should check it before it becomes a later phase.

Risks: the inbox feature is experimental; the team directory is keyed to the session id and `config.json` is deleted when the session ends; hand edits to team config are overwritten. If the team directory or inbox file is missing, fall back to path 2 rather than failing.

## Testing

1. Rust unit tests with scrubbed real transcript fixtures (reuse the helpers at `subagent_transcript.rs:81-111`): grouping inputs, per-tool summaries, tool_use/tool_result join, tokens and elapsed, unknown record shapes fall back to plain rows, chunk boundaries splitting a call from its result, 9 MiB-scale reads.
2. Angular component tests (vitest): collapse and expand, active group open, "show more", status line states, stuck indicator, hidden-blocks marker.
3. End-to-end with the `hmux-qa` agent (briefed from `docs/qa/AGENT.md`, tracker `docs/qa/QA.md`) on the isolated QA build, with a scripted run that spawns a slow background subagent whose sleeps run in the foreground (an earlier test agent backgrounded its sleeps and finished in 7 seconds, which is useless as a chip test). Any nested `claude` used for testing must run with `HMUX_*` and `TMUX*` unset, so it cannot report into a real tab. Never run app-launching scripts against the owner's running prod hmux.

## Calls made after the builder check (marked as the designer's calls)

- **Fixtures and record shapes.** Real transcripts already exist under `~/.claude/projects/*/<session>/subagents/agent-*.jsonl`. The first plan task copies two or three of them (a short one, one with a tool error, one with a lead message), scrubs paths and text, and commits them as test fixtures. The parser and `Block` design are checked against these before any UI work. Record shapes seen so far: `user` (prompt string, or `tool_result` item plus `toolUseResult`), `assistant` (`text` / `thinking` / `tool_use` items plus `message.usage`), each with `timestamp`, `uuid`, `parentUuid`.
- **Named vs plain subagent and delivery state:** deferred with messaging (see above).
- **Block cap.** The view keeps the prompt block pinned plus the latest 1000 blocks; older ones collapse into an "N earlier blocks hidden" marker. No backwards paging in this round.
- **Done vs stuck.** The finished/running state comes from the existing runtime (`subagents_runtime.rs`), not from transcript contents. Elapsed time is last minus first timestamp when finished, now minus first while running. The "stuck" indicator only applies while running. Known gap, tracked separately: a subagent parked on its own background shell fires `SubagentStopped` and its `meta.json` says `finished` while Claude Code still shows it as waiting.
- **Polling.** About 500 ms, only for the open panel; not per chip.

## Left to the builder

Block-merging location (reader vs frontend), exact summarizer wording, list virtualisation library, verb list for the spinner, poll interval tuning, component file layout.

## Open items for the owner

None for this round. Messaging questions (inbox race with the lead, delivery timing, the hook-queue spike) are parked for the later messaging work.
