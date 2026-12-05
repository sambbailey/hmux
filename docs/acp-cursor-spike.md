# ACP cursor-agent spike: findings

*2026-12-05 · `cursor-agent` 2026.11.22-e9042b2 · macOS · owner's Cursor login*

Method: a scripted JSON-RPC client (Python, not committed) drove `cursor-agent acp` over stdio (newline-delimited JSON) with cwd a scratch dir. Prompts were trivial. Logged-out runs used `HOME` pointed at an empty dir. Account email omitted throughout.

## Answers

1. **Launch.** `cursor-agent acp`, no flags needed. Binary at `~/.local/bin/cursor-agent`. `--help` shows `--force/--yolo`, `--mode`, `--model`; we pass none.
2. **initialize** (protocolVersion 1): `agentCapabilities` = `loadSession: true`, `mcpCapabilities {http, sse}`, `promptCapabilities {audio:false, embeddedContext:false, image:true}`, `sessionCapabilities {list:{}}`. `authMethods: [{id:"cursor_login"}]` (description says "Run 'agent login'", the real binary is `cursor-agent login`). No `_meta.steering`, so mid-turn steering is unsupported and hmux queues.
3. **session/new** `{cwd, mcpServers: []}` works. Result: `sessionId` (uuid), `modes {currentModeId:"agent", availableModes: agent|plan|ask}`, `models {currentModelId, availableModels:[{modelId, name}]}`. **No `configOptions`**; modes and models are separate top-level fields (Claude adapter uses configOptions/`set_config_option`). Model ids carry bracket params, e.g. `composer-2.5[fast=true]`. Shortly after, `available_commands_update` lists Cursor skills/commands (mostly irrelevant to hmux), and `session_info_update {title}` arrives on the first prompt.
4. **session/prompt**: updates are `agent_thought_chunk`, `agent_message_chunk` (token-sized, text only), `tool_call` (`kind: execute`, `status: pending`, `title` is the backticked command, `rawInput {command}`), `tool_call_update` (`in_progress`, then `completed` with `rawOutput {exitCode, stdout, stderr}`). Result `{stopReason: "end_turn"}`. Thought chunks use `agent_thought_chunk` (not `agent_message_chunk`).
5. **Permissions.** Commands not on the allowlist trigger client request `session/request_permission` `{sessionId, toolCall {toolCallId, title, kind, status, content:[{type:"content", content:{type:"text", text:"Not in allowlist: printf"}}]}, options:[{optionId:"allow-once", kind:"allow_once"}, {optionId:"allow-always", kind:"allow_always"}, {optionId:"reject-once", kind:"reject_once"}]}`. Same shape as the Claude adapter's request; option ids differ (`reject-once` vs `reject`). Reply `{outcome:{outcome:"selected", optionId}}`. Some commands (`echo`) ran with no request in one run, so requests are not guaranteed per tool call. `toolCallId` can contain a newline.
6. **session/cancel** (notification) while streaming: the pending `session/prompt` resolved with `stopReason: "end_turn"`, **not** `"cancelled"`. hmux must treat its own cancel intent as the cancelled state.
7. **session/load** `{sessionId, cwd, mcpServers}`: replays history as updates first (`user_message_chunk`, `agent_thought_chunk`, `tool_call` with ids `replay-<turn>-<n>`, `tool_call_update`, `agent_message_chunk`), then returns `{modes, models}`. Unknown id: error `-32602 "Invalid params"`, `data.message: Session "<id>" not found`.
8. **Logged out** (`HOME` empty): `initialize` succeeds; `session/new` fails with `-32000 "Authentication required"`, `data.message` "Authentication required. Please run 'agent login' first, then call authenticate() with methodId 'cursor_login'." Nothing on stderr, process stays alive. `cursor-agent status` prints `Not logged in` (exit 0). Logged in it prints `✓ Logged in as <email>` (exit 0).

## Consequences for hmux

- R1-R5 hold; no amendment. Existing `AUTH_REQUIRED = -32000` detection (`mod.rs:50`) already catches the logged-out case. The error text says `agent login`: UI must show `cursor-agent login` instead (R2/R4), not pass the message through.
- `cursor_auth::parse_status`: logged-in line starts with `✓ Logged in`; `Not logged in` is out. Never keep the email.
- Cancel: don't rely on `stopReason: "cancelled"`.
- Model/mode: read `models`/`modes` from `session/new`, not `configOptions`; for v1 leave defaults (no pickers) unless the existing UI copes with absent configOptions.
- Permission option ids differ from Claude: match by `kind`, not id.
- Loaded-session replay uses `replay-*` toolCallIds; fall back to fresh session on `-32602` "not found".
- `mcpServers: []` always (hmux's MCP injection is Claude-lead specific, R3).
