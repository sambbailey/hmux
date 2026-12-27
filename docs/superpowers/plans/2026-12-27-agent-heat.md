# Agent Heat and Burners Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The sidebar shows which agents are active, slow or quiet, with one small dot per working subagent under its lead.

**Architecture:** A new runtime module, `heat.rs`, looks every 2 s at when each working agent was last heard from and sends an event when its heat changes. The UI keeps the heats in one service, which the tab icon, the new burner row and its hover list read. The list asks for live rows only while it is open.

**Tech Stack:** Rust (`crates/hmux-runtime`, `src-tauri`, `crates/hmux-daemon`), Angular (`ui/`).

**Spec:** `docs/superpowers/specs/2026-12-27-agent-heat-design.md`. Mock: `docs/design/agent-heat-mock.html`, option B.

## Global Constraints

- Active: heard from less than 15 s ago. Slow: 15 s up to 3 min. Quiet: 3 min or more. Constants, not settings.
- Copy is `quiet 9m`. Never "stuck".
- Quiet gets no row tint and no badge. Solid amber and `!` stay for needs-you.
- Waiting for the usage limit is never quiet.
- `Subagent.running`, `has_running`, `is_busy` and the Finished banner behave exactly as before.
- A silent terminal subagent is shown for 10 min, or 2 h (`LONG_TOOL_MS`) with a tool call open.
- Teammates, reviewers and plain terminals are unchanged.
- Events and replies carry a duration (`silentMs`), never a clock time: a remote's clock may differ.
- Theme tokens only; shared CSS in `ui/src/styles.css`; no pulse under `prefers-reduced-motion`.
- Never launch or quit the owner's hmux. Take only one `CoreState` lock at a time in the new code.

## Review Focus

1. **A subagent that really finished after going silent.** It must leave the burners at once, not linger as quiet. `finish_after_silence_is_not_silent` (Task 1).
2. **A lead waiting 20 minutes on busy subagents.** It must not turn quiet. `lead_takes_its_freshest_subagent` (Task 2).
3. **A new turn after a long idle spell.** It starts active, not quiet since yesterday. `new_turn_starts_active` (Task 2).
4. **A remote running an older daemon.** No heat arrives: today's dot, no errors, burners still drawn as active. `no heat looks as today` (Task 4), `burners without heat` (Task 5).
5. **More than 18 subagents with the quiet one last.** It must stay visible. `never folds quiet or needs-you` (Task 5).

---

### Task 1: Keep silent terminal subagents visible

**Files:**
- Modify and test: `crates/hmux-runtime/src/subagents_runtime.rs`
- Modify: `crates/hmux-runtime/src/subagent_transcript.rs` (its `Subagent` literal)

**Interfaces:**
- Produces: `Subagent.stale_done` is sent to the UI as `silent` (`#[serde(rename = "silent")]` instead of `skip`). True means: marked done only for being silent, still shown.
- Produces: `const SILENT_SHOW_MS: u64 = 600_000`

- [ ] **Step 1: Failing tests**, using the module's existing fixtures:
  - `silent_subagent_stays_shown`: a background subagent silent for 121 s → after `tick`, `shown` holds it with `running == false`, `stale_done == true`, and `has_running` is false.
  - `silent_subagent_goes_after_ten_minutes`: silent 601 s, no open tool → gone from `shown` and `all`, its id in `dismissed`.
  - `silent_with_open_tool_stays_two_hours`: `open_tools == 1`: shown at 1 h, gone past `LONG_TOOL_MS`.
  - `finish_after_silence_is_not_silent`: once silent, both a `SubagentStopped` event and `finished: true` in `meta.json` clear `stale_done`.
  - `lead_activity_keeps_silent_ones`: a lead `ToolStarting` clears finished chips but not a silent one.
  - `late_hook_revives_a_removed_one`: after removal, a hook from the same id shows it again as running.
- [ ] **Step 2:** `cargo test -p hmux-runtime subagents_runtime` → the new tests fail.
- [ ] **Step 3:** Implement: expiry in `tick` before `publish`; `moved_past` skips `stale_done`; `publish` sorts silent ones with the running ones, by `started_ms`.
- [ ] **Step 4:** Same command → all pass, old tests unchanged.
- [ ] **Step 5:** Commit `feat(runtime): keep silent subagents visible`.

### Task 2: Work out the heat

**Files:**
- Create: `crates/hmux-runtime/src/heat.rs` (with its tests)
- Modify: `crates/hmux-runtime/src/{lib.rs,app_state.rs,hooks_runtime.rs}`, `crates/hmux-runtime/src/acp_runtime/own_turn.rs`

**Interfaces:**
- Consumes: Task 1's `stale_done`.
- Produces, in `heat.rs`:

```rust
#[serde(rename_all = "snake_case")]
pub enum Heat { Active, Slow, Quiet }
pub const TICK: Duration = Duration::from_secs(2);
pub fn heat_of(silent_ms: u64) -> Heat;

/// `sub` is a terminal tab's subagent id; None is the agent itself.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct HeatKey { pub agent_id: String, pub sub: Option<String> }

/// How long each working agent has been silent. Not working or limit-waiting: absent.
pub fn silences(state: &CoreState, acp: Option<&AcpRuntime>, projects: &Path, now_ms: u64) -> HashMap<HeatKey, u64>;
```

- Produces: `CoreState.heats: Mutex<HashMap<HeatKey, u64>>`, the latest `silences`.
- Produces: `CoreState.lead_heard: Mutex<HashMap<String, u64>>`, Unix ms of each terminal lead's own last hook, written in `handle_msg_with` for messages without `sub`.
- Produces: `AcpRuntime::silent_ms(&self, agent_id: &str) -> Option<u64>`, from `Tab.heard`; `None` for an unknown tab.

- [ ] **Step 1: Failing tests:**
  - `thresholds`: 14_999 → Active, 15_000 → Slow, 179_999 → Slow, 180_000 → Quiet.
  - `lead_takes_its_freshest_subagent`: lead silent 20 min, one subagent 2 s, another 5 min → lead 2 s; each subagent keeps its own. For a terminal lead and for an ACP lead (children by `parent_id`).
  - `terminal_lead_counts_its_transcript`: last hook 5 min ago, `<projects>/*/<session>.jsonl` written 3 s ago → 3 s.
  - `new_turn_starts_active`: status Running since 1 s, last heard 10 h ago → 1 s (silence never exceeds time since `status_changed_ms`).
  - `limit_wait_has_no_heat`, `idle_done_and_needs_you_have_no_heat`, `plain_shell_has_no_heat`.
  - `silent_terminal_subagent_has_heat`: a `stale_done` one silent 6 min → Quiet.
- [ ] **Step 2:** `cargo test -p hmux-runtime heat` → fails to compile, then fails.
- [ ] **Step 3:** Implement. A lead counts as working while its status is Running, or while any plain subagent of its own is. `projects` is Claude's `projects` folder, as `subagents_runtime::start` finds it. Read transcript times with no lock held.
- [ ] **Step 4:** Same command → passes.
- [ ] **Step 5:** Commit `feat(runtime): work out how long each agent has been silent`.

### Task 3: Send it to the UI

**Files:**
- Modify: `crates/hmux-runtime/src/{heat.rs,dto.rs,api/mod.rs,api/misc.rs}`, `src-tauri/src/{lib.rs,commands.rs}`, `crates/hmux-daemon/src/run.rs`
- Test: `heat.rs`, `crates/hmux-runtime/src/api/tests.rs`

**Interfaces:**
- Produces: event `agent-heat` `{ agentId, sub: string | null, heat: "active" | "slow" | "quiet" | null, silentMs }`; `heat: null` means no longer working.
- Produces: `StateDto.heats: Vec<HeatDto>`, the same shape, omitted when empty.
- Produces: command `agent_activity { agentId } -> Vec<ActivityRow>`, `ActivityRow { id, silentMs, lastAction: string | null }`: one row per working plain subagent of that lead.
- Produces: `heat::start<H: Host>(host: H)`

- [ ] **Step 1: Failing tests:**
  - `one_event_per_change`: silences 1 s, 3 s, 16 s, 18 s, 181 s → exactly three events (active, slow, quiet); then gone → one with `heat: null`.
  - `get_state_carries_heats`.
  - `activity_rows_name_the_last_action`: ACP: the last `tool_use` block's name and arg, `Thinking` when a thinking block is newest; terminal: `last_tool`. An unknown lead → an empty list, not an error.
- [ ] **Step 2:** `cargo test -p hmux-runtime` → they fail.
- [ ] **Step 3:** Implement. Start the poller beside `subagents_runtime::start` in both the desktop app and the daemon. Register the command in the dispatch table and in `lib.rs`. It only reads: no resume, no spawn.
- [ ] **Step 4:** `cargo test -p hmux-runtime -p hmux-daemon` and `cargo test --manifest-path src-tauri/Cargo.toml api_coverage` → pass.
- [ ] **Step 5:** Commit `feat(runtime): tell the UI when an agent goes slow or quiet`.

### Task 4: Dots and "quiet 9m"

**Files:**
- Create: `ui/src/app/heat.service.ts`, `ui/src/app/heat.service.spec.ts`
- Modify and test: `ui/src/app/{agent-icon.component,app.component,agent-cell.component,mock-api}.ts` and specs; `app.component.html`
- Modify: `ui/src/app/api.service.ts`, `ui/src/styles.css`

**Interfaces:**
- Consumes: Task 3's event, `heats` and command.
- Produces, in `api.service.ts`: `Heat = 'active' | 'slow' | 'quiet'`, `HeatDto`, `ActivityRow`, `onAgentHeat(cb)`, `agentActivity(agentId): Promise<ActivityRow[]>`, `StateDto.heats?: HeatDto[]`, `SubagentDto.silent?: boolean`.
- Produces: `HeatService` with `seed(heats: HeatDto[] | undefined, agentIds: string[])` (replaces only those agents' entries, so one remote's fetch leaves the others alone), `apply(e: HeatDto)`, `heat(agentId, sub?): Heat | null`, `quietFor(agentId, sub?, now): string | null` (`"9m"`, `"1h 5m"`; null unless quiet).
- Produces: shared class `.hmx-heat[data-heat='active' | 'slow' | 'quiet' | 'needs_you']`, 6 px (quiet 7 px, 1.5 px ring), pulses 0.9 s and 2.8 s.

- [ ] **Step 1: Failing tests:**
  - Service: `quietFor` counts on from the moment the event arrived (silentMs 540_000, one minute later → `10m`); `heat: null` clears; `seed` for one agent keeps another's.
  - Icon: a running agent with each heat has that `data-heat`; `no heat looks as today` (`data-dot="running"`, `.pulse`); limited, done and needs-you ignore heat.
  - Tab and status line: a quiet agent shows `quiet 9m` in place of the timer; a needs-you one shows `!` as before; the accessible name contains `quiet 9m`.
- [ ] **Step 2:** `cd ui && npx ng test --watch=false` → they fail.
- [ ] **Step 3:** Implement. `agent-icon` takes a new input `heat = input<Heat | null>(null)`.
- [ ] **Step 4:** Same command → passes.
- [ ] **Step 5:** Commit `feat(ui): show whether a running agent is active, slow or quiet`.

### Task 5: Burner row

**Files:**
- Create: `ui/src/app/burners.ts` (pure), `ui/src/app/burner-row.component.ts`, and a spec for each
- Modify and test: `ui/src/app/{app.component,subagent-chips,mock-api}.ts`, `app.component.html`, `app.component.spec.ts`
- Modify: `ui/src/styles.css`

**Interfaces:**
- Consumes: `HeatService.heat`, `.hmx-heat`, `SubagentNames.names`, `SubagentDto.silent`.
- Produces, in `burners.ts`:

```ts
export type BurnerState = Heat | 'needs_you';
export interface Burner { id: string; name: string; state: BurnerState }
export const ROW_MAX = 18;
export const RAIL_MAX = 15;
/** Working and needs-you subagents of a lead, in the order they started. */
export function burnersOf(lead: AgentDto, names: SubName[], heat: (agentId: string, sub?: string) => Heat | null): Burner[];
/** What fits; quiet and needs-you are always in `shown`, order kept. */
export function fold(all: Burner[], max: number): { shown: Burner[]; more: number };
```

- Produces: `<hmx-burner-row [burners] [rail] />`, a button (it opens the list in Task 6).

- [ ] **Step 1: Failing tests:**
  - `burnersOf`: ACP lead from `names`, terminal lead from `subagents` with `running || silent`, sorted by `startedMs`; finished ones left out; `burners without heat` → `active`.
  - `fold`: 18 → all, `more` 0; 25 → 17 shown and `more` 8 (the `+N` takes a slot); `never folds quiet or needs-you`: 25 with only the last quiet → it is shown; 20 all quiet → all 20 shown.
  - App: a lead with burners in the sidebar has the row, and its icon no number; tabs in the title bar keep the number and have no row; the chips under a terminal lead are gone in the sidebar; teammates' and reviewers' tabs are unchanged.
  - Accessible name: `Refactor auth flow, Running, 13 agents working, 1 quiet`.
- [ ] **Step 2:** `npx ng test --watch=false` → they fail.
- [ ] **Step 3:** Implement to the mock: 6 px dots, 4 px gap, 22 px in from the icon; rail 4 px dots, 3 px gap, five per line. Count silent subagents as working in `chipState().running`. The row wraps only when quiet and needs-you ones alone exceed the limit.
- [ ] **Step 4:** Same command → passes.
- [ ] **Step 5:** Commit `feat(ui): one burner per working subagent in the sidebar`.

### Task 6: The list, docs and a look

**Files:**
- Create: `ui/src/app/burner-list.component.ts` and its spec
- Modify and test: `ui/src/app/{burner-row.component,subagent-names.service,chat-pane.component,app.component,mock-api}.ts` and specs
- Modify: `docs/design/DESIGN.md`

**Interfaces:**
- Consumes: `Burner`, `agentActivity`, `openSubagent(a, s)` (terminal tabs), `ChatPaneComponent.pin(id)`.
- Produces: `SubagentNames.pinRequest: Signal<{ leadId: string; id: string; seq: number } | null>` and `requestPin(leadId, id)`; the lead's chat pane pins that id, and never un-pins one already shown.
- Produces: `<hmx-burner-list [lead] [burners] [finished] (pick) />`, an `.hmx-pop` 400 px wide.

- [ ] **Step 1: Failing tests:**
  - Groups in order `Needs you`, `Gone quiet`, `Active · 8`, `Slow · 4`; empty groups left out; a terminal lead's finished ones last, under `Finished`.
  - A row shows name, last action, and `3s`, or `quiet 6m` for a quiet one.
  - `agentActivity` is called on open and every second while open, and not again after closing. A failed call keeps the rows without actions.
  - Opens after 120 ms of hover, on focus and on click; stays while the pointer is on it; Esc closes it and does not reach the chat (where it would stop Claude).
  - Picking a row: ACP → lead selected and the subagent pinned, `acpResume` never called; terminal → `openSubagent`.
  - Hovering the number on a title-bar tab opens the same list.
- [ ] **Step 2:** `npx ng test --watch=false` → they fail.
- [ ] **Step 3:** Implement. Place the list outside the scrolling tab strip so it isn't clipped, to the right of the sidebar, and keep it inside the window.
- [ ] **Step 4:** Same command → passes.
- [ ] **Step 5:** In `DESIGN.md` update **Status dot** and **Agent count**, and add **Burners** with a link to the mock.
- [ ] **Step 6:** Give the mock API the mock's scene (one lead, 13 subagents, a quiet tab). Serve the UI and compare with the mock: dark and light, open and collapsed, title-bar tabs, reduced motion, a 25-subagent lead. Fix what differs.
- [ ] **Step 7:** Run everything once: `cargo test --workspace`, `cd ui && npm test -- --watch=false && npm run build` → all pass, no style-budget warning.
- [ ] **Step 8:** Commit `feat(ui): list a lead's subagents from its burners`.
