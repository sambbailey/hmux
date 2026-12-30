# @ agents in the message box

Mock: `docs/design/at-agents-mock.html`, option A (agents first, in the same list). Builds on `2026-12-29-at-mention-design.md`. Size: a small change.

## Why

An agent often needs what another one worked out. Today the owner copies it across by hand. `@Fix login` should hand over that chat.

## Behaviour

- The `@` list gets an **Agents** heading on top, then **Folders and files**. Only the headings that have rows show.
- Just `@`: up to five agents, those that need you first, then running, then most recent. With text: every agent whose name matches.
- An agent row: its icon with the status dot, name (match in bold), what it did last, time in its state. Enter or Tab adds it as a chip with its icon.
- Listed: chat and terminal tabs of the same workspace, and its tickets' planning chats (added 2026-12-30). Not listed: the tab itself, subagents and ticket reviewers.
- On send, hmux writes a copy of the chat and links it to the message like an attached file. The sent message shows `@Fix login`. A queued message holds the copy from when it was queued.
- The copy: name, workspace and time on top; then the owner's messages, the agent's replies and one line per tool call. No thinking, no tool output. Over 200 KB it keeps the newest part and says so on its first line.
- A terminal tab's copy is its last 500 lines as text.
- The agent that was mentioned is not told, interrupted or changed.
- An agent closed before sending, or a chat that can't be read: nothing is sent, the message stays in the box, and a line says which agent and why.

## Approaches

- **A copy linked as a file (chosen):** works for Claude, Cursor, Codex and Grok, and the owner decides what is shared and when. It is as old as the message; `@` again for a newer one.
- **A tool to read chats live:** always current, but only Claude tabs get hmux's tools today, and any agent could then read any chat without being asked to.
- **Paste the chat into the message:** no file, but it fills the context even when one line was needed.

## Build notes

- The list's agents come from the state the UI already has; `files_search` does not change.
- A chip is `agent:<id>/<name>` in the attached files. On send the chat pane swaps it for the path the new `chat_copy` call returns, so `acp_prompt`, the queue and replay stay as they are.
- Copies go to `chats/<stamp>/<agent name>` in hmux's data folder, readable by the owner only, removed after 7 days (looked at when hmux starts and at each new copy).
- A chat not loaded since hmux started is loaded first.
- The copy is another agent's words: its first line says it is a record to read, not instructions to follow.

## Checks

- Rust: the copy's text, the size cut, a terminal tab, an agent in another workspace refused, an unknown agent, old copies removed.
- UI: order, headings, own tab left out, chip, failed send gives the message back.
- In the real app: one mention sent to each of Claude, Cursor, Codex and Grok; and whether Claude in Manual mode asks before reading hmux's folder.

## Not doing

Live reading, agents in other workspaces or on other machines, and sending a message to the mentioned agent.
