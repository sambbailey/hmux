# Subagent transcript fixtures

Real `~/.claude/projects/*/<session>/subagents/agent-*.jsonl` transcripts from Claude Code 2.1.332, scrubbed:
`api-request*`, `data-flow*` and `attachment` records dropped; `/Users/<name>` paths replaced by `/Users/test`;
any string over 200 characters replaced by `<scrubbed N chars>`; thinking text replaced by `...`.
Every structural field (`type`, `message.content[].type`, ids, `timestamp`, `message.id`, `message.usage`,
`toolUseResult` keys) is untouched.

| File | Covers |
|---|---|
| `short.jsonl` | prompt (3 leading user strings), thinking + tool_use + tool_result for Read and Bash, `toolUseResult` as an object |
| `tool_error.jsonl` | a `tool_result` with `is_error: true` whose content is a plain string, a result with `is_error` absent, a trailing user `text` record |
| `parallel_tools.jsonl` | three `tool_use` records from one API message (same `message.id`, same `usage`) before their results, results arriving out of order, `toolUseResult` null |

Facts the parser relies on, observed here:
- One API message is split across several records (thinking, then each tool_use, text), all with the same `message.id` and the same `usage.output_tokens`. Token totals must count each `message.id` once.
- `tool_result.content` can be a string or a list of `text` items; `is_error` can be absent; `toolUseResult` can be an object, a string, a list or null.
- No fixture contains a mid-run message from the lead to a plain subagent. The only lead-shaped text is a teammate's prompt wrapped in `<teammate-message teammate_id="team-lead" ...>`, which is a plain user string. The spec's `Message` block is therefore dropped for this round and such text renders as ordinary text.
