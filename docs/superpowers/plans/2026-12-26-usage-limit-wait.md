# Usage limit wait Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Claude chat tabs wait out a usage limit and carry on, the owner sees that they wait, and no new ticket work starts until the reset.

**Architecture:** Claude Code does the waiting inside the turn, switched on by an environment variable at adapter launch. hmux derives "limited until" from the usage it already tracks, holds the ticket and reviewer schedulers on it, and marks waiting tabs.

**Tech Stack:** Rust (`crates/hmux-core`, `crates/hmux-runtime`), Angular (`ui/`).

**Spec:** `docs/superpowers/specs/2026-12-26-usage-limit-wait-design.md`

## Global Constraints

- `CLAUDE_CODE_RETRY_WATCHDOG=1` and `CLAUDE_CODE_RETRY_WATCHDOG_USAGE_LIMIT_RECHECK_MS=600000`, Claude chat tabs only. No cap on the wait and no off switch.
- "Limited" means the session or weekly window is at 100% and its reset is in the future. An unknown or stale reading (older than 30 min) never holds anything.
- The owner starting a ticket by hand always works.
- A waiting agent's status stays Running.
- Desktop and daemon behave the same: shared runtime code only.
- UI: theme tokens only, reuse `.hmx-*` classes, and **no UI code before the owner picks a mock** (Task 4).
- Never launch or quit the owner's hmux. Tests use private sockets and temp data dirs.

## Review Focus

1. **Usage credits are on.** At 100% agents keep running on credits, so holding tickets would be wrong. Task 1 records whether `get_usage` shows this; test `credits_in_use_do_not_hold` (Task 3).
2. **Both windows are full.** Hold until the later reset. Test `both_full_uses_later_reset` (Task 3).
3. **Mac asleep over the reset.** The hold compares wall-clock time on each tick rather than using one long timer. Test `hold_ends_when_clock_passes_reset` (Task 3).
4. **A long quiet tool call at 100%.** A 20-minute build isn't a wait. Test `running_tool_is_not_waiting` (Task 5).
5. **Usage reading is old or background polling is off.** Nothing is held; a started agent just waits by itself. Test `stale_reading_does_not_hold` (Task 3).

---

### Task 1: Prove the wait works (throwaway, gate)

**Files:**
- Create: `docs/qa/2026-12-26-usage-limit-wait-test.md` (results; the only file kept)

**Interfaces:** Produces two recorded decisions: the waiting **signal** (Task 5) and how **credits in use** shows up (Task 3).

- [ ] **Step 1:** Write a throwaway script in the session's temp folder that runs the pinned adapter (0.113.0) with both variables and speaks ACP to it: `initialize`, `session/new`, `session/prompt`, `session/cancel`. Log every message with a timestamp.
- [ ] **Step 2:** Try a local stub through `ANTHROPIC_BASE_URL` that answers 429 with the recorded limit (`rateLimitType: five_hour`, `overageDisabledReason: out_of_credits`, reset 2 minutes ahead), then succeeds. Use a dummy credential, never the owner's login. If Claude Code won't treat a stubbed answer as a subscription limit, record that and list the checks that need a real limit.
- [ ] **Step 3:** Record pass, fail or not testable, with log lines, for: the prompt completes after the reset; `session/cancel` during the wait answers within 5 s; a second prompt sent during the wait is delivered; the turn survives its client disconnecting and reattaching through hmux's adapter host; which messages arrive during the wait.
- [ ] **Step 4:** From `crates/hmux-core/src/usage_probe.rs` and one logged `get_usage` reply, record which field, if any, says usage credits are in use.
- [ ] **Step 5: Gate.** Completion or cancel **fails**: stop and return to the owner with approach B. **Not testable**: tell the owner which checks wait for a real limit, and ask before going on.
- [ ] **Step 6:** Commit `docs(qa): test Claude Code's usage limit wait through the adapter`.

### Task 2: Turn on waiting

**Files:**
- Modify and test: `crates/hmux-runtime/src/acp_runtime/launch.rs` (`adapter_spec`)

- [ ] **Step 1: Failing tests.** Build the inputs as in `adapter_command_uses_bundle_and_cwd`:
  - `adapter_waits_out_usage_limits`: with `CLAUDE_CODE_RETRY_WATCHDOG=0` in `base_env`, `spec.env` holds each variable exactly once, with values `1` and `600000`.
  - `cursor_gets_no_watchdog`: no key in `cursor_spec`'s env starts with `CLAUDE_CODE_RETRY_WATCHDOG`.
- [ ] **Step 2:** `cargo test -p hmux-runtime launch` → the first test fails.
- [ ] **Step 3:** Push both variables next to `CLAUDE_CODE_EXECUTABLE`, after the scrub.
- [ ] **Step 4:** Same command → passes.
- [ ] **Step 5:** Commit `feat(acp): Claude tabs wait out a usage limit`.

### Task 3: Hold new tickets and reviewers

**Files:**
- Modify and test: `crates/hmux-core/src/usage.rs`
- Modify: `crates/hmux-runtime/src/tickets/{host.rs,engine.rs,review.rs}`, `crates/hmux-runtime/src/boot.rs`
- Test: `crates/hmux-runtime/src/tickets/tests/{fake_host.rs,engine_tests.rs}`

**Interfaces:**
- Produces: `Usage::limited_until(&self, now_ms: u64) -> Option<u64>` (Unix seconds)
- Produces: `TicketHost::limited_until(&self) -> Option<u64>`, default `None`; `AppTicketHost` answers from `core.usage()` and its own clock
- Produces: `TicketEngine::limit_tick(&self)`

- [ ] **Step 1: Failing tests in `usage.rs`:**
  - `full_window_limits_until_its_reset`: 100% → the reset time; 99.9% → `None`.
  - `both_full_uses_later_reset`.
  - `passed_or_unknown_reset_does_not_limit`.
  - `stale_reading_does_not_hold`: `observed_ms` 31 min ago → `None`; 29 min ago → `Some`.
  - `credits_in_use_do_not_hold`: only if Task 1 found a field. Add it to `Usage` as a `#[serde(default)]` bool. Without a field, note the limit in the spec instead.
- [ ] **Step 2: Failing tests in `engine_tests.rs`** (give `FakeHost` a settable `limited_until`):
  - `limit_holds_auto_start`: a ready Backlog ticket stays in Backlog after `schedule`.
  - `limit_holds_reviewers`: a ticket in Review stays `reviewing` with no reviewer tab created.
  - `manual_start_works_while_limited`: the owner's Start reaches In Progress.
  - `hold_ends_when_clock_passes_reset`: `limit_tick` while limited, clear the limit, `limit_tick` again → both the ticket and the reviewer start.
  - `limit_tick_is_quiet_when_nothing_changed`: two ticks with no limit start nothing and send no `board_changed`.
- [ ] **Step 3:** `cargo test -p hmux-core usage` and `cargo test -p hmux-runtime limit` → fail.
- [ ] **Step 4:** Implement. The checks go at the top of `schedule_inner` and `claim_reviewer_slots`, so the manual start path isn't touched. `limit_tick` remembers whether the last tick was limited; on limited → not limited it runs `schedule` and `schedule_reviewers` for each of `db.projects()`. Call it from the session watch loop in `boot.rs`, whose interval is already short. Log one line when a hold starts and one when it ends.
- [ ] **Step 5:** Same commands → pass.
- [ ] **Step 6:** Commit `feat(tickets): hold new work while the usage limit is hit`.

### Task 4: Owner picks the look (gate)

**Files:**
- Create: `docs/design/usage-limit-wait.html`

- [ ] **Step 1:** Read `docs/design/DESIGN.md`. Draw 2–3 options in Geist and theme tokens, light and dark, each showing a waiting tab, a waiting ticket card, and a Backlog ticket held by the limit. Text to start from: `Waiting for limit · 16:10`, and with a weekday for a weekly limit, `Waiting for limit · Mon 09:00`.
- [ ] **Step 2:** Look at the rendered page, then ask the owner to pick. Write no UI code before the answer.
- [ ] **Step 3:** Commit `docs(design): options for the usage limit wait`.

### Task 5: Show the wait

**Files:**
- Modify: `crates/hmux-runtime/src/dto.rs` (`AgentDto`), `crates/hmux-runtime/src/acp_runtime/` (`mod.rs`, `turn.rs`, `messages.rs`), and the ticket DTO in `tickets/commands.rs`
- Modify: `ui/src/app/status.ts`, plus the tab and ticket card components the picked mock touches
- Test: `acp_runtime/tests.rs`, `ui/src/app/status.spec.ts`, and those components' specs

**Interfaces:**
- Consumes: `Usage::limited_until` (Task 3), the signal recorded in Task 1, and the pick from Task 4
- Produces: `AgentDto.limited_until: Option<u64>` (Unix seconds, omitted when `None`), and the same field on the ticket DTO, taken from its agent

- [ ] **Step 1: Failing Rust tests:**
  - `waiting_tab_reports_reset`: the signal arrives mid-turn → `limited_until` is set and the status is Running.
  - `output_stop_and_turn_end_clear_waiting`: each of the three clears it.
  - `running_tool_is_not_waiting`: at 100% with a tool call open → `None`.
  - `waiting_ticket_is_not_nudged`: no nudge event, and the ticket stays In Progress.
- [ ] **Step 2:** `cargo test -p hmux-runtime waiting` → fails.
- [ ] **Step 3:** Implement with the signal from Task 1. If the adapter reports nothing, use the fallback: a turn is running, no tool call, permission or question is open, usage is limited, and there has been no output for 60 s. Announce a change through the existing agent-changed event.
- [ ] **Step 4:** Same command → passes.
- [ ] **Step 5: Failing UI tests:** the label shows the time for a reset today and the weekday plus time otherwise; no `limitedUntil` shows today's label; the held Backlog ticket matches the pick.
- [ ] **Step 6:** Build the picked mock as drawn. Render it and compare it with the mock before calling it done.
- [ ] **Step 7:** In parallel: `cargo test --workspace`, and in `ui/` `npm test`. Then `cargo clippy --workspace --all-targets -- -D warnings` and the UI build. All pass.
- [ ] **Step 8:** Add a short "Usage limits" section to `docs/remote-daemon.md`, and a `docs/qa/QA.md` check for the next real limit hit. Commit `feat(ui): show when an agent waits for the usage limit`.
