# The merger on real conflicts (T-14, task 9)

Run 2026-12-29. Each case is one headless `claude -p` run on Opus 5.5 with `prompts/merger.md`, in a throwaway copy under `/tmp/t14-trial` (the owner's repos were only read). The headless run has no `merge_*` or `ask_agent` tools: it read a context folder (`ticket.md`, `other-side.md`) and ended with the report and a level. Script: kept with the trial, not in the repo.

## The six logged conflicts (4 to 9 December)

| Case | Still replayable? |
|---|---|
| T-31 hmux, base conflict 4 Dec | No: the branch was rebased before it merged, and the tip that conflicted is gone |
| T-49 hmux, base conflict 4 Dec | No: same |
| T-87 hmux, merge conflict 9 Dec | Yes (b94a3da9 into 69848af8) |
| T-9 owt, merge conflict 6 Dec | Yes (412b870 into 37bb770) |
| T-8 owt, base conflict 6 Dec | Yes (0977a06 into 2db81c4) |
| T-7 owt, merge conflict 6 Dec | Yes (47bd20b into fbee0f8) |

## Results

| Case | Files | Result | Level | Time | Tokens in / out | Cost | Tests |
|---|---|---|---|---|---|---|---|
| T-87 | QA.md, api_coverage.rs, ticket-drawer.component.ts | Both sides kept. Two files identical to the merge that landed; api_coverage.rs differs only in the order of two list items | 2 | 124 s | 660k / 5.3k | $0.56 | `api_coverage` 3/3 pass; UI tests not run (not allowed in the trial) |
| T-9 | project.pbxproj, SettingsView.swift | Both kept; used the moved Keychain.swift's id and dropped the stale one | 2 | 123 s | 982k / 9.9k | $0.87 | iOS: not built (no Xcode); checked by reading, `plutil` |
| T-8 | pbxproj, entitlements, NookApp, SettingsView, project.yml | Both kept; caught that XcodeGen would drop the push entitlement and added it to `project.yml` | 3 | 143 s | 1.27M / 14.4k | $1.17 | iOS: not built; `plutil -lint` passes |
| T-7 first run | 7 files | Both kept, but changed `Shared/API.swift` (outside the clash) and renamed main's `open(url:)` | 3 (wrong) | 413 s | 3.64M / 37.7k | $2.58 | iOS: not built |
| T-7 after the fix | 7 files | Both kept; listed for the owner every change outside the clash | 8 | 449 s | 3.59M / 39.1k | $2.56 | iOS: not built |

## Two local-edit clashes (temporary clone of hmux)

| Case | Clash | Result | Level | Time | Tokens in / out | Cost | Tests |
|---|---|---|---|---|---|---|---|
| Both can stay | Ticket adds a `title` to the Copy debug report button; the owner's edit adds `[disabled]` to the same line | Both attributes kept | 1 | 31 s | 357k / 1.7k | $0.34 | No spec for that component; not run |
| First run, can't both stay | Ticket sets `WAIT_ALERT_MS` to 30 min; the owner's edit sets it to 5 | Gave up, markers left, rated 1 | 1 (wrong) | 30 s | 186k / 1.7k | $0.30 | n/a |
| After the fix | same | Took the ticket's 30 min and said the 5-min edit was dropped and how to restore it; noticed one test then needs updating | 8 | 139 s | 429k / 3.4k | $0.43 | tickets tests 784/785: the one failing test expects 15 min, part of the ticket's own follow-up |

## What changed in `merger.md`

1. When both sides can't stay, make the choice, rate it 8 or more and say what was dropped; give up only when no working code is possible. (Before: it gave up and rated that 1.)
2. Changing a file outside the clash, or renaming or changing the signature of something one side wrote, is at least 8. (Before: T-7 did both and rated it 3.)

## Not checked

- The iOS merges were never built: there is no Xcode here. A real T-7-sized merge would need the owner's Mac or a check command that builds.
- In the app the merger also has `ask_agent`. Neither trial could use it, so asking is untested here.
