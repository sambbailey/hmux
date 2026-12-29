# T-15: designs inside the question — checks in the real app

Status: **not run** (opening the app needs the owner's OK).

Set up: start a ticket whose agent calls `ticket_ask` with three `options` (png pictures in its worktree).

1. Ticket view: three pictures side by side, each with Pick. Click a picture: full size; ← → change it; Esc closes only the picture, not the ticket.
2. Agent's tab: the same above the message box. Narrow the window to about 400px: cards stack and the list scrolls.
3. In the tab type "I can't see it": the agent gets it and replies, the question stays open. Then type "B": it closes with the second option's name.
4. Ask again; type a free answer ("B but smaller"): the agent closes it with `ticket_answer`.
5. Click Pick: the agent receives the option's name.
6. A question with `file` only: "Open file" opens it. A plain question looks as before.
7. Have an agent propose a plan change (`ticket_plan_change`), then type "yes" in its tab: the agent replies, the plan change stays open with its Approve / Request changes buttons, and the step is unchanged until Approve is clicked.
8. The same pictures and Pick on a workspace served by hmux-daemon.
