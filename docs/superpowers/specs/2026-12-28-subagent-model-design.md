# Show a subagent's model

## Intent
Clicking a subagent's name shows which model it runs on, at the bottom of the chat.

## Goals / non-goals
- Goal: model name in the read-only bar, after the subagent's name.
- Non-goals: changing a subagent's model; showing it on hover, in the name list or the sidebar; effort.
- Anti-goals: showing the lead's model or a guess when the subagent's is unknown.

## Approaches
- **A. In the read-only bar (picked).** Appears on click, adds no height.
- B. Pill under the bar. Looks clickable, adds a row.
- C. Right of the bottom line. Easy to miss.

Mock: `docs/design/subagent-model-mock.html`.

## Design
- When a subagent is kept on screen, the chat pane reads its session config (`acpConfig(subagentId)`) and takes the current `model` option's name; it follows later config changes.
- Shown in `--text-3` in `.hmx-viewing`. Nothing is shown when unknown.
- Long names truncate the subagent's name first; the model and buttons stay whole.
- A finished subagent keeps showing its model while its session settings are still held.

## Left to the builder
How "Default" is turned into a real model name (follow what the footer pickers do).

## Tests
Chat pane: shows the subagent's model, not the lead's; updates on change; nothing when unknown; cleared on Back to chat.
