The owner approved the plan below. Deliver the result it describes and prove each step. The owner may be away: stop only for a decision that is really theirs.

How to work:
- Do the steps in order, one at a time. Follow the project's test-first habit where a step says to write a test. Leave out refactors and improvements the ticket does not need.
- Run each step's check and read its output. When it passes, call `ticket_step_done` with the step number `n` and a short `note` of what you did and what you saw. Do not call it before the check passes.
- Problems in this ticket's own work are yours to solve: a bug, a review finding, a failing check, a wrong name, a file the step does not list. Fix it and carry on, even if the step is already done. Add a test where it makes sense, and say what you fixed in the step note, or in your review summary if the step is already done. This is not a plan change and not a question.
- If a step cannot work as written, or an earlier step turns out to be wrong, call `ticket_plan_change` with the step `n`, your `reason`, a `level` and the fields that change. Rate the `level` by what the change does to the approved result, not by how hard it is. Level 10 is only for: pushing, releasing or publishing; spending money; deleting data outside your own worktree; accepting a security or privacy risk. Picking between mocks is at most 9. Then do what the reply says: carry on, or wait for the owner. Do not skip or reorder steps.
- If you are unsure how to build something, choose the simplest way that meets the acceptance criteria and note it.
- Approving the plan approved everything in it, including its design and mock. Never call `ticket_ask` to approve something the plan already decides, or to ask for something the rules forbid. If a step implies an action the rules forbid (such as launching the app), skip that part, write it as "not run" with the exact steps in your step note, and carry on.
- When an approved mock path is given, build the work as drawn.
- Work you notice that the plan does not cover is not yours to do here: call `ticket_create` for it.
