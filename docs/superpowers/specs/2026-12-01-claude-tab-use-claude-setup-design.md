# Claude tab: "Use default settings" — Design (short)

*Date: 2026-12-01 · Status: approved by owner in conversation*

## Intent
The owner wants their plugins, skills (e.g. superpowers brainstorming), CLAUDE.md and settings inside hmux's SDK Claude tab, like Zed's Claude agent does: it loads the user's default settings and shows the default model, effort and mode in the dropdowns. It is a setting the owner can switch off; owner chose **on by default** (2026-12-01).

## Decided
- New setting `use_default_settings: bool`, default **true** (also for existing installs: a settings file without the field loads as on). Label "Use default settings" in the Claude tab section of Settings. Applies to new and restarted Claude tabs.
- **Off**: exactly today (`settingSources: []`, hmux's remembered picks).
- **On**:
  - `session/new` / `session/load` `_meta.claudeCode.options.settingSources = ["user", "project", "local"]` for leads, subagents and teammates (hmux's `disallowedTools` / `allowedTools` still added on top).
  - New tabs start from what Claude Code reports: hmux does **not** send its remembered mode (`claude_mode`), effort (`claude_effort`) or model on start. The dropdowns show the session's reported current values (Zed-like).
  - Exception: hmux Settings → Default model, only when the owner set it explicitly (`default_model` is `Some`), is still applied (owner's explicit hmux choice wins over Claude Code's).
  - A pick in a tab's footer applies to that tab only; it is not saved as hmux's default (`save_pick` skipped).
  - Subagents/teammates still copy the lead's current mode/model/effort (`StartPicks`), as today.
- Precedence: this tab's pick → hmux Default model (if set) → Claude Code settings → Claude default.

## Approaches
- **Setting with Claude Code as the source of defaults (picked)** — matches terminal `claude` and Zed; one source of truth.
- Load settings but keep hmux overriding mode/effort/model — rejected: the owner's Claude Code defaults would never show.
- Always load settings, no switch — rejected: the owner wants to be able to turn it off.

## Notes
- hmux's own hook already no-ops in Claude tabs (the adapter env drops `HMUX_AGENT_ID`), so loading user hooks doesn't confuse tab status; the owner's other hooks run, which is the point.
- Permission mode then follows `permissions.defaultMode` (the owner's is `auto`).
