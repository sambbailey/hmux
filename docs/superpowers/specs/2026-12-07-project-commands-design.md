# Project commands: design

Status: draft for approval. Date: 2026-12-07. Backlog origin: "Run button with saved commands per project" in `docs/ideas.md`.

## Intent

Let a project define named, reusable commands (build to the iOS simulator, start the local API, migrate the database) that the owner runs from `⌘K` and that agents can discover and run through hmux. This is the VS Code `tasks.json` / Zed tasks idea, fitted to a multi-agent app.

Why: today these are shell lines the owner types by hand and agents guess at. A named command is typed once, found by name, and runs the same way for the owner and for every agent.

## Goals

- Define commands per project, in a file in the repo, so they travel with it.
- Run them from `⌘K` (type "migrate", Enter), in the project's folder, or the agent's worktree when the agent has one.
- Two modes: run once and exit (build, migrate), or keep running (API). Keep-running commands have Stop and Restart.
- Optional "run these first" (`before`) so "start API" can run "migrate" first.
- Optional `confirm` flag. A confirm command pauses for the owner's OK, whoever asked for it, agent included.
- Agents get hmux MCP tools to list, run, read logs of and stop commands.
- One instance of a keep-running command per project/worktree at a time (no second API on the same port).

## Non-goals

- A settings UI to edit commands. Hand-edit the file first.
- Understanding what a command does. Xcode, the API and migrations are all plain shell lines.
- Per-worktree unique ports (separate backlog item), setup-on-worktree-create scripts, file copying.
- Cron or scheduled runs, CI integration, remote-host execution.

## Anti-goals

- Agents running a confirm command with no human OK.
- A command surface that only works for one agent kind.
- Hidden execution: anything an agent starts must be visible to the owner.

## Constraints

- UI follows `docs/design/DESIGN.md`: theme tokens only, reuse `.hmx-pill`, `.hmx-pop`, `.hmx-tag`, `.mono`, shared CSS in `ui/src/styles.css`.
- Agents already reach hmux through the MCP server in `crates/hmux-hook/src/mcp.rs`; tools are chosen per role and feature flags in `tools_for`.
- `⌘K` is `ui/src/app/command-palette.component.ts`; entries are `PaletteEntry` (action rows exist but are built in).

## Approaches considered

1. **hmux MCP tools (chosen).** `list_commands`, `run_command(name)`, `command_logs`, `stop_command`. Execution goes through one path shared with `⌘K`, so confirm, dependencies and one-instance rules are enforced in hmux, and the owner sees every run. Cost: only agents wired to the hmux MCP can use it.
2. **File only.** Agents read the commands file or a copy in `CLAUDE.md` and run the lines themselves. Works with any agent, no hmux code, but no confirm gate, no shared visibility, easy to start the API twice.
3. **Both.** File is the source of truth, approach 1 is the run path, and the agent startup prompt gets a one-line pointer to `list_commands` / `run_command`. Agents without the tools can still read the file.

Chosen: approach 1, plus the startup-prompt line from approach 3. The owner picked "a".

## Decided

- Commands live per project, in a file in the repo. The owner wants it like `tasks.json`.
- Triggered from `⌘K`, like VS Code's palette-driven "Run Task".
- Agents run commands through hmux MCP tools, not by reading the file and shelling out.

## My calls (not yet confirmed by the owner)

- File path and format: `.hmux/commands.json`, an array of `{ name, command, mode: "once" | "service", before?: [name], confirm?: bool, cwd?: string, env?: {} }`. Builder may choose TOML or another path if the repo convention differs.
- The simulator build is a single shell line (e.g. one `xcodebuild`); device choice is part of that line. Multi-step flows use `before`.
- Agent use is in the first version (the owner asked how to tell agents), but the owner-facing `⌘K` path ships first inside the same plan.
- Agent-facing tools appear only for roles that may spawn work (not the read-only reviewer role).

## Corrections found while reading the code

- The existing background-task panel (`bg-task-panel.component.ts`, `acp_runtime/bg_tasks.rs`) tracks an ACP agent's own background commands, not processes hmux starts. Earlier I proposed showing running commands there. That is not a given; the builder should decide whether service commands run as terminal tabs (hmux already has PTYs in `hmux-core/src/pty.rs`) or get their own panel. Either way the owner must be able to see them and stop them.

## Left to the builder

- Where the runner lives (likely `hmux-runtime`, next to `term_ops.rs`) and how it uses PTYs.
- How `⌘K` rows are labelled and grouped, and how a confirm prompt looks (reuse the shared confirm modal).
- Log capture size and retention for `command_logs`.
- How `before` failure is reported (a failing dependency stops the chain).
- File watching or reload when the commands file changes.
- Tests: file parsing, dependency ordering, one-instance rule, confirm gating for agent-initiated runs, MCP tool listing per role.

## Open questions for the owner

1. Should an agent-requested confirm command show its prompt as a modal over the app, or as a message in that agent's tab?
2. Is `.hmux/commands.json` acceptable as the path, or do you want it somewhere else?
