# hmux agent teams (lead + teammates as tray tabs) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** When a Claude lead runs an agent team in tmux panes, hmux shows the lead and each teammate as grouped tabs (tray style A) with live status, and lets the owner view and type into any teammate.

**Architecture:** Teammates are panes of the lead's tmux session (spike). hmux discovers them from `~/.claude/teams/<team>/config.json` (names, colours, pane ids, activity) cross-checked against `tmux list-panes`, keeps them as runtime-only children of the lead agent, updates their status from pane-attributed hooks, and shows one in the lead's terminal by selecting and zooming its pane. Permission prompts stay on the lead (spike Q4).

**Tech Stack:** Rust (hmux-core, src-tauri), Tauri 2 events/commands, Angular UI, tmux 3.5.

**Spec:** `docs/superpowers/specs/2026-11-29-hmux-agent-teams-design.md` (with the spike addendum), findings in `docs/agent-teams-spike.md`, mock `docs/design/team-tabs-mock.html`.

## Global Constraints

- Build and test in hmux Dev/QA only; never touch prod or `~/.claude/settings.json`. The team feature is opt-in via a Settings toggle (Task 9).
- Teammates are never persisted: no `store.json` change besides what `lead_pane` already added. Everything derives from the team config + tmux on each tick.
- Reading `~/.claude/teams/*/config.json` is read-only; never write there.
- A missing/invalid/changed-format config must degrade to "no teammates" with one eventlog line, never an error dialog or a stuck poller.
- Permission/needs-you stays on the lead tab. Teammate hooks never change the lead's status (already fixed, commit 746d04f).
- Teammate tab shows: ✳ dot colour = member `color`, name = `members[].name`, status running (`isActive`) / idle / ✓ done.
- UI: tray look = rounded tray, lead first, teammates beside it; collapse ▾/▸ on the lead; collapsed shows mini dots + most urgent badge. Collapse state persisted per lead agent id in `localStorage`.
- Keys: ⌥⌘1–9 top-level tabs (unchanged); ⌥⌘←/→ moves lead → teammates → lead within the focused team.

## Review Focus

- Config file present but pane already gone (stale `members`): teammate must not appear (tmux is the existence check).
- Two teams on disk for the same lead session id after a lead restart/`/resume`: pick the one whose `leadSessionId` equals the agent's current `claude_session_id`; older directories ignored.
- Lead restarts or is stopped while teammates exist: teammates vanish with it, no orphan tabs.
- Team config disappears mid-tick (lead session ended): teammates cleared, no panic.
- Zoomed pane left behind: selecting the lead (or closing the teammate) must unzoom, or the lead's own view stays hidden.
- Teammate named with spaces/emoji/very long string: UI truncates, no layout break; name is never passed to a shell.
- Old agents with no `lead_pane` or `claude_session_id`: no teams lookup, no errors.

---

### Task 1: Team config parser

**Files:**
- Create: `crates/hmux-core/src/teams.rs`; Modify: `crates/hmux-core/src/lib.rs` (`pub mod teams;`)
- Test: in-file `#[cfg(test)]`, fixture JSON inline (trimmed copy of the spike's config)

**Interfaces:**
- Produces:
  - `pub struct Member { pub name: String, pub color: Option<String>, pub pane_id: String, pub is_active: bool, pub agent_type: Option<String>, pub model: Option<String> }`
  - `pub struct Team { pub name: String, pub lead_session_id: String, pub members: Vec<Member> }` (only `backendType == "tmux"` members with a `%N` pane id)
  - `pub fn parse_team(json: &str) -> Option<Team>`
  - `pub fn find_team(teams_dir: &Path, lead_session_id: &str) -> Option<Team>` scans `<teams_dir>/*/config.json`

- [ ] **Step 1: Write failing tests** `parse_keeps_only_tmux_members_with_pane_ids` (spike fixture: lead `tmuxPaneId:"leader"` backend in-process is dropped, alpha `%1` inactive, beta `%2` active, colours blue/green), `parse_rejects_garbage_and_missing_fields` (invalid JSON, no `leadSessionId` → `None`), `find_team_matches_lead_session_and_ignores_others` (two tempdirs, only the matching `leadSessionId` returned; unreadable dir → `None`).
- [ ] **Step 2:** `cargo test -p hmux-core teams` → FAIL (module missing).
- [ ] **Step 3: Implement** with `serde_json::Value` navigation (tolerant: unknown fields ignored, wrong types skip the member, never panic).
- [ ] **Step 4:** tests PASS. **Step 5: Commit** `feat(core): parse Claude agent-team config`.

### Task 2: List a session's panes

**Files:** Modify `crates/hmux-core/src/tmux.rs`; Test `crates/hmux-core/tests/tmux_it.rs`

**Interfaces:** Produces `pub struct PaneInfo { pub id: String, pub dead: bool, pub zoomed: bool }` and `Tmux::list_panes(&self, session: &str) -> anyhow::Result<Vec<PaneInfo>>` (`list-panes -s -t =<session>: -F '#{pane_id} #{pane_dead} #{window_zoomed_flag}'`; missing session → `Ok(vec![])`).

- [ ] **Step 1: Failing test** `list_panes_sees_split_panes_and_empty_for_missing`: new session, `split-window` via the test's raw tmux, expect two ids both starting `%`; missing session → empty.
- [ ] **Step 2:** run → FAIL. **Step 3:** implement. **Step 4:** PASS. **Step 5: Commit** `feat(tmux): list_panes`.

### Task 3: Teammate model and reconciliation

**Files:** Create `src-tauri/src/teams_runtime.rs`; Modify `src-tauri/src/lib.rs` (mod), `src-tauri/src/app_state.rs` (`CoreState.teammates: Mutex<HashMap<String, Vec<Teammate>>>`, keyed by lead agent id)

**Interfaces:**
- Produces:
  - `pub struct Teammate { pub pane_id: String, pub name: String, pub color: Option<String>, pub status: Status, pub done: bool }` (`Serialize`, camelCase)
  - `pub fn reconcile(team: Option<&Team>, live: &[PaneInfo], previous: &[Teammate]) -> Vec<Teammate>`: member kept only if its pane is live and not dead; status `Running` when `is_active` else `Idle`; a previous teammate whose pane is gone is dropped (no done-fold in v1); `None` team → empty.

- [ ] **Step 1: Failing tests:** `reconcile_requires_a_live_pane` (member `%2` not in `live` → absent), `reconcile_maps_activity_to_status`, `reconcile_none_team_clears`, `reconcile_dead_pane_dropped`.
- [ ] **Step 2:** FAIL. **Step 3:** implement (pure fn). **Step 4:** PASS. **Step 5: Commit** `feat: teammate reconciliation`.

### Task 4: Poller and events

**Files:** Modify `src-tauri/src/teams_runtime.rs`, `src-tauri/src/lib.rs` (start thread), `src-tauri/src/commands.rs` (`AgentDto.teammates: Vec<Teammate>`, `#[serde(skip_serializing_if = "Vec::is_empty")]`, filled from `CoreState.teammates` in the state/DTO builders)

**Interfaces:**
- Consumes: Tasks 1–3, `Tmux::list_panes`, `Store` agents' `session`, `claude_session_id`, `status != Stopped`.
- Produces: `pub fn tick(core: &CoreState, teams_dir: &Path, list_panes: &dyn Fn(&str) -> Vec<PaneInfo>, sink: &mut impl EventSink)`; emits `teammates-changed { agentId, teammates }` only when the list for that agent changed; `EventSink` gets `fn teammates_changed(&mut self, _agent_id: &str, _t: &[Teammate]) {}`. `start(app)` calls `tick` every 2 s on a thread, only while the setting `agentTeams` is on. Teams dir = `~/.claude/teams` (resolved like `claude_skill_setup`'s config dir, honouring `CLAUDE_CONFIG_DIR`).

- [ ] **Step 1: Failing tests** with a tempdir teams dir + fake `list_panes`: `tick_emits_once_then_stays_quiet`, `tick_clears_when_agent_stopped`, `tick_ignores_agents_without_claude_session_id`, `tick_survives_unreadable_teams_dir`.
- [ ] **Step 2:** FAIL. **Step 3:** implement; `AppSink::teammates_changed` emits the Tauri event. **Step 4:** PASS + `cargo test --workspace`. **Step 5: Commit** `feat: poll agent teams and emit teammates-changed`.

### Task 5: Pane-attributed hooks update teammate status

**Files:** Modify `src-tauri/src/hooks_runtime.rs` (the teammate-pane early return added in 746d04f)

**Interfaces:** Consumes `HookMessage.pane`, `Agent.lead_pane`, `CoreState.teammates`. Behaviour: a hook from a non-lead pane updates the matching teammate (`ToolStarting|PromptSubmitted|ToolFinished` → Running, `Stopped` → Idle and `done = true`, `SessionEnded` → removed) and calls `sink.teammates_changed`; unknown pane: ignored as today.

- [ ] **Step 1: Failing tests:** `teammate_hook_sets_teammate_running_not_lead`, `teammate_stop_marks_done`, `teammate_session_end_removes`, `unknown_pane_hook_changes_nothing` (all assert the lead's status unchanged).
- [ ] **Step 2:** FAIL. **Step 3:** implement. **Step 4:** PASS. **Step 5: Commit** `feat: route teammate-pane hooks to teammates`.

### Task 6: View a teammate (select + zoom)

**Files:** Modify `crates/hmux-core/src/tmux.rs` (`select_pane(session, pane)`, `zoom_pane(session, pane, on: bool)`), `src-tauri/src/commands.rs` (`focus_teammate(agent_id: String, pane_id: Option<String>)`; `None` = back to the lead: select `lead_pane` and unzoom), `src-tauri/src/lib.rs` (register); Test `crates/hmux-core/tests/tmux_it.rs`

**Interfaces:** Produces the Tauri command above. Zoom only when the window has more than one pane; unzoom is idempotent.

- [ ] **Step 1: Failing tests:** `select_and_zoom_pane_marks_it_active_and_zoomed`, `unzoom_is_idempotent_and_selects_lead` (raw `display-message -p '#{pane_id} #{window_zoomed_flag}'` checks), `focus_teammate_unknown_pane_errors_cleanly`.
- [ ] **Step 2:** FAIL. **Step 3:** implement (always validate `pane_id` matches `^%\d+$` before use). **Step 4:** PASS. **Step 5: Commit** `feat: focus a teammate pane`.

### Task 7: UI data layer

**Files:** Modify `ui/src/app/api.service.ts` (types `TeammateDto { paneId; name; color?; status; done }`, `AgentDto.teammates?`, `focusTeammate(agentId, paneId|null)`, `onTeammatesChanged(cb)`), `ui/src/app/mock-api.ts`, `ui/src/app/app.component.ts` (apply `teammates-changed` to the agent in `workspaces()`); Test `api.service.spec.ts`, `app.component.spec.ts`

- [ ] **Step 1: Failing tests:** `focusTeammate invokes focus_teammate`, `teammates-changed updates only that agent's teammates`.
- [ ] **Step 2:** FAIL. **Step 3:** implement. **Step 4:** PASS. **Step 5: Commit** `feat(ui): teammate data and events`.

### Task 8: Tray tabs, collapse, keys

**Files:** Create `ui/src/app/team-tray.ts` (pure helpers: `trayState(agent, collapsed)` → `{ teammates, miniDots, badge }`, `nextTarget(agent, currentPane, dir)`); Modify `ui/src/app/app.component.ts` (render lead + teammates in a tray, ▾/▸ toggle, teammate tab click → `api.focusTeammate`, lead click → `focusTeammate(id, null)`), `ui/src/app/shortcuts.ts` (`{ kind: 'teammate', dir: 1 | -1 }` for ⌥⌘←/→); Tests `team-tray.spec.ts`, `shortcuts.spec.ts`, `app.component.spec.ts`

**Interfaces:** `export function nextTarget(agent: AgentDto, currentPaneId: string | null, dir: 1 | -1): string | null` cycles lead (`null`) → teammate panes → lead.

- [ ] **Step 1: Failing tests:** tray helper cases (no teammates → plain tab, collapsed mini dots count/colours, badge = needs-you amber first), `nextTarget` wraps both ways, shortcuts spec rows for ⌥⌘←/→ (and plain ⌘← unchanged/null), app spec: lead with 2 teammates renders a tray with 3 tabs; ▾ collapses to one tab with 2 mini dots and persists in `localStorage`; clicking teammate calls `focusTeammate`; long/emoji names truncate (CSS class asserted).
- [ ] **Step 2:** FAIL. **Step 3:** implement per tray style A. **Step 4:** PASS + full UI suite (known flaky tauri-mock specs excepted, rerun). **Step 5: Commit** `feat(ui): agent team tray tabs`.

### Task 9: Opt-in launch setting

**Files:** Modify the Settings struct + validation (`agent_teams: bool`, default false, in hmux-core settings), `ui/src/app/settings.ts`, `settings-panel.component.ts` (switch in Agents → Claude Code "Show agent teams as tabs"), launch path (`app_state.rs` command builders): when on, Claude launches with env `CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS=1` and `--teammate-mode tmux`; Tests in hmux-core models/tmux command tests and settings spec

- [ ] **Step 1: Failing tests:** `settings default agent_teams false and roundtrips`, `claude command adds teammate flags only when enabled` (and not for Terminal agents), UI switch saves `agentTeams`.
- [ ] **Step 2:** FAIL. **Step 3:** implement. **Step 4:** PASS. **Step 5: Commit** `feat: opt-in agent teams launch setting`.

### Task 10: Real-team verification and docs

**Files:** Modify `docs/qa/QA.md` (cases), `docs/agent-teams-spike.md` (link), `docs/dev-vs-prod.md` (one paragraph)

- [ ] **Step 1:** Build QA (`scripts/build-qa.sh --open`), run the hmux-qa agent against a throwaway project with the setting on and a 2-teammate team: tray appears, teammate status follows activity, focusing a teammate zooms its pane and typing reaches it, lead tab returns to full width, closing teammates removes them, permission prompt shows amber on the lead.
- [ ] **Step 2:** Record results in the QA report; fix blockers with tests first.
- [ ] **Step 3: Commit** `docs: agent teams QA and notes`.

## Deferred (not in this plan)

Teammate-labelled banners (best-effort text parse of the lead pane), ✓ folding after a delay and hover-to-reveal, split control-room view, All-together layout, teammates' statusline pushes (they carry the lead's agent id and may overwrite the lead's model/context; needs pane on the usage message), scrubbing `CLAUDE_*` env from app-launched tmux.
