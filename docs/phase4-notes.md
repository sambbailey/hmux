# Phase 4 — `hmux term` manual QA (hmux Dev, 2026-11-30)

Build: `scripts/build-dev.sh --open` (debug, dev flavour). Driven from a shell
with `HMUX_SOCKET` / `HMUX_AGENT_ID` of Dev's `agent 3`, through the symlink
`<data dir>/bin/hmux` → `hmux Dev.app/Contents/MacOS/hmux-cli`.

| Step | Result |
|---|---|
| `hmux term new e2e-dev -- sleep 300` | printed id `a619fd6`, exit 0 |
| `hmux term ls` | listed the 3 Claude agents plus `e2e-dev` (shell) |
| `hmux term new e2e-sh` + `term send e2e-sh "echo hi-from-agent" --enter` + `term read e2e-sh --tail 5` | output contained `hi-from-agent` |
| `hmux term close` on both | both gone from `ls` |
| `hmux term read ghost` | `no terminal named or numbered ghost`, exit 3 |
| `hmux term close "agent 3"` (Claude agent) | refused, exit 1 |
| events.log | `term.new … by agent 3` lines present |

**Not checked by eye:** that the tab appears live without taking focus, and
the "created by agent 3" tooltip in the Dev window. Automated: UI spec
`tab_title_mentions_creator`; Rust `new_does_not_change_selection`.
Not exercised from inside a real Claude tab (PATH injection) yet: only the
symlink and `session_path` unit tests cover it.
