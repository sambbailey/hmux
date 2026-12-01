# Claude tab context handling (0.3, agent handling)

Status: approved in conversation 2026-12-01. Scope: SDK/ACP-backed "Claude" tabs only.

## Intent
Long-lived agent sessions grow their context window every turn, which costs tokens and degrades quality. Today the `ctx N%` pill only warns (amber 70, red 90). Give the user a way to act on it without losing the tab.

## Goals
- At >= 70% the `ctx` pill on a Claude tab becomes clickable and opens a menu: **Compact**, **New session with handoff**.
- **Compact** sends `/compact` through the normal prompt path.
- **Handoff:** prompt the agent for a brief (goal, decisions, files in play, next steps, must-not-forget); show it in an editable box; on confirm start a fresh session in the same tab seeded with the brief. Tab keeps name, settings, cwd. Old session stays in history, nothing deleted.

## Non-goals
- Terminal ("Claude Code") tabs: pill stays read-only; user types `/compact` / `/clear` themselves.
- Auto-rollover at a threshold, per-tab cost view, subagent-offload hygiene (later in 0.3 or after).
- Settings for the threshold or the brief prompt.

## Anti-goals
- Silent auto-compact or rollover the user cannot see or edit.
- Losing tab identity/settings on rollover.

## Approaches considered
1. Nudge + Compact + visible handoff (chosen): cheap, user-visible, handoff is the base for later auto-rollover.
2. Auto-compact on the user's behalf: lossy, hides the summary. Dropped.
3. Make the user close and reopen: loses settings and identity. Dropped.

## Calls made (builder's to revisit only with reason)
- Threshold fixed at 70% (existing warn constant).
- Brief prompt is a fixed template.
- Brief is held only in the confirm step, not persisted.
