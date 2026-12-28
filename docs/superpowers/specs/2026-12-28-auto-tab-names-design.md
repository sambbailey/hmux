# Tabs named after the work: design

*2026-12-28 · status: approved by the owner in chat 2026-12-28; facts marked † were corrected while planning*

## Intent

Every Claude tab is called "Claude", so a row of them can't be told apart. A tab should carry a short name for the change the owner asked for.

## Behaviour

- **Claude tabs (chat):** take the title the adapter sends (`session_info_update`), after a turn ends.
- **Claude Code tabs (terminal):** when a turn ends, take the title Claude Code wrote in its session file.
- **Before the first title:** the default name: "Claude", or "agent N" in a terminal tab †.
- **The owner's names win:** a tab the owner renamed is never auto-named. Nor is a tab created with a name (tickets, reviewers, planners, subagents, teammates).
- **`/clear`** puts the default name back until the next title.
- **After `/clear` in a chat tab** the adapter (0.113.0, checked live) sends the old title again and never a new one. hmux ignores it and reads the new conversation's title from the session file Claude Code started: the first one in the same folder, made since the `/clear`, that opens with it.
- **While the owner is typing a new name**, an arriving title leaves the field alone.
- **Later titles:** the tab follows a changed title. In chat tabs the adapter titles a conversation once †, so the name stays until `/clear`, `/rename` or a handoff to a new session.
- **Length:** at most 80 characters (`MAX_AGENT_NAME`; first 40, which cut ordinary titles where there was room), cut at a word, ending in "…". Where a name shows, the UI shortens it to the room there.
- **Existing tabs** still on a default name are named after their next turn.

## Non-goals

- No layout or styling change; the name shows wherever the tab name shows now.
- No model call by hmux.
- Cursor tabs, plain terminals, and Claude started by hand inside a plain terminal keep their names.
- No setting to turn it off.

## Approaches

1. **Use Claude's own titles (picked).** Costs nothing extra. Names arrive after the first reply, in Claude's wording.
2. **A separate Haiku call per tab.** Sooner and in our wording, but spends tokens on something Claude already does.
3. **First words of the message.** Instant, but gives names like "with the sidebar and collapsed to".

## Known limits

- When Claude can't make a title, the adapter sends the first message instead; the tab shows that, shortened.
- `hmux` commands that find a tab by name must use the new name; ids don't change.
