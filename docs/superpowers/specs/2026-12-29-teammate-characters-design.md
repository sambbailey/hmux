# Teammate characters: design

*2026-12-29 · status: approved by the owner 2026-12-29*

Mocks: `docs/design/teammate-icons-minimal-mock.html` (style C1, One colour) and `docs/design/teammate-lead-chat-mock.html` (option 2, Lines and party).

## Intent

Teammates stay with their lead between tasks, but look like any other tab with a coloured dot, and the lead's chat hardly shows them. The owner wants them to look like lasting members of a team: each with an icon for its job, "like a games icon", minimal, and present in the lead's chat.

## Goals

1. Every teammate has a small pixel character for its job, the same everywhere it appears.
2. The lead's chat shows who is on the team, how each is doing, and when they join or exchange messages with the lead.
3. Teammates are visible with the sidebar collapsed (today they are hidden there).

## Non-goals

- Teammates that outlive their lead. Their lifetime does not change.
- Turning Agent teams on by default. It stays an opt-in setting.
- Plain subagents and reviewers. They look and work as today.
- The iPhone app.
- Animated or custom characters.

## Anti-goals

- The lead's chat filling up with teammates' text. A message is one line until it is clicked.
- A colour that can be read as a status. Status is always the corner dot.

## Design

"My call" marks what the owner has been told or will read here for the first time, rather than asked for.

### Characters

- A 10×10 single-colour pixel drawing: a head with two eyes and one piece of headgear. The grids and hues are in the first mock.
- Jobs: Frontend (beret), Backend (horned helmet), Tests (goggles), Docs (wizard hat), Security (hood), DevOps (hard hat), Design (crown), Data (antenna). Any other job: the plain head in `--text-2`, no headgear (my call).
- 20px in lists and lines, so each pixel is 2px and stays sharp.
- Two teammates with one job share a character; their names tell them apart (my call).
- Hues go through the existing `--ident-strength`, so light themes tone them down. Each must reach 3:1 on the sidebar and chat grounds in all fifteen themes. They replace today's `MEMBER_COLORS` dots.

### Choosing the job (my calls)

- `spawn_agent` gains an optional `job`, one of the eight, offered only with Agent teams on. The lead is told to set it for teammates. It is ignored for a plain subagent; an unknown value counts as none.
- With no `job`, hmux matches whole words in the teammate's name ("api-tests" → Tests, "ui" → Frontend). A word for tests wins, else the first match in the name; no match gives the plain head. This also covers teammates that exist already and those of terminal tabs, which only have a name.
- The owner can change it: right-click the teammate, Character, pick one of the nine. The choice is saved and wins over the lead's job and the name. Teammates of terminal tabs have no such menu, because hmux does not store them.

### Sidebar and Overview

- The character replaces the coloured dot, with a 7px status dot at its lower right corner: working (pulsing), idle, needs you, stopped. Time and `!` stay where they are.
- Collapsed sidebar: teammates show under their lead as characters, with the usual label on hover. A folded terminal-tab team stays folded; Claude-tab teams have no fold and get none.
- A closed teammate's chip shows its character at 55% opacity, without a dot.
- Both lists draw tabs with `hmx-side-tab`, so Overview's open list changes with it (Claude-tab teammates only: it does not list terminal-tab ones, and that stays). Reviewers keep their dot and stay hidden on the rail.

### Lead's chat: lines

Centred lines in the style of `hmx-agent-line`, with the character before the name:

| What happened | Line | A click opens |
| --- | --- | --- |
| The lead started teammates | "⟨⟩ Frontend ⟨⟩ Backend joined"; starts in a row share one line | their briefs, each under its name |
| The lead messaged one (`message_agent`, `team_message`) | "Messaged ⟨⟩ Frontend" | the message |
| One messaged the lead (`team_message`), or answered a turn the lead started | "Message from ⟨⟩ Backend" | the message |
| One's turn failed | "⟨⟩ Backend did not finish" | the reason |
| The lead shut one down (`stop_agent`) | "⟨⟩ Backend left" | nothing |

- A call that fails stays an ordinary tool row, so errors are not hidden.
- Messages between two teammates stay hidden in the lead's chat, as today; they are in the teammates' own tabs. So do notes about what the owner typed to a teammate, and its answers to turns that the owner or another teammate started (my call).
- Task-list, roster and waiting calls stay tool rows. An answer that is itself the result of a waiting call stays in that row. A message that hmux adds to the result of some other call does get its line, right after that row, so a busy lead's chat misses none.
- Older conversations gain the lines when reopened, except "replied" notes, which don't say who started the turn and stay hidden. A line about a teammate that has since been removed still shows, with the character its name gives.

### Lead's chat: party

- In the bottom line, after the status text and before the subagent names: each teammate's character with its status dot, then its name, in the order they joined. One that needs you also gets an amber `!`.
- Always there while the team has members, also when the lead is idle. Teammates that were shut down or closed leave the party and return when they start again. Closing one with × is therefore saved, as the lead's `stop_agent` already is: after a relaunch it is still a chip, and it becomes a tab again when it next starts (my call; today it comes back as a tab after a relaunch, and stays a chip when the lead messages it).
- A click opens the teammate, exactly as its tab does. Hover shows a tooltip with its name and state; it does not lay its work over the chat, as subagent names do, because a teammate has a tab.
- Too narrow: the teammates' names go first, all at once, then subagent names go behind their "+N". Characters stay; past eight the rest go behind a "+N" of their own, never one that needs you.
- The Tasks button stays where it is.

### Elsewhere

The character also stands in for the agent icon in the teammate's own chat header, ⌘K, the @ list and Overview's cards. Toasts have no agent icon today and get none.

## Constraints from the code

- Teammate data: `AcpAgentInfo` (`hmux-core/src/store.rs`) gets the job and the owner's choice, both optional, so saved state from before still loads. `AcpSubagentDto` and `AgentDto` carry the resulting job to the UI. Terminal tabs' `TeammateDto` has only a name.
- What teammates say to the lead reaches it in two ways. With a prompt it becomes `note` blocks, which `transcript-view.ts` drops unless `agentNote` recognises them. A teammate's own message reads `[Teammate "x" says: …]`; its turn's answer reads `[Subagent "x" replied: …]`, the same words as for a plain subagent. The lines must not appear for plain subagents, and only for turns the lead started, so the note must say both. Added to a tool result (`acp_runtime/mcp.rs`, `subagents.rs`), it never becomes a `note` block today; it has to, live and on replay.
- `render_note` escapes and clips the text. A line shows what the lead was given, clipped.
- `chat-pane.component.ts` is at its style budget (~7 kB): the party is its own component.
- `SubagentNames` leaves teammates out on purpose; the sidebar's burner counts depend on that and must not change.
- Only `stop_agent` sets `ended`; the owner's × uses the generic stop, and "closed" lives in the UI's memory (`openSubTabIds`).
- A remote running an older hmux sends no job: the UI falls back to the name.

## Approaches

1. **Lines and party (picked).** The whole team at a glance, and the chat stays readable. Cost: one more thing in the bottom line.
2. **Lines only.** Smallest, but who is on the team scrolls away.
3. **Group chat.** Teammates speak in full in the lead's chat. Liveliest, but a busy team buries what the lead says.

For the icon: line icons, class crests, full-colour pixel characters, grey and smooth versions were drawn. The owner picked one colour, minimal.

## Design system

`docs/design/DESIGN.md` gets a Teammate character and a Party pattern, and "Neutral first" names teammate characters as an exception beside file icons.

## Testing

- Rust: job stored, defaulted, ignored for subagents; saved state without it loads; the owner's choice wins.
- Rust: who started a turn is kept in the note; notes in tool results become blocks, also on replay; closing with × survives a relaunch and clears on the next start.
- UI: job from name; each line, merged joins, failed calls left as rows, nothing for plain subagents or peer copies; party order, states, narrow widths and "+N"; collapsed sidebar shows teammates and not reviewers; theme contrast check.
- By eye in the running app: a real two-teammate team, desktop and narrow window, dark and light, sidebar open and collapsed.

## Left to the builder

Component names, the word list for matching names to jobs, how the job travels in the tool row, and how a note says who sent it and who started the turn.
