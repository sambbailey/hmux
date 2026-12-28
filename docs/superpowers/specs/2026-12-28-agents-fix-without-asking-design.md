# Agents fix problems without asking

Approved by the owner on 2026-12-28, then changed the same day from a yes/no `needs_owner` flag to a level out of 10.

**Why:** Ticket agents should run around the clock. T-2 stopped twice for the owner over ordinary fixes inside approved work: a file its step did not list, and a bug its own review found. T-1 stopped to ask whether it could run a headless browser.

**Goal:** The agent stops only for decisions above a level the owner sets.

## Behaviour

1. **Fix and keep going.** Bugs in the ticket's own work, review findings, unlisted files, wrong names and failing checks are not questions. The agent notes the fix in the step note, or in the review summary if the step is already done.
2. **Levels.** `ticket_ask` and `ticket_plan_change` carry a `level` from 1 to 10. `ticket_ask` also carries `decision`: what the agent would do.

   | Level | Meaning |
   |---|---|
   | 1-3 | Routine detail |
   | 4-6 | Choosing between approaches with the same result, or how to check the work |
   | 7-8 | Small visible behaviour change, or unclear acceptance criteria |
   | 9 | Changes the approved mock, scope or acceptance criteria |
   | 10 | Could lose data, spends money, publishes something, or needs a password or secret |

3. **Setting.** Board settings, "Agents decide up to", default 6, from 0 (always ask) to 9. At or below it the call returns at once and the agent carries on. Above it the owner is asked, as today. Level 10 always asks, and so does a call with no level. The setting is read when the agent asks, so a change reaches tickets already running.
4. **Record.** Each decision is logged on the ticket timeline with its level.
5. **Reviewer.** Sees every decision and every step changed alone, with the step's original text. Accepts sound ones. Sends back work that was rated too low and changes what the owner approved.

Unrelated bugs still go to `ticket_create`.

## Approaches

- **Level out of 10 with a board setting (picked).** The owner can hand over harder questions without a new build.
- **Yes/no `needs_owner` flag.** Simpler, but the owner cannot adjust it.
- **Prompts only.** Any plan change would still block overnight.
- **Approve everything automatically.** Never blocks, but an agent could change what was asked for.

## Builder's calls

- A plan change the agent may decide, but which changes nothing in the step, is refused with a message telling it to fix the problem and note it.
- While the ticket is blocked, the agent cannot decide anything, so it cannot get round a question it already asked.
- A changed step must be marked done again, even if it was done before.
- The advisor's "escalate when the agent asks" fires only when the owner is really asked.
- In an epic, a rated question above the limit goes to the owner, never to the lead, whatever "Sub-task questions go to" says. That setting still covers questions with no level.
- A ticket marked blocked only because it looked stuck (an old permission prompt or a stopped turn) lets its agent decide and carries on, as it already does for asking and submitting.
- The reviewer also sees the owner's answers. An epic's reviewer sees each sub-task's current steps, decisions and answers.
- An agent's rating is its own judgment. The timeline and the reviewer are the check on it.
