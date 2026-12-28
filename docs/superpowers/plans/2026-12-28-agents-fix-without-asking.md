# Agents Fix Without Asking Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Agents fix routine problems themselves and stop only for decisions above a level the owner sets.

**Architecture:** `ticket_ask` and `ticket_plan_change` carry a `level`. The engine compares it with the board setting `agents_decide_up_to`, read live: at or below, it logs the decision and returns; above, today's blocking path runs. The reviewer prompt lists those decisions from ticket events.

**Tech Stack:** Rust (`crates/hmux-runtime`, `crates/hmux-hook`), Angular (`ui/`).

**Spec:** `docs/superpowers/specs/2026-12-28-agents-fix-without-asking-design.md`

## Global Constraints

- `agents_decide_up_to`: `u32`, default 6, valid 0 to 9. UI label "Agents decide up to".
- `level` outside 1 to 10 is an error. No `level` means ask the owner. The tool schemas list it as required.
- Events: `decided` `{question, detail, decision, level}`; `plan_change_applied` `{n, reason, level, before, after}`. The blocking path is unchanged.
- No database migration.
- `execute_plan.md` and `review_plan.md` must not contain "superpowers", "subagent", "human partner" or "worktree".
- Never launch the app or run `e2e-phase1.sh`.

## Review Focus

1. **Agent already waiting on the owner:** it cannot decide anything until answered (Task 1).
2. **Setting raised while a ticket runs:** the next question uses the new value (Task 1).
3. **Change to a finished step:** goes back to `Changed`, and can be marked done again (Task 1).
4. **Step changed, then marked done:** the reviewer still sees the change and original text (Task 2).
5. **Ticket with no plan:** its decisions still reach the reviewer (Task 2).

---

### Task 1: Levels and the board setting

**Files:** `tickets/config.rs`, `tickets/tools.rs` (`tool_ask`, `tool_plan_change`), `tickets/tests/tools_tests.rs`, `crates/hmux-hook/src/mcp.rs`

**Produces:** the setting, the `level` and `decision` arguments, and both events.

- [ ] Failing tests: a plan change at the limit applies without waiting; one above it asks; level 10 asks at limit 9; no level asks; a done step reopens; nothing changed is refused; refused while blocked; `ticket_ask` at the limit returns the agent's decision and logs `decided`; `ticket_ask` without `decision` is refused; a raised setting applies to a running ticket; level 0 and 11 are errors; the setting defaults to 6 and rejects 10; both schemas require `level`.
- [ ] Implement, run `cargo test -p hmux-runtime tickets::` and `cargo test -p hmux-hook`, commit.

### Task 2: The reviewer sees decisions

**Files:** `tickets/prompt.rs`, `tickets/review.rs`, `tickets/prompts/review_plan.md`

**Produces:** `pub fn review_decisions_block(events: &[EventRow], run_id: i64, approved_ms: Option<u64>) -> Option<String>`, added to every reviewer prompt. `decided` events come from the current run; plan changes from the latest approval on.

- [ ] Failing tests: lists a decision with its level; lists a changed step with its original text; skips other runs and earlier approvals; `None` when there is nothing; the started reviewer's prompt contains a decision.
- [ ] Implement, run the tests, commit.

### Task 3: Prompts, settings row and timeline

**Files:** `tickets/prompts/execute_plan.md`, `ui/src/app/board/board-settings.component.ts`, `ui/src/app/board/ticket-drawer.component.ts`, their specs, `docs/qa/QA.md`, `README.md`

- [ ] Failing tests: the execute prompt says `Fix it and carry on` and drops `Follow it exactly`; the settings row shows and saves; the timeline shows "Agent decided (level n)" and "Plan updated (level n)".
- [ ] Implement, run `cargo fmt --all --check`, `cargo test --workspace` and `npm test` in `ui`, commit.
