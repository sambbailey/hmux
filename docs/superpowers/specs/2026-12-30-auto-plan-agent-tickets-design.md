# Auto-plan tickets made by agents: design

Status: approved by the owner 2026-12-30; must-ask and the plan check added with their agreement the same day. Size: a small-to-medium backend change plus a prompt and a "needs you" state on the ticket.

Lines marked **(call)** are choices made by the agent writing this. The owner saw those in the summary they approved unless marked **(new call)**.

## Intent

Tickets made by agents land on the board with no plan. When one starts, its building agent asks questions that planning should have settled. Every ticket an agent makes is planned first, and the planner asks the owner only what is above the board's "Agents decide up to" level.

## Goals

- No agent-made ticket starts building without an approved plan, unless the owner starts it by hand.
- The owner is asked only about decisions above the level, or on the must-ask list (level 11, from T-37).
- What the planner decided itself, and why, is recorded.

## Non-goals

- Planning the owner starts: it stays manual, as today.
- Scheduled (trigger) tickets **(call)**.
- The planning page's layout (`2026-12-30-planning-page-design.md`).

## Anti-goals

- An agent ticket stuck in Backlog with nobody told.
- A plan approved while a question to the owner is open.
- A must-ask decision settled by the planner because it rated itself too low.
- A second copy of the must-ask list.
- A burst of new tickets starting a burst of planners.

## Behaviour

| Ticket made by | Planned | When the plan is ready |
|---|---|---|
| Chat (`board_create`) or ticket agent (`ticket_create`), "Start automatically" | Yes | Approves itself and queues to build |
| The same, "Hold for me" | Yes | Waits for Approve |
| Reviewer (`review_raise_ticket`) | Yes | Waits for Approve, as reviewer tickets wait today |
| Owner, or a planner's sub-task | No | As today |
| Schedule | No | As today |

- **Epics** are planned as a whole, never per sub-task **(call)**. An epic made by a chat is planned once that chat's turn ends, so its sub-tasks exist. A sub-task added by a lead to a running epic keeps today's rules **(new call)**.
- **Questions:** the planner rates each decision 1-11 on the scale building agents use. hmux checks the level against the live resolved setting, so Unattended applies. At or below it, the planner decides and hmux records the decision. Above it, or at 11, the ticket shows that it needs the owner and alerts them; the answer goes in the planning chat. The question is on the question card every Claude tab has, one question at a time, with the answers the planner can name to pick from (changed 2026-12-30: it was a line of text above the message box).
- **Must ask covers what the ticket will cause**, not only what the planner does itself. Example: T-37's planner found that heavy containers slow the Mac, and that changed the owner's answer. A plan that lets agents start containers is a must ask, though planning it starts none.
- **Side effects:** with each decision the planner says what the owner would notice: speed, interruptions, cost, anything lost. If that is on the list, or goes against something the owner said, it asks.
- **Plan check:** before a plan approves itself, a second read-only agent on a cheap model reads the ticket, plan, decisions and answers, and looks only for something the owner should have been asked. Every find, by any check, is asked on the ticket, and after the owner's answers the plan is revised and checked again, whole, with the same instructions; a clean check approves it. There is no maximum number of checks: hmux never starts a round by itself, since each needs the owner's answer, and Approve ends it at any time. An answer of "Not answered." leaves its question open. If the check can't run twice in a row, the plan waits for Approve, and its page says why (changed 2026-12-30: a second find was only alerted, under "Plan ready"). Plans that wait for Approve anyway are not checked **(new call)**.
- **One list:** the must-ask list and level text live in one place, made by T-37. The planner, the checker and their tools read it from there.
- **No bypass:** the scheduler and an agent's `board_start` do not start an unplanned agent ticket; `board_start` says it is being planned. The owner's Start works as today. The one exception is `planned_with_user`, below.
- **Already planned with the owner:** a chat sets `planned_with_user` on `board_create` or `board_update` when the owner settled the ticket's design with it. hmux then skips its own planning, and the plan check with it. The ticket needs a description, still waits for its `after`, and stays parked if it was. hmux takes the chat's word and records which chat said so. An epic gets it once its sub-tasks exist. It is refused while a saved plan waits for Approve or the owner is planning on the ticket's page.
- **Order:** a ticket that starts after another is planned once that one is Done.
- **Limits:** one auto plan at a time per workspace. None starts while usage limits hold the queue, the board is quiet, or everything is stopped. A plan waiting on the owner does not hold the place **(new call)**.
- **Failure:** a planner that exits, or ends its turn with neither a plan nor an open question, is retried once. Then the ticket alerts the owner.
- **Taking over:** pressing Plan switches the ticket to manual: same chat, and Approve is the owner's. So does typing in the planning chat when it has no question open, or stopping it: an auto plan's chat is already on the page, so there is no Plan button to press **(new call)**. Answering a question does not switch it **(new call)**.
- **Tickets already in Backlog** that an agent made and nobody planned are covered too **(new call)**.

## Approaches

| | Approach | Trade-off |
|---|---|---|
| **A (picked)** | hmux runs the existing planner in an auto mode | One planner run per ticket; reuses the plan, approval and chat that exist |
| B | The creating chat writes the plan | Cheaper, but easy to skip, and that chat may not have read the code |
| C | The building agent plans first | Still asks after the ticket is In Progress, which is the complaint |

## Constraints

- Build after T-37 (level 11 and the shared must-ask list).
- Build after the `planning-page` branch and the uncommitted `after` work on master land: all three change `plan.rs`, and the first also changes `plan_chat.md`.
- State survives a restart: a ticket mid-plan resumes or retries, never starts unplanned.
- Any new UI follows `docs/design/DESIGN.md`, reusing the board's existing "needs you" look. A new look needs the owner's pick first.

## Left to the builder

- How auto-plan state is stored, and the name of the planner's ask tool.
- The auto version of the planner prompt. It keeps the grounding, design and step rules of `plan_chat.md` and drops the turn-by-turn conversation.

## Testing

- Each row of the behaviour table, plus: level below, at and above the setting, level 11, and Unattended.
- Plan check: nothing found, something found, a second find, and a check that fails. The T-37 container case is one of the real-app checks.
- The scheduler and `board_start` refuse an unplanned agent ticket; the owner's Start does not.
- One at a time, waiting on another ticket, usage limit, stop-all, restart mid-plan, retry then alert.
- Taking over mid-plan stops the self-approval.
- Real app: a chat makes a vague ticket; it is planned, asks one high-level question, and builds after the answer.
