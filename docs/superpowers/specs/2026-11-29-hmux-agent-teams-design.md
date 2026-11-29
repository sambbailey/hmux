# hmux — Agent teams (lead + teammates as grouped tabs) — Design

*Date: 2026-11-29 · Status: agreed in conversation, queued as the next build · Owner picked tray style "A"*

## Intent
The owner mostly runs one Claude Code per project that leads a team of agents. Today teammates are invisible (hidden subagents) or would land in the lead's tmux session unnoticed. hmux should show the team: the lead and each teammate as its own tab with live status, so the owner can watch any teammate and answer its prompts.

## Decided
- **Look: tray style A.** Each team sits in a rounded tray: lead tab first (✳ name, timer, ▾), teammates beside it (status dot, name, timer, `!` pill, ✓). Plain agents and Terminal tabs stay as single tabs outside trays. Reference mock: `docs/design/team-tabs-mock.html` (rendered from the conversation).
- **Collapse.** ▾/▸ on the lead collapses the tray to one tab with mini status dots (one per teammate) and the most urgent badge (amber `!`). The focused team is open, others may be collapsed.
- **Several leads** = several trays, never mixed.
- **Notifications** come from the teammate, labelled with its team: "Remux · tests (backend) — Wants to run `cargo add …`". Click opens that teammate's tab. The lead's tray/collapsed tab also shows the amber `!`. If Claude routes teammate permission prompts through the lead, the banner is the lead's but hmux points at the teammate when it can.
- **Keys:** ⌥⌘1–9 jumps between top-level tabs (leads/agents/terminals); ⌥⌘←/→ moves between teammates within the current team.
- **Teammate finished:** shows ✓, then folds away after a while; hovering the lead reveals finished teammates.
- **Optional later:** per-team split "control room" view (2×2 panes).

## Approach
Claude Code agent teams can show each teammate in its own tmux pane (split inside the lead's session). hmux already runs every agent in tmux, so:
1. **Spike first (hmux Dev only):** start a real agent team in a dev lead tab and record: pane creation (split-window in the lead's session?), pane titles/names, what env each teammate inherits (HMUX_AGENT_ID of the lead, TMUX_PANE), which hooks fire per teammate and their `session_id`, and whether permission prompts are asked by the teammate or relayed to the lead. Write findings to `docs/agent-teams-spike.md`.
2. **Attribution:** the hook adds `TMUX_PANE` and Claude's `session_id` to every message. hmux maps pane → teammate (child of the lead agent), named from the pane title / teammate name.
3. **Store:** `Agent` gets optional `parent_id` + `pane_id` (teammates are child agents, not separate tmux sessions). Teammates are discovered from tmux (`list-panes` / `after-split-window` hook) and from hook messages; removed when their pane closes.
4. **Viewing a teammate:** the pane view attaches to the lead's session focused/zoomed on that pane (or a linked view) so the owner sees and types into that teammate only.
5. **UI:** tray rendering, collapse state (persisted per team), mini dots, team-labelled nudge/banner/status line ("tests · teammate of backend").

## Open questions for the spike
- Exact teammate pane naming/layout and whether Claude needs a setting (teammate display mode) to use tmux panes.
- Permission prompts: teammate-local or relayed to lead.
- Whether teammates fire the full hook set (Stop / Notification / PermissionRequest) with distinct session ids.

## Non-goals (this round)
Split control-room view, cross-project teams, hmux CLI for agents (`hmux spawn/send/read/wait` — separate idea, see conversation).

## Addendum — "All together" layout (owner picked option 1, 2026-11-29)
For people who don't want segregated workspaces: **Settings → Layout**
- **Separate projects** (default, today): project dropdown, one project's tabs at a time.
- **All together**: no switcher; every project is a rounded tray in the title bar (project initials + name, then its agents/terminals). Same tray component as agent teams — a team sits inside its project's tray (lead + teammates), collapsible.
- ⌘1–9 jumps to project trays (focuses its last agent); ⌥⌘1–9 agents within the focused tray; ＋ adds to the focused project (＋ at the end offers "Add project…").
- Overflow: trays collapse to one chip with mini status dots, furthest-from-focus first; strip scrolls as today.
- Banners/nudge unchanged (already name the project).
Mock: `docs/design/all-together-mock.html` (option 1). Build after the teams spike, sharing the tray component.


> Part of the linked track: `2026-11-29-hmux-agents-track.md` (shared two-way socket, caller identity, pane model, tray component).
