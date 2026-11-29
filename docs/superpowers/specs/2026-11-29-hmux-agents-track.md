# hmux — "Agents talk to hmux" track (linked plan)

*Date: 2026-11-29 · Owner: "yeah link them" · Next build after the current fixes*

Two features share one foundation and ship as one track:

- **Agent teams** — lead + teammates as grouped tray tabs, plus the "All together" layout → `2026-11-29-hmux-agent-teams-design.md`
- **hmux CLI** — agents create/read/send to terminals in their own project → `2026-11-29-hmux-cli-terminals-design.md`

## Shared foundation (build once)
1. **Two-way socket protocol.** Today the hook socket is one-way (hook → app). Add request/reply framing (`{id, agent_id, op, args}` → `{id, ok, data|error}`), versioned, user-only socket. Used by `hmux term …` and by teammate attribution.
2. **Caller identity → project.** Every request carries `HMUX_AGENT_ID` (+ `TMUX_PANE`, Claude `session_id` when present). App resolves agent → workspace; teammates resolve via pane → parent agent.
3. **Pane-level model.** `Agent` gains optional `parent_id` + `pane_id`; tabs can target a tmux *pane* (teammates) or a *session* (agents/terminals). One capture/send/read layer serves both `hmux term read/send` and teammate views.
4. **`hmux` on PATH** in every session (bundle `Contents/MacOS`), multi-call with `hmux-hook`.
5. **Tray component** shared by teams and the All-together layout.

## Order
1. Spike in hmux Dev: real Claude agent team in tmux mode → `docs/agent-teams-spike.md` (pane naming, env, hooks per teammate, permission routing).
2. Foundation 1–4 (+ tests on private tmux sockets).
3. `hmux term new/ls/read/send/close` (small, proves the foundation end-to-end).
4. Teammate attribution + tray tabs (+ collapse, team-labelled notifications).
5. Opt-in Claude skill/snippet teaching both (`hmux term …`, teams appear automatically).
6. Saved setups `.hmux.json`, then All-together layout.

Rule: build/test in **hmux Dev** only; prod updated only when the owner asks.
