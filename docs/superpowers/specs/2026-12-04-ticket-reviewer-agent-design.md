# Ticket reviewer agent (configurable model)

Status: draft, awaiting approval. Size: project. Fills the "Reviewer agent"
slot in `2026-12-03-ticket-board-design.md` ("Later").

## Intent
Today every ticket that passes checks waits in Review for the owner to read
and approve. Let a configurable reviewer model do that review: pass merges to
master automatically; fail sends the ticket back to its agent; real problems
outside the ticket become new tickets. The owner stops being the bottleneck
but can still override and sees why each decision was made.

## Goals
- Reviewer model, effort and on/off configurable in board settings (same
  pattern as `model`, `advisor_*`).
- Reviewer is a Claude (ACP) tab in the ticket's worktree, read-only, given the
  ticket, the agent's submit summary, check results and diff vs base. It may
  read files, grep and run the check command.
- Three reviewer tools: `review.pass(summary)`, `review.send_back(notes)`,
  `review.raise_ticket(title, description, acceptance)`.
- Pass -> existing merge flow (pre-merge re-run of checks, `MergeOk` ->
  Done). Fail -> existing send-back path with the notes, then re-review on
  the next submit.
- Every review leaves events on the ticket run: rounds, verdicts, notes,
  raised tickets.

## Non-goals
Planner agent, dependencies, PRs/CI, reviewing Claude Code terminal tabs,
a one-shot (diff-only) reviewer, escalation hybrid. Reviewer never edits code.

## Anti-goals
- Bad code reaching master unseen, or a ticket shown Done/Review that is not
  true. Board state must follow real state.
- Unbounded loops or token burn when reviewer and agent disagree.
- Board spam from raised tickets.

## Constraints
- Engine is a pure state machine (`tickets/machine.rs`: `Input` -> `Step` with
  `Effect`s run by `effects.rs`). Keep the reviewer inside it, with tests.
- "Only the user approves and merges" is enforced today (`board_move` refuses
  Review/Done). Reviewer pass is a new, config-gated path; with auto-merge off
  it must not merge.
- Working tree discipline: build on a ticket branch, one ticket at a time.

## Approaches
1. **Reviewer agent in its own tab** (picked): full read access and can run
   tests; reuses agent-spawn and tool plumbing; costs a tab and tokens.
2. One-shot diff-only model call: cheap, but shallow on large or cross-file
   changes. Rejected.
3. Hybrid (one-shot then escalate): best cost, two paths to build. Later,
   on top of 1.

## Design
**State.** Ticket stays in `Review`; new `sub_status` `"reviewing"` (like
`SUB_MERGING`) while the reviewer runs, so the board never lies. `ChecksPassed`
and `checks_skipped` currently `go(Review)`; with the reviewer on they go to
Review + `reviewing` and push `Effect::StartReviewer`. Off: unchanged.

**New inputs.** `ReviewPass{summary}`, `ReviewSendBack{notes}`,
`ReviewerFailed{error}` (tab died / no verdict). `ReviewPass` with
`reviewer_auto_merge` on behaves like `Approve` (merge effect, `MergeOk`).
With it off: clear `reviewing`, leave in Review with a "reviewer passed"
badge and the summary, notify; owner approves.
`ReviewSendBack` behaves like `SendBack` using `send_back_prompt` plus notes;
the run's `review_rounds` increments (`RunDelta`).

**Loop cap.** `reviewer_max_rounds` (default 3). On reaching it the ticket
stays in Review with sub_status cleared and a "reviewer gave up" note;
owner decides. `ReviewerFailed` also stops and notifies, no retry loop.

**Raise ticket.** `review.raise_ticket` creates a Backlog ticket, parked
(proposed, never auto-started), tagged "from review of T-n". Cap per review
(`reviewer_max_raised`, default 3) and skip a title matching an open ticket.
Does not change the reviewed ticket's state.

**Tools / agent.** Spawn like a ticket agent but: model/effort from
`reviewer_model`/`reviewer_effort`, read-only (no edit/write tools; Bash
restricted to read and the check command), own prompt template
`reviewer_prompt` (editable). Own concurrency limit `reviewer_max_concurrent`
(default 1) separate from `max_concurrent`. Tab archived after the verdict.

**Config keys (board settings).** `reviewer_enabled` (false),
`reviewer_model`, `reviewer_effort`, `reviewer_auto_merge` (false),
`reviewer_max_rounds` (3), `reviewer_max_raised` (3),
`reviewer_max_concurrent` (1), `reviewer_prompt`.

**UI.** Board settings section "Reviewer". Card shows "Reviewing…" and round
n/N; review drawer shows verdicts and notes, and links raised tickets.

## Safety defaults
Disabled by default; auto-merge off by default; reviewer model should be at
least as strong as the ticket model (setting note says so, not enforced).

## Left to the builder
Exact tool names and prompt wording, DB migration for `review_rounds` and
events, tab/permission plumbing for a read-only agent, UI layout, test layout.
