# hmux: subagents as tray tabs (research)

*Date: 2026-11-30 · Claude Code 2.1.332 · Status: research only, no code changed · Companion to `2026-11-29-hmux-agent-teams-design.md` and `docs/agent-teams-spike.md`*

**Question.** Can hmux show ordinary Claude Code subagents (the Agent/Task tool, foreground and `run_in_background`) the way it shows agent-team teammates: tray tabs with a name, live status, elapsed time and a done state? Can the owner see what a subagent is doing, or steer it?

**Short answer.** Yes for tabs, live status, elapsed time, done state and a read-only live view. Steering is possible only through the lead.
- **Hook events.** These already carry the subagent's identity: `agent_id` and `agent_type` on tool events, plus `SubagentStart` and `SubagentStop`. hmux discards all of it today.
- **On disk.** A per-subagent `agent-<id>.meta.json` holds a human label (`description`) and a `finished` flag. The `agent-<id>.jsonl` beside it is the live transcript.
- **No pane.** A subagent has no pane and no process of its own, so there is nothing to attach a terminal to.
- **Steering.** Possible only through the lead, either by the lead calling `SendMessage`, or by the owner opening the agent in the lead's TUI (`↓ to manage`, or `/tasks`).

### Evidence markers used throughout
- **[V]**: verified on this machine (files, logs, tmux, or strings in the 2.1.332 binary).
- **[CL]**: from the local changelog `~/.claude/cache/changelog.md`, with the version heading it sits under.
- **[D]**: from the official docs only (fetched 2026-11-30; some passages came back as fetch-tool summaries, marked [D-sum]).
- **[G]**: guessed or inferred, not verified.

---

## 1. What the docs and the CLI say about subagent events

Sources:
- https://code.claude.com/docs/en/hooks
- https://code.claude.com/docs/en/sub-agents
- https://code.claude.com/docs/en/agent-teams
- https://code.claude.com/docs/en/agent-sdk/hooks

Checked against the schema and payload builders compiled into `~/.local/share/claude/versions/2.1.332`.

### 1.1 Events that exist
**[D]** The hooks page's lifecycle table lists 34 events, among them `SubagentStart` ("When a subagent is spawned"), `SubagentStop` ("When a subagent finishes"), `TaskCreated`, `TaskCompleted`, `TeammateIdle`, `Stop` and `StopFailure`.

**[D]** Matchers: "`SubagentStart` | agent type | `general-purpose`, `Explore`, `Plan`, custom agent names…". `SubagentStop` uses the same values.

### 1.2 `SubagentStart` payload
**[V, binary]** The builder in 2.1.332:
```js
let L={...bh(e.session,hS()),hook_event_name:"SubagentStart",agent_id:n,agent_type:r};
```
- The schema is `{hook_event_name:"SubagentStart", agent_id:string, agent_type:string}` plus the common fields (`session_id`, `transcript_path`, `cwd`, …).
- **There is no description, no prompt and no parent id.** So `SubagentStart` alone cannot label a tab beyond "general-purpose" or "Explore".

**[D-sum]** Example: `{"session_id":"abc123","transcript_path":"…/<session>.jsonl","cwd":"…","hook_event_name":"SubagentStart","agent_id":"agent-abc123","agent_type":"Explore"}`.

**[CL]** `SubagentStart` was added in **2.0.43**.

### 1.3 `SubagentStop` payload
**[V, binary]**
```js
{...Ce, hook_event_name:"SubagentStop", stop_hook_active:g, agent_id:h,
 agent_transcript_path: Fg(h), agent_type: A??Ce.agent_type??"",
 last_assistant_message: ie, background_tasks:[…], session_crons:[…]}
```
- Schema doc string for `last_assistant_message`: "Text content of the last assistant message before stopping. Avoids the need to read and parse the transcript file."
- Field history **[CL]**:
  - `agent_id` and `agent_transcript_path` on SubagentStop: **2.0.42**.
  - `last_assistant_message` on Stop and SubagentStop: **2.1.47**.
  - `background_tasks` and `session_crons` on Stop and SubagentStop: **2.1.145**.
  - "Fixed `SubagentStop` hooks running about twice a minute for each running subagent instead of once when it finishes": **2.1.311**. On older CLIs, SubagentStop was not a reliable done signal.
  - "Fixed failing hooks showing nothing: SubagentStop in background agents…": **2.1.327**.

**[D-sum]** `transcript_path` is the *main* session's transcript. `agent_transcript_path` is `…/<session>/subagents/agent-<id>.jsonl`.

### 1.4 Tool and other events fired inside a subagent
**[V, binary]** Common-input schema text in 2.1.332:
- `agent_id`: "Subagent identifier. Present only when the hook fires from within a subagent (e.g., a tool called by an AgentTool worker). Absent for the main thread, even in --agent sessions. Use this field (not agent_type) to distinguish subagent calls from main-thread calls."
- `agent_type`: "Present when the hook fires from within a subagent (alongside agent_id), or on the main thread of a session started with --agent (without agent_id)."

**[D]** Hooks page: "When a subagent calls a tool, tool events such as `PreToolUse` and `PostToolUse` fire the same configured hooks as in the main conversation, and the input carries the `agent_id` and `agent_type` that identify the subagent."

**[D]** SDK page: "`agent_id` and `agent_type` are populated when the hook fires inside a subagent." The SDK lists them as optional on PreToolUse, PostToolUse, PostToolUseFailure and PermissionRequest, and required on SubagentStart and SubagentStop.

**[CL]** `agent_id`/`agent_type` were added to hook events in **2.1.69**. Later fixes added them to PreCompact, PostCompact and post-compaction SessionStart (2.1.323) and to InstructionsLoaded.

**Parent linkage.** None in hook payloads: there is no `parent_agent_id` and no parent `tool_use_id`.
- **[V]** The binary has `parent_agent_id` only on OTEL spans and API headers. **[CL]** 2.1.139 and 2.1.145: "API requests from subagents now carry `x-claude-code-agent-id` / `x-claude-code-parent-agent-id` headers…".
- **[V]** Parent linkage *is* on disk: `meta.json` has `parentAgentId` and `spawnDepth` (§2.2).

**Notification and PermissionRequest inside a subagent.** **[G]** These probably carry `agent_id`, since the binary builds them from the same base helper `bh(...)` with agent context. This is **not verified**; it is experiment E3.

### 1.5 Background work: `Stop.background_tasks`, task events
**[V, binary]** `background_tasks` items are built by `y4o()`:
```js
{id, type, status, description}
// + agent_type  for "local_agent"
// + command     for "local_bash"
// + server,tool for MCP tasks
```
- Schema doc: "In-flight background work (running/pending + backgrounded) registered in this session. Lets hooks distinguish 'session is done' from 'session is paused waiting for background work to wake it'."
- So **every lead `Stop` payload lists the running background agents with their description**. hmux can reconcile its subagent list on each Stop for free.

**[D]** `TaskCreated` and `TaskCompleted` fire for the **shared task list** (TaskCreate, agent teams), not for subagents.
- Fields: `task_id`, `task_subject`, `task_description`, `teammate_name`, `team_name`, `agent_id`.
- **[CL]** `TeammateIdle`/`TaskCompleted` added in **2.1.33**, `TaskCreated` in **2.1.84**.
- These are not useful for subagent tabs.

**[V, transcript]** For a background launch, the Agent tool's PostToolUse `tool_response` is:
```
{isAsync:true, status:"async_launched", agentId, description, resolvedModel, prompt, outputFile, canReadOutputFile, canContinueAgent}
```
**[D]** "`status` | `"completed"` for foreground subagents, `"async_launched"` for background subagents."

**PreToolUse(Agent).** `tool_input` has `description`, `subagent_type`, `model`, `run_in_background`, `prompt` **[V]**. It is the only hook that carries the **description** before the subagent starts. It does not carry the agent id; that only appears in PostToolUse's response.

### 1.6 Docs on background subagents, steering and limits
These are [D-sum] unless marked.
- "With nothing configured, a subagent other than `web-fetch` that Claude spawns from your main conversation starts in the background." **[V]** 39 of the last 40 local subagents have `requestShape:"background"`.
- Transcripts: "`~/.claude/projects/{project}/{sessionId}/subagents/` … `agent-{agentId}.jsonl`". Cleaned up after `cleanupPeriodDays` (30 by default).
- Resume and steer: "Claude uses the `SendMessage` tool with the agent's ID or name as the `to` field to resume it. `SendMessage` doesn't require agent teams to be enabled." In `/tasks`, Enter opens a background agent's transcript, where you can "send it follow-up messages", and `x` stops it.
- **[CL]** 2.1.251: "the prompt placeholder … reads 'Message @name…' while viewing a background subagent or fork transcript opened from the subagent panel or `/tasks`."
- Concurrency: "when 20 subagents are running in a session, spawning another with the Agent tool fails with `Concurrent subagent limit reached`", overridable with `CLAUDE_CODE_MAX_CONCURRENT_SUBAGENTS`.
  - **[V, binary]** The message string and the env var exist. The default of 20 is from the docs only.
  - `CLAUDE_CODE_MAX_SUBAGENT_SPAWN_DEPTH` also exists **[V, binary]**.
- **[CL]** 2.1.326: "Improved CPU use when more than 20 subagents are running…". So >20 at once is a real case.
- **[CL]** 2.1.323: "Removed the `subagentStatusLine` setting". There is no longer a per-subagent statusline hook hmux could use.

---

## 2. What is on disk (all [V], read-only inspection)

### 2.1 Layout
```
~/.claude/projects/<proj>/<sessionId>.jsonl                      lead transcript
~/.claude/projects/<proj>/<sessionId>/subagents/agent-<id>.jsonl  one per subagent (flat, incl. nested)
~/.claude/projects/<proj>/<sessionId>/subagents/agent-<id>.meta.json
~/.claude/projects/<proj>/<sessionId>/tool-results/…
/private/tmp/claude-501/<proj>/<runId>/tasks/<agentId>.output  -> symlink to the subagent .jsonl
~/.claude/sessions/<pid>.json        live CLI registry: sessionId, tmux "sess:@win.%pane", status busy|idle, messagingSocketPath
~/.claude/teams/session-<8>/config.json   agent teams only (also written for in-process teammates)
~/.claude/tasks/session-<8>/        TaskCreate task list (empty for plain subagents)
```

Counts and notes:
- 363 `.jsonl` and 368 `.meta.json` under `projects/*/*/subagents/` across 29 sessions.
- `~/.claude/tasks/session-*` dirs exist but were all empty in the samples. Plain subagents do not use them.
- The `/private/tmp/.../<runId>` dir name is **not** the session id. In this session it is `93bf06d7…`, the CLI's run or original-session id, while the transcripts sit under `ccb4df70…`.
- Nested subagents (depth 2) sit in the **same flat `subagents/` dir** of the top session. The link is `parentAgentId` in the meta file.

### 2.2 `agent-<id>.meta.json`: the best label source
Examples from this session:
```json
{"agentType":"general-purpose","isBuiltIn":true,"description":"Research subagent tabs for hmux","toolUseId":"toolu_01Tk…","spawnDepth":1,"requestShape":"background","requestNonInteractive":true,"model":"opus","pickedEffortModel":"claude-sonnet-5-5"}
{"agentType":"web-fetch","isBuiltIn":true,"description":"Fetch Claude Code hooks docs","toolUseId":"toolu_017R…","parentAgentId":"ae9325e649d412f9d","spawnDepth":2,"requestShape":"foreground",…,"model":"claude-haiku-5-5","finished":true}
{"agentType":"qa-hmux","isBuiltIn":false,"description":"QA test hmux Dev app","name":"qa-hmux","spawnDepth":0,"taskKind":"in_process_teammate","teamName":"session-93bf06d7","color":"blue",…}
```

Keys seen in the last 40 files:
- Present in every file: `agentType`, `isBuiltIn`, `description`, `spawnDepth`, `requestShape`, `model`.
- Common: `toolUseId` (39 of 40), `finished` (34 of 40).
- Occasional: `parentAgentId`, `name`, `color`, `taskKind`, `teamName`, `worktreePath`, `worktreeBranch`.

What these give hmux:
- **The tab label is `description`.** It is the 3–5 word text Claude wrote ("Whole-branch code review"). It is stable for the life of the agent. A named agent also has `name`.
- **`finished: true` is added when the agent finishes.** This agent's own meta has no `finished` while it runs. The web-fetch child's meta was rewritten at 13:05 with `finished:true` when it handed back.
  - Caveat: 6 of 40 have no `finished`. One is running (this agent). The others ended abnormally: their last record was a `WebSearch` tool_use, a `thinking` block, or no assistant record at all. Those look like stopped or killed agents, or a lead that exited.
  - So **`finished` absent ≠ running**. Liveness also needs the lead process (`~/.claude/sessions/<pid>.json` or tmux) and recent jsonl writes.
- `toolUseId` links the subagent to the lead's `Agent` tool_use. `requestShape` tells background from foreground.
- The **meta file is undocumented** (not mentioned in docs or changelog). It may change without notice.

### 2.3 `agent-<id>.jsonl` record structure
Every line has `agentId`, `sessionId` (the lead's), `type` and `timestamp`. Conversation lines also carry `isSidechain:true`, `parentUuid`, `uuid`, `cwd`, `gitBranch`, `version` and `slug`.

Record types in a 58-line example:

| type | count |
|---|---|
| `assistant` | 15 |
| `user` | 12 |
| `attachment` | 11 |
| `api-request-blob` | 9 |
| `api-request` | 5 |
| `data-flow-records` | 5 |
| `api-request-shape` | 1 |

How the records read:
- The first `user` record is the prompt. `assistant.message.content[]` holds `text`, `thinking` and `tool_use` items with `name` and `input`. `user` records carry the `tool_result`s, with a `toolUseResult` sidecar.
- **The final result is the last `assistant`.** In this harness it is a `tool_use` named `SubagentHandback` whose `input.message` is the report. In plain Claude Code it is a final `text` block **[G]**.
- `last_assistant_message` on SubagentStop is the simpler source for the result.

### 2.4 Size and growth
Measured over the last 40 subagent files:

| Measure | Value |
|---|---|
| Size | 254 KiB–8.6 MiB |
| Lifetime | 4 s–15 min |
| Average write rate | 120–1800 KiB/min (up to 5 MiB/min for 4-second agents) |

- Even a 4-second "pwd" agent writes about 395 KiB. Most bytes are `api-request-blob`/`api-request` lines that carry whole system prompts and tool schemas.
- **A viewer must skip those lines by type and never parse them in full.**

### 2.5 The lead pane already shows subagents
`tmux -L hmux capture-pane -t %11` of this session's lead:
```
✻ Waiting for 1 background agent to finish
  ⏵⏵ auto mode on (shift+tab to cycle) · ↓ to manage
  ⏺ main
  ◯ general-purpose  Searching changelog.md for subagent entries      4m 14s · ↓ 139.4k tokens
```
Each agent row has a type, a live one-line activity summary, elapsed time and tokens. hmux could scrape this. It would be fragile, but it is the only place the generated "current activity" sentence is visible.

### 2.6 `~/.claude/settings.json` hooks today
hmux registers 8 events (`crates/hmux-core/src/installer.rs::HOOK_EVENTS`): SessionStart, UserPromptSubmit, PreToolUse, PostToolUse, PermissionRequest, Notification, Stop, SessionEnd. **Not** SubagentStart, SubagentStop or TeammateIdle. The env has `CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS`, and `teammateMode` is unset.

---

## 3. What hmux receives today

### 3.1 The hook pipeline
`crates/hmux-hook/src/main.rs`:
1. Reads the payload, then `parse_hook(event, payload)`. Unknown events return `None` and are dropped. `parse_hook("SubagentStop")` is asserted `None` in a test.
2. Sends `HookMessage { agent_id: $HMUX_AGENT_ID, event, ts_ms, pane: $TMUX_PANE }`.
3. The payload's `agent_id`, `agent_type`, `session_id` (except on SessionStart), `tool_input` and `background_tasks` are all **discarded**.

### 3.2 Subagent events arrive as lead events
Live proof from prod `~/Library/Application Support/hmux/events.log`. This research agent is a background subagent of lead `a956a59`, pane `%11`. Its own tool calls show up as the lead's:
```
13:03:16.603Z hook a956a59 Stopped { … "The subagent research is running in the background…" }
13:03:16.604Z transition a956a59 running → idle
13:03:26.604Z hook a956a59 ToolStarting { tool_name: "Agent" }      <- this subagent spawning web-fetch
13:03:26.604Z transition a956a59 idle → running
13:05:36.956Z hook a956a59 ToolStarting { tool_name: "Bash" }       <- this subagent's Bash calls
```
More from the same logs:
- `hmux-dev/events.log`: `hook a9ffb21 ToolStarting { tool_name: "SubagentHandback" }` (twice, from 2 test subagents).
- No `SubagentStart` or `SubagentStop` lines anywhere. They are not registered, and `parse_hook` would drop them.

What this means:
- **The lead tab flips idle → running while its background subagents work.** That is half right: the lead *is* "waiting for background agents". But the cause is invisible, and a permission prompt from a subagent would show as the lead's.
- The teammate filter (`hooks_runtime.rs` "from teammate pane … ignored") does not help. Subagents run in the **lead's own pane**, so `pane == lead_pane`.

### 3.3 What would have to change (summary; details in §7)

| Layer | Change |
|---|---|
| Installer (`crates/hmux-core/src/installer.rs` `HOOK_EVENTS`, used by `src-tauri/src/hooks_setup.rs`) | Add `SubagentStart` and `SubagentStop`. Installed prod hooks need a reinstall (the installer already replaces its own entries). |
| `hook_event.rs` | New variants `SubagentStarted { sub_id, agent_type }` and `SubagentStopped { sub_id, agent_type, last_message, transcript_path }`. Add an optional `sub` field (`agent_id`/`agent_type` from the payload) on `HookMessage`, since `agent_id` there is already hmux's id. Optional: `ToolStarting` keeps `description` when the tool is `Agent`, and `Stopped` carries `background_tasks` trimmed to id, type, status and description. |
| `hmux-hook` | Fill `sub` from the payload for every event. Add `agent_id` and `agent_type` to `KNOWN_FIELDS` for the lenient parser. Truncate `last_message` as now. |
| Runtime (`hooks_runtime.rs`) | A message with `sub` set goes to a new `route_subagent`. It updates the child, not the lead's status. Exception: `Notification(permission_prompt)` and `PermissionRequest` still raise needs-you on the lead, with the subagent label as best effort. |
| Store or runtime | A runtime-only `subagents: HashMap<lead hmux id, Vec<Subagent>>`, like `teammates`. Not persisted. |
| Watcher | Poll or watch `~/.claude/projects/<proj>/<claude_session_id>/subagents/*.meta.json` for labels, `finished` and `parentAgentId`. The lead's `claude_session_id` is already stored and repaired. |
| UI | Subagent chips in the lead's tray, plus a read-only transcript panel (§4, §5). |

---

## 4. Viewing a subagent

A subagent is not a process or a pane **[V]**: no tmux pane, no PID, no socket of its own. It is an async loop inside the lead's `claude` process. So **attaching a terminal is impossible**. The options:

**(a) Read-only live transcript view (recommended for the "look" action).**
- Tail `agent-<id>.jsonl` from a byte offset.
- Parse only lines whose `"type"` is `user` or `assistant`. Check the type cheaply by prefix or substring before a full parse, and skip `api-request*`, `data-flow-records` and `attachment`.
- Render compact rows: ▸ prompt (first 3 lines), 💭 thinking (collapsed), `Bash: <command>`, `Read <path>`, `Edit <path>`, `→ result (n lines)` (collapsed), text blocks as markdown. End with the final report.
- Cost: incremental reads of a few KiB per second for live agents, and one full read of up to about 9 MiB when the panel opens (stream it, skip big blobs).
- [G] Rendering effort is moderate. The Angular app has no transcript renderer yet.

**(b) Summary only (cheap, always on).**
- Tab tooltip or status line: `agent_type · description · elapsed · current tool (from PreToolUse with sub) · last message (from SubagentStop)`.
- Needs only hooks and meta. Good enough for the tray and for 10+ agents.

**(c) Scrape the lead pane's agent rows (§2.5).**
- Gives the generated activity sentence and the token count.
- Fragile: TUI layout, width truncation, and rows can be hidden or collapsed. Rows are matched by type, not id. [G] Not recommended except as an optional "activity" hint.

**(d) Steering.**
- **Impossible directly.** hmux has no API into a subagent. The CLI's `messagingSocketPath` (`/tmp/cc-socks/<pid>.sock`) is an undocumented peer protocol between sessions, not a subagent channel [G]. Do not use it.
- Possible **through the lead**:
  1. **Ask the lead.** hmux types into the lead pane, e.g. a prefilled prompt "Send a message to the agent '<description>': …". Claude then uses `SendMessage` with the agent id **[D-sum]**. This works for finished agents too: it resumes them **[D-sum]** (`canContinueAgent:true` in the launch result **[V]**).
  2. **Open it in the lead's TUI.** Focus the lead tab and let the owner press `↓` (manage) or type `/tasks`. Enter opens the agent's transcript with a "Message @name…" prompt **[CL 2.1.251]**, and `x` stops it **[D-sum]**. hmux could automate this with `send-keys`, but the key sequence is unspecified and changes between versions **[G]**. Prefer a hint ("Press ↓ in the lead to message or stop it") over automation.
  - Stopping a subagent from hmux has the same constraint: only through the lead's TUI or by asking the lead (`TaskStop`).

---

## 5. Background subagents vs agent-team teammates

| | Subagent (Agent tool, fg or bg) | Teammate (agent teams, tmux mode) |
|---|---|---|
| Process | Inside the lead process **[V]** | Own `claude` process in its own tmux pane **[V spike]** |
| Pane / terminal | None | `%N` in the lead's window |
| Identity in hooks | `agent_id` + `agent_type` on every event fired inside it **[V binary/D]**; same `TMUX_PANE` and `session_id` as the lead | Own `session_id` and `TMUX_PANE`; name only in TeammateIdle / config.json |
| Label | `meta.json.description` **[V]** (or `tool_input.description`) | `config.json members[].name` |
| Communication | "Return a result to the caller" **[D]**; follow-ups only via lead's `SendMessage` or `/tasks` | "Teammates message each other directly" **[D]**; owner can type in its pane |
| Done signal | `SubagentStop` + `meta.finished` | `Stop`/`TeammateIdle`, config `isActive:false` |
| Permission prompts | Surface in the lead TUI **[G]** | Relayed to the lead **[V spike]** |
| Cap | 20 concurrent by default **[D]** | Team size set by lead |

Two edge cases:
- With agent teams enabled, "a subagent that Claude names launches as a teammate" **[D]**. Named Agent calls may become teammates (tmux panes), not subagents. hmux must not double-show them. A meta with `taskKind:"in_process_teammate"` is the in-process teammate case **[V]**.
- A teammate can spawn its own subagents **[G]**. Its hooks come from the teammate's pane with `agent_id` set, so they belong under that teammate, or at least in the same tray.

**UI recommendation.** Same tray as teammates, visibly quieter:
- **Teammates.** Coloured dot, bold name, full chip; click opens the pane.
- **Subagents.** Hollow or ring dot (`◯`, the lead TUI's own glyph), dimmer text, smaller chip with `description` (ellipsised to about 18 characters) and elapsed time. Click opens the **read-only transcript panel**, not a terminal, with a header line "read-only · runs inside <lead> · ↓ in the lead to message/stop".
- **Done.** ✓ then fade after about 30 s, which matches Claude's own "finished subagents stay listed for 30 seconds" **[D-sum]**. Hovering the lead reveals the finished ones (the existing teammate rule).
- **Foreground subagents** (the lead blocks on them) get the same chips. [G] Hide subagents that finish in under about 2 s to avoid flicker.

**Many subagents (10+).**
- Show at most about 4 subagent chips, then a `+N` overflow chip that opens a list popover. The list has a row per agent: status, description, type, elapsed, current tool, ✓.
- The collapsed tray shows one aggregate badge (`◯ 7`) rather than 7 mini dots, keeping teammate dots separate.
- Sort: running first by start time, then needs-you, then done.
- Nested agents (depth 2) are indented under their parent in the popover, not given their own chips.

---

## 6. Risks

- **Privacy.**
  - Transcripts contain file contents, command output, secrets read by tools, full system prompts and the prompts Claude wrote. Reading them stays local, as the CLI already does.
  - hmux must **not** copy transcript text into `events.log`. Note that today `events.log` already logs the full `last_message`.
  - The viewer should never send content anywhere and should not persist it. Cap what is kept in memory.
  - `meta.json` is safe to log (description and type only).
- **Performance.**
  - Files reach up to about 9 MiB and are dominated by `api-request-blob` lines. Grow at up to about 1.8 MiB/min per agent, with 20 or more at once possible.
  - Never re-read whole files on a timer. Tail by offset, and only for the agent whose panel is open. Use meta.json plus hooks for everyone else.
  - Directory watching: one `subagents/` dir per live lead, with a cheap 1–2 s poll on dir mtime.
- **Hook payload size and latency.**
  - SubagentStop carries `last_assistant_message`, which can be long. The hook already caps it at 4096 chars.
  - PostToolUse(Agent) carries the full prompt. Forward only id and description.
  - Every subagent tool call already spawns `hmux-hook` (it does today). Adding two events per subagent is negligible.
- **Version drift.**
  - `meta.json`, record `type`s, `SubagentHandback`, `requestShape`, `finished` and the `/private/tmp/…/tasks/*.output` symlink are **undocumented**.
  - `SubagentStart/Stop`, `agent_id/agent_type` and `last_assistant_message` are documented and versioned (2.0.42–2.1.145).
  - Design for missing fields: degrade to `agent_type` as the label and hook-only status.
  - Older CLIs (<2.1.311) fire SubagentStop repeatedly, so treat it as idempotent.
- **Liveness.** Treat `finished` absent as "running" only while (a) the lead process is alive and (b) the jsonl was written in the last N minutes, or a hook was seen. Otherwise mark it "stopped (unknown)". Killed agents never get `finished` **[V]**.
- **Attribution.** Do not let subagent events drive the lead's status. Decide instead whether the lead shows "waiting on N background agents" (open question 2).

---

## 7. Recommended design

**Data sources, in priority order.**
1. **Hooks** for live status: `SubagentStart` (appear, start time), `PreToolUse` and `PostToolUse` with `agent_id` (running, current tool), `SubagentStop` (done, last message, transcript path), and lead `Stop.background_tasks` (reconcile the list, catch missed starts and stops).
2. **`meta.json`** for the label (`description`, `name`), `parentAgentId`, `requestShape`, `model` and `finished`, keyed by `agent_id`.
3. **`agent-<id>.jsonl`** only for the open viewer panel.

**Runtime model** (runtime only, like `teams_runtime::Teammate`):
```rust
pub struct Subagent {
    pub id: String,              // Claude agent_id ("a96b19…")
    pub agent_type: String,      // "general-purpose", "Explore"
    pub label: Option<String>,   // meta.description / name
    pub parent: Option<String>,  // parentAgentId (nested)
    pub background: bool,        // requestShape
    pub started_ms: u64,
    pub status: Status,          // Running | Idle(done) | NeedsYou(best effort)
    pub done: bool,
    pub last_tool: Option<String>,
    pub last_message: Option<String>, // capped
    pub via_pane: Option<String>,     // lead pane or a teammate pane
}
```
Keyed by lead hmux agent id. Emit `subagents-changed`, mirroring `teammates-changed`.

**Phased plan.**
1. **Attribution and wire (small, ships alone).**
   - Forward `agent_id`/`agent_type` (and `session_id`) from every payload in `HookMessage`.
   - Register `SubagentStart`/`SubagentStop` in `HOOK_EVENTS` and parse them.
   - Subagent tool events stop flipping the lead idle → running.
   - Tests in `hook_event.rs`/`hooks_runtime.rs`. Reinstall prod hooks.
2. **Runtime list and meta watcher.**
   - Add `subagents_runtime.rs`: maintain `Vec<Subagent>` per lead from hooks, label from `meta.json`, reconcile on lead `Stop.background_tasks`.
   - Liveness fallback using the lead process and jsonl mtime.
   - Event `subagents-changed`. Unit-test the reconcile like `teams_runtime::reconcile`.
3. **Tray UI.**
   - Quiet subagent chips in the lead's tray (◯ dot, description, timer, ✓ fade), `+N` overflow popover, collapsed aggregate badge, ⌥⌘←/→ skipping or including subagents (open question).
   - Tooltip with type, model, current tool, last message.
4. **Read-only transcript panel.**
   - Rust command `subagent_transcript(lead, id, from_offset)` returning parsed compact rows and a new offset. Type filter, size caps, no logging.
   - Angular panel replaces the terminal view while selected, with a "message via lead" hint button that prefills the lead prompt (open question 3).
5. **(Optional) Spike and polish.**
   - Run the experiments in §8. Optionally scrape the lead's agent rows for the live activity sentence.
   - Handle teammates' own subagents and depth-2 nesting.

---

## 8. Experiments for a later QA spike (do not run without the owner; they spend quota)

Setup: run in the QA flavour, as in the teams spike.
1. `scripts/build-qa.sh --open`, launched with `CLAUDE*`/`ANTHROPIC*` unset.
2. `target/debug/hmux-cli qa add-project /private/tmp/hmux-sub-spike` and `target/debug/hmux-cli qa new-agent <ws> --kind claude`.
3. Give the throwaway project a `.claude/settings.local.json` logging hook on SessionStart, PreToolUse, PostToolUse, Notification, PermissionRequest, Stop, SubagentStart, SubagentStop and SessionEnd:
```json
{"hooks":{"SubagentStart":[{"hooks":[{"type":"command","command":"jq -c --arg ev SubagentStart '{ev:$ev,pane:env.TMUX_PANE}+.' >> /private/tmp/hmux-sub-spike/hooks.log"}]}], "…same for the other events…": []}}
```
4. Use `tmux -L hmux-qa capture-pane -p -t <lead pane>` for the TUI rows.
5. Use Haiku or Sonnet and trivial tasks (`ls`, `wc -l`) to keep cost low.

| # | Experiment | Prompt / action | Verify |
|---|---|---|---|
| E1 | Foreground subagent | "Use the Explore agent in the foreground to list the repo root" | SubagentStart/Stop fields; `agent_id` on PreToolUse; whether `agent_id` matches the meta/jsonl file name (docs example shows an `agent-` prefix; files use `agent-<id>`) |
| E2 | Two background agents | "Start 2 background agents: A runs `ls`, B runs `sleep 20; pwd`" | Lead `Stop.background_tasks` lists B while running; `meta.finished` timing vs SubagentStop; jsonl growth |
| E3 | Permission inside a background agent | Lead in Manual mode; agent B must Write a file | Which event fires (Notification? PermissionRequest?), does it carry `agent_id`, where the dialog shows (lead TUI), does hmux's lead go needs_you |
| E4 | Stop via TUI | While B sleeps, in the lead press `↓`, select it, `x` | SubagentStop fires? `meta.finished`? jsonl tail; `background_tasks` status |
| E5 | Follow-up / resume | After A finishes: "Send agent A a follow-up: also run `pwd`" | SendMessage tool used; new SubagentStart with the same `agent_id`? jsonl appended to the same file? `finished` reset? |
| E6 | Lead exits mid-run | Start B (`sleep 60`), then `/exit` the lead | Meta never gets `finished`; SessionEnd; what hmux should show |
| E7 | Subagent inside a teammate | Agent-teams QA setup; ask a teammate to use a subagent | Events come from the teammate pane with `agent_id`; meta location (teammate's own session dir?) |
| E8 | Many | "Start 12 background agents that each run `echo n`" (Haiku) | Hook rate, file count, UI overflow; check whether `Concurrent subagent limit reached` appears at 20 (optional, more quota) |
| E9 | Named agent with teams on | `CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS=1`, "spawn an agent named scout to run ls" | Does it become a teammate (pane) instead of a subagent? Avoid double tabs |

Record for each: the raw hook log, `ls -la …/subagents/`, the meta before and after, `events.log` lines, and lead pane captures. Clean up the throwaway transcripts afterwards, as the teams spike did.

---

## 9. Open questions for the owner

1. **Placement.** Subagent chips in the same tray as teammates (quieter style), or only behind one "◯ N agents" chip that opens a list?
2. **Lead status while background agents run.** Keep "running" (today's accidental behaviour, matching the CLI's "Waiting for 1 background agent"), or show idle/done plus a "◯ 2 running" badge? The second means a lead `Stop` is a real "your turn" signal. It is not today, because the lead often stops and waits.
3. **Steering.** Is a "Message via lead" button, which prefills the lead's prompt, worth it? Or just a hint pointing to `↓` in the lead? hmux driving the TUI with send-keys is fragile.
4. **Notifications.** Banner when a background subagent finishes? The lead usually reacts right away anyway, so probably no banner, just the ✓.
5. **Scope.** Show foreground subagents too, or only background ones? Hide sub-2-second agents?
6. **⌥⌘←/→.** Should these cycle through subagent panels as well as teammates?
7. **Retention.** How long to keep finished subagents visible (30 s like the CLI, or until the lead's next prompt)?

---

## 10. Claim ledger (verified vs docs vs guessed)

| Claim | Status |
|---|---|
| SubagentStart = common + `agent_id`, `agent_type` only (no description) | V (binary) |
| SubagentStop has `agent_transcript_path`, `last_assistant_message`, `background_tasks`, `stop_hook_active` | V (binary) + D |
| `agent_id`/`agent_type` on tool events inside subagents | V (binary schema text) + D; not yet seen in a raw payload (E1) |
| `agent_id` on Notification/PermissionRequest inside subagents | G (E3) |
| No parent id in hook payloads; `parentAgentId` in meta.json | V |
| Lead `Stop.background_tasks` lists running bg agents with description | V (binary); not yet seen in a raw payload (E2) |
| Version history (2.0.42, 2.0.43, 2.1.33, 2.1.47, 2.1.69, 2.1.84, 2.1.145, 2.1.311) | CL |
| meta.json fields, `description` label, `finished` flag semantics | V (40 files); undocumented |
| Running vs killed indistinguishable by meta alone | V (6/40 without `finished`) |
| Transcript layout, record types, sizes, growth rates | V |
| `/private/tmp/…/tasks/<id>.output` symlinks to the jsonl | V |
| hmux attributes subagent tool events to the lead (idle → running) | V (prod events.log) |
| hmux drops SubagentStart/Stop (not registered, parse_hook None) | V (code + settings.json) |
| Lead TUI agent rows show activity, elapsed, tokens | V (capture-pane) |
| Default concurrency cap 20, env override | D; env var and message string V (binary) |
| SendMessage resumes or steers a subagent; `/tasks` Enter/x | D-sum + CL |
| No way to attach to or message a subagent directly from outside | V (no pane/pid) + G (no public API) |
| Named agents become teammates when teams are enabled | D (E9) |
| Teammates' own subagents report via the teammate pane | G (E7) |

## Verification (real run, 2026-11-30, master 5bbf7eb, hmux QA flavour)

Setup: throwaway project with a project-local `.claude/settings.local.json` (the installed prod hook has no `sub` field or Subagent events, and `~/.claude/settings.json` was not touched). It registered `target/debug/hmux-hook` for SessionStart, UserPromptSubmit, PreToolUse, PostToolUse, PermissionRequest, Notification, Stop, SessionEnd, SubagentStart, SubagentStop, with `HMUX_AGENT_ID=""` in the project env (blanks the prod hook so no pane-less duplicate event arrives) and the agent id recovered from the tmux session name. A second logging hook wrote the raw stdin of every event to a scratch file. Claude 2.1.332, Sonnet 5.5, lead in auto mode. QA launched with all `CLAUDE*`/`ANTHROPIC*` env unset.

Finding (E9, confirmed): the owner's `~/.claude/settings.json` sets `CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS=1`. With it, two background `Agent` calls that were **named** ("quick-ls", "slow-sleep") became tmux **teammates** (panes %1/%2, own `SessionStart`, `~/.claude/teams/session-<id>/`), and **no `SubagentStart`/`SubagentStop` fired at all**. For the real run the project env was set to `CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS=0` (project env overrides user env) and the agents were launched without a `name`; they then were plain background subagents.

Raw payloads (real, unedited apart from line breaks; two background agents, lead pane `%3`):

`SubagentStart` (E1, fires per agent at spawn; no description, no transcript path):
```
{"session_id":"6ad4f1ac-4360-4f48-8964-29bcdf48b09c","transcript_path":"/Users/sambailey/.claude/projects/-private-tmp-hmux-subqa-proj-aiJM/6ad4f1ac-4360-4f48-8964-29bcdf48b09c.jsonl","cwd":"/private/tmp/hmux-subqa-proj.aiJM","scratchpad_dir":"/private/tmp/claude-501/-private-tmp-hmux-subqa-proj-aiJM/6ad4f1ac-4360-4f48-8964-29bcdf48b09c/scratchpad","prompt_id":"ed76c11a-68a2-45e5-bf07-5cb6f85ff286","agent_id":"a9dc34c580590be21","agent_type":"general-purpose","hook_event_name":"SubagentStart"}
```
`PreToolUse` fired inside a subagent (E1: `agent_id`/`agent_type` present; same `session_id` as the lead, same `TMUX_PANE`):
```
{"session_id":"6ad4f1ac-…","transcript_path":"…/6ad4f1ac-….jsonl","cwd":"/private/tmp/hmux-subqa-proj.aiJM","scratchpad_dir":"…","prompt_id":"ed76c11a-…","permission_mode":"auto","agent_id":"a9dc34c580590be21","agent_type":"general-purpose","effort":{"level":"medium"},"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":"ls"},"tool_use_id":"toolu_017g6S4inGfETtfvRFUjnVnH"}
```
A lead-own tool event carries no `agent_id` (the lead's `PreToolUse(Agent)` payloads had none).

`SubagentStop` (first agent; note `background_tasks` with `description`, `agent_transcript_path`, and **no `last_assistant_message`**):
```
{"session_id":"6ad4f1ac-…","transcript_path":"…/6ad4f1ac-….jsonl","cwd":"…","scratchpad_dir":"…","prompt_id":"93f6e2cf-3ff5-4a7f-bb30-3bc814c7ab6b","permission_mode":"auto","agent_id":"a9dc34c580590be21","agent_type":"general-purpose","effort":{"level":"medium"},"hook_event_name":"SubagentStop","stop_hook_active":false,"agent_transcript_path":"/Users/sambailey/.claude/projects/-private-tmp-hmux-subqa-proj-aiJM/6ad4f1ac-4360-4f48-8964-29bcdf48b09c/subagents/agent-a9dc34c580590be21.jsonl","background_tasks":[{"id":"a9dc34c580590be21","type":"subagent","status":"running","description":"List repo files","agent_type":"general-purpose"},{"id":"a9ceeae532a3724f9","type":"subagent","status":"running","description":"Slow counter","agent_type":"general-purpose"}],"session_crons":[]}
```
Facts closed:
- E1 (partly: background, not foreground): `agent_id` is the bare id (`a9dc34c…`); the file is `subagents/agent-<id>.jsonl`, so the `agent-` prefix is added to build the path. `agent_transcript_path` is given on Stop only. Start has no label; the label comes from `meta.json` (hmux showed "List repo files", "Slow counter", the Agent `description`).
- E2: `SubagentStop.background_tasks` lists every agent still `running`, **including the one that is stopping** (its own status is still `running`), with `description`. A subagent finishing triggers a lead `UserPromptSubmit` (the synthetic task notification, 70-80 ms **before** `SubagentStop`) and a lead turn ending in `Stop`. `PostToolUse` of the subagent's last tool (`SubagentHandback`) precedes both.
- E3 (permission inside a subagent): **not run**; the lead was in auto mode, no prompt appeared. Still open.
- `last_assistant_message` was absent on `SubagentStop`, so `last_message` in the chip tooltip stays `None` with these payloads (events.log: `SubagentStopped { last_message: None, … }`).
- Lead `SessionStart` is the only SessionStart (agents do not fire one); subagent events reuse the lead's `session_id` and pane, so `sub` (from `agent_id`) is the only way to tell them apart.

Cleanup of this run is listed in `docs/qa/2026-11-30-subagent-chips-qa-report.md`.
