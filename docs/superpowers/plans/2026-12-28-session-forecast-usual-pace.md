# Session Forecast Usual Pace Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** In the first 2h of a 5-hour window, show "Usually ends around N%" from past windows instead of a current-pace forecast.

**Architecture:** `session_verdict` gains a `Usual` verdict computed from earlier windows in the same samples. The runtime reads the full retained history so there are windows to learn from. The UI renders it like "On pace".

**Tech Stack:** Rust (`hmux-runtime`), Angular.

**Spec:** `docs/superpowers/specs/2026-12-28-session-forecast-usual-pace-design.md`

## Global Constraints

- Before 2h: grey "Usually ends around N%", faded bar at N, no red, nothing in the title bar.
- From 2h, weekly forecast, and "Limit reached": unchanged.
- Fewer than 10 past windows: today's behaviour, including the 30-minute "Runs out" rule.
- N = current pct + median of past (end pct − pct at the same minute), capped at 100.
- No new stored data or setting; theme tokens only (`docs/design/DESIGN.md`).
- `master` holds other uncommitted session-forecast work: do not commit unless the owner asks.

## Review Focus

- Past window hmux did not see finish (no reading in its last hour): ignored.
- Idle past window (all 0%): ignored, or it drags the median to 0.
- The current window never counts as its own history.
- Reset times a few seconds apart are one window (`SAME_WINDOW_SECS`).
- A stale current reading shows no forecast, even with plenty of history.

---

### Task 1: `Usual` verdict in the runtime

**Files:**
- Modify: `crates/hmux-runtime/src/usage_history/analysis.rs` (`VerdictDto`, `session_verdict`, tests)
- Modify: `crates/hmux-runtime/src/app_state.rs:305` (`usage_history_view`)

**Interfaces:**
- Produces: `VerdictDto::Usual { projected_pct: f64, resets_at_ms: u64 }`, serialized `{ kind: "usual", projectedPct, resetsAtMs }`.
- Constants: `SESSION_USUAL_MS = 2 h`, `SESSION_MIN_WINDOWS = 10`.

- [ ] **Step 1: Write the failing tests** (in `mod tests`)

```rust
/// `n` finished windows before MID: 10% at minute 60, `end` % at minute 290.
fn past(n: u64, end: f64) -> Vec<Sample> {
    (1..=n)
        .rev()
        .flat_map(|i| {
            let open = MID - i * 6 * H;
            [(60, 10.0), (290, end)].map(|(m, p)| Sample {
                five_hour_pct: Some(p),
                five_hour_resets_at: Some((open + 5 * H) / 1000),
                ..s(open + m * MIN_MS, 1.0, Some(RESET))
            })
        })
        .collect()
}

/// The current window at `pct`, seen `now` minutes in, after `history`.
fn after(mut history: Vec<Sample>, now: u64, pct: f64) -> VerdictDto {
    history.push(Sample {
        five_hour_pct: Some(pct),
        five_hour_resets_at: Some((MID + 5 * H) / 1000),
        ..s(MID + now * MIN_MS, 1.0, Some(RESET))
    });
    build(&history, Some(MID), &bounds(), MID + now * MIN_MS).session_verdict
}

fn usual(projected_pct: f64) -> VerdictDto {
    VerdictDto::Usual {
        projected_pct,
        resets_at_ms: MID + 5 * H,
    }
}

#[test]
fn session_first_two_hours_add_the_usual_rest() {
    // Past windows added 30% after minute 60.
    assert_eq!(after(past(10, 40.0), 60, 25.0), usual(55.0));
    assert_eq!(after(past(10, 40.0), 60, 90.0), usual(100.0));
}

#[test]
fn session_from_two_hours_uses_the_current_pace() {
    assert!(matches!(
        after(past(10, 40.0), 120, 80.0),
        VerdictDto::HitsLimit { .. }
    ));
}

#[test]
fn session_needs_ten_past_windows() {
    assert!(matches!(
        after(past(9, 40.0), 60, 50.0),
        VerdictDto::HitsLimit { .. }
    ));
}

#[test]
fn session_history_skips_idle_and_unfinished_windows() {
    // Nine good windows plus one idle one, then plus one last seen at minute 60.
    let mut idle = past(10, 40.0);
    idle[0].five_hour_pct = Some(0.0);
    idle[1].five_hour_pct = Some(0.0);
    assert!(!matches!(after(idle, 60, 25.0), VerdictDto::Usual { .. }));
    let mut unfinished = past(10, 40.0);
    unfinished.remove(1);
    assert!(!matches!(after(unfinished, 60, 25.0), VerdictDto::Usual { .. }));
}
```

Also add to the last test: a `past(10, 40.0)` with `five_hour_resets_at` of sample 1 shifted by `+5` s still gives `usual(55.0)`.

- [ ] **Step 2: Run, expect compile failure** (`no variant named Usual`)

Run: `cargo test -p hmux-runtime --lib usage_history::analysis`

- [ ] **Step 3: Implement.** A helper `usual_rest(samples: &[Sample], reset: u64, elapsed_ms: u64) -> Option<f64>`: group samples by `five_hour_resets_at` within `SAME_WINDOW_SECS`; keep windows with reset `< reset - SAME_WINDOW_SECS`, max pct `> 0`, and a reading in the last hour; for each, `max − pct_at(points from (start, 0), start + elapsed_ms)`; `None` under `SESSION_MIN_WINDOWS`, else the median. Call it in `session_verdict` after the `Reached` and freshness checks and before the 15-minute span check, only when `now - start < SESSION_USUAL_MS`. Round to one decimal as `OnPace` does.

- [ ] **Step 4: Read full history.** In `usage_history_view`, read from `now_ms - RETENTION_MS` (make the constant visible to `app_state.rs`) instead of 15 days.

- [ ] **Step 5: Run, expect all pass**, then `cargo fmt --check -p hmux-runtime`.

### Task 2: Show it in the meter

**Files:**
- Modify: `ui/src/app/api.service.ts:694` (`UsageVerdictDto`), `ui/src/app/usage.ts` (`forecast`), `ui/src/app/mock-api.ts:466` (`mockSessionVerdict`)
- Test: `ui/src/app/usage-meter.component.spec.ts`

**Interfaces:**
- Consumes: `{ kind: 'usual'; projectedPct: number; resetsAtMs: number }`
- Produces: `forecast()` returns `{ pct, text: 'Usually ends around N%', out: null, crit: false }`

- [ ] **Step 1: Mock first.** Canvas of the popover's early state (options for the wording and faded bar); the owner picks. If the pick differs from the copy above, update spec and plan.
- [ ] **Step 2: Failing test** in `UsageMeterComponent forecast`:

```ts
it('early in a window it shows the usual end, never red', async () => {
  const t = await setup(sample(), verdicts({ kind: 'usual', projectedPct: 55.4, resetsAtMs: SESSION_END }));
  // open the popover as the neighbouring tests do
  expect(row(t, 'session').querySelector('.forecast')!.textContent).toBe('Usually ends around 55%');
  expect(row(t, 'session').querySelector('.forecast.crit')).toBeNull();
});
```

- [ ] **Step 3: Run `cd ui && npm test`, expect this test to fail.**
- [ ] **Step 4: Implement** the type member, the `forecast()` branch, and a `usual` result from the mock for one `?usage=` kind that is not `fast` or `hot`.
- [ ] **Step 5: Run `npm test`, expect pass; open the mock UI and look at the popover.**
