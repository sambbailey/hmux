# Review history and follow-up reviews

Mock: `docs/design/review-history-mock.html` (option B). Approved by the owner on 2026-12-31. Plan: `docs/superpowers/plans/2026-12-31-review-history.md`.

## Why

When a ticket's checks fail after its review passed, the next submit starts a new reviewer that knows nothing of the earlier review and reads the whole ticket again. A send-back has the same cost. The review page also splits what happened over separate sections. It should work like a GitHub pull request: one history, and each review picks up where the last one stopped.

## Goals

- A follow-up review covers the changes since the last reviewed commit.
- A ticket in Review shows one timeline of submits, reviews and checks.

Not in this work: comments on lines of the diff, the iPhone app, a history on the page of a ticket that is not in Review.

Must not happen: a commit merges without a review having covered it. A pass belongs to its commit and never carries over to a new one.

## Approaches

1. **New reviewer with a handover (picked).** It gets the last review's commit and notes, and the diff to read. Small prompt, survives restarts, holds no slot between rounds.
2. Keep the old reviewer's chat and message it. It remembers more, but holds or must regain a slot, costs more each round, and is lost on a restart.
3. Skip the review when only checks failed. Cheapest, but the fix itself would merge unreviewed.

## Follow-up reviews

- `submit`, `review_send_back`, `send_back`, `checks_failed` and `checks_passed` events record their commit as `sha`. `review_pass` already does.
- The baseline is the newest `review_pass`, `review_send_back` or `send_back` with a `sha` in the same run. A review that gave up, failed or was stopped is not a baseline.
- With a baseline, the reviewer's prompt gets a "Follow-up review" part: the commit, the verdict and its notes, the end of the check output if checks failed since, and the command for the diff since. It is told to check that the notes are dealt with, review the new changes and what they affect, and read more where needed. The verdict is still on the whole ticket.
- The part is added when the prompt is built, as the plan part is, so boards with their own saved reviewer prompt get it too. It says that it replaces the instruction to read the full diff.
- Commits merged in from the base branch are named as such, so they are not reviewed as the agent's work. How conflicts were resolved is still reviewed.
- **Full review instead** when there is no baseline, the baseline is no longer an ancestor of the branch (rebase, amend), the ticket's description, acceptance criteria or plan changed after it, or git cannot tell.
- If the new submit is the same commit that passed, there is nothing new to read: the part says so and the reviewer confirms.
- Applies to tickets, sub-tasks and epics, in every workspace, local or remote. No new setting. Send-back limits count as today.

## Review page

- Tabs **History** (opens first) and **Changes**, each with its count, in the main column. The bar and the right column stay as they are.
- **History**, oldest first: submits (commits, short commit, diff, the agent's summary), reviews (verdict, notes, "changes since …" when it was a follow-up), your own send-backs, checks (failed ones with their output folded), merge problems, and what is running now with its timer. The send-back box is at the end.
- It replaces the Reviewer, Agent summary and check output sections. Proof, merge failure and errors that need you stay above the tabs.
- **Changes**: All changes, or Since last review, which now counts from the baseline above, the reviewer's reviews included. If that review covered the newest commit, it counts from the review before it, so it shows what the last review looked at instead of nothing; with no earlier review it is disabled. All changes stays the default. The commit list stays here.
- Older events have no commit: the row is shown without one.
- Narrow, the details go above the tabs, as today.
- Built from the ticket's saved events as one shared component. `docs/design/DESIGN.md` gets an entry.

## Tests

- Baseline: after a pass, a send-back by the reviewer and by the owner; none after a review that gave up or was stopped, or from an earlier run.
- Pass, checks fail, fix, submit: the new prompt names the passed commit, its notes and the check output, and the ticket does not merge without a new pass.
- Full review after a rebase and after changed criteria. A base merge is named.
- A saved custom reviewer prompt gets the follow-up part.
- Page: event order, events without a commit, both tabs, the diff choice, wide and narrow in a headless browser.

## Left to the builder

Names, wording of the prompt part, and how "criteria changed after the review" is detected.
