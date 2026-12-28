# iPhone alerts: checks by hand

Build: `feat/iphone-questions`. Plan: `docs/superpowers/plans/2026-12-28-iphone-alerts-stage2.md`.

| Check | Where | Result |
|---|---|---|
| Alerts allowed, Apple gives the phone an address | iPhone 17 Pro Max | Pass, 2026-12-28 |
| The phone registers itself with a real server | Simulator, server of its own | Pass, 2026-12-28 |
| Settings: no phone, in use, failed, Remove; dark, light, narrow window | Browser with that server | Pass, 2026-12-28 |
| Apple is reached and refuses an unknown key in its own words | Mac | Pass, 2026-12-28 |
| Send test arrives | iPhone | Pass, 2026-12-28 (owner) |
| Mac unlocked and untouched for over 2 minutes: nothing arrives, the app still lists the question | iPhone | Pass, 2026-12-28 (owner) |
| Mac locked with a question open: one alert within about 20 seconds | iPhone | Pass, 2026-12-28 (owner) |
| The same with WireGuard off | iPhone | Open |
| Phone locked: it buzzes | iPhone | Pass, 2026-12-28 (owner) |
| A tap opens the list; the badge follows | iPhone | Open |
| Answered on the Mac while held: nothing arrives | iPhone | Open |
| Question asked while the Mac is locked: alert within about 10 seconds, and the answer reaches the agent | iPhone | Open |
| Removed: no more alerts; off and on in iOS Settings adds it again | iPhone | Open |
| A Linux server alerts while the Mac sleeps | iPhone, server with this build and the key | Open |
