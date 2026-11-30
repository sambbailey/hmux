# Usage probe spike

*2026-11-30 · claude 2.1.332 · one real call, run from a neutral cwd*

## Result
The recipe in `docs/superpowers/specs/2026-11-29-hmux-live-usage-design.md` works as written.

Command: `claude -p --input-format stream-json --output-format stream-json --verbose --strict-mcp-config --settings '{"disableAllHooks":true}'`, stdin = the `initialize` then `get_usage` control requests (one JSON per line).

- Both requests got `control_response` / `subtype:"success"`, `request_id` echoed (`init1`, `u1`). stdout had exactly 2 lines. No model turn, no `user` message.
- Reply arrived well inside the 15 s timeout (reply's own `total_duration_ms` = 705). The process only exits when stdin closes, so the runner must close stdin and kill after the `u1` reply.
- Not tested (one call only): `get_usage` without `initialize`; logged-out / API-key; `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC`. The parser treats `rate_limits_available:false` and `rate_limits:null` as unavailable.

## Reply shape (fixture: `crates/hmux-core/tests/fixtures/usage_reply_full.json`)
`response` = `{ session, subscription_type, rate_limits_available, rate_limits, behaviors }`.

- `rate_limits.five_hour` / `seven_day` = `{ utilization, resets_at, limit_dollars, used_dollars, remaining_dollars, locked_reason }`.
  - `utilization` is a percent (76 = 76%), number.
  - `resets_at` is ISO8601 with microseconds and offset, e.g. `2026-11-30T13:00:00.116664+00:00`.
- **Differs from the spec:** there is no `model_scoped[]`. Per-model weekly windows are sibling keys on `rate_limits` with the same window shape (`seven_day_opus`, `seven_day_sonnet`, plus many other keys that are `null`). The parser reads `seven_day_opus` / `seven_day_sonnet` when non-null.
- **Differs from the spec:** `extra_usage` is inside `rate_limits`, not top level.
- `behaviors` is `null` with `skip_behaviors:true`.
- Unknown keys are many and obfuscated, so the parser must ignore anything it does not know.
