# hmux — Effort picker next to the model pill — Design

*Date: 2026-11-30 · Status: for approval · Owner: "add effort next to the model dropdown… it needs to get current one and make sure that is selected… keep typing it in for now"*

## Intent
Switch an agent's reasoning effort from the pane footer, as the model pill switches the model, with the agent's **current** level always shown as the selected row.

## Facts checked (Claude Code 2.1.332)
- `/effort <level>` is a live slash command; levels `low`, `medium`, `high`, `xhigh`, `max`.
- The statusLine JSON carries `effort.level` (live session level). The object is absent when the current model has no effort setting.
- `claude --effort <level>` sets it at launch.

## Decided
- **Second pill, built to match the model selector exactly.** It sits right of the model pill and reuses its look: the shared `.hmx-pill` / `.hmx-pop` styles, the same panel (opens upward, anchored to the pill, same width rules, padding, row height, `#1f1f24` active highlight, muted disabled rows, ✓ at the right edge of the selected row), the same chevron, the same dimmed "pending" text, and the same keyboard behaviour (↑/↓ move, Enter picks, Esc closes, click outside closes, focus returns to the pane). Same listbox/option ARIA, with aria-label "Effort: high. Change effort". The only differences: five rows (low, medium, high, xhigh, max), no search field, no "Favorites"/section titles. Panel row and pill styles that are currently private to `model-picker.component.ts` move into shared styles so both pickers use one definition, not a copy.
- **Selected (✓) = the level the statusline reports.** Unlike the model (where the statusline can't tell "default" from a pick, so hmux stores a choice), effort is reported directly, so no separate choice is stored.
- **Switching types `/effort <level>` into the pane**, only while the agent is idle or done; otherwise rows are disabled with the same hint as the model pill. After picking, the new level shows dimmed ("pending") until the statusline confirms it, then normal. If it never confirms the dimmed state reverts to the reported level on the next statusline push.
- **Hidden** when the agent has not reported an effort (model without effort, or no statusline push yet). Same source as the model name, so the same prerequisite: the usage/statusline hook runs for that agent.
- **Restart/resume** keeps the level: hmux stores the last reported level on the agent and adds `--effort <level>` to the relaunch, unless the user's own Claude flags already contain `--effort`.
- Shown for Claude tabs only (same rule as the model pill).

## Non-goals
Settings default effort (users can put `--effort high` in Settings → Claude flags); `ultracode`; a per-model list of supported levels (the report's presence is the signal); changing effort without typing (see model discussion: only restart gives that).

## Approaches considered
A) Mirror the model pill — chosen. B) One combined model+effort pill — crowds the search-based model panel. C) Launch-only setting — no live control. The owner picked live with typing.

## How it fits
- `hmux-hook usage`/`statusline`: add `effort` (`effort.level`) to the usage line it already sends with the model.
- App: `Agent.effort` stored/persisted like `model`; `agent-model` event and `AgentDto` carry it; restart passes it.
- UI: `hmx-effort-picker` beside `hmx-model-picker`; reuses the idle/done gate and busy hint.

## Left to the builder
Level labels and order (low → max); where the statusline text shows effort, if anywhere.
