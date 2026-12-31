# Review history and follow-up reviews: Implementation Plan

> **For agentic workers:** work the tasks in order, test first. Steps use checkbox (`- [ ]`) syntax.

**Goal:** A follow-up review reads only what changed since the last reviewed commit, and a ticket in Review shows one GitHub-like history.

**Architecture:** Ticket events carry the commit they are about. One Rust module works out the last review from them; the reviewer's prompt, "Since last review" and the page all use it. The page gets a History component built from the events.

**Tech stack:** Rust (`crates/hmux-runtime/src/tickets`), Angular (`ui/src/app/board`), git CLI.

**Spec:** `docs/superpowers/specs/2026-12-31-review-history-design.md`. **Mock:** `docs/design/review-history-mock.html`, option B.

Line numbers and names are from master at 98684fed. T-58, T-70 and T-73 change nearby code: find things by name.

## Global constraints

- A commit never merges without a pass that covers it. This work changes what a reviewer is told, never which state follows a verdict.
- No new setting, no database migration. Works in every workspace: never assume the base branch is `master`.
- Events from before this have no `sha`; an unreadable commit is `""`. Neither is ever a baseline.
- UI: theme tokens only, shared classes first (`docs/design/DESIGN.md`), no accent at rest.
- Never touch the owner's running hmux. Check the UI with the mock API in a headless browser.

## Review focus

1. Rebased or amended after a review: full review, no failed git command in the prompt.
2. Base branch merged in between: its changes are not presented as the agent's.
3. The reviewer passed the newest commit: "Since last review" is not an empty diff.
4. A ticket that was reset: reviews of the earlier run neither count nor show.
5. A ticket already in Review when hmux updates: the page works without commits on its events, and its next review is a full one.

### Task 1: Events carry their commit

**Files:** `tickets/engine.rs` (the loop over `step.events`), `tickets/machine.rs`, `tickets/tests/engine_tests.rs`

**Produces:** payload fields
- `submit`: `sha`; `since: {commits, diff: [files, added, deleted] | null}`, counted from the run's previous submit, else from its base. `commits` counts first-parent commits. `diff` is null when the base was merged in between.
- `send_back`: `sha` (the branch tip, from `facts`).
- `review_send_back`, `checks_failed`, `checks_passed`: `sha` = the run's `submitted_sha`, as `review_pass` does. Left out when the pre-merge re-run (`SUB_MERGING`) failed: that ran on another commit.
- `submit`, `send_back`, `review_pass`, `review_send_back`: `scope`, from `review_scope` below.

- [ ] Test `events_carry_the_commit_they_are_about`: submit, reviewer sends back, submit, reviewer passes, checks fail. Each payload's `sha` equals the branch tip at that submit, and the second submit's `since.commits` is 1.
- [ ] Test `a_premerge_failure_names_no_commit`.
- [ ] Run `cargo test -p hmux-runtime events_carry` and see it fail; implement; see both pass.
- [ ] Add `pub(super) fn review_scope(t: &Ticket) -> String` in the new `tickets/last_review.rs`: a stable hash (not `DefaultHasher`) of title, description, acceptance and the plan steps' text. Step status is left out, so ticking off a step does not change it. Test both.
- [ ] Commit.

### Task 2: The last review

**Files:** create `tickets/last_review.rs`; modify `tickets/mod.rs`, `tickets/git.rs`, `tickets/commands.rs`

**Produces:**
```rust
pub(super) enum Verdict { Passed, SentBack, OwnerSentBack }
pub(super) struct LastReview {
    pub sha: String,
    pub verdict: Verdict,
    pub notes: String,                 // summary of a pass, else the notes
    pub scope: String,
    pub checks_failed: Option<String>, // output tail of the newest failure after it
}
/// Newest first; only this run's events, only those with a non-empty sha.
pub(super) fn reviews(events: &[EventRow], run: i64) -> Vec<LastReview>;
/// First-parent commits of from..HEAD, oldest first; `from_base`: a merge whose
/// second parent is in `base`.
pub struct BranchCommit { pub sha: String, pub subject: String, pub from_base: bool }
pub fn first_parent_since(dir: &Path, from: &str, base: &str) -> Result<Vec<BranchCommit>>; // git.rs
```

- [ ] Unit tests for `reviews`: a pass, a reviewer send-back and an owner send-back each count; `review_gave_up` and `reviewer_failed` do not; another run's events do not; `sha` missing or `""` does not; a failure before the review is not in `checks_failed`, one after it is.
- [ ] Git test for `first_parent_since`: two commits, then a merge of the base, then one commit gives 4 rows, only the merge with `from_base`.
- [ ] `ticket_changes(.., since_review: true)` diffs from the newest review whose `sha` is not the branch tip and is an ancestor of it; else from `run.reviewed_sha`, under the same two conditions; else it returns nothing. `ticket_detail`'s `run.reviewedSha` is that same commit, or null, so the page's button matches. Put it in one function used by both.
- [ ] Tests: `since_review_counts_the_reviewers_reviews`; `since_review_skips_a_review_of_the_newest_commit`; none after a rebase. Update `changes_since_review_uses_reviewed_sha` only as far as the new rule requires.
- [ ] Commit.

### Task 3: Follow-up review prompt

**Files:** create `tickets/prompts/follow_up_review.md`; modify `tickets/prompt.rs`, `tickets/review.rs` (`start_reviewer`), `tickets/tests/engine_tests.rs`

**Produces:** `pub fn follow_up_block(r: &LastReview, commits: &[BranchCommit]) -> String`, and event `review_started {sha, since: sha | null}`, written once the reviewer has its prompt.

- [ ] `start_reviewer` adds the block after the plan and decisions parts, for every template. No block (a full review) unless the newest review's `sha` is an ancestor of HEAD, its `scope` equals `review_scope(&ticket)`, and git answered. A git error logs and gives a full review; it never fails the review.
- [ ] The block says, in this order:
  1. This is a follow-up review. It replaces the instruction above to read the whole diff.
  2. Commit X was reviewed: passed, sent back by a reviewer, or sent back by the owner; then the notes.
  3. If checks failed since: the end of their output, at most 40 lines.
  4. The commits since, one per line, those from the base marked "merged in from <base>, not this ticket's work".
  5. Read the ticket's own commits (`git diff X..HEAD` when no base merge is among them, else `git show <sha>` for each) and what they affect. For a base merge read only `git show <merge>`, which shows how conflicts were resolved.
  6. Check that the notes and the failure are dealt with. Read more of the ticket where the change calls for it. The verdict is on the whole ticket.
  7. With no commits since: nothing changed; confirm or correct the last verdict.
- [ ] Engine tests, reading the reviewer's prompt as `the_reviewer_is_not_told_the_checks_passed` does:
  - `after_failed_checks_the_review_covers_the_fix`: pass, checks fail, fix, submit. The prompt has the passed sha, the pass summary and the check output; the ticket is not merged until a new `review_pass`.
  - `after_a_send_back_the_next_reviewer_gets_the_notes`.
  - `a_rebased_branch_gets_a_full_review`, `changed_criteria_get_a_full_review`, `a_reset_ticket_gets_a_full_review`.
  - `a_base_merge_is_not_the_agents_work`, with a base branch named `trunk`.
  - `a_saved_reviewer_prompt_gets_the_follow_up`.
  - An epic's follow-up keeps its whole-epic line.
- [ ] Commit.

### Task 4: History component

**Files:** create `ui/src/app/board/ticket-history.ts` (rows), `ticket-history.component.ts` and their specs; modify `eventLine` in `ticket-drawer.component.ts` for `review_started`

**Produces:**
```ts
export interface HistoryRow {
  id: string; icon: 'dot' | 'run' | 'pass' | 'fail' | 'back';
  title: string; sha: string; meta: string;   // '' when unknown
  diff: [number, number] | null;               // added, deleted
  ms: number; running: boolean;
  text: string; boxed: boolean; output: string; // output is folded
}
export function historyRows(d: TicketDetailDto, t: TicketDto): HistoryRow[];
// <hmx-ticket-history [detail] [ticket]>, usable on any ticket view
```

- [ ] `historyRows`: only events from `run.startedMs` on, oldest first. Titles, as in the mock: "Claude submitted 3 commits" (the run's agent name; "submitted" without a count), "Reviewer passed", "Reviewer sent it back", "You sent it back", "Checks passed", "Checks failed", "Reviewer gave up", "Reviewer failed", "Reviewer raised T-n", "Merge failed", "Merge conflict", "Approved". A verdict takes "changes since <short sha>" from its `review_started`. A `review_started` has no row of its own.
- [ ] Last, from `subStatus` and the ticket's checks state: "Reviewing" or "Reviewing changes since <sha>", "In review queue #n", "Checks running" or "Checks waiting", with the timer the ticket card uses.
- [ ] Specs: the mock's ticket gives the mock's eight rows in order; events without `sha` or `since` still give rows; an earlier run's events are left out; both running rows show.
- [ ] Component: a list with the mock's look, 6px dots, icons and rail; notes in a `surface` box, rendered as plain text; output in a closed `details`. The running dot stops under `prefers-reduced-motion`.
- [ ] Commit.

### Task 5: History and Changes tabs

**Files:** `review-drawer.component.ts` and spec, `docs/design/DESIGN.md`, `docs/features.md`, `docs/qa/` (the board's page)

- [ ] Tabs `History` (first, count = rows) and `Changes` (count = files of the whole ticket) with `role="tablist"`, arrow keys, and `selected` fill. The tab stays when the ticket reloads.
- [ ] History holds the timeline and, under it, the send-back box. Remove the Reviewer, Agent summary and check output sections. The waiting line, merge failure, merge result, proof and errors stay above the tabs.
- [ ] Changes holds the commit list, All changes (default) / Since last review, and the diff.
- [ ] Notes typed in the send-back box survive switching tabs, and Send back works from both.
- [ ] Specs for each point above; move the existing specs of the removed sections to the history's.
- [ ] Look at it with the mock API in a headless browser at 1240px and 390px, dark and light, next to the mock. Fix what differs.
- [ ] Add a "Review history" entry to DESIGN.md naming the mock, and describe the behaviour in `docs/features.md` and the QA page.
- [ ] Commit, then submit. Submitting runs the full checks.
