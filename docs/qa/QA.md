# hmux QA tracker

The QA engineer's memory. Brief: `docs/qa/AGENT.md`. Reports: `docs/qa/YYYY-MM-DD-*-qa-report.md`. Say **"qa test"** to run it (the lead spawns the `hmux-qa` agent, which reads this file first and updates it at the end).

## Environment
Preferred target: hmux QA (`scripts/build-qa.sh --open`), driven with the QA driver (`hmux qa …`, planned: `docs/superpowers/plans/2026-11-30-hmux-qa-driver.md`). Last run was against hmux Dev without GUI control.

## Test plan (cases, status as of last run)
Legend: PASS · FAIL(bug) · PARTIAL · UNTESTED (reason). Detail per case in the report named in the run history.

| Area | Cases | Status |
|---|---|---|
| `hmux term` CLI: exit codes, usage errors, new/ls/read/send/close, quoting, `--cwd` containment, volume, concurrency | 1.1–1.x | PASS except B-1, B-2, B-3 |
| Socket protocol: version, unknown agent/op, malformed and oversized lines, idle clients | 1.x | PASS except B-4, O-10 |
| Effort picker: pill shown/hidden, ✓, panel, keyboard, pending, restart `--effort` | 2.x | pill logic PASS; panel/keyboard/restart UNTESTED (no GUI) |
| Model picker regression (style refactor) | 3.x | UNTESTED (no GUI) |
| Usage meter: polling fg/bg with pushes arriving, card, Refresh, settings | 4.x | polling PASS; card/Refresh/settings UNTESTED (no GUI) |
| Settings → Claude Code (dev toggles disabled) | 5.x | UNTESTED (no GUI) |
| Regression sweep: tabs, project dropdown, shortcuts, restart/stop, resize | 6.x | UNTESTED (no GUI) |
| Persistence across quit/relaunch (§6.4) | 6.4 | PASS (sessions, store, statuses survive; O-17) |

## Open bugs
| ID | Sev | Title | Status |
|---|---|---|---|
| B-1 | Major | Control characters accepted in tab names (forged `ls` rows, ANSI, split log lines) | fix in progress |
| B-2 | Minor | `term read --tail N` returns N lines plus the visible screen; `--tail 0` = 1 | fix in progress |
| B-3 | Minor | `term send` fails above ~16–32 KB ("command too long") | fix in progress |
| B-4 | Minor | Each idle socket client stalls the accept thread ~25 ms | fix in progress |
| B-5 | Minor (unconfirmed) | Restart passes `--effort <old level>` after the model moved to one without effort | open: verify claude's behaviour first |

## Observations backlog (not bugs; owner's call)
- O-1 Usage never decreases within a window (`merge_window`); one bad high reading sticks until reset.
- O-2 Duplicate tab names and id-shaped names are allowed; name addressing then fails.
- O-3 `close` works on any CLI-created tab in the project, not just the caller's (`created_by` stores a display name).
- O-4 `ls` status of terminal tabs is always `idle`.
- O-5 `-- cmd…` is an argv run via `/bin/sh "$@"`, not a login-shell string; no aliases or `&&` in one string; document `-- sh -c '…'`.
- O-6 Unknown or stale `HMUX_AGENT_ID` exits 1; spec's "not in hmux" is 2.
- O-7 CLI: no `--help`; `hmux foo` says "expected a command"; error text mentions "numbered" though numbers aren't supported; names can't start with `-`.
- O-8 `--cwd` relative paths resolve against the project root (undocumented).
- O-9 `--json` does not cover errors (plain stderr only).
- O-10 Malformed request-shaped lines get no reply (fall into the `Usage` variant); a 1 MB `agent_id` is echoed back whole.
- O-11 Effort pending state: re-picking the reported level while pending dims for 30 s; reverts on timeout, not on the next push.
- O-13 Tab overflow: only ~5 tabs visible, no count/menu/fade cue; an agent can bury the owner's tabs.
- O-14 Test debris: `/private/tmp/tmux-501` accumulates `hmux-test-*` socket files from cargo tests (cleanup planned with the B-1..B-4 fixes).
- O-15 Effort pill depends on an up-to-date `hmux-hook`; hint in the UI would help.
- O-16 Title ring can differ from Claude's own statusline (`merge_window` plus fresher poll).
- O-17 After an app relaunch the effort pill is hidden until the agent's next statusline push (~50 s): the live flag isn't persisted (by design: hidden until reported). Model pill unaffected.
- O-18 A blank Dev screenshot came from capturing a covered window, not a crash.
- From the effort review (deferred minors): `/effort`/`/model` typed into a half-typed prompt; picker specs use real sleeps; mock-api has no effort; no focus ring in the effort list when busy.

## Fixed
(none yet)

## Run history
| Date | Target | Scope | Result | Report |
|---|---|---|---|---|
| 2026-11-30 | hmux Dev (build 1394429), no GUI control | CLI, protocol, effort pill, usage polling | 0 Blocker, 0 Critical, 1 Major, 4 Minor, 16 observations | `docs/qa/2026-11-30-hmux-dev-qa-report.md` |
