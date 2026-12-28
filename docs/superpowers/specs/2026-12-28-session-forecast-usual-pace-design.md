# Session forecast: your usual first, then current pace

## Why
The 5-hour forecast stretches the last hour's pace to the reset. Early in a window a fast start reads as "runs out", but fast starts usually slow down.

## Evidence
Replay of 29 past windows (2026-12-04 to 12-28), each using only earlier history. Average miss on the final percent:

| Into window | Current pace | Usual (median) |
|---|---|---|
| 30 min | 25 | 20 |
| 1h | 21 | 18 |
| 2h | 10 | 12 |
| 3h | 6 | 7 |

At 30 and 60 min, current pace raised "runs out" 5 and 4 times and was right once each. Only 3 of 39 windows reached 90%.

## Behaviour
- **First 2h of a window:** grey "Usually ends around N%". No red warning, nothing in the title bar. The faded part of the bar shows N.
- **From 2h:** today's forecast, unchanged ("On pace for N%" / "Runs out at …").
- **At 100%:** "Limit reached" at any time.
- **Fewer than 10 past windows:** today's behaviour, including the 30-minute rule for "Runs out".
- The weekly forecast is unchanged.

N = percent used now + median of what past windows added from the same minute to their end, capped at 100.

## Coarse display
So the figures do not move with each reading (both windows): percents to the nearest 5, never below what is used; run-out times to the nearest quarter hour with "~" ("Runs out ~14:15, …"), kept before the reset, and to the minute when under 30 minutes away.

## Colour of a run-out
By the share of the window it loses, both windows: under 10% grey, 10–30% amber, over 30% red (session: 30 and 90 min; week: about 17h and 2d 2h). Title bar, line and faded bar match. "Limit reached" stays red.

## Non-goals
Time-of-day or weekday patterns; any new stored data or setting.

## Cost accepted
A real fast burn in the first 2h warns later. The percent and its amber/red colour still show.

## Approaches
- **A. Usual first, then current pace (chosen).** Best of both ranges in the replay.
- **B. Usual everywhere.** Simpler, less accurate after 2h, rarely warns.
- **C. No learning, red only from 2h.** Smallest, but no useful number early.

## How
- `crates/hmux-runtime/src/usage_history/analysis.rs`: `session_verdict` groups earlier samples by 5-hour reset (the existing `SAME_WINDOW_SECS` tolerance) and returns a new `usual { projectedPct, resetsAtMs }` verdict before 2h.
- `ui/src/app/usage.ts` `forecast()` and the `UsageVerdictDto` type handle `usual`; mock API too.

## Builder's calls (mine, correct if wrong)
- A past window counts if it had some use and a reading in its last hour, so windows hmux did not see finish are skipped. The replay did not apply this filter.
- History is whatever is kept now (90 days).
- A fresh reading is still required: the live reading's own time, since heartbeats re-store old ones.
- Known limit: if reading usage fails while hmux stays open, heartbeats can make a past window look seen to its end, which pulls the median down.
