# T-66: checks and review at the same time

Mac: 12 cores, 38 GB. Times in seconds. Measured 2026-12-31.

## Submit to merge-ready

| median of 39 tickets | seconds |
| --- | --- |
| review only (T-46 figure; those tickets had no check command) | 90 |
| before: checks, then review | 416 (calculated) |
| after: both at once | 325 (calculated) |

The "after" time is **calculated**, not measured on live tickets, and leaves out
waiting in the full-run queue and for a free reviewer.

- Review time: the same 39 tickets as in `2026-12-30-t46-timings.md` (project
  `wdf433b`, last `submit` before the last `review_pass`, up to 15:52 UTC on
  2026-12-30). The query gives 39 tickets, median 91.
- Check time: median of `ended_ms - started_ms` over the 38 passing runs of
  `scripts/ticket-checks.sh` in `ticket_checks`: 325 (67 to 404).
- Per ticket, before is review plus checks and after is the longer of the two.

On live tickets, open the database read-only
(`sqlite3 'file:<path to hmux.db>?mode=ro'`). This measures from a ticket's last
`submit` to the later of its last `review_pass` and `checks_passed`:

```sql
WITH submit AS (
  SELECT ticket_id, MAX(ms) AS ms FROM ticket_events
  WHERE project_id = 'wdf433b' AND kind = 'submit' GROUP BY ticket_id
), passed AS (
  SELECT e.ticket_id, (MAX(e.ms) - s.ms) / 1000.0 AS secs
  FROM ticket_events e JOIN submit s ON s.ticket_id = e.ticket_id AND e.ms >= s.ms
  WHERE e.project_id = 'wdf433b' AND e.kind IN ('review_pass', 'checks_passed')
  GROUP BY e.ticket_id
  HAVING SUM(e.kind = 'review_pass') > 0 AND SUM(e.kind = 'checks_passed') > 0
)
SELECT COUNT(*) OVER () AS tickets, ROUND(secs) AS median_secs FROM passed
ORDER BY secs LIMIT 1 OFFSET (SELECT COUNT(*) / 2 FROM passed);
```

It takes every ticket with both events after its last submit, so add a
`ms > <rollout time>` filter to `submit` to leave out older tickets.

Run on 2026-12-31, before this change is in use, it gives 13 tickets with a
median of 1194. That includes queue waiting, so compare later live figures with
it rather than with the calculated 416.

## A targeted test while checks build

`cargo test -p hmux-core --lib full_run`, timed while another build ran in a
private copy of the checks' folder (`target/measure`), so no other ticket's
checks were involved. Both folders were built once beforehand.

| | build folder | waited on the build folder's lock |
| --- | --- | --- |
| before | the checks' (`CARGO_TARGET_DIR` set to it) | 23 s during `cargo clippy`; 5 s during a warm `cargo test --workspace --no-run` (two runs) |
| after | the worktree's own `target/` (unset) | none |

- The wait lasts as long as the other build still has to go, so a cold checks
  build makes it minutes.
- Load (1 minute): 17 for the 23 s run, 14 to 15 for the 5 s runs.
- In one "after" run cargo waited under 0.1 s for the shared package cache,
  which no build folder avoids.
- `scripts/touch-sources.sh`, run by the checks, marks every file changed, so the
  next targeted test rebuilds hmux's own crates once (about 1 s here, for
  `hmux-core`). Left as it is: it prevents wrong builds.

## Full run

`HMUX_CHECKS_TARGET="$PWD/target/measure" scripts/ticket-checks.sh --all` passed
on commit 81a71f7d: Rust 348, UI 73 (night limits: 6 jobs, nice 5).

## Not run

- Looking at the card against `docs/design/checks-and-review-mock.html` in the
  running UI: open the dev UI with `?mock=1&scenario=checks` and compare T-57 and
  T-58 in dark, light and a narrow window.
