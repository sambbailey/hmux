# One-page ticket: design

> The page itself is now three views: see `2026-12-30-planning-page-design.md`, which says what it replaces here.

Status: approved by the owner 2026-12-28 (flow A, with the ⌘K part). Replaces the ⌘K capture box, layout 2C and M1 in `2026-12-21-planning-tab-design.md`.

Canvas: https://claude.ai/artifact/MP2oz12UwteEdaYh8bZhM7 (section A, frames A to A14; "A · Try it" is clickable). Flows B and C on the same canvas were not picked.

Lines marked **(call)** are choices made while writing this up, not things the owner said.

## Intent

Making a ticket should feel smooth, solid, minimal and complete, in hmux's own style, whether the owner plans it with Claude or writes it by hand. The New ticket modal didn't feel right and moving planning into a tab only half fixed it: you still write in a ⌘K box, then land in one of two different layouts depending on ↵ or ⌘↵.

## Goals

- One place to write a ticket: its tab. The page is the ticket.
- No mode to pick. Write in the page, tell Claude in the box below it, or both, in any order.
- Nothing jumps: the same page from blank to plan ready, with one primary button in one spot.
- Nothing typed is lost.

## Non-goals

- Planner model, plan storage, plan grounding checks, the build and review pipeline.
- Tickets that are not in Backlog, except as "After Start" says.
- Epics and sub-tasks beyond showing them as the plan shows them today.

## Anti-goals

- A second place to write a ticket (a modal, a capture box, a form).
- More than one primary button, or a primary button that moves.
- Hiding something Claude said that the owner needs to read.

## The page

One centred column (max 720px **(call)**), scrolling; Claude's box docked under it at the same width.

- **Bar:** `T-n`, status word, `⋯`, the primary button, close. The title is in the page, not repeated in the bar. Status: `New ticket` → `Saved draft`; `Queued` once it is in the queue.
- **Page:** title, detail, Done when. Always plain editable fields, no click-to-edit. Design and Plan sections appear only once written; no "Claude will write this" placeholders. Screenshots show as today's strip under the detail **(call)**. "Open mock" stays with the Design section **(call)**.
- **Keys:** ↵ in the title moves to the detail. ⌘↵ presses the primary button from anywhere on the page, but not while the message box holds unsent text **(call)**.
- **Primary button:** `Start`, or `Approve and start` once there is a plan. Disabled with no title and while Claude is working. A `Start` that has to wait for a slot shows today's queue message in the line above the box and disables the button **(call)**. An approved ticket that has to wait goes to today's ticket view, as now.
- **⋯ menu:** `Queue for later` (today's Mark ready; only for a parked draft with no plan, because the scheduler never starts an unapproved plan) and `Delete ticket` (confirms, as today).

## Saving

- New ticket opens a blank tab and creates nothing. One blank tab per workspace; asking again focuses it **(call)**.
- The ticket is created, parked so auto-start never takes it, at the first pause in typing (about 600 ms) or when a field loses focus **(call)**. From then on edits save the same way. The tab turns into the ticket's tab without losing focus, caret or typed text.
- Detail typed with no title: the title comes from its first line (`ticketTitle`) and shows in the title field **(call)**.
- Clearing the title of a saved ticket puts the last saved title back on blur; a ticket always has one **(call)**.
- Closing a tab with nothing in it leaves nothing behind. Closing one with unsaved words saves first.
- Unsaved words, including text left over from the old ⌘K box, are kept per workspace as today and open in the blank tab **(call)**.
- Editing a queued ticket, or planning it with Claude, takes it out of the queue: it reads `Saved draft` again and auto-start can't take it mid-sentence **(call)**. If the scheduler got there first, the unsaved words are kept and open in the blank tab.
- A failed save keeps the text on screen and says so in the line above the box, with Try again **(call)**.

## Claude

- **Box, before planning:** "Or describe it to Claude" with `Plan with Claude`. Enabled when the box or the title has text. ↵ plans, ⇧↵ is a new line. Image and mic buttons; hold ⌥Space to dictate, as in the box today.
- **Blank page:** the message becomes the detail, screenshots go on the ticket, and the title reads "Naming…" until Claude names it (today's `naming`).
- **Ticket with words already:** the message goes to Claude with the ticket, and the written fields stay.
- **While planning** the box is the ordinary chat message box, queueing included. One line sits above it: what Claude is doing with time and Stop, "Claude has a question", "Plan ready", or "Claude couldn't start. Your ticket is saved." with Try again.
- **Questions with choices** are rows joined to the top of the box; pick one or type an answer. Every kind of question the card handles today still works (several questions, multi-select, skip). Permission requests show in the same place **(call)**.
- **Claude's latest reply** shows above the box, scrolling past about 40% of the pane height, and folds away when the owner starts editing the page. Older messages stay behind Show chat. (Owner, 2026-12-28; not drawn on the canvas.)
- **Show chat** opens the whole conversation above the box, same height limit; Hide chat closes it.
- The planner is reused if one exists, as today. Closing the tab leaves it running, as today.

### Editing while Claude plans

Today the ticket is locked while Claude plans. Now both can write, and the owner's words win:

- Claude never replaces a field the owner changed after Claude last read the ticket. That edit is refused with the current text, so Claude re-reads and tries again. The check belongs in the runtime, where both edits land.
- A field with the caret in it is never replaced on screen. If Claude did change it, the new text appears on blur, unless the owner typed, in which case the owner's text is saved.
- Claude renames a ticket only while it is "Naming…". A title the owner wrote stays unless they ask. The planner prompt needs this line; today it always sets a title in its first reply.
- Editing after the plan is ready doesn't undo the plan. The owner asks for a change if the plan should follow **(call)**.

## Starting

- `Start` with no plan works while a planner is open and idle, and stops that planner, as it does today.
- If Claude has saved a design or mock but no steps yet, `Start` passes them to the building agent **(call)**. Today only an approved plan does, so they would be dropped silently.
- **After Start:** the tab shows today's In progress ticket view. Frame A6, which keeps the same page, is not part of this work; restyling the In progress view is a separate job. (Owner, 2026-12-28.)

## ⌘K and the board

- ⌘K → **New ticket** opens the blank tab with the caret in the title. So do the board's New ticket and + buttons.
- Typing anything else adds two rows under any matches, headed New ticket: **Write "…"** opens the tab with the text as title; **Plan "…" with Claude** (⌘↵) opens it with Claude already planning. ↵ always runs the highlighted row, so it still switches agents and runs commands first.
- The two rows are hidden when the text is the start of any result's name, and when the workspace has no board.
- Esc closes the palette and changes nothing.

## Small windows

This work is Mac only (owner, 2026-12-28): no phone layout, and frames A9 to A11 and A14 are not built; phones are the iPhone app project. In a narrow window nothing is cut off: the bar never pushes a button off screen, the status word truncates first, ⌘K stays inside the window, and a question's choices drop their notes.

## Approaches

- **A · One page (picked).** No mode, nothing moves. Costs the most: chat gets less room, and hand edits during planning need a rule.
- **B · One box in the tab, then chat and draft split.** Closest to today and least work, but the layout still jumps.
- **C · Ticket with a Claude column.** Chat always visible, but busiest and tight in small windows.

## Removed

- `hmx-new-ticket` and its ⌘K capture. Capture mode stays for Add command.
- The 2C split, the three stage dots, the solo/plan modes of `hmx-ticket-doc`, and the Mark ready / Delete / Plan with Claude buttons in the bar.

## Constraints

- `docs/design/DESIGN.md`; theme tokens only; shared CSS in `ui/src/styles.css`; component CSS ≤ 7 kB. Reuse the chat pane's message box, queue and question card rather than writing second ones.
- Build as drawn; look at it in the running app at a normal and a narrow window size before calling it done.
- Ticket tabs stay in `TicketTabsService`. Tabs are keyed by ticket number today, so the blank tab needs a stand-in key; it survives a reload only if it holds words **(call)**.

## Runtime changes this needs

1. Refuse a planner edit to a field the owner changed since the planner's last read.
2. `ticket_update` can add and remove screenshots; today only create takes them.
3. None after all: the owner's first message is sent as an ordinary chat message once the planner is open. Folded into the opening brief it would be hidden in the chat and left out of the building agent's planning notes.
4. None after all: a started ticket already stops its planner.
5. Planner prompt: keep the owner's title.
6. A queued ticket can be parked again; today `ticket_ready` only goes one way.
7. The building agent gets a saved design and mock without an approved plan.

## Left to the builder

Component split, how the chat pane is slimmed or shared, the shape of the "last read" check, autosave plumbing, motion within DESIGN.md's 120 to 160 ms, test updates.
