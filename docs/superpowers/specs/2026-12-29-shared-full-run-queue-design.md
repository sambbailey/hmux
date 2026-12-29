# One shared queue for full test runs (T-22)

## Intent
Only one full test run on the machine at a time, whether an agent or hmux
started it. Two or more at once pushed load to about 50 on 12 cores.

## Approaches
- **A. Wrapper command (picked).** Agents run `hmux full-run -- <command>`.
  Works for every agent kind and needs no guessing. An agent that types the
  command bare skips the queue.
- B. Pre-tool hook that spots full-suite commands. No reliance on the agent,
  but variants slip through and support differs per agent.
- C. MCP tool that runs the board's check command. Only that one command, and
  long waits hit tool-call time limits.

The owner left the choice to the ticket's agent (level 7 `ticket_ask`).

## Design
- T-14's in-app lock becomes a file lock, `/tmp/hmux-full-run-<uid>.lock`
  (`HMUX_FULL_RUN_LOCK` overrides), in `/tmp` so Codex's `workspace-write`
  sandbox may open it, shared by every hmux app, daemon and
  wrapper of this user. The system releases it when its holder dies.
- A command run under the lock gets `HMUX_FULL_RUN_HELD=<holder pid>`. A
  nested run that finds that pid holding the lock does not wait.
- Every agent has `<data dir>/bin`, where `hmux` is, first on its `PATH`:
  terminal tabs through `agent_env`, chat tabs through `spec_for`.
- Ticket agents are told to use the wrapper in their first prompt. This repo's
  full-test scripts use it themselves.

## Limits
- An agent in a read-only sandbox cannot write the lock, so its run is not
  queued.
- Waiting runs are not served in arrival order.
- `kill -9` of the wrapper alone frees the queue while its command still runs.
- A full run that hangs holds the queue until it is stopped.
