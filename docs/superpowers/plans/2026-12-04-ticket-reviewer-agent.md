# Ticket Reviewer Agent Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A configurable reviewer model reviews tickets that reach Review: pass (optionally auto-merge), send back to the agent with notes, or raise follow-up tickets.

**Architecture:** The ticket stays in `Review` with new sub_status `reviewing` while a read-only reviewer Claude (ACP) tab runs in its worktree. The pure state machine (`tickets/machine.rs`) gets three new inputs and one new effect; the engine runs the reviewer tab and exposes three `review_*` MCP tools (same path as `ticket_*`). Reuses `SendBack`, `Approve`/`Merge` and board create.

**Tech Stack:** Rust (`src-tauri/src/tickets/`, `acp_runtime`), rusqlite migrations, Angular board settings (`ui/src/app/board/`).

**Spec:** `docs/superpowers/specs/2026-12-04-ticket-reviewer-agent-design.md`

## Global Constraints

- Reviewer off by default (`reviewer_enabled=false`); auto-merge off by default (`reviewer_auto_merge=false`).
- `reviewer_max_rounds` default 3; `reviewer_max_raised` default 3; `reviewer_max_concurrent` default 1 (separate from `max_concurrent`).
- Reviewer is read-only: it never edits the worktree or calls `ticket_*` tools.
- Raised tickets are created parked (`proposed`), never auto-started, tagged "from review of T-n".
- Board state must follow real state: a ticket is never `Review`+`reviewing` without a live reviewer tab (reconcile on restart).
- Tool arguments are ticket text and are never logged; log ids only (as `tools.rs` does).
- Every machine transition has a test in `machine.rs`; engine flows get a test in `tests/engine_tests.rs` using `tests/fake_host.rs`.

## Review Focus

- Reviewer tab dies or never gives a verdict -> `ReviewerFailed`: stop, notify, ticket stays in Review, no retry.
- Owner approves, resets, deletes or drags the ticket while it is `reviewing` -> refused or cleanly cancels the reviewer (no orphan tab).
- Base branch moves during review -> `BaseMoved` still flags behind-base; verdict still applies.
- Two verdicts from one reviewer (pass then send_back) -> second is ignored.
- App restart mid-review -> reconcile resumes or fails the review, never leaves `reviewing` stuck.
- `review_raise_ticket` duplicate of an open ticket title, or over the cap -> skipped with a clear tool result, not an error loop.
- Reviewer calls `ticket_submit`/`ticket_*` or `review_*` from a non-reviewer tab -> refused.
- Reviewer's permission prompts (it runs commands) -> surface like ticket agents', not hang silently.

---

### Task 1: Config keys and reviewer prompt

**Files:**
- Modify: `src-tauri/src/tickets/config.rs` (struct `BoardConfig`, `Default`)
- Modify: `src-tauri/src/tickets/prompt.rs` (add `DEFAULT_REVIEWER`)
- Modify: `src-tauri/src/tickets/effects.rs` (template lookup near line 54: add `"reviewer_prompt"`)
- Modify: `ui/src/app/board/board-settings.component.ts` (section "Reviewer", after the Advisor fields) and its spec
- Test: `src-tauri/src/tickets/config.rs` tests module

**Interfaces:**
- Produces: `BoardConfig { reviewer_enabled: bool, reviewer_model: Option<String>, reviewer_effort: Option<String>, reviewer_auto_merge: bool, reviewer_max_rounds: u32, reviewer_max_raised: u32, reviewer_max_concurrent: u32, reviewer_prompt: String }` with the defaults in Global Constraints; `reviewer_prompt` defaults to `prompt::DEFAULT_REVIEWER`.

- [ ] **Step 1: Write failing tests** in `config.rs`: `reviewer_defaults_are_off_and_bounded` (asserts each default above) and `old_config_json_without_reviewer_keys_loads_defaults` (deserialize a JSON lacking them; `#[serde(default)]` covers it).
- [ ] **Step 2: Run** `cargo test -p hmux config::tests::reviewer` (adjust package name from `Cargo.toml`); expect FAIL, fields missing.
- [ ] **Step 3: Add the fields and defaults.** `DEFAULT_REVIEWER` states: you are a read-only reviewer; read the ticket, the agent's summary and the diff vs base; run the check command if useful; finish by calling exactly one of `review_pass`, `review_send_back`; raise out-of-scope problems with `review_raise_ticket`; never edit files. Placeholders follow the existing `prompt.rs` template syntax.
- [ ] **Step 4: Settings UI.** Add a "Reviewer" group using the same `kind: 'select' | 'bool' | 'number' | 'textarea'` entries as the advisor group; `reviewer_model` uses `MODEL_OPTIONS`; notes say "Use a model at least as strong as the ticket model" and "Auto-merge: merge to base when the reviewer passes. Off: you still approve." Update the spec's config fixture at `board-settings.component.spec.ts:15` and add a test that the group renders.
- [ ] **Step 5: Run** cargo config tests and `npm test -- board-settings` (see `ui/package.json`); expect PASS.
- [ ] **Step 6: Commit** `feat(tickets): reviewer config keys and prompt`.

### Task 2: DB columns for review state

**Files:**
- Modify: `src-tauri/src/tickets/db.rs` (append to `MIGRATIONS`, `Run` mapping, new methods)
- Modify: `src-tauri/src/tickets/mod.rs` (`Run` struct, line ~137)
- Test: `src-tauri/src/tickets/db.rs` tests

**Interfaces:**
- Produces: `Run { review_rounds: u32, review_agent_id: Option<String>, ..}`; `Db::set_review_agent(project: &str, id: u32, agent: Option<&str>) -> Result<()>`; `RunDelta.review_rounds: Option<u32>` is added in Task 3.

- [ ] **Step 1: Failing test** `migration_adds_review_columns` (fresh and upgraded DB both have `review_rounds` default 0, `review_agent_id` NULL) and `set_review_agent_round_trips`.
- [ ] **Step 2: Run** `cargo test db::tests::review`; expect FAIL.
- [ ] **Step 3: Migration** `ALTER TABLE ticket_runs ADD COLUMN review_rounds INTEGER NOT NULL DEFAULT 0; ALTER TABLE ticket_runs ADD COLUMN review_agent_id TEXT;` as the next entry in `MIGRATIONS`; update the run row mapper and `transition_with_run` to persist both.
- [ ] **Step 4: Run** tests; expect PASS (including all existing db tests).
- [ ] **Step 5: Commit** `feat(tickets): review_rounds and review_agent_id on runs`.

### Task 3: State machine

**Files:**
- Modify: `src-tauri/src/tickets/machine.rs`
- Test: `src-tauri/src/tickets/machine.rs` tests module

**Interfaces:**
- Produces: `pub const SUB_REVIEWING: &str = "reviewing"`; `Input::{ReviewPass{summary:String}, ReviewSendBack{notes:String}, ReviewerFailed{error:String}}` (names in `Input::name`: `review_pass`, `review_send_back`, `reviewer_failed`); `Effect::StartReviewer`, `Effect::StopReviewer`; `RunDelta.review_rounds: Option<u32>`; `busy()` also true for `SUB_REVIEWING`.
- Consumes: Task 1 config, Task 2 `Run.review_rounds`.

- [ ] **Step 1: Failing tests** (names and assertions):
  - `checks_passed_with_reviewer_enters_reviewing`: reviewer on -> `to=Review`, `sub_status=Some("reviewing")`, effects contain `StartReviewer`, no `Notify(Review)` yet.
  - `checks_passed_with_reviewer_off_is_unchanged` and `checks_skipped_with_reviewer_goes_to_reviewing`.
  - `review_pass_auto_merge_approves`: `auto_merge` on -> sub_status `merging`, effects `[StopReviewer, Merge]`, event `review_pass`.
  - `review_pass_without_auto_merge_waits_for_owner`: stays Review, sub_status None, effects `[StopReviewer, Notify(Review)]`, event carries summary.
  - `review_send_back_resumes_agent_and_counts_round`: `to=InProgress`, effects include `StopReviewer` and `Prompt("send_back_prompt", Some(notes))`, `run_delta.review_rounds == Some(rounds+1)`.
  - `review_send_back_at_cap_stays_in_review`: rounds already `reviewer_max_rounds` -> stays Review, sub_status None, event `review_gave_up`, notify.
  - `reviewer_failed_stops_and_notifies`: sub_status None, event `reviewer_failed`, no retry effect.
  - `verdict_ignored_when_not_reviewing` (returns `Ok` no-op, not an error), `approve_and_reset_refused_while_reviewing` (via `busy`).
- [ ] **Step 2: Run** `cargo test machine::tests::review`; expect FAIL.
- [ ] **Step 3: Implement** in `apply`: a helper `enter_review(s, cfg)` used by `ChecksPassed` and the checks-skipped path that does `go(Review)`, and when `cfg.reviewer_enabled` sets `sub_status=SUB_REVIEWING` and pushes `StartReviewer` (the `step()` wrapper's `Notify` is suppressed for that case: notify on final verdict instead). Verdict arms require `in_review && sub_status==reviewing`.
- [ ] **Step 4: Run** the full `machine` tests; expect PASS (existing transitions unchanged).
- [ ] **Step 5: Commit** `feat(tickets): reviewing sub-state and verdict inputs`.

### Task 4: Engine runs the reviewer tab

**Files:**
- Modify: `src-tauri/src/tickets/effects.rs` (`Effect::StartReviewer`, `StopReviewer`; new `start_reviewer`/`stop_reviewer`)
- Modify: `src-tauri/src/tickets/host.rs` (trait `TicketHost::create_reviewer_tab(project, name, cwd, cfg) -> Result<String>`; `AppTicketHost` impl)
- Modify: `src-tauri/src/tickets/engine.rs` (concurrency gate, restart reconcile hook), `src-tauri/src/tickets/reconcile.rs`
- Modify: `src-tauri/src/tickets/tests/fake_host.rs`
- Test: `src-tauri/src/tickets/tests/engine_tests.rs`

**Interfaces:**
- Consumes: Task 3 effects; Task 2 `Db::set_review_agent`.
- Produces: `TicketEngine::on_reviewer_exit(agent_id: &str)` -> feeds `ReviewerFailed` when the tab ends with `reviewing` still set.

- [ ] **Step 1: Failing engine tests** with fake host: `reviewer_tab_starts_in_worktree_after_checks_pass` (tab created with the run's worktree, model/effort from `reviewer_*`, prompt rendered from `reviewer_prompt`, `review_agent_id` stored); `reviewer_respects_max_concurrent` (second ticket waits, starts when first verdict lands); `verdict_archives_reviewer_tab`; `reviewer_tab_exit_without_verdict_fails_review`; `restart_with_reviewing_and_dead_tab_fails_review` and `..._live_tab_keeps_waiting`.
- [ ] **Step 2: Run** `cargo test tickets::tests::engine_tests::reviewer`; expect FAIL.
- [ ] **Step 3: Implement.** `StartReviewer` spawns a worker (like `Merge`) that waits for a reviewer slot, creates the tab via `create_reviewer_tab`, stores the agent id, sends the rendered prompt (ticket title/description/acceptance, agent summary, base ref, check command). `StopReviewer` stops and archives that tab and clears `review_agent_id`. Reconcile treats `reviewing` with no live reviewer tab as `ReviewerFailed`.
- [ ] **Step 4: Run** engine tests; expect PASS.
- [ ] **Step 5: Commit** `feat(tickets): engine starts and stops the reviewer tab`.

### Task 5: Review tools over MCP

**Files:**
- Modify: `src-tauri/src/tickets/tools.rs` (add `review_*` handlers; new `tool_review_pass/send_back/raise`)
- Modify: `src-tauri/src/acp_runtime/mod.rs` (trait `TicketTools`: add `fn is_reviewer_agent(&self, agent_id: &str) -> bool`)
- Modify: `src-tauri/src/acp_runtime/subagents.rs` (~line 433: push feature `"review"` for reviewer agents, never `"tickets"`/`"board"`)
- Modify: `src-tauri/src/acp_runtime/mcp.rs` (~line 198: route `tool.starts_with("review_")`)
- Modify: `crates/hmux-hook/src/mcp.rs` (declare `review_pass(summary)`, `review_send_back(notes)`, `review_raise_ticket(title, description, acceptance)` under feature `review`)
- Test: `tests/tools_tests.rs`, `src-tauri/src/tab_mcp_tests.rs`, `acp_runtime/tests.rs` (near line 8530)

**Interfaces:**
- Consumes: Task 3 inputs. `review_pass`/`review_send_back` call `engine.input(project, id, Input::ReviewPass/ReviewSendBack)`.

- [ ] **Step 1: Failing tests:** `review_pass_moves_ticket` / `review_send_back_sends_notes`; `second_verdict_is_ignored`; `review_tools_refused_for_ticket_agent`; `ticket_tools_refused_for_reviewer`; `raise_creates_parked_ticket_tagged_with_source`; `raise_over_cap_is_skipped` (tool result text says cap reached, no ticket); `raise_duplicate_open_title_is_skipped`; feature list for a reviewer agent is exactly `review`.
- [ ] **Step 2: Run** the named tests; expect FAIL.
- [ ] **Step 3: Implement** handlers: resolve the run by `review_agent_id` (new `Db::run_by_review_agent`); raise uses the existing `NewTicket`/`CreatedBy` path (add `CreatedBy::Reviewer` if the enum needs it, parked via `proposed=true`) and counts per review round against `reviewer_max_raised`.
- [ ] **Step 4: Read-only enforcement:** reviewer tab's permission mode is read-only/plan with edit and write denied; if the host cannot restrict tools per tab, the builder adds a permission rule deny list in `create_reviewer_tab` and a test that an edit request in a reviewer tab is denied.
- [ ] **Step 5: Run** all three test files; expect PASS.
- [ ] **Step 6: Commit** `feat(tickets): review_pass, review_send_back, review_raise_ticket tools`.

### Task 6: Board UI

**Files:**
- Modify: `ui/src/app/board/` ticket card and review drawer components (find by `grep -l "sub_status\|merging" ui/src/app/board/*.ts`), `ui/src/app/api.service.ts` types, `ui/src/app/mock-api.ts`
- Test: matching `*.spec.ts`

- [ ] **Step 1: Failing specs:** card shows "Reviewing… round n/N" when `subStatus==='reviewing'`; drawer lists `review_pass`/`review_send_back`/`review_gave_up`/`reviewer_failed` events with their notes; raised tickets show "from review of T-n".
- [ ] **Step 2: Run** `npm test -- board`; expect FAIL.
- [ ] **Step 3: Implement** the three display changes using existing event rendering; no new endpoints.
- [ ] **Step 4: Run** tests; expect PASS.
- [ ] **Step 5: Commit** `feat(board): reviewer status and verdicts in card and drawer`.

### Task 7: Full flow and docs

**Files:**
- Test: `src-tauri/src/tickets/tests/engine_tests.rs`
- Modify: `docs/superpowers/specs/2026-12-03-ticket-board-design.md` ("Later": mark Reviewer agent built, link the new spec)

- [ ] **Step 1: Write tests:** `full_loop_send_back_then_pass_auto_merges` (submit -> checks -> reviewer sends back -> agent resubmits -> reviewer passes -> merged, round counted) and `loop_stops_at_round_cap_and_leaves_ticket_for_owner`.
- [ ] **Step 2: Run** and fix until PASS.
- [ ] **Step 3: Run the full suites** (`cargo test` in the workspace and the UI tests), per project rule once at the end.
- [ ] **Step 4: Commit** `test(tickets): reviewer loop end to end; docs`.
