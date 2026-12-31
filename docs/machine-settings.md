# Machine settings

One small file per machine, shared by every checkout and worktree:
`~/.config/hmux/machine.conf`, on macOS and Linux. It is read, never run, and
nothing needs it: without it every setting has the default below.

```
# ~/.config/hmux/machine.conf
HMUX_CHECKS_DAY_JOBS=4
HMUX_CHECKS_DAY_NICE=15
HMUX_CHECKS_NIGHT_JOBS=6
HMUX_CHECKS_NIGHT_NICE=5
HMUX_CHECKS_NIGHT_START=23:00
HMUX_CHECKS_NIGHT_END=07:00
HMUX_FULL_RUNS=1
HMUX_DISK_STOP_GB=20
```

| key | default | valid | meaning |
| --- | --- | --- | --- |
| `HMUX_CHECKS_DAY_JOBS` | 4 | 1 to 64 | build jobs of `scripts/ticket-checks.sh` outside the window |
| `HMUX_CHECKS_DAY_NICE` | 15 | 0 to 19 | its nice level outside the window |
| `HMUX_CHECKS_NIGHT_JOBS` | 6 | 1 to 64 | build jobs inside the window |
| `HMUX_CHECKS_NIGHT_NICE` | 5 | 0 to 19 | nice level inside the window |
| `HMUX_CHECKS_NIGHT_START` | none | `HH:MM` | first minute of the window |
| `HMUX_CHECKS_NIGHT_END` | none | `HH:MM` | first minute after it |
| `HMUX_FULL_RUNS` | 1 | 1 to 8 | full test runs that may go at once |
| `HMUX_DISK_STOP_GB` | 20 | 0 to 500 | below this many GB free the board starts nothing new by itself and full checks wait; they go again at 5 GB more; 0 turns it off |

- `KEY=value` lines. Spaces around the key and the value are ignored, a line
  starting with `#` is a comment, and the last line for a key wins.
- An environment variable of the same name wins over the file, for one run:
  `HMUX_CHECKS_DAY_JOBS=8 scripts/ticket-checks.sh`.
- A value that is not valid falls back to the default, with a printed note. It
  never fails a run.
- There is a night window only with a start and an end that differ. It may cross
  midnight (23:00 to 07:00). The checks pick their limits when their turn
  starts, so a run that began at night finishes as it began. They print what
  they picked.
- `$HMUX_MACHINE_CONF` names another file.

## More than one full run at once

`HMUX_FULL_RUNS=2` lets two full runs (`hmux full-run`, the board's checks,
`npm test`, `scripts/ci-local.sh`) go at the same time. Before raising it:

- **Disk:** each slot after the first builds in its own folder (`target-2` next
  to `~/Library/Caches/hmux-checks/target`) or container volume, about 20 GB each.
- **Every hmux on the machine must be up to date** (apps, daemons and the `hmux`
  command). An older one only knows slot 1, and would queue behind it.

The number is also in Settings › General › Full runs at once (1 to 8). Saving
there changes only the `HMUX_FULL_RUNS` line of `machine.conf` (or adds one at
the end) and keeps every other line and comment; a linked `machine.conf` stays a
link. A run that is already waiting reads the number again about once a second,
so raising it lets it in; lowering it never stops a run that has started. When
`HMUX_FULL_RUNS` is set in hmux's own environment it wins: the row says so and
its buttons are off. hmux cannot see an `HMUX_FULL_RUNS` set only in a tab's
shell, which still wins for the runs started from that shell.

## The check cache's cap

Each slot's folder in `~/Library/Caches/hmux-checks` (`target`, `target-2`, …)
is capped at 15 GB (`CAP_GB` in `crates/hmux-core/src/check_cache.rs`, with the
measurements). A full run that takes its turn (the board's checks, or
`hmux full-run`) clears its own slot's folder when it is over the cap, before it
starts, and says so in the events log or on stderr. Only a run that holds the
slot itself does: a run nested in another, or one that could not queue, never
clears. A folder something still builds in or copies from (cargo's build lock is
held) is left for the next turn. No other slot's folder, and nothing outside
the cache, is touched. Nothing else clears it: a low disk makes the board wait
(`HMUX_DISK_STOP_GB`), it never clears a cache.

## Which chats are told to queue

With Settings › General › Queue full test runs on (the default), new and
restarted chats in every workspace on this Mac are told to start a whole suite
as `hmux full-run -- <command>`, to run it in the background if their command
tool has a time limit, that targeted tests don't need it, and to run the command
directly if `hmux full-run` isn't available. Nothing is set up per workspace or
repo. Open chats follow after a restart. The setting is `queueFullRuns` in
hmux's `settings.json` (absent = on).

| Chat | How it is told |
| --- | --- |
| Claude chat, teammate, Claude run on this Mac for a remote | hmux's MCP server `instructions` |
| Claude Code terminal tab | hmux's MCP server `instructions` |
| Codex chat | `systemPrompt` in append mode on `session/new` and `session/load`; codex-acp adds it after your own `developer_instructions` |
| Grok chat | `_meta.rules` on `session/new` ("extra rules appended to the system prompt") |
| A Claude chat's plain subagents | no MCP server of their own; the rule asks the chat to pass it on |
| Ticket agents, reviewers, planners, plan checkers, mergers, Proof agents | not sent: their prompts already say what to run, switch on or off |

Not told (gaps): Local (Ollama) chats, and `codex` or `grok` typed into a
terminal tab.

The Codex and Grok routes were checked against the bundled codex-acp 2.18.0
source and Grok's agent-mode guide, and by tests of the exact fields hmux
sends, not in a live session.

A remote server's chats are told too, by default: its daemon has its own
`settings.json` and `machine.conf`, and this Mac's two settings don't change
the server's.

## cargo-nextest

Optional. Where `cargo nextest --version` works, the checks run the Rust tests
with it (`scripts/rust-tests.sh`), which is faster; version 0.9.155 was
measured (`docs/qa/2026-12-30-t46-timings.md`). To install it, download the
binary archive for your system and its `.sha256` file from the GitHub release
`cargo-nextest-0.9.155` of `nextest-rs/nextest`, check it
(`shasum -a 256 -c <file>.sha256`), and unpack `cargo-nextest` into
`~/.cargo/bin`. Deleting `~/.cargo/bin/cargo-nextest` goes back to `cargo test`.

