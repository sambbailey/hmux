# ACP subagent spike: findings

*2026-12-01 · claude-agent-acp v0.113.0 (darwin-arm64) · Claude Code 2.1.332 · Haiku, trivial prompts, owner's Max login*

Method: a scripted JSON-RPC client (Python, not committed) drove the standalone adapter over stdio with `CLAUDE*`, `ANTHROPIC*`, `HMUX_*`, `TMUX*` removed, in a throwaway dir, with a trivial stdio MCP server named `hmux` (tools `ping`, `slow(seconds)`). Traffic (paths and email scrubbed): `src-tauri/tests/fixtures/acp/subagent_mcp.jsonl`, `subagent_slow_and_permission.jsonl` (`>>` client to agent, `<<` agent to client).

## Answers (design spike questions 1–5)

1. **Client-supplied MCP server works.** `session/new` `mcpServers: [{"name":"hmux","command":"python3","args":["/path/mcp_echo.py"],"env":[]}]` (stdio, newline-delimited JSON-RPC). The model called `hmux: ping` and got `pong`. Tools appear to the model as `mcp__hmux__<tool>`; the model found them through its tool search. A tool call that blocks **60 s** (`slow`) returned normally after 64 s; no adapter or SDK timeout.
2. **Built-in tools are disabled by `_meta.claudeCode.options.disallowedTools`.** With `["Agent","Task","SendMessage","TeamCreate","TeamDelete"]` the model reported it has no Agent, Task, SendMessage or Team tool. It still has `ListAgents`, `TaskStop` and `McpTaskCheck` (harmless: they list or stop background tasks). The exact `session/new` `_meta` that worked: `{"claudeCode":{"options":{"settingSources":[],"disallowedTools":["Agent","Task","SendMessage","TeamCreate","TeamDelete"],"allowedTools":["mcp__hmux__*"]}}}`.
3. **Pre-approve works in Manual mode.** With `allowedTools: ["mcp__hmux__*"]` and `session/set_mode default`, `ping` and `slow` raised no `session/request_permission`, while a `Write` raised one ("Write note.txt", options as in `docs/acp-claude-spike.md`). The model also reports `currentModeId: auto` on `session/new`, as before; `set_mode` is still needed.
4. **Second prompt and load work.** A later `session/prompt` on the same session works (the model remembered the first message). A new adapter process `session/load`ed the stored session id (`loadSession: true`): it replayed `user_message_chunk`, `agent_message_chunk`, `tool_call` and `tool_call_update`, and a following prompt worked with the same `mcpServers` and options passed again. So `session/load` must re-pass `mcpServers` and the options (as the plan says).
5. **Two adapter processes side by side in one cwd work.** A second process ran a prompt while the first was alive; no lock or login conflict. This supports one adapter process per subagent.

## Effect on the plan

- Tasks 4 and 7 use the literals above. The `mcpServers` entry for hmux will be `{"name":"hmux","command":"<hmux-hook path>","args":["mcp"],"env":[{"name":"HMUX_MCP_SOCK","value":…},{"name":"HMUX_MCP_TOKEN","value":…}]}` (the adapter takes `env` as a list of `{name,value}`; checked live in Task 7: a non-empty list reached the MCP server's environment and `ping` returned the token, with no permission card).
- Subagent sessions pass the same `disallowedTools` and no `mcpServers`.
- Gate passed: questions 1 and 2 succeeded.

## Addendum 2026-12-01: can a user message be addressed to a native subagent?

Question: with `claude -p --input-format stream-json` (no adapter), does a user message carrying `parent_tool_use_id` = the Agent call's id reach that subagent directly, the way the terminal UI's "Message @name" box does?

Test (claude 2.1.333, Haiku, throwaway dir, `--allowedTools Agent "Bash(sleep *)"`): start a background subagent that sleeps 45 s, then 15 s in send `{"type":"user", …, "parent_tool_use_id":"<Agent tool_use id>"}` with an extra instruction.

Result: **no.** The CLI treated it as an ordinary user turn for the lead. The lead then called `SendMessage {to: <agent id>}` itself to relay it, and the subagent only saw it after finishing its first reply (it resumed and answered `DONE BANANA`). The transcript shows the `SendMessage` tool call on the lead (`parent_tool_use_id` null). So the field does not route input; direct typing into a running subagent is only reachable through the terminal UI's internal path. Control-request subtypes found in the binary cover stopping and reading tasks (`stop_task`, `get_task_output`, `task_*` events), not sending to one.

Consequence: exact parity with direct typing is not available through the SDK stream-json input or the ACP adapter. Native subagents can be messaged only through the lead (`SendMessage`), which costs a lead turn.

## Addendum 2026-12-01: why hmux runs agent teams itself

The adapter keeps no record of Claude Code's in-process teammates: there is no child session, no streamed output, and no way to prompt one. A teammate exists only inside the lead's process, so the adapter cannot show its transcript, stream its activity, or deliver a message to it. That is why hmux runs teams itself: each teammate is its own adapter session that hmux creates, streams, and messages, with the shared task list and peer messages routed through hmux's MCP tools.
