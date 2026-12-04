# Usage History and Graph: Design

**Date:** 2026-12-04
**Status:** Draft for owner approval. Approach and the two open choices (timezone, separate view) decided in conversation.

## Intent

hmux shows only the latest plan usage (5-hour and 7-day percent used, plus reset times). Nothing is kept, so the owner cannot tell whether they will hit the weekly limit before it resets, which days burn the most, or how this week compares with last. Record usage over time and show it in a clean graph view.

## Questions the view must answer

1. **Will I hit my weekly limit before it resets?** Projected percent at reset, shown on the graph and as a one-line verdict.
2. **Which days did I burn the most?** Per-day burn bars, in the owner's local timezone.
3. **How does this week compare with last week?** Last week's curve drawn behind this week's, aligned by time since each week's reset.

## Goals

- A `usage_samples` table in the existing `hmux.db` (SQLite, already used by the ticket board), written from the single place usage is accepted.
- A separate usage view (not the popover) opened from the usage card. It looks like the rest of hmux: same tokens, type scale, hairlines, pill/pop styling, works on every theme (Dark, Light, Nord).
- History starts when this ships. No backfill: Claude Desktop's `plan-usage-history.json` has about one sample a day on this machine (20 samples in a month), which is too coarse to draw a curve.
- Retain 90 days; older rows are pruned.

## Non-goals

- Graphing the 5-hour window (it is stored, not shown, in v1).
- Per-project or per-agent attribution of usage. Usage is account-wide.
- Cost in money, token counts, export, or sharing.
- A forecasting model beyond a straight-line projection.
- Backfilling from Claude Desktop's file.

## Anti-goals

- A graph that shows a false dip (a lagging source reporting a lower number inside the same window).
- Gaps that look like "no usage" when hmux was simply closed.
- A chart that is busy or clever at the cost of reading the three answers at a glance.

## Approaches considered

| Approach | Verdict |
|---|---|
| **`usage_samples` table in `hmux.db`** | **Chosen.** SQLite and its migration (`schema_version`) already exist; range queries, pruning and week grouping are one-liners. |
| Append-only JSONL beside `usage.json` | Rejected once the db was found: a second storage mechanism for no gain. |
| Daily rollups only | Rejected: loses the curve shape, so no pace line or week-over-week overlay. |

## Design

### Capture

- **Own connection.** A `UsageHistory` module opens its own `rusqlite` connection to `hmux.db` (WAL, `busy_timeout`) at startup and is held in `CoreState` as `Option<…>`. It does not share the ticket board's `Db` (opened later in `start_ticket_board`, and a board open failure must not disable history). It lives beside `src-tauri/src/tickets/db.rs`.
- **Own table, own schema.** `CREATE TABLE IF NOT EXISTS usage_samples` run by the usage module itself, outside the board's `MIGRATIONS` / `schema_version` (so an older build never trips "schema newer than this build" and disables the board, and migration numbers cannot collide across branches). Columns: `id INTEGER PRIMARY KEY`, `t_ms INTEGER NOT NULL` (indexed, not unique), `five_hour_pct REAL NULL`, `seven_day_pct REAL NULL`, `five_hour_resets_at INTEGER NULL`, `seven_day_resets_at INTEGER NULL`, `source TEXT` (debug only; the merge can mix sources). If versioning is wanted later, use a separate `usage_schema_version`.
- **Funnel.** `CoreState::apply_usage` (`src-tauri/src/app_state.rs`) is the funnel for the statusline, poll and Desktop sources. After a reading is accepted and merged, hand a sample to a writer thread over a channel. Never write while holding the `usage` lock; a db failure is logged (`eventlog`) and never affects `apply_usage`. The writer keeps the last stored sample in memory, so the change check needs no SELECT.
- **Readings taken while hmux is closed** go to `usage.json` via the hook's `save_if_newer` and never reach `apply_usage`. At startup, record the loaded usage if its `observed_ms` is newer than the last stored row. `t_ms` is always the reading's `observed_ms`, not the write time (spool drains replay old readings).
- **No false data.** Before recording: a window whose `resets_at` is at or before the sample time is stored with pct NULL (5-hour: 0), because `merged_onto` can carry an expired window over and the Desktop source inherits an old `resets_at`. Windows with a `resets_at` earlier than the current known window (lagging statusline from an old week) are not recorded. Tests cover each path.
- **When.** Write when pct (rounded to 0.1) or a reset time differs from the last stored sample. **Heartbeat:** driven by the poller's existing tick, one sample per 10 minutes while hmux runs, so "open and idle" differs from "closed". Records only while the usage meter setting is on (the poller does not run otherwise).
- Prune rows older than 90 days at startup and lazily on insert.

### Weeks and burn

- **Week** = one 7-day window, starting at `seven_day_resets_at − 7 days`. A sample with a NULL reset time takes the last known one only if it has not passed. Samples group by the first-seen reset time within `SAME_WINDOW_SECS` (60 s). If Anthropic resets early, the previous week is clipped at the new window's start. This week = the window containing now; last week = the one before.
- **Burn per local day.** The UI computes local-midnight boundaries with `Date` (DST-correct; there is no timezone crate in the deps) and passes them to the Rust command as ms boundaries; Rust buckets against them. Tests feed 23 h and 25 h days.
  - Burn = sum of positive increases in the 7-day percent between consecutive samples in a week. After a reset the base is 0 at week start, so usage while hmux was closed counts. For the very first sample ever the base is its own pct (earlier days are "no data").
  - **Gap across midnight:** the increase goes to the later sample's day. Spreading it would invent a pattern.
  - **No data vs zero:** a day with no samples and no gap spanning it renders as "no data" (empty slot, labelled), visibly different from a zero bar.
  - A reset-to-reset week spans up to 8 local days; the first and last are partial and are labelled with the real start/end time ("Fri from 09:00", "Thu until 09:00").
- **Projection** uses the latest sample's time, not "now" (stale data must not extrapolate). Straight line at average weekly pace to the reset. `projected ≥ 100` reports the estimated hit time; at/over 100 shows "Limit reached, resets <time>". Under ~6 h elapsed or fewer than 3 samples: "Not enough data yet". Copy always says "weekly". The 5-hour window is not graphed; if it is at crit, show a one-line note under the verdict.

### The view

Opened from a "History" link at the foot of the usage card popover (next to refresh) and from the command palette; the popover closes when it opens. Shown as an overlay like Settings (Escape closes, content underneath inert, focus returns), not the Tabs/Board view. The entry point disappears when the usage meter is off. Refreshes on `usage-changed` while open. Contents, top to bottom:

```
Weekly usage                                  This week · Last week
62% used · on pace for 91% at reset (Thu 09:00)

100% ┤                              ╭─ ─ ─ ─ projected
     ┤                 ╭───────────╯
 50% ┤        ╭────────╯             ···· last week
     ┤  ╭─────╯  ···········
  0% ┼──┴──────────────────────────────
      Fri   Sat   Sun   Mon   Tue   Wed

Burned per day
  Fri ▂ 4   Sat ▅ 12   Sun ▁ 1   Mon ▇ 19   Tue ▆ 17   Wed ▃ 9
```

- Headline verdict in plain words: "On pace for 91% at reset (Thu 09:00)" or, when projected over 100, "On pace to hit the limit Wed 14:00, 19 h before reset" (warn/crit colour from the existing usage levels).
- Line chart: this week solid, last week faint behind it aligned by time since reset, the projection dashed, a 100% line, today marked. X axis in local days.
- Daily burn bars: local-day labels, the biggest day emphasised, values in points.
- Empty and thin-data states: a short message while history is young ("Recording started today; the graph fills in as you use Claude"); no chart frame of zeros.
- The chart is its own component (Angular style budget). Usage-level colours are hex today in `usage-meter.component.ts`; use theme tokens agreed with the T-29 themes work, or land after it.
- Accessibility: SVG `role="img"` with a text summary, a visually hidden data table, states conveyed beyond colour, honours reduced motion.
- Chart drawn as inline SVG in an Angular component (no chart library), reading colours from theme tokens (`--text`, `--text-3`, `--hairline`, the usage level colours) so it follows Dark, Light and Nord. Honours `--text-scale`. Chart has an accessible text summary (verdict plus per-day values) for screen readers.
- Data comes from a new Tauri command returning the samples for this and last week plus per-day burn computed in Rust (tested), so the UI only draws.

### Builder's calls (not discussed with the owner)

- Heartbeat of 10 minutes and 90-day retention; record only while the meter setting is on.
- Midnight-spanning increases go to the later day; "no data" days are drawn differently from zero.
- 5-hour crit shows a one-line note only.
- Average-pace projection rather than recent-pace.
- "Burn" counts only increases within a week.
- All three sources recorded, deduplicated by the existing merge.
- Entry point is a link in the popover footer; no new title-bar button.

## Constraints

- hmux never reads tokens (existing rule); only percentages and reset times are stored.
- Existing `usage.json` and the popover behaviour are unchanged.
- Dark must not change visually outside the new view; the new view must follow Light/Nord (T-29 themes work is in flight: use theme tokens only, no hex literals).
- Launching the app can quit a running prod hmux: ask the owner before running `npm run dev`, `dev:app`, `qa:app` or e2e scripts.
- Run the full suite once at the end, before pushing.

## Testing focus

- Sample written on change, on reset-time change, on heartbeat; not written for an unchanged reading inside 10 minutes.
- Weekly merge rule means no recorded dip within a window; a genuine new window starts a new week.
- Burn per local day across a DST change and across local midnight inside one sample gap.
- Projection: under 100, over 100 (with hit time), too little data.
- Pruning at 90 days; db write failure does not affect `apply_usage`.
- View: empty, young history, normal, projected-over-limit; keyboard and screen-reader summary; all three themes.

## Left to the builder

Exact SQL, module and command names, chart dimensions and typography within existing tokens, how the pane is toggled (follow the Settings/Board pattern in `app.component.ts`), and the mock data scenarios for the UI mock API.
