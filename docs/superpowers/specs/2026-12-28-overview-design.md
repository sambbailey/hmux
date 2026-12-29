# Overview: every workspace and agent on one screen

Status: replaced 2026-12-29 by [the sidebar](2026-12-29-overview-sidebar-design.md). Approved by the owner 2026-12-28.
Mock: option A on the [canvas](https://claude.ai/artifact/AtuERVFw6cj9xsNMzKeE1f#artboard-Main).

## Intent

The owner asked for one space that shows all workspaces with all agents. Today that takes switching workspaces, or ⌘K and the workspace menu, which are lists that close once you pick something.

The owner has not said which moment they want it for. This design assumes both: seeing the state of everything at a glance, and dealing with what needs them without leaving the screen.

## Goals

1. Every workspace and its agents on one screen, each workspace always in the same place.
2. See which agents need you, are working, have gone quiet or are done, without a click.
3. Answer a simple question on the spot.
4. Read and message any chat agent beside the wall, without leaving it.

## Non-goals

- Live output from every agent at once (option C).
- Typing in a terminal from Overview.
- Board, Files, Git, or moving tabs between workspaces.
- The iPhone app.

## Anti-goals (a failure even if it "works")

- An answer that reaches the wrong question.
- Looking at an agent starts, resumes or resizes it.
- Boxes that change places when an agent's state changes.
- Usage from separate accounts added together.

## Approaches

| | Approach | Trade-off |
|---|---|---|
| **A, wall (picked)** | A box per workspace, one row per agent, a side panel on click | Closest to the request. One line per agent until you open it. |
| B, inbox | One list by urgency, with the chat beside it | Quick for clearing questions. Workspaces become a label, and it repeats ⌘K. |
| C, live lanes | A row per workspace, a tile of output per agent | Shows the work itself. Tallest, and needs output from every agent. |

For a click, the owner picked the side panel over jumping straight to the agent's tab.

## Design

### Opening it

- ⌥⌘0, an "Overview" row pinned at the top of the workspace menu, and "Open Overview" in ⌘K. ⌥⌘0 is unused in `shortcuts.ts`, which matches only digits 1–9.
- It covers the workspace as Board and Git do. The title bar's workspace switcher reads "Overview"; tabs, sidebar, and the Git, Files and Board buttons are hidden. There is no second heading.
- ⌥⌘0 again, or Esc with no panel open, goes back to where you were. hmux never starts on Overview.

### The wall

- One box per workspace in the saved order, Home first. Boxes are dealt left to right into 3 columns (2, then 1, as the window narrows), so a box's place depends only on the order and the width there is: the window's, less the side panel's. (Changed 2026-12-29 with the wider panel.)
- Box header: name (opens the workspace), the machine if it is not this Mac, and + (the new-tab menu for that workspace).
- Rows follow the sidebar's order: agents, then terminals. Teammates and reviewers have rows, after their lead. Plain subagents are the lead's burner dots, with today's list on hover. A ticket's planning chat is left out unless it needs you, as in ⌘K.
- A row has the agent's icon with its usual status mark, name, time, and one mono line with its last action.
- A workspace with no tabs shows only its header.
- Filters: All, Need you, Quiet, Working, Done, each with a count, and a text filter on agent and workspace names. Boxes stay put; one with no match says "None here".

### Rows that need you

The row turns amber with its question. What it offers depends on the question:

| Question | In the row |
|---|---|
| Permission in a chat tab | The options the agent gave |
| One question with a single choice, in a chat tab | Its choices, and Other… when offered, which opens the panel |
| Several questions, multiple choice or free text, in a chat tab | Answer…, which opens the panel |
| Ticket approval | Approve, and Request changes…, which opens the ticket |
| Ticket plan change | Review…, which opens the ticket. Approving rewrites the plan, so it is never approved from one line. |
| Other ticket question | Answer…, which opens the ticket |
| A terminal tab's own prompt, Claude Code included | The reason, when known, and Open, which goes to the tab. hmux has no question card there to answer. |

- **A ticket's question has its own row** at the top of its workspace's box: the ticket's ID and title, then the question. A ticket can wait with no agent tab left, so it cannot hang on an agent's row. If its agent does have a tab, that row stays as it is and is not amber for the same question. "Need you" counts the ticket once. The row goes when the question is answered.
- **A plain subagent's question** turns its lead's row amber, led by the subagent's name.
- **Several at once** under one row: the longest-waiting shows, with "+1 more". Answering it shows the next.

- An answer names the exact question it is for. If that question is already closed, the row says "Already answered" and nothing is sent.
- While the agent's panel is open, the buttons are only in the panel.

### The side panel

- A click on a row opens it on the right, 40% of the window wide (at least 440px); its edge drags and the width is remembered. The wall takes the columns that fit beside it. (Was 440px; changed 2026-12-29: too narrow in a wide window.) Another row swaps it. The same row, × or Esc closes it. Below 900px it covers the wall.
- A double-click, or "Open in workspace", goes to the agent's tab.
- **Chat tabs:** the app's own chat, question card and message box.
- **Terminals and commands:** recent output as text, refreshed while open, read-only. It must not attach: a 440px attach would resize the agent's real terminal.
- **Subagents:** picked from the dots' list, their work read-only, with a back arrow to the lead.
- An agent that is not connected stays unconnected when its row is opened. When it has a saved conversation the panel offers **Load conversation**, which connects it; sending a message does too. (Changed when the plan was approved: only a connected agent can hand over its conversation.)
- Esc goes one step back: a subagent to its lead, then the panel closes. It never stops the agent, as it does in the agent's own tab; Stop is its button. (Added when the plan was approved.)
- Showing an agent in the panel counts as viewing it, as opening its tab does: its Done clears and its alerts are read. The wall alone does not count, and alerts then behave as they do over the Board.

### Usage in the title bar

- One figure per account: icon, ring and session percent. Claude always; Codex and Grok when this Mac has an agent of that kind and its limits are known. Cursor reports none.
- Colours follow the current meter: amber, then red, by how full the account is. Claude also keeps its forecast, "out 21:36".
- Hover opens the usage card with every account: its windows, reset times and how many of this Mac's agents use it.
- **This Mac's accounts only.** hmux ignores a remote machine's usage events today, and that machine may use another account. When a remote is connected the card says "This Mac". Remote usage is a separate piece of work.
- Outside Overview the meter follows the open tab, as now.

### Look

Tokens and shared classes only, so all themes work. The selected row is shown by fill, not an outline. The mock is dark only: check Light and one other theme in the running app.

## What the code has today

- Workspaces, statuses, times, heats and subagents are already in the UI for every connected machine.
- `open_questions` and `answer_open_question` are on master, built for the iPhone. They cover chat tabs and tickets, and refuse a late answer. The Mac app cannot call them yet, and has to ask each connected machine itself. An agent's entry has a label but no agent id, which a row needs: add it. Ticket entries have no agent and need none.
- The last action exists only for subagents (`agent_activity`). Chat tabs have it on the server (`AcpRuntime::last_action`), but nothing sends it for the main agent. Add one read-only call for all agents, used only while Overview is open. Terminal tabs show their status in words instead.
- `ChatPaneComponent` resumes an agent that has not started as soon as it is drawn. The panel needs it not to.
- `set_focused_agent` marks an agent viewed only when nothing covers the tabs, and Overview counts as covering them, like the Board. Marking alerts read is separate code in the UI (`readOnScreen`). Both must learn about the panel. It also makes the agent its workspace's remembered tab, which is fine.

A remote with an older hmux lacks the new data. Its rows then show status words, and Open in place of answer buttons. A remote on the same version works like this Mac, answers included.

## Stages

1. **The wall.** Opening, boxes, rows, filters, burner dots. A click goes to the agent's tab.
2. **The side panel.**
3. **Answering in the row.**
4. **Usage per account.**

Each stage is usable by itself.

## Calls I made (owner to check)

- Home comes first, following your saved order. The mock had it bottom left.
- Terminal agents that need you cannot be answered from the wall, only opened. The mock did not show this.
- Usage covers this Mac's accounts only.
- An amber level comes before red, to match the current meter.
- A ticket's question gets its own row, separate from its agent's. The mock did not show this.
- Ticket questions that need typing, and plan changes, open the ticket.
- Opening an agent in the panel clears its Done.

## Left to the builder

Component names and split, how often last actions and terminal text refresh, the exact narrow-window widths for 2 and 1 columns, and arrow-key movement between rows.

## Tests

- A box keeps its place through every status change and filter.
- Answers: a permission and a single choice from the row; two agents asking at once, each getting its own answer; a lead and its subagent both asking; a ticket question with and without its agent's tab, counted once; a plan change that cannot be approved from the row; a question answered elsewhere first; a remote agent's question.
- Opening the panel on an unconnected agent starts nothing; on a terminal it does not change the terminal's size.
- Done clears on opening the panel, not on opening Overview.
- Esc closes the subagent list, then the subagent, then the panel, then Overview.
- An older remote: status words, Open, no errors.
- Usage: Claude alone; Claude and Codex; a remote connected; each colour level.
- In the running app: a wide and a narrow window, 1 and 20 workspaces, Dark, Light and one other theme.
