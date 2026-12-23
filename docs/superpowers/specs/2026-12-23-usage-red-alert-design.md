# Usage red alert: design

## Intent
Tell the owner when Claude plan usage turns red (90%+, `CRIT_PCT`), so they see it without watching the title-bar meter.

## Goals
- Session (5h) and week windows alert independently, once per window.
- Already red on the first reading: alert once.
- A restart of hmux does not repeat an alert (state saved in the data dir).
- Works with the window closed, on desktop and daemon.

## Non-goals
- No new settings or UI. No amber (70%) alert. No "reset" alert.

## Behaviour
- Text: title `Claude usage 92%`, body `Session resets 21:50` (week: `Week resets Mon 09:00`; no reset time: just the window name).
- Delivery: native banner even when hmux is focused (in-app toasts need a tab to open), plus a notification center entry. Banners off: center entry only. Sound setting and sound gate apply.
- A click only brings hmux forward; the alert belongs to no agent or ticket.
- Re-arm: with a known reset time, only once that window has reset (a dip below 90 and back does not repeat). With no reset time, when the reading drops below 90.
- Usage meter setting off: no alert.

## Limit
Only as fresh as usage polling; with background polling off the alert can be late or never come.

## Approaches
1. **In the runtime, where new usage is applied (`handle_usage`)**: picked. Works headless, one alert per host.
2. In the UI, watching the meter: less code, but needs a window open and every client would alert.

## Left to the builder
- Saved-state format, tolerance for reset-time jitter between usage sources, how an agent-less banner is carried.
