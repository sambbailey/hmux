# Minimal subagents: design

*2026-12-26 · status: approved by the owner 2026-12-26*

Mock (private to the owner): https://claude.ai/artifact/6Lj9w2aMB4BphVLz8inFvo, row "G · Hover a name, see its work", with sidebar count 3 (Number). Earlier rows on that canvas are superseded.

Replaces the UI part of `2026-12-01-claude-tab-subagent-tabs-design.md` for plain subagents: they stop being tabs you can talk to.

## Intent

Subagents take too much room for something the owner only wants to watch. With the sidebar collapsed they vanish entirely; with it open they fill it with tabs, each with its own message box. The owner wants them shown working alongside the conversation, and nothing more.

## Goals

1. While subagents work, their names show in the line under the lead's message box.
2. The owner can see what any of them is doing without leaving the lead's chat.
3. The sidebar icon shows how many are working, collapsed or open.
4. A subagent that needs an answer is never missed.

## Non-goals

- Agent teams. Teammates keep their tabs and message boxes. (Designer's call.)
- Reviewer tabs (`reviewOf`), which share the subagent tab markup today. Unchanged.
- Cursor tabs, which have no subagents.
- Changing how the lead starts, waits for or messages subagents.

## Anti-goals

- Looking at a subagent must never start, restart or keep alive its process.
- No permission or question may end up somewhere the owner cannot see it.

## Design

"Claude tab" is the chat tab (`AgentKind::Acp`); "terminal tab" is Claude Code in a terminal.

### Bottom line (Claude tabs)

The line that shows `Pondering… (1m 20s)` and `esc to stop` gains the subagent names:

`Pondering… (1m 20s)   • Read the auth flow   • Reproduce the flake   ✓ Check CI history`

- Working: pulsing dot. Finished: green check, muted name. Needs you: amber `!`.
- Order: the order they started. A name does not move when its state changes.
- Finished names go 2 minutes after finishing, or on the owner's next message to the lead if that is sooner. A failed one stays until that message; one whose work is on screen (hovered or pinned) stays while it is.
- Background subagents can outlive the lead's turn, so the line stays while any works, even when the lead is idle.
- Names that do not fit collapse into `+N`, which opens a list (`.hmx-pop`). One that needs you is never hidden in `+N`.
- No subagents: the line is exactly as it is today.

### Seeing the work

- Hover or keyboard focus on a name: the chat area shows that subagent's transcript, read-only. Moving away returns to the lead's chat at the same scroll position.
- Click: it stays. Clicking the status text (`Pondering…`) returns. Clicking another name switches.
- The status text is empty when the lead is idle. While a subagent is pinned it then reads `Back to chat`, so there is always something to click.
- The message box always goes to the lead, including while a subagent is shown. Its draft is untouched.
- `esc` still stops the lead, as today.
- Right-click a name: menu with Stop, for that subagent only. Not in the mock; without tabs there is no other way to stop just one.

### Sidebar

- Plain subagents have no tabs or chips under a Claude tab.
- The lead's icon carries a small number: how many are working now. It rolls when it changes; with Reduce Motion it just changes. Zero shows nothing.
- If any needs you, the amber `!` takes the number's place.
- hmux can also draw the tabs in the title bar instead of the sidebar. Same rules there.
- The number is part of the tab's accessible name ("Fix login tests, 2 agents working").

### Needs you

Today a subagent's permission card appears in its own tab. With no tab, it must move:

- Permission and question cards from subagents show in the lead's chat, headed with the subagent's name. The answer goes to the subagent, not the lead.
- Several can be open at once, each its own card, oldest first.
- Cards stay visible while a subagent's work is being shown.
- Banners, toasts and notification entries that point at a subagent open its lead.

### Terminal tabs

- The sidebar icon gets the same number.
- Their chips and read-only panel stay as they are for now. Their bottom area is the terminal, so the names need a different spot, which has not been drawn. Removing the chips first would leave no way to see the work.

## Constraints from the code

- `hmx-chat-pane` has a `readOnly` input, but do not reuse the pane for the hover view: on init it calls `acpResume` for a stopped session. Read the blocks (`acpBlocks`) and render them with `hmx-transcript-blocks` instead.
- hmux stops an idle subagent shortly after it finishes (`tidy_due`), and used to delete it once the lead's run was over. It now deletes it only after the owner's next message to the lead, so its blocks stay readable until then. After a relaunch they are gone until the session is resumed, so finished names do not come back after a relaunch.
- `tidy_due` spares the focused agent. A hovered or pinned subagent must not be reported as focused.
- `AcpSubagentDto` already has `running`, `needsYou`, `teammate`, `ended`; terminal tabs have `SubagentDto.running`. The count needs no new backend data.
- The mock's `Agent(Read the auth flow)` rows in the chat are illustrative. In Claude tabs the lead calls hmux's own `spawn_agent` tool, and rows show the tool name they are given, so the real rows may read differently. This design does not change them.
- The lead already rolls up "needs you" from its subagents, and its Finished banner already waits for the last one. Keep both.
- Selecting a subagent today fills its lead's cell (`shownChild`). Every route that selects a plain subagent (palette, banners, notifications, saved selection) must land on the lead.
- Subagents the owner typed to before this change are treated like any other.
- Component styles have a ~7 kB budget and `chat-pane` is at it: put the names line in its own component.

## Approaches

1. **Names in the existing bottom line, hover to look (picked).** Adds no new surface and works with the sidebar collapsed. Cost: hover is easy to miss, so click and keyboard focus must work too.
2. **List inside the chat.** Always readable, but scrolls away and adds rows to every conversation.
3. **Side column.** Shows the most, takes the most room; the opposite of what was asked.

For the sidebar count: orbiting dots and bars were also drawn. The owner picked the number.

What is given up: the owner can no longer correct a subagent directly, only through the lead. The notes that tell the lead what the owner typed to a subagent then matter for teammates only.

## Testing

- Angular: names line states, order, overflow and clearing; hover, focus, click and return; draft and scroll position kept; count and `!` on the icon; teammates and reviewers unchanged.
- A test that showing a stopped subagent never calls `acpResume`.
- Cards: a subagent's card appears in the lead's chat and answers the subagent; two at once.
- By eye against the mock, in dark and light, collapsed and open sidebar, and a narrow split.

## Left to the builder

Hover delay, how the shown subagent is labelled at the top of the chat area, how cards are routed to the lead's pane, and whether the now unused "type to a subagent" backend path is removed or left.

## Decided with the owner's approval

1. **Old finished work.** Today a finished subagent's chip reopens its conversation at any time. Here its name goes at your next message, and the work can no longer be opened. Accepted for the first version; the lead's chat keeps the result it was given.
2. **Terminal tabs.** Ship Claude tabs first, then draw a spot for the names in terminal tabs.
