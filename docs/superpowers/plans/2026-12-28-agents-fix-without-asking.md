# Agents Fix Without Asking Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Agents on an approved ticket fix routine problems themselves and stop only for a decision that is the owner's.

**Architecture:** `ticket_plan_change` applies the change and returns, unless `needs_owner` is true, which keeps today's blocking path. The reviewer prompt lists the changes made without the owner, read from ticket events. The prompts say which case is which.

**Tech Stack:** Rust (`crates/hmux-runtime`, `crates/hmux-hook`), Angular (`ui/`).

**Spec:** `docs/superpowers/specs/2026-12-28-agents-fix-without-asking-design.md`

## Global Constraints

- `needs_owner` is an optional boolean. Missing means false.
- New event kind: `plan_change_applied`, payload `{n, reason, before, after}`. The blocking path keeps `plan_change` and `plan_change_approved`.
- No database migration.
- `execute_plan.md` and `review_plan.md` must not contain "superpowers", "subagent", "human partner" or "worktree" (existing test).
- Never launch the app or run `e2e-phase1.sh`.

## Review Focus

1. **Agent already waiting on the owner:** a change without the flag is refused and the plan stays as it was (Task 1).
2. **Change to a finished step:** it goes back to `Changed` and can be marked done again (Task 1).
3. **Reason given but no field changed:** refused with advice, not logged as a change (Task 1).
4. **Step changed, then marked done:** the note is overwritten, but the reviewer still sees the change and the original text (Task 2).
5. **Plan approved again after a send-back:** changes from before the latest approval are not shown to the reviewer (Task 2).

---

### Task 1: Plan changes apply without waiting

**Files:**
- Modify: `crates/hmux-runtime/src/tickets/tools.rs` (`tool_plan_change`)
- Modify: `crates/hmux-hook/src/mcp.rs` (`planned_tools`)
- Test: `crates/hmux-runtime/src/tickets/tests/tools_tests.rs`, `mcp.rs` tests

**Interfaces:**
- Produces: the `needs_owner` argument and the `plan_change_applied` event.

- [ ] **Step 1: Keep the blocking tests on the blocking path.** Make `spawn_change` insert `"needs_owner": true` into its args.
- [ ] **Step 2: Write failing tests**, calling `ticket_plan_change` directly on an `approved(&e)` ticket:
  - `plan_change_applies_without_waiting`: `{"n":2,"reason":"no such API","title":"Second v2"}` returns `Step 2 updated to "Second v2". Carry on.`; state is `InProgress`; `plan[1]` has the new title and status `Changed`; `plan_change` is `None`; kinds contain `plan_change_applied` and not `ask`; the payload has the reason and both titles.
  - `plan_change_reopens_a_done_step`: mark step 1 done, change its check, assert `Changed`; mark it done again, assert `Done`.
  - `plan_change_with_nothing_changed_is_refused`: `{"n":2,"reason":"r"}` gives the error `Nothing in step 2 changes. Fix the problem, note it in ticket_step_done or your review summary, and carry on.`; no `plan_change_applied` event.
  - `plan_change_refused_while_blocked`: set the ticket to `Blocked` with no open waiter (as after an ask times out), then a change without the flag gives the error `You are waiting on the owner. End your turn; the answer arrives as a message.`; the plan is unchanged.
- [ ] **Step 3: In `mcp.rs` tests, assert** the `ticket_plan_change` schema has a boolean `needs_owner` that is not in `required`.
- [ ] **Step 4: Run and see them fail.** `cargo test -p hmux-runtime plan_change` and `cargo test -p hmux-hook`
- [ ] **Step 5: Implement in `tool_plan_change`.** Keep the shared checks (reason, open question, step number, `ground_steps`). Without the flag, compare the step before its note is set, then check the state, save the plan and log the event inside one `with_db` call. Call `board_changed` afterwards. With the flag, leave the current code path as it is.
- [ ] **Step 6: Update the tool text in `mcp.rs`.**
  - Tool: "Update step n when it cannot work as written. The change is recorded and you carry on at once. Do not call it for bugs, review findings or extra files: fix those and note them. Only the fields you pass change. Paths must exist in your worktree, or be listed in new_files."
  - `needs_owner`: "True only if the change alters what the owner approved (behaviour, acceptance criteria or mock), risks losing data, or needs something only the owner can give. Waits for the owner. If no answer comes in time, end your turn; the answer arrives later as a message."
- [ ] **Step 7: Run both commands again.** All pass.
- [ ] **Step 8: Commit.** `feat(tickets): plan changes apply without waiting for the owner`

### Task 2: The reviewer sees changes made without the owner

**Files:**
- Modify: `crates/hmux-runtime/src/tickets/prompt.rs` (`steps_text`, `review_plan_block`)
- Modify: `crates/hmux-runtime/src/tickets/review.rs:127`
- Modify: `crates/hmux-runtime/src/tickets/prompts/review_plan.md`
- Test: `prompt.rs` tests

**Interfaces:**
- Consumes: `plan_change_applied` events from Task 1.
- Produces: `pub fn review_plan_block(steps: &[PlanStep], approved_ms: i64, events: &[EventRow]) -> String` (match the integer type of `plan_approved_ms`).

- [ ] **Step 1: Write failing tests**
  - `review_block_lists_changes_made_alone`: a `Done` step with an unrelated note, plus one event, gives output containing `Changed by the agent without asking the owner:`, `Step 2: no such API`, and the original title, files, change and check after `Was:`.
  - `review_block_skips_changes_before_the_approval`: an event with `ms` below `approved_ms` is left out, and so is the heading.
  - `review_prompt_accepts_noted_fixes`: `REVIEW_PLAN_PROMPT` contains `Accept` and `changes what the owner approved`.
  - Pass `0, &[]` in the existing `reviewer_prompt_has_plan_steps`.
- [ ] **Step 2: Run and see them fail.** `cargo test -p hmux-runtime review_`
- [ ] **Step 3: Implement.** List changes in event order after the steps. In `steps_text`, `Changed` now reads `Changed, not marked done since`. `review.rs` passes `db.events(project, id)`.
- [ ] **Step 4: Replace `review_plan.md` with:**

```text
This ticket has an approved plan. Check the diff against it, step by step, and send back any step not done.

The agent may fix problems without asking. Accept fixes the plan does not list, including extra files, when they are needed for the approved result and are noted in a step note, the summary, or the list of changes below. Send back work that changes what the owner approved (behaviour, acceptance criteria or mock) without the owner's agreement, and changes unrelated to the ticket. If a needed fix is sound but not noted, mention it in your review; that alone is not a reason to send back.

Separate work the ticket does not need goes to `review_raise_ticket`. A check written as "not run" because it needs the running app is not grounds to send back.
```

- [ ] **Step 5: Run `cargo test -p hmux-runtime`.** All pass.
- [ ] **Step 6: Commit.** `feat(tickets): reviewers see plan changes made without the owner`

### Task 3: Tell agents to fix and carry on

**Files:**
- Modify: `crates/hmux-runtime/src/tickets/prompts/execute_plan.md`
- Modify: `ui/src/app/board/ticket-drawer.component.ts` (event labels, near line 45)
- Modify: `docs/qa/QA.md` (row 19.4)
- Test: `prompt.rs` tests, `ticket-drawer.component.spec.ts`

**Interfaces:**
- Consumes: `needs_owner` and `plan_change_applied` from Task 1.

- [ ] **Step 1: Write failing tests**
  - `execute_prompt_fixes_without_asking`: the prompt contains `Fix it and carry on` and `needs_owner`, and does not contain `Follow it exactly`, `no neighbouring fixes` or `The owner answers`.
  - UI: a `plan_change_applied` event with reason `no such API` shows the label `Plan updated` and that reason.
- [ ] **Step 2: Run and see them fail.** `cargo test -p hmux-runtime execute_prompt`; in `ui`, the drawer spec.
- [ ] **Step 3: Edit `execute_plan.md`.** Replace the opening line and the first, third and fourth bullets with the text below. Keep the other bullets.

```text
The owner approved the plan below. Deliver the result it describes and prove each step. The owner may be away: stop only for a decision that is theirs.

- Do the steps in order, one at a time. Follow the project's test-first habit where a step says to write a test. Leave out refactors and improvements the ticket does not need.
- Problems in this ticket's own work are yours to solve: a bug, a review finding, a failing check, a wrong name, a file the step does not list. Fix it and carry on, even if the step is already done. Add a test where it makes sense, and say what you fixed in the step note, or in your review summary if the step is already done. This is not a plan change.
- If a step cannot work as written but the approved result stays the same, call `ticket_plan_change` with the step `n`, your `reason` and the fields that change. It returns at once; carry on. Do the same for an earlier step that turns out to be wrong. Do not skip or reorder steps.
- Set `needs_owner` to true only if the change would alter what the owner approved (behaviour, acceptance criteria or mock), risk losing data, or need something only the owner can give. Then wait for the answer. If you are unsure how to build something, choose the simplest way that meets the acceptance criteria and note it.
```

- [ ] **Step 4: Add the `plan_change_applied` label** beside the `ask` and `answer` cases. It is one more text line in the existing timeline, with no new styles.
- [ ] **Step 5: Update QA 19.4** to cover both paths: a routine change carries on and shows "Plan updated"; a `needs_owner` change shows the card.
- [ ] **Step 6: Run everything.** `cargo fmt --all --check`, `cargo test --workspace`, and `npm test` in `ui`. All pass.
- [ ] **Step 7: Commit.** `feat(tickets): agents fix problems and carry on`
