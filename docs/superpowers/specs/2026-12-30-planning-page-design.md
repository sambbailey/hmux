# Planning page: design

Status: approved by the owner 2026-12-30. Size: one page rebuilt around the existing chat window, plus a prompt edit and a small backend change for `@`. Changes parts of `2026-12-28-one-page-ticket-design.md` (see "What this replaces").

Canvas: https://claude.ai/artifact/Mnqh8ekWrv77th9wbLTgDz, page "1 in detail". Build frames 1.1, 1.2, 1.3 and 1.5 to 1.10 as drawn. Frame 1.4 (big cards) was not picked.

Lines marked **(call)** are choices made while writing this up, not things the owner said.

## Intent

Planning a ticket with Claude happens in a tiny box. Claude's reply and its question scroll inside 40% of the page, while a nearly empty ticket holds the rest. During planning, the conversation is the work, so it gets the page.

## Goals

- Claude's reply and its question can be read together without scrolling, at a normal window size, for a reply as long as the one in frame 1.3.
- Planning uses the same chat window as every other Claude tab, `@` included (owner, 2026-12-30).
- Answering is one click, one number key, or typing.
- The ticket stays in sight and can be edited at any point without losing the question.
- When the plan is ready, the ticket is what you see and approve.

## Non-goals

- Epics, plan storage, the build and review pipeline, the ticket view after Start.
- The iPhone app and the board.
- Saving drafts, dictation, screenshots, ⌘K and queueing: they work as they do today.
- Changing the chat window in other tabs.

## Anti-goals

- A second, cut-down chat or message box just for tickets.
- Nested scrolling: a chat that scrolls inside a box inside the page.
- The page switching under the owner while they type.
- A second primary button, or one that moves.

## The page

One page, two views. The bar (`T-n`, status, `⋯`, primary button, close) never changes place.

| View | When | Frame |
|---|---|---|
| **Start** | New blank ticket | 1.1 |
| **Planning** | A planner is open and there is no plan yet | 1.2, 1.3, 1.5 |
| **Ticket** | Written by hand, or the plan is ready | 1.6, 1.7 |

**Start.** "What needs to happen?" over the chat's message box, taller than usual, with the caret in it. ↵ plans with Claude. "Write it myself" opens the Ticket view with the caret in the title; text already in the box moves to the detail **(call)**.

**Planning.** A 44px line under the bar shows the ticket's title, "No checks yet" or "3 checks" (the lines in Done when), and `Open ticket`. The chat fills the rest: a 760px column with ordinary scrolling, newest at the bottom, the message box under it. What Claude is doing and its time are on the chat's own bottom line, and Stop is in the box, as in any Claude tab.

**Open ticket.** The line unfolds into the title, detail and Done when, above the chat. The chat keeps its place. `Close ticket` or Esc folds it. Fields longer than half the page scroll **(call)**.

**Ticket.** The fields, then Design and Plan once written, with the message box docked below. With a plan ready, a line above the box says "Plan ready" and has `Back to planning`, which shows the chat again. The box is the chat's own here too. The primary button reads `Approve and start`.

**A saved draft that is opened again** shows Planning if its planner is still open and there is no plan, else Ticket **(call)**.

### Switching

- Start becomes Planning as soon as a message is sent.
- Planning becomes Ticket when the plan is saved and Claude has finished its turn. If the message box holds unsent text or the owner has scrolled up, the page stays, and the line above the box says "Plan ready" with `Open ticket` **(call)**.
- Asking for a change from the Ticket view goes back to Planning; it returns when Claude finishes **(call)**.
- The switch is a 160 ms fade, none with reduced motion **(call)**.

## The chat window

The planning chat is the ordinary chat pane, not the docked version. It has everything a Claude tab has:

- the message box with expand, queued messages, chips for attached files, and drag and drop
- `@` for agents, folders and files, and `/` for commands (commands once a planner is open; before that there is no Claude to list them)
- the Model, Effort and Context pills and the mic
- the bottom line with what Claude is doing, its subagents and the key hints
- the usual look of messages, tool calls and code

Three differences:

- **No Mode pill (call).** A planner is always read-only, so there is nothing to pick.
- **760px wide (call),** in line with the ticket's fields. Other tabs use nearly the full width.
- **Single-choice questions are the amber list** below, not today's card.

### `@` everywhere, from the first message

Frame 1.10. The list, its keys and its chips are the ones in `2026-12-29-at-mention-design.md` and `2026-12-29-at-agents-design.md`.

- It works in Start and in the Ticket view's box too, before a planner exists. Today those use a separate, simpler box with no `@`, and the file search only accepts an agent. It has to accept a workspace as well.
- **Files and folders** go to Claude with the message. When the first message becomes the ticket's detail, their paths are added to it, so the building agent has them too **(call)**.
- **Agents:** Claude gets a copy of that agent's chat, as in other tabs. The planner still can't message the agent back; hmux blocks that for planners today and this keeps it **(call)**. The copy goes to the planner only, not into the ticket **(call)**.
- Model and Effort picked before the first message apply to the planner that opens **(call)**.
- Title, detail and Done when stay plain text fields with no `@` **(call)**.

## Claude's questions

- A question with choices is an amber list at the end of the chat, directly above the message box: the question, then a row per choice with its name, its trade-off on the line below, and "Claude's pick" on the recommended one.
- A click answers. Number keys and ↑↓ with ↵ work as in today's rows **(call: rows are numbered 1, 2, 3, so the label is the key to press)**.
- Typing in the message box answers in the owner's own words. Skip stays.
- Several questions at once, multi-select, permission requests and mock picks keep the cards they have today, in the same place.
- Once answered, the question stays in the chat as one line with the answer **(call)**.

**The planner has to ask this way.** Today `plan_chat.md` never mentions a question tool, so Claude writes A, B and C as plain text, as it did on T-34, and no list appears. The prompt gets one rule: when a question has choices you can name, ask it with AskUserQuestion, your pick first and marked, the trade-off in each description. Open questions stay plain text. Findings go in the reply before the question, not inside it.

## Decided

Frame 1.6 shows what was settled while planning. It is not a new field: the planner starts the saved design with a `## Decided` list, one line per answer, and the page shows the design as it does today **(call)**. The building agent already receives the design, so it gets the decisions too.

## Narrow windows

From frame 1.9: the column takes the full width, the count in the ticket line goes first, then the title shortens with an ellipsis. `Open ticket`, the primary button and close always stay. Choices keep their trade-offs; today's rule that hides them in a narrow dock goes for this list.

## Approaches

- **1 · Planning takes the page (picked).** Most room and works for any reply. The page now switches views.
- **2 · Run sheet.** Pipeline as columns. Busiest, and tight in narrow windows.
- **3 · One question at a time.** Best for choices, but a long plain reply has no place.
- **4 · Written into the ticket.** No separate chat, but the page grows long.
- **5 · On the desk.** File beside chat. Half the page idles without a file.

## What this replaces

In `2026-12-28-one-page-ticket-design.md`:

- "Nothing jumps: the same page from blank to plan ready". The primary button still never moves.
- The 40% limit on Claude's reply and the chat, the reply that folds away while editing, and Show chat / Hide chat.
- "A question's choices drop their notes" in a narrow window.

Its rules on saving, and on the owner's words winning over Claude's edits, stay.

## Where it lands

- `ui/src/app/board/backlog-page.component.ts`: the three views and when they switch.
- `ui/src/app/chat-pane.component.ts`: the planning chat uses the `pane` layout, with its footer. The `dock` layout and the `.hmx-dock` rules in `ui/src/styles.css` go once nothing uses them.
- The message box (text, chips, `@`, `/`, dictation, footer pills) becomes a component of its own, used by the chat pane and by Start before there is an agent.
- `ui/src/app/question-card.component.ts`: the amber list, from today's `joined` rows.
- `ui/src/app/board/plan-box.component.ts`: removed; the shared message box replaces it.
- `crates/hmux-runtime/src/api/files_search.rs`: search by workspace when there is no agent. An older remote without it shows no list, as today.
- Opening a planner takes the picked model and effort, if it doesn't already.
- `crates/hmux-runtime/src/tickets/prompts/plan_chat.md`: the question rule and `## Decided`.
- `docs/design/DESIGN.md`: the Ticket page entry.

**Overlap:** on 2026-12-30 `backlog-page.component.ts` and `chat-pane.component.ts` had someone else's uncommitted changes (marking a planning chat as read). Land those first.

## Done when

- The T-34 reply and its three choices show in full, with no scrolling, at 1280×800.
- A planning question with choices arrives as the amber list, in a real planning run.
- `@` adds a file and an agent in Start, in Planning and in the Ticket view, and Claude receives both. Also checked on a remote workspace.
- Apart from the three differences above, the planning chat and an ordinary Claude tab look and act the same side by side.
- Other Claude tabs are unchanged.
- Opening the ticket, editing Done when and closing it leaves the question and any half-typed answer as they were.
- The page never switches view while the message box holds text.
- Checked in the running app: Dark and Light, a normal and a 640px window, keyboard only, reduced motion.

## Left to the builder

How the message box is split out of the chat pane, test updates.
