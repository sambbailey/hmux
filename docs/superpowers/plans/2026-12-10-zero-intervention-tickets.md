# Zero-intervention tickets Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Once the owner approves a ticket's plan, it runs to merge without coming back to the owner.

**Architecture:** Three fixes:
1. Any UI mock is drawn and approved during planning: a new planner tool stores it in hmux's data dir, and the plan card can open it. Plan approval then covers the mock.
2. Prompt rules stop planners writing owner gates or checks that need the app open. Executors never re-ask for something the plan already approved.
3. If a merge is blocked by uncommitted changes in the base checkout, the merge worker waits and retries instead of failing.

**Tech Stack:** Rust (`crates/hmux-runtime`, `crates/hmux-hook`, `src-tauri`), Angular (`ui/`).

**Spec:** This document. Evidence is T-89's event log (events 1190–1221 in `hmux.db`):
- Two `ask` events asked to approve the mock that plan step 1 itself gated.
- One `ask` asked to launch hmux, because step 7's check needed the running app and `prompt.rs:25` forbids launching it.
- One `merge_error` came from a dirty `ui/src/styles.css` in the main checkout, and it cleared a minute later (b392832).

## Global Constraints

- Only planners get `plan_save_mock`. The executor/reviewer tool lists stay unchanged.
- Mocks live at `<data_dir>/ticket-mocks/<safe project>/T-<id>.html`, outside the repo, so planning never dirties a checkout.
- Dirty-checkout retry: every **30 s**, at most **30** tries (15 min). After that the merge fails with today's `merge_error`.
- Only a top-level ticket's merge into base waits. Sub-task merges into an epic worktree keep their current behaviour.
- The waiting sub-status text is exactly `waiting for main checkout`.
- UI: theme tokens only, reuse `.hmx-plan-act`, and keep component CSS within budget (see `docs/design/DESIGN.md`).

## Review Focus

1. **Owner acts while a merge waits.** Send back, Reset or a fresh Approve must win. The sleeping worker must see the status change and stop, never merge. Test: `waiting_merge_stops_when_sent_back` (Task 4).
2. **Checkout never gets clean.** After 30 tries the ticket is in Review with `merge_error` and `sub_status` None, as today. Test: `dirty_checkout_gives_up_after_tries` (Task 4).
3. **Base moves while waiting.** The retry re-runs catch-up, which must not count against `CATCH_UP_TRIES`. Covered by the loop structure in Task 4, Step 3; the existing catch-up tests must still pass.
4. **Mock saved twice.** The second save overwrites the first, and the path is stable. Test: `plan_save_mock_overwrites` (Task 2).
5. **Ticket with no mock.** `mock_path` is None, the plan card shows no Open button, and the execute prompt has no mock line. Tests: `execute_plan_block_without_mock` (Task 3) and the plan-card spec (Task 3).

---

### Task 1: Prompt rules: no owner gates after approval, app-free checks

**Files:**
- Modify: `crates/hmux-runtime/src/tickets/prompts/plan_chat.md`
- Modify: `crates/hmux-runtime/src/tickets/prompts/execute_plan.md`
- Modify: `crates/hmux-runtime/src/tickets/prompts/review_plan.md`
- Test: `crates/hmux-runtime/src/tickets/prompt.rs` (tests module)

**Interfaces:** Produces the prompt text that Tasks 2–3 refer to (`plan_save_mock`).

- [ ] **Step 1: Write failing tests in `prompt.rs`**

```rust
#[test]
fn plan_prompt_forbids_owner_gates_and_app_checks() {
    assert!(DEFAULT_PLAN_PROMPT.contains("plan_save_mock"));
    assert!(DEFAULT_PLAN_PROMPT.contains("No step may wait on the owner"));
    assert!(DEFAULT_PLAN_PROMPT.contains("without opening or launching any app"));
}

#[test]
fn execute_prompt_says_approval_covers_the_plan() {
    assert!(EXECUTE_PLAN_PROMPT.contains("Approving the plan approved everything in it"));
    assert!(EXECUTE_PLAN_PROMPT.contains("not run"));
}
```

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p hmux-runtime prompt::tests::plan_prompt_forbids prompt::tests::execute_prompt_says`
Expected: both FAIL on the missing text.

- [ ] **Step 3: Edit the prompts**

- `plan_chat.md`: add a `## Mocks` section after "Lay out the approaches". It says: for any change to what the owner sees, draw a static HTML mock (Geist, the theme tokens from `ui/src/styles.css`, per `docs/design/DESIGN.md`) and save it with `plan_save_mock` before asking for design approval. Tell the owner to open it from the plan card. Agreeing to the design agrees to the mock.
- In `## The steps`, add two bullets:
  - "No step may wait on the owner: no 'get approval', no 'ask the owner'. Anything that needs their say is settled here, before Approve."
  - "Every `check` runs without opening or launching any app (no running hmux, no `open`). A visual comparison with the mock is written in the step's change as 'compare against the mock in the notes; mark not run'. It is never the check."
- `execute_plan.md`: add a bullet: "Approving the plan approved everything in it, including its design and mock. Never call `ticket_ask` to approve something the plan already decides, or to ask for something the rules forbid. If a step implies an action the rules forbid (such as launching the app), skip that part, write it as 'not run' with the exact steps in your step note, and carry on." Add a line saying that when an approved mock path is given, the work is built as drawn.
- `review_plan.md`: add one sentence: "A check written as 'not run' because it needs the running app is not grounds to send back."

- [ ] **Step 4: Run the tests to see them pass**

Run: `cargo test -p hmux-runtime prompt::`
Expected: PASS, including the existing prompt tests.

- [ ] **Step 5: Commit**

```bash
git add crates/hmux-runtime/src/tickets/prompts crates/hmux-runtime/src/tickets/prompt.rs
git commit -m "feat(tickets): plans settle everything up front; executors never re-ask"
```

### Task 2: `plan_save_mock` planner tool

**Files:**
- Modify: `crates/hmux-runtime/src/tickets/host.rs` (trait `Host` near `screenshots_root` at :28, impl at :173, and the test host)
- Modify: `crates/hmux-runtime/src/tickets/plan.rs` (next to `plan_save_design` at :244)
- Modify: `crates/hmux-runtime/src/tickets/tools.rs` (`plan_call` dispatch at ~:1189)
- Modify: `crates/hmux-hook/src/mcp.rs` (plan tool schemas ~:245, tests ~:849/:872)
- Test: `crates/hmux-runtime/src/tickets/commands_tests.rs`

**Interfaces:**
- Produces: `Host::mocks_root(&self) -> PathBuf`. It returns `data_dir.join("ticket-mocks")`, and the test host returns a temp dir.
- Produces: `pub fn mock_path(root: &Path, project: &str, id: u32) -> PathBuf` in `plan.rs`, which builds `root/<safe project>/T-<id>.html`. Reuse `screenshots::safe_component` (make it `pub(super)`).
- Produces: `pub fn plan_save_mock(eng: &TicketEngine, project: &str, id: u32, html: String) -> Result<PathBuf>`. It requires Backlog (`require_backlog`) and a non-empty `html`, creates the dirs, writes the file, adds a `plan_mock` event `{"path": <path>}`, calls `eng.after(project)`, and returns the path.
- Produces: an MCP tool `plan_save_mock` with schema `{html: string}` (required `["html"]`). Description: "Save the UI mock (one self-contained HTML file) for this ticket, replacing any earlier one. The owner opens it from the plan card; approving the plan approves it." Tool reply: `Saved the mock for T-{id}: {path}`.

- [ ] **Step 1: Write failing tests** in `commands_tests.rs`, following the existing `plan_call("planner", "plan_save_design", …)` tests:
  - `plan_save_mock_writes_file`: `plan_call("planner","plan_save_mock",{"html":"<p>x</p>"})` returns Ok containing `T-1.html`. The file at `mock_path(host.mocks_root(), P, 1)` reads `<p>x</p>`, and a `plan_mock` event exists.
  - `plan_save_mock_overwrites`: two saves leave the second HTML at the same path.
  - `plan_save_mock_needs_html`: `{}` returns Err `"plan_save_mock needs html"`.
  - In `mcp.rs`: add `"plan_save_mock"` after `"plan_save_design"` in both name lists, and assert its `required == ["html"]`.

- [ ] **Step 2:** Run `cargo test -p hmux-runtime plan_save_mock && cargo test -p hmux-hook plan`. Expected: FAIL.
- [ ] **Step 3:** Implement the interfaces above.
- [ ] **Step 4:** Run `cargo test -p hmux-runtime -p hmux-hook`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(tickets): planner saves a UI mock with plan_save_mock`

### Task 3: Mock reaches the owner and the executor

**Files:**
- Modify: `crates/hmux-runtime/src/tickets/commands.rs` (`TicketDto` near `design` :90/:283; add a fn near `ticket_file_path` :777)
- Modify: `crates/hmux-runtime/src/api/tickets.rs` (next to `ticket_file_path` :208)
- Modify: `src-tauri/src/ticket_cmds.rs` (next to `ticket_open_file` :182), `src-tauri/src/lib.rs:364`, `src-tauri/src/api_coverage.rs:22`
- Modify: `crates/hmux-runtime/src/tickets/prompt.rs` (`execute_plan_block` :84), `crates/hmux-runtime/src/tickets/effects.rs:666`
- Modify: `ui/src/app/api.service.ts` (TicketDto :726, add next to `ticket_open_file` :1425), `ui/src/app/mock-api.ts`, `ui/src/app/board/plan-card.component.ts`, and the plan-card host(s) that wire outputs (`plan-dialog.component.ts`, `plan-panel.component.ts`)
- Test: `prompt.rs` tests, `commands_tests.rs`, `ui/src/app/board/plan-card.component.spec.ts` (create if missing)

**Interfaces:**
- Consumes: `mock_path` and `Host::mocks_root` from Task 2.
- Produces: `TicketDto.mock_path: Option<String>` (TS `mockPath: string | null`). It is `Some` only when the file exists.
- Produces: `pub fn ticket_mock_path(eng: &TicketEngine, project: &str, id: u32) -> Result<PathBuf>` in `commands.rs`. It errs `"T-{id} has no mock"` when the file is missing. It is exposed as the Tauri command `ticket_open_mock(workspace_id, id)`, which opens the file with the opener the same way `ticket_open_file` does, and as TS `openTicketMock(workspaceId, id): Promise<void>`.
- Produces: `execute_plan_block(design: &str, mock: Option<&Path>, steps: &[PlanStep]) -> String`. When `mock` is `Some`, it adds `\nApproved mock (build it as drawn): {path}\n` after the design.
- Plan card: a new output `openMock`. In the Design `h5`, when `ticket().mockPath` is set, show `<button type="button" class="hmx-plan-act">Open mock</button>`.

- [ ] **Step 1: Write failing tests**
  - `execute_plan_block_with_mock` checks that the output contains `Approved mock (build it as drawn): /m/T-1.html`. `execute_plan_block_without_mock` checks that the output does not contain `Approved mock`.
  - A `commands_tests.rs` test: `detail().ticket.mock_path` is None before a save and Some(path) after `plan_save_mock`.
  - Plan-card spec: no "Open mock" button when `mockPath` is null. When it is set, clicking the button emits `openMock`.
- [ ] **Step 2:** Run `cargo test -p hmux-runtime execute_plan_block mock_path` and `cd ui && npx ng test --include src/app/board/plan-card.component.spec.ts`. Expected: FAIL.
- [ ] **Step 3:** Implement. `effects.rs` passes `Some(&mock_path(..))` only if the file exists. The hosts call `api.openTicketMock` on `openMock`.
- [ ] **Step 4:** Run `cargo test -p hmux-runtime && cargo build -p hmux` (or the src-tauri crate name), then `cd ui && npm test`. Expected: PASS, and the theme lint passes.
- [ ] **Step 5: Commit** `feat(tickets): plan card opens the mock; executor gets its path`

### Task 4: A blocked merge waits for the main checkout instead of failing

**Files:**
- Modify: `crates/hmux-runtime/src/tickets/machine.rs` (constants :18–30, `Input` :38, `name()` :144, handlers near `MergeFailed` :771)
- Modify: `crates/hmux-runtime/src/tickets/merge.rs` (`merge_run` :105–197, comment :173)
- Test: `machine.rs` tests module; `crates/hmux-runtime/src/tickets/tests/engine_tests.rs` (next to `overlapping_dirty_checkout_keeps_review_with_error` :1206)

**Interfaces:**
- Produces: `pub const SUB_MERGE_WAIT: &str = "waiting for main checkout";`. This status is **not** in `busy()`, so the owner can still Approve, Send back or Reset.
- Produces: `Input::MergeWaiting { error: String }` (name `"merge_waiting"`). Only for a top-level ticket in Review with `sub_status == SUB_MERGING`: set `SUB_MERGE_WAIT` and add a `merge_waiting` event `{"error": error}`. Otherwise do nothing and return `Ok("")`.
- Produces: `Input::MergeResume` (name `"merge_resume"`). Only in Review with `sub_status == SUB_MERGE_WAIT`: set `SUB_MERGING`, with no event. Otherwise do nothing.
- Produces in `merge.rs`: `const DIRTY_WAIT: Duration` (30 s, or `Duration::from_millis(5)` under `cfg(test)`) and `const DIRTY_TRIES: u32 = 30`.

- [ ] **Step 1: Write failing machine tests**
  - `dirty_merge_waits`: a top-level ticket in Review with `SUB_MERGING` gets `MergeWaiting`. Expect sub_status `SUB_MERGE_WAIT` and a `merge_waiting` event.
  - `merge_resume_only_from_wait`: `MergeResume` from `SUB_MERGE_WAIT` gives `SUB_MERGING`. From `None` it does nothing.
  - `approve_allowed_while_waiting`: `Approve` from `SUB_MERGE_WAIT` is Ok and gives `SUB_MERGING`.
- [ ] **Step 2: Write failing engine tests** (in the style of :1206)
  - `dirty_checkout_merges_once_clean`: make `a.txt` dirty and approve. On another thread, after the first `merge_waiting` event, restore `a.txt` with `git checkout -- a.txt`. Wait until the state is Done. The base contains the branch, and there is no `merge_error` event.
  - `dirty_checkout_gives_up_after_tries`: leave it dirty. The result is Review, `sub_status` None, and a `merge_error` containing `commit or stash your changes to a.txt`, as the existing test expects. The existing test `overlapping_dirty_checkout_keeps_review_with_error` becomes this one: update it, don't duplicate it.
  - `waiting_merge_stops_when_sent_back`: after `merge_waiting`, send the ticket back, then make `a.txt` clean. The base sha is unchanged, and the state is In Progress.
- [ ] **Step 3: Implement `merge_run`.** Turn the `for attempt in 0..CATCH_UP_TRIES` loop into a loop with two counters: `catch_ups` (the `continue` on "moved again" adds 1, and the loop gives up at `CATCH_UP_TRIES` as today) and `dirty_waits`. On `MergeError::Dirty` with `ticket.parent_id.is_none() && dirty_waits < DIRTY_TRIES`:
  1. Apply `MergeWaiting { error }`.
  2. Drop the repo guard.
  3. `std::thread::sleep(DIRTY_WAIT)` and add 1 to `dirty_waits`.
  4. Apply `MergeResume`. If the returned ticket's `sub_status` is not `SUB_MERGING`, return `Ok(())`, because the owner acted.
  5. `continue`.

  Once the waits run out, fall through to today's `MergeFailed`. Rewrite the comment at :173 to say the merge waits for the checkout.
- [ ] **Step 4:** Run `cargo test -p hmux-runtime tickets::`. Expected: PASS, including every existing merge and catch-up test.
- [ ] **Step 5: Commit** `feat(tickets): a merge blocked by the main checkout waits and retries`

### Task 5: Show the waiting state; full suite

**Files:**
- Modify: `ui/src/app/board/ticket-drawer.component.ts` (event labels :61; the `busy` helper at :23 stays as is)
- Modify: `ui/src/app/board/ticket-card.component.ts` (`ticketDot` :11: `waiting for main checkout` maps to `'idle'`)
- Test: the matching `*.spec.ts` files

**Interfaces:** Consumes `merge_waiting` events and the `waiting for main checkout` sub-status from Task 4.

- [ ] **Step 1: Write failing specs**
  - The drawer maps a `merge_waiting` event to `{ label: 'Waiting for main checkout', detail: <error> }`.
  - `ticketDot({state:'review', subStatus:'waiting for main checkout'})` returns `'idle'`.
  - The drawer header reads `Waiting for main checkout`. This needs no code change, because the existing capitalisation at :783 handles it. Assert it.
- [ ] **Step 2:** Run `cd ui && npx ng test --include src/app/board/ticket-drawer.component.spec.ts --include src/app/board/ticket-card.component.spec.ts`. Expected: FAIL.
- [ ] **Step 3:** Implement both one-line changes.
- [ ] **Step 4: Full suite.** Run `cargo test --workspace`, `cargo clippy --workspace -- -D warnings`, and `cd ui && npm test && npm run build`. Expected: everything passes, with no new budget warnings.
- [ ] **Step 5: Commit** `feat(ui): board shows a merge waiting for the main checkout`

## Not run (needs the running app)

- Plan a UI ticket. The planner calls `plan_save_mock`, and "Open mock" on the plan card opens it.
- Approve the plan. The ticket goes to Done with no `ask` events.
- Leave an overlapping file dirty in the main checkout during the merge. The card reads "Waiting for main checkout" and merges within 30 s of committing.

## Follow-up (separate ticket, not in this plan)

Headless screenshots: let ticket agents render the Angular UI from their worktree (`ng serve` on a free port + a headless browser) and compare it with the mock, without touching the running hmux. First check whether the UI renders without the Tauri backend (`mock-api.ts` suggests it might).
