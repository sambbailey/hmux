# Remember model/effort picks; auto-compact (0.3, agent handling)

Status: approved in conversation 2026-12-01. Scope: SDK/ACP "Claude" tabs only. Builds on `2026-12-01-claude-tab-context-handling-design.md`.

## Intent
1. A new, restarted or rolled-over Claude tab should start with the model and effort the user last picked, not the adapter default (today only the permission mode is remembered).
2. Like Zed, compact automatically near the context limit, configurable in `settings.json`.

## Goals
- `settings.json` gets `claudeModel`, `claudeEffort` (last picked values, optional), `autoCompact` (default true), `autoCompactThreshold` (percent, default 90, 50..=95).
- A model/effort pick in any Claude tab is saved; every session start applies the saved values when the adapter offers them.
- When a turn ends with context >= threshold and nothing queued, hmux sends `/compact` itself. It shows in the transcript like any message; never twice in a row; not after the handoff brief turn.
- Settings panel has the toggle and the threshold.

## Non-goals
- Per-tab remembered model/effort (last-picked-anywhere, same as the mode). Zed's token-count and "tokens remaining" thresholds (we only get a percentage). A separate compaction model. Auto-handoff.

## Anti-goals
- A compact loop. Compacting under the handoff brief so the brief is lost. Overriding a pick the user just made.

## Approaches considered
- Remember last-picked globally (chosen, mirrors `claudeMode`) vs per tab (needs a store field, restores mixed setups; deferred).
- Auto-compact in the backend at turn end (chosen: works for unfocused tabs) vs in the UI (misses background tabs).

## Calls made
- Defaults mirror Zed: on, 90%.
- Saved model/effort that the adapter does not offer are skipped silently.
- Handoff tells the backend to skip the next auto-compact (`acp_hold_auto_compact`) before it sends the brief prompt.
