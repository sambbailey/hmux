# Does Claude Code wait out a usage limit through our chat adapter?

*2026-12-26 · Plan: `docs/superpowers/plans/2026-12-26-usage-limit-wait.md`, task 1*

Yes. Tested with a throwaway ACP client, the pinned adapter (0.113.0), Claude Code 2.1.358, and a local stub API that answered 429 with the headers of a session limit that is also out of usage credits, then normally after the reset. Dummy subscription token, no real usage.

| Check | Result |
|---|---|
| Without `CLAUDE_CODE_RETRY_WATCHDOG` | The prompt fails at once: `-32603`, `data.errorKind: "rate_limit"`, `You've hit your 5-hour limit`. The same as the hits recorded on 2026-12-21. |
| With it: the turn finishes after the reset | Pass. 429 at 0.5 s, next request at 44.3 s (the reset), then `end_turn`. |
| Stop during the wait | Pass. `session/cancel` answered `cancelled` within 0.1 s. |
| A second prompt during the wait | Pass. It ran right after the first one finished. |
| Messages at a session's first request | **None.** The adapter reports the limit only after it lifts. |
| Messages at any later request | **The refusal, at once:** a `usage_update` with `_meta["_claude/rateLimit"]` = `status: "rejected"`, `resetsAt`, `rateLimitType`. Seen mid-turn, on a second turn, and for the Opus weekly limit. |
| A subagent hits the limit | Same refusal, in the foreground and in the background. It finished after the reset. A foreground one also reports progress every 30 s on its open `Agent` call. |
| hmux restarting mid-wait | Not tested here. hmux reattaches to an adapter mid-turn the same way as for any long turn. |

## What this decides

- **Waiting signal (task 5):** the adapter's refusal. The fallback in the plan (silence while the limit is known to be hit) covers a session's first request.
- **Usage credits in use (task 3):** a `usage_update` carries `_meta["_claude/rateLimit"].isUsingOverage`. True means agents run on credits, so a full window must not hold tickets.
- **All waiting agents wake within 0.1 s of each other** at the reset.

## Still needs a real limit

The stub copies the header names and the recorded limit data. A real session or weekly limit has not been seen waiting yet.
