# hmux — Live plan usage via Claude Code `get_usage` — Design

*Date: 2026-11-29 · Status: owner chose "ask Claude Code itself" · Queued*

## Intent
The usage rings only change when some Claude session gets an API response (statusLine `rate_limits`). The owner wants fresh numbers even when idle — without hmux ever handling Anthropic tokens.

## Decision
Poll Claude Code's own (experimental) `get_usage` control request — the data behind `/usage`, exposed in the Agent SDK as `usage_EXPERIMENTAL_MAY_CHANGE_DO_NOT_RELY_ON_THIS_API_YET({skipBehaviors:true})`. Claude Code resolves and refreshes its own login and calls `/api/oauth/usage` itself; no model turn is sent (no quota cost). hmux never reads the Keychain or tokens.

Rejected: reading `Claude Code-credentials` from Keychain + calling `/api/oauth/usage` directly (token handling, ToS, heavy 429s); claude.ai cookies; scraping `/usage` in a pty; JSONL token estimates.

## Sources, in priority order
1. **statusLine push** (existing, primary): free, instant on every response.
2. **Local reset clock** (existing): window past `resets_at` → 0% / "reset".
3. **`get_usage` poll** (new): on its own schedule, whatever the pushes say.
4. **Claude Desktop file** (optional, zero-cost): `~/Library/Application Support/Claude/plan-usage-history.json` (`samples[].u.{fh,sd,so,sn}`, `t` ms; v1/v2 shapes) when < 30 min old and same `org`; percentages only, keep last known reset times.

## Poll recipe (Rust, no Node)
- Spawn `claude -p --input-format stream-json --output-format stream-json --verbose --strict-mcp-config --settings '{"disableAllHooks":true}'` in a neutral cwd (app data dir), user's login PATH env, `HMUX_*` stripped so our hooks never fire.
- stdin (one JSON per line):
  `{"type":"control_request","request_id":"init1","request":{"subtype":"initialize"}}`
  `{"type":"control_request","request_id":"u1","request":{"subtype":"get_usage","skip_behaviors":true}}`
- Read stdout until `{"type":"control_response","response":{"subtype":"success","request_id":"u1","response":{…}}}`; 15 s timeout; then close stdin and kill. Never send a user message.
- Parse untyped JSON: `rate_limits_available`, `subscription_type`, `rate_limits.five_hour|seven_day.{utilization, resets_at (ISO8601)}`, optional `model_scoped[]`, `extra_usage`. Convert to hmux `Usage` (pct, epoch secs). Keep method name + parsing in ONE module (`usage_probe.rs`) — it's experimental and may change.

## Poll policy (revised: owner wants it near-instant)
- No inference tokens/quota are used (no model turn) — only the rate-limited usage endpoint, shared per account with Claude Code's own `/usage`.
- **Foreground: every 60 s** while hmux is the active app or the usage card is open. **Background: every 5 min.** Setting: "Check usage every 1 / 2 / 5 min" (default 1).
- Pushes do **not** suppress polls (amended 2026-11-30: a push is stamped on arrival but can carry a stale cached snapshot, and active sessions push every few seconds, which left the meter stuck): only the last poll gates the next. Also poll right after a window resets and on ↻ Refresh (min 30 s between manual refreshes).
- One poll in flight. On 429 / errors / `rate_limits: null` / missing method: exponential backoff 2 min → 2 h cap, honour `retry-after`; UI shows "next check in 4m".
- Results go through `apply_usage` (newer-wins, window carry-over) and `usage-changed`.

## UI
- Usage card footer: "Updated 3m ago · via statusline | Claude Code | desktop app"; a small ↻ Refresh in the card (respects the 5-min floor, shows "next check in 2m").
- Optional later: per-model weekly rows from `model_scoped` (e.g. Opus weekly).
- Settings → Claude Code: toggle "Check usage in the background" (default on, prod + dev).

## Spike first (hmux Dev)
Verify the exact control-request framing against the installed `claude` (the recipe is from the SDK's `sdk.d.ts`, not yet run): initialize handshake, `get_usage` reply shape, timing, behaviour when logged out / API-key users (`rate_limits_available:false`), `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC` (returns null). Record in `docs/usage-probe-spike.md`. One real call only.

## Tests
Probe parser (fixtures: full, null windows, model_scoped, unavailable, garbage), policy (staleness, floor, backoff, skip-on-recent-push), process runner with a fake `claude` script on PATH (handshake, timeout/kill, no user message ever sent), UI freshness text + refresh button.

## Risks
Experimental API may change → isolated module, graceful fallback to statusline-only. Shared per-account 429 bucket → conservative policy. Spawn cost ~1–2 s per poll → background thread, rare.
