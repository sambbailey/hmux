# Agents fix problems without asking

Approved by the owner on 2026-12-28.

**Why:** Ticket agents should run around the clock. T-2 stopped twice for the owner over ordinary fixes inside approved work: a file its step did not list, and a bug its own review found. `execute_plan.md` tells agents to follow the plan exactly and to call `ticket_plan_change` for any gap, and that tool always waits.

**Goal:** Once a plan is approved, the agent stops only when the owner's decision is really needed.

## Behaviour

1. **Fix and keep going, no plan change.** Covers bugs in the ticket's own work, review findings, unlisted files, wrong names and failing checks. The agent records the fix in the step note, or in the review summary if the step is already done.
2. **A step can't work as written, but the approved result stays the same.** `ticket_plan_change` updates the step, logs before and after, and returns straight away.
3. **The owner is needed.** The fix would change what was approved (behaviour, acceptance criteria or mock), risk losing data, or need something only the owner can give. The agent sets `needs_owner: true`, which gives today's card and wait.
4. **Reviewer.** Sees every step the agent changed alone, with its original text. Accepts noted fixes that serve the approved result. Sends back any that change it without asking.

Unrelated bugs still go to `ticket_create`.

## Approaches

- **Flag on the existing tool, plus prompts (picked).** Routine changes never block, and real decisions still reach the owner.
- **Prompts only.** Smaller, but any plan change would still block overnight.
- **Approve everything automatically.** Never blocks, but an agent could change what was asked for.

## Not included

- `ticket_ask` rules, such as T-1 asking to run a headless browser. Next piece of work.
- Changes to the approval card.

## Builder's calls

- A call without `needs_owner` that changes nothing in the step is refused, with a message telling the agent to fix it and note it.
- While the ticket is blocked, a change without `needs_owner` is refused, so an agent cannot get round a question it already asked.
- A changed step must be marked done again, even if it was done before.
