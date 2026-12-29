# Remote files: run Claude on this Mac, work on a remote

Status: mock approved by the owner, 2026-12-29. The design below is a proposal.
Mock: `docs/design/remotes-settings-mock.html`.

## Why

A Claude tab in a remote workspace uses the Claude account signed in on the remote. The owner wants it to use the account of the Mac they sit at, without putting that login on the remote.

## What the owner decided

- Claude runs on this Mac; files, commands and builds stay on the remote.
- It only has to work while this Mac is active.
- Settings › Remotes follows Settings › Agents, as in the mock: list, Available, a page per remote, the Add dialog, and **Run Claude on** (This Mac / the remote).
- The choice is per remote.

## How it works

The tab stays where it is today: in the remote's hmux, with its history, splits, approvals, subagents and alerts. Only the Claude process moves. hmux's own window on the remote does not list such a tab, count it or alert for it (owner's decision, 2026-12-29): the Mac that runs its Claude does.

```
remote hmux ─stdio─ acp-host ─ acp-bridge ═══ssh═══ guard ─stdio─ claude-agent-acp + claude (this Mac)
                                                                        │ MCP
remote files, commands ◀── hmux-hook remote-tools ═══ssh═══ hmux-hook remote-mcp
```

1. A new Claude tab stores which Mac runs it (`run_on`, that app's install id).
2. For such a tab the remote starts `hmux-hook acp-bridge` in place of the adapter, and emits `claude-wanted`.
3. The app with that id starts the adapter here and joins it to the bridge over its own ssh.
4. Claude's built-in tools are off. Its file and command tools are an MCP server that runs on the remote.
5. When the link drops, the bridge exits, running commands on the remote are ended, and the tab says it is waiting for this Mac. The next message resumes the conversation.

## Trust

The remote must not be able to run anything on this Mac or read its files. The guard, on this Mac, therefore treats every line from the remote as untrusted:

- It writes `cwd`, `mcpServers`, `tools`, `settingSources`, `strictMcpConfig` and `hooks` itself and never copies them from the remote.
- It passes only the ACP methods it knows and drops the rest.
- It never sends the login, a token or this Mac's environment to the remote.
- Message text is not harmless. Tested on 2026-12-29: with every tool off, Claude Code still reads a local file named by `@/path` or a file link in a prompt, and runs slash commands such as `/config` and `/plugin` here. So `@` mentions are turned off (`CLAUDE_CODE_DISABLE_ATTACHMENTS=1`) and defused in the text, links become plain text, and only `/compact` and `/context` stay commands.
- It resumes only conversations this Mac started for that tab.

Known limit: Claude Code tells Claude the account's email address, and no switch found on 2026-12-29 stops it. Someone who controls the remote could ask Claude for it. The guard sends no account details by itself.

A remote can still use this Mac's Claude account for prompts while it is connected. That is what the setting means, and its page says whose account is used.

## Not in this change

- Claude Code terminal tabs, Codex, Grok Build and terminals: they run on the remote, as now.
- Board tickets and schedules: they keep running on the remote, because they must work with no app connected.
- The remote user's own skills, plugins, hooks and MCP servers, and this Mac's. The project's `CLAUDE.md` is included.
- Images pasted into a remote tab (already a known limit).
- The iPhone app.
