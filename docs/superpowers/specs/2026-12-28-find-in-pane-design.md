# Find in pane (⌘F): design

Status: approved by the owner, 2026-12-28 (look: option B).

## Intent

Find text in what an agent or terminal has printed, without scrolling for it.

## Behaviour

- ⌘F turns the focused pane's status line into the find bar: search icon, field, count, ↑, ↓, ×. Nothing is covered and the terminal does not resize. Mock: `docs/design/find-in-pane-mock.html` (option B).
- Plain text, ignoring case. Results update while typing. The first match shown is the newest; Enter goes to the next older one, ⇧Enter back, both wrapping. ↑ is older, ↓ newer.
- The count reads "3 of 4", numbered from the top, or "No matches".
- ⌘F again selects the text in the field. Esc or × closes, clears the highlights and puts focus back where it was. The pane stays scrolled to the match.
- Other matches get a grey wash; the current one is inverted (`text` on `pane-bg`).
- **Chats:** searches messages, thinking, commands, tool results and diffs, collapsed or not. Going to a match opens what it is in; closing find folds it again, except where the last match is. A match stops the chat from following new output.
- **Terminals:** searches the history hmux holds (10,000 lines). In a full-screen program, or with the native terminal off, only the visible screen can be searched and the count says "on screen".
- One find per pane; switching tabs closes it. New output updates the count without moving the view.
- With the board, Git, Files or settings on top, ⌘F does nothing.

## Non-goals

Searching every tab at once, regular expressions, match case, replace, tmux's older history, the text a tool result was already cut from, the subagent and background-task panels.

## Approaches

1. **One bar, two searchers (chosen).** The bar lives in `hmx-agent-cell`; the terminal and chat panes each implement find, next, previous and clear. Terminals search xterm's buffer and mark matches with its decorations. (Planned with `@xterm/addon-search`; dropped while planning: it cannot invert the current match's text colour, and it counts only the first 1,000 matches from the top, so the newest could be missed.) Chats search the conversation's data, open the block a match is in, and paint it with the CSS Custom Highlight API, so the rendered messages are not altered.
2. **Search only what is on the page.** Less code, but silently misses collapsed tool output.
3. **Search in the backend (tmux `capture-pane`).** Reaches 50,000 lines and works with the native terminal off, but matches must be mapped back onto what the window shows, and chats need their own search anyway.

## Notes for building

- xterm decorations need `allowProposedApi` and take plain #RRGGBB, so the wash is mixed per terminal theme.
- At most 2,000 matches, those nearest the current one, are painted; all are counted.
- The Custom Highlight API needs Safari 17.2's web view. Without it, the block holding the current match gets the wash instead.
- While a match in collapsed content is current its block is held open; stepping away folds it again.
