# Planning tab: design

Status: approved by owner 2026-12-21. Replaces the "Where the chat lives" call in `2026-12-09-plan-first-tickets-design.md`. Mock: `docs/design/planning-tab-mock.html` (layout 2C, icon A, write-it-yourself M1).

Superseded 2026-12-28 by `2026-12-28-one-page-ticket-design.md` for layout 2C, the ⌘K New ticket box and write-it-yourself M1. The planning tab icon and one-tab-per-ticket parts still stand.

Amended 2026-12-21 (owner): every board card opens in a tab and the quick-look modal is removed; writing a ticket yourself is M1; agent-made drafts open the same way.

## Intent

Planning a ticket with Claude happens in two different places today: the ⌘K New ticket dialog grows into a chat + plan card, and the board quick look bolts a planning chat onto its right side (⌘J), with an Actions list, "Changes from chat / Undo", a doubled title and a key-hint footer. They look different and feel heavy. The owner wants one simple, minimal place to plan: a tab.

## Goals

- ⌘K → New ticket: one text box. ↵ creates the Backlog draft, starts the planner, opens the ticket's tab, closes the palette. ⌘↵ creates it as typed (see Write it yourself).
- The ticket tab, while the ticket is being planned, shows layout 2C: chat left, draft right, half and half.
  - Draft column: meta line (`T-n · Draft`, stage as three dots + stage word on the right), title, Design, Plan steps.
  - **Approve and start** (⌘↵) sits under the plan, shown only once a plan exists; disabled while Claude is replying.
  - No top bar, no footer, no Actions list, no "Changes from chat".
- Sidebar: a ticket tab in planning shows the planning icon (real Claude logo + 8px "plan lines" badge, top-left, same pattern as the Claude Code `>_` badge) and the planner's status dot. Collapsed rail shows icon + dot only.
- Board: a ticket in planning is a dashed card with the Claude mark and "Planning". Click opens or focuses its tab instead of the quick look.
- After Approve, the same tab shows the ticket being built (today's ticket view in the tab).
- "Plan with AI" on an existing Backlog ticket opens its planning tab.
- **Write it yourself (M1):** the ⌘K box footer reads `↵ plan with Claude · ⌘↵ create as is · esc`. ⌘↵ creates a Backlog ticket from the text (first line → title via `ticketTitle()`, the rest → description) and opens its tab. The separate New ticket form (`ticket-draft` in ⌘K, ⌘E) goes.
- **Backlog ticket not being planned** (written by hand, or a draft an agent made): its tab shows the draft column alone, centred, max 720px: meta line (`T-n · Backlog` or `· Draft` for agent-proposed), title, Description, Done when, then **Start** (⌘↵). Title, description and done-when edit in place (click to edit, blur or ⌘↵ saves via `ticketUpdate`). **Plan with Claude** in the meta line opens the planner and the chat slides in on the left (2C).
- **Voice in ⌘K New ticket** (owner, 2026-12-21): the mic `.hmx-pill` sits at the right of the box's footer; hold ⌥Space in the box to dictate. Words stream in at the caret; Esc while dictating takes them back out (the box stays open); ↵ / ⌘↵ stop and create with the words so far.
- **Every board card opens its tab** (open or focus); the quick-look modal and its prev/next go. In Progress / Review / Done tickets show today's ticket view in page layout, minus its planning parts.
- **Ticket tab icon (R1):** every ticket tab gets an icon, so it shows on the collapsed rail. Planning tickets: the planning icon with the planner's status dot. Others: a quiet card-outline glyph (`text-2`) with a status dot from `ticketDot()` (idle Backlog, running In progress, needs-you Blocked, done Review/Done). Hover title `T-n title`.
- Things that pointed at the quick look (notification and toast clicks, needs-you rows, sub-task links, planner `focusAgent`) open the ticket's tab.

## Non-goals

- Changing the planner prompt, plan storage, grounding checks, Approve semantics or the build/review pipeline.
- Redesigning the ticket view for non-planning tickets beyond removing its planning parts.

## Anti-goals

- Two planning surfaces again (any planning chat outside the tab).
- New chrome in the tab (bars, footers, action lists).
- Accent used for stage or selection; colour beyond the Claude mark and status dots.

## Constraints

- `docs/design/DESIGN.md`, theme tokens only, shared CSS in `ui/src/styles.css`, component CSS ≤ 7 kB.
- Build as drawn in the mock; render and look before calling it done.
- Ticket tabs keep using `TicketTabsService` (per-workspace, persisted).

## Approaches

1. **Ticket tab with a planning mode (chosen).** Ticket tabs already exist, persist, and sit in the sidebar. The tab renders the 2C planning layout while the ticket is a Backlog ticket with a planner, and the normal ticket page otherwise, so "becomes the ticket's tab after Approve" falls out for free.
2. Unhide the planner agent as its own tab with the draft attached. Rejected: planners are hidden from the strip by design and close after Approve, so the tab would vanish.
3. Restyle the ⌘K / quick-look modal. Rejected: owner wants a tab.

## Removed

- `plan-dialog` split view (chat + `plan-card`) in ⌘K; the dialog keeps only the one-box capture.
- `plan-panel` on the quick look (⌘J), its "Plan with AI / Hide planning chat" rows and header button, "Changes from chat / Undo".
- The quick-look modal (`layout='modal'` paths of the ticket and review drawers, prev/next nav, board selection overlay).
- The ⌘K manual form (`ticket-draft` in the palette) and the ⌘E toggle.

## Builder calls (owner may correct)

- Preview tabs (a click that replaces the last unpinned tab) are left out for now; every click opens a normal tab.
- Delete and Mark ready on a Backlog ticket live in a quiet `⋯` `.hmx-pop` menu in the draft's meta line; nothing else from the old Actions list survives.
- ⌘↵ "create as is" makes a parked (draft) Backlog ticket so auto-start never takes it; Start starts it, ⋯ → Mark ready queues it.
- The board's "+" add button opens the same ⌘K New ticket box (its inline form goes with `ticket-draft`).
- Board cards: a ticket being planned shows the Claude mark + "Planning" and a dashed border; agent drafts keep today's "Draft" label.

## Left to the builder

- Component split (new planning-layout component vs. a mode inside `ticket-page`); reuse `chat-pane` and `plan-steps`, slim or replace `plan-card`.
- Where "in planning" is derived (Backlog + `planAgent`, not approved).
- Planning icon as a kind/badge on the existing agent-icon pattern.
- Board card dashed style and routing; focusAgent on a planner keeps opening its ticket tab.
- Test updates for removed paths.
