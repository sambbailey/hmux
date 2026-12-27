# Agent heat and burners: design

*2026-12-27 · status: approved by the owner 2026-12-27*

Mock: `docs/design/agent-heat-mock.html`, option B.

## Intent

With many agents running, every working one looks the same: a pulsing dot. The owner wants to see at a glance which are moving, which are slow and which may need a look, without clicking through them. The idea is a kitchen stove: simmering, boiling, burning.

## Goals

1. Each working tab's dot shows whether it is active, slow or quiet.
2. A lead's subagents each show as one small dot ("burner"), with the sidebar open or collapsed.
3. A quiet subagent can be found, and its work opened, from the sidebar.

## Non-goals

- An overview across workspaces (option D). It can come later on the same data.
- Activity history or graphs (option C).
- Notifications or sounds for quiet agents.
- Teammate and reviewer tabs, and plain terminals. Unchanged.

## Anti-goals

- Never say "stuck". hmux cannot tell a hang from a long build, only how long it has been silent.
- Quiet must stay weaker than needs-you: no row tint, no badge.
- Looking at an agent must never start or resume it.

## The heats

| Heat | When | Dot |
|---|---|---|
| Active | heard from in the last 15 s | `st-running`, 0.9 s pulse |
| Slow | silent for 15 s to 3 min | `text-3`, 2.8 s pulse |
| Quiet | silent for 3 min or more | hollow, `st-needs-you`, still |
| Needs you | as today | as today |

- A quiet tab's timer is replaced by `quiet 9m` in `st-needs-you`.
- Waiting for the usage limit is never quiet. It keeps its own dot and reset time.
- A lead silently waiting on subagents is not quiet while any of them moves: it takes the most recent activity of itself and its subagents.
- Reduced motion: no pulse. Colour and fill still tell the heats apart.

## Burners

- One dot per plain subagent still working or needing you, under the lead's name, in the order they started. A dot leaves when its subagent finishes.
- They replace the number on the lead's icon in the sidebar.
- The sidebar row fits 18. Beyond that a `+N` ends the row; quiet and needs-you ones are never folded into it. Collapsed: five per line, three lines, same rule.
- Hovering or focusing the burners opens a list (`.hmx-pop`): needs you, quiet, active, slow. Each row has its name, last action and time since it was heard from. Clicking a row opens that subagent's work, as its name in the chat does today.
- Tabs in the title bar have no room for a second line. They keep the number, and hovering it opens the same list.
- The accessible name says it in words: "Refactor auth flow, 13 agents working, 1 quiet".

## Approaches

- **A, hotter dots only.** Smallest change, but 13 subagents stay one number.
- **B, A plus burners (picked by the owner).** Answers "which of the 13 are working?" without a click. Leads get a taller row.
- **C, activity trace.** Shows the trend, but is busy, loses the timer and hides a quiet subagent.
- **D, one overview list.** Covers all workspaces, but has to be opened.

## Constraints from the code

- Claude tabs already record when the adapter was last heard from (`Tab.heard`, `acp_runtime/mod.rs`). Terminal-tab subagents have `last_activity_ms` (`subagents_runtime.rs`), which is not sent to the UI. Terminal-tab leads need the same, from their hooks and transcript file time.
- The backend works out the heat and sends an event only when it changes, not on every message. It sends how long the agent has been silent, not a clock time, because a remote machine's clock may differ.
- An older remote daemon sends no heat. The dot then looks as it does today.
- Terminal-tab subagents silent for 2 minutes (`STALE_MS`) are marked done, because a killed one never reports that it finished. Changing that would delay the lead's Finished banner, so `running` and `has_running` keep the rule. Only what is shown changes: a silent subagent shows as quiet for up to 10 minutes, or up to 2 hours while a tool call is open, then goes.

## Calls made by the designer

1. The thresholds: 15 seconds and 3 minutes. Constants, not settings.
2. In terminal tabs the burners replace the subagent chips under the lead. Both would show the same thing twice, and the list opens the same panel a chip does.
3. Finished subagents get no burner. The chat's bottom line still shows them with a check in Claude tabs. In terminal tabs, the list keeps finished ones at the end until the lead moves on, as the chips do now.

## Testing

- Rust: each threshold; a lead kept active by its subagents; the usage-limit wait; one event per change; a silent terminal subagent shown as quiet while the Finished banner fires as before.
- Angular: dot per heat; burner order, `+N` and the never-folded rule; list order and clicking a row; no heat from an old daemon; accessible names.
- By eye against the mock: dark and light, open and collapsed, title-bar tabs, reduced motion.

## Left to the builder

Event and field names, where the heat is computed, hover delay, and the component split. Shared CSS goes in `ui/src/styles.css`. Update `DESIGN.md` (status dot, agent count, a new Burners entry).
