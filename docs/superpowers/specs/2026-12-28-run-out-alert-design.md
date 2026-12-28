# Run-out alert: tell me when usage will not last to the reset

## Why
The forecast already knows when the 5-hour or weekly limit will run out early, but only shows it on screen. The owner wants a notification.

## Behaviour
- **Trigger:** the forecast for the session or the week is "runs out before the reset", by any amount.
- **Delivery:** as the 90% alert: macOS banner (banner and sound settings apply) and a notification center entry. Off when the usage meter is off.
- **Text:** title `Claude session running out` / `Claude week running out`; body `Runs out ~14:15, resets 15:30`, with the weekday when over 24 h away. Time rounded as the meter does.
- **Once per window**, kept across restarts; a wobbling forecast does not alert again. Cleared with the other usage alerts.
- **Independent of the 90% alert**, which is unchanged.

## Non-goals
New settings or UI; changing how the forecast is computed.

## Limits
- No session warning in a window's first 2 h (the forecast does not predict run-outs then), unless there are fewer than 10 past windows.
- Needs usage history recording.

## Approaches
- **A. Backend, beside the 90% alert (chosen).** Works with hmux in the background and on daemon hosts.
- **B. In the UI.** Reuses `forecast()`, but only works while a window is open.

## Builder's calls
- A window already at 100% is left to the 90% alert.
- If both a 90% and a run-out alert fall due at once, both are sent.
