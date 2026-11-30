# Effort Picker Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A pill next to the model pill that shows the agent's current Claude Code effort, marks it selected, and switches it by typing `/effort <level>`.

**Architecture:** Mirror the model path. `hmux-hook` forwards `effort.level` from the statusLine JSON with the model; the app stores `Agent.effort`, emits it on `agent-model`, and reuses it on restart via `--effort`. The UI adds `EffortSwitcher` (types the command, pending state) and `hmx-effort-picker`, sharing panel/row/pill styles with the model picker through one exported style block.

**Tech Stack:** Rust (hmux-core, hmux-hook, src-tauri), Angular (ui/), vitest via `ng test`.

**Spec:** `docs/superpowers/specs/2026-11-30-hmux-effort-picker-design.md`

## Global Constraints

- Levels, in order: `low`, `medium`, `high`, `xhigh`, `max` (Claude Code 2.1.332). Anything else is ignored.
- The ✓ is on the level the statusline reports (`effort.level`); no stored choice.
- `/effort <level>` is typed only while the agent is idle or done (reuse `canSwitchModel`); busy rows are disabled with `BUSY_HINT`.
- Pill hidden while the agent has not reported an effort; shown for Claude tabs only (`showsModel`).
- Unconfirmed pick shows dimmed ("pending") for at most `PENDING_MS` (30 s), then reverts to the reported level.
- Restart passes `--effort <last reported>` unless the user's Claude flags already contain `--effort` / `--effort=`.
- Look matches the model selector exactly (shared pill/panel/row/✓/active/disabled/chevron styles, same keyboard behaviour: ↑/↓, Enter, Esc, outside click, focus back to the pane). No search field, no section titles. aria-label `Effort: <level>. Change effort`.
- Build/test in hmux Dev only; never run `scripts/e2e-phase1.sh`; ask before launching any app.

## Review Focus

- Statusline line with `effort` absent after one was present (model switched to one without effort) → the pill disappears; stored level is kept for restart but not shown.
- `effort.level` with an unknown value (`"ultracode"`, `""`, number) → ignored, nothing stored or emitted.
- Statusline repeats the same level every refresh → no store write, no event.
- Picking while busy → no text typed; picking the already-selected level → nothing typed.
- User flags `--effort=low` plus a stored `high` → restart uses the user's flag only.
- Agent restarted with no reported effort → no `--effort` added.

---

## File Structure

- `crates/hmux-core/src/models.rs` — effort helpers. `store.rs` — `Agent.effort`, `set_agent_effort`. `ipc.rs` — `UsageMessage.effort`.
- `crates/hmux-hook/src/usage.rs` — extract `effort.level`.
- `src-tauri/src/agent_model.rs`, `commands.rs`, `app_state.rs` — event, DTO, restart.
- `ui/src/app/effort.ts` (new), `effort-picker.component.ts` (new), `picker-styles.ts` (new), `model-picker.component.ts`, `api.service.ts`, `mock-api.ts`, `app.component.ts`.

### Task 1: Effort helpers and `Agent.effort`

**Files:** Modify `crates/hmux-core/src/models.rs`, `crates/hmux-core/src/store.rs`; tests in both.

**Interfaces — Produces:**
- `pub const EFFORT_LEVELS: [&str; 5]`; `pub fn valid_effort(level: &str) -> bool`; `pub fn has_effort_flag(claude_args: &str) -> bool`; `pub fn with_effort(args: &str, effort: Option<&str>) -> String` (appends ` --effort <level>` when `effort` is valid and `!has_effort_flag(args)`; trims; empty args gives just the flag).
- `Agent.effort: Option<String>` (`#[serde(default, skip_serializing_if = "Option::is_none")]`); `Store::set_agent_effort(&mut self, id: &AgentId, level: &str) -> bool` (true only if valid and changed).

- [ ] **Step 1: Failing tests** — `models`: `effort_levels_validate` (the five valid; `""`, `"ultracode"`, `"High"`, `"high "` invalid), `effort_flag_detection` (`--effort high`, `--effort=low`, not `--efforts`), `with_effort_appends_unless_user_set` (`("", Some("high"))` → `--effort high`; `("--verbose", Some("max"))` → `--verbose --effort max`; `("--effort=low", Some("high"))` → unchanged; `("--verbose", None)`/`Some("bogus")` → unchanged). `store`: `set_agent_effort_only_on_change_and_valid`, `old_store_without_effort_loads`.
- [ ] **Step 2:** `cargo test -p hmux-core models store` — FAIL.
- [ ] **Step 3:** Implement the items above; `add_agent` sets `effort: None`; fix every `Agent {…}` literal in tests (`commands.rs` tests).
- [ ] **Step 4:** `cargo test -p hmux-core` — PASS.
- [ ] **Step 5: Commit** `feat(core): effort levels and Agent.effort`.

### Task 2: Hook forwards effort

**Files:** Modify `crates/hmux-core/src/ipc.rs` (`UsageMessage`), `crates/hmux-hook/src/usage.rs`; tests in both.

**Interfaces — Produces:** `UsageMessage.effort: Option<String>` (`skip_serializing_if` none; old hooks omit it); `UsageMessage::agent_effort(&self) -> Option<(&str, &str)>` (agent id, level; requires non-empty agent id and a `valid_effort` level). `usage::message` sets `effort` from `v["effort"]["level"]` when `agent_id` is set, and still sets `agent_id` when only effort is present.

- [ ] **Step 1: Failing tests** — `ipc`: `usage_wire_with_effort_round_trips`, `agent_effort_needs_agent_and_valid_level`, existing wire-shape tests unchanged. `usage.rs`: `effort_level_is_forwarded_with_agent_id`, `effort_without_agent_id_is_dropped`, `unknown_effort_level_is_ignored`, `effort_only_line_still_carries_agent_id`.
- [ ] **Step 2:** `cargo test -p hmux-core ipc && cargo test -p hmux-hook usage` — FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** both commands — PASS.
- [ ] **Step 5: Commit** `feat(hook): forward effort level from the statusline`.

### Task 3: App stores, emits and restarts with effort

**Files:** Modify `src-tauri/src/agent_model.rs`, `src-tauri/src/commands.rs` (`AgentDto.effort`), `src-tauri/src/app_state.rs` (`restart_args`); tests in each.

**Interfaces — Consumes:** Task 1 and 2. **Produces:** `AgentModelEvent.effort: Option<String>` (camelCase `effort`, always present = the stored level); `AgentDto.effort` (skipped when none); `apply_model` also applies `msg.agent_effort()` and returns an event when model **or** effort changed; `restart_args` returns `models::with_effort(launch_args(choice), agent.effort)`.

- [ ] **Step 1: Failing tests** — `agent_model`: `effort_report_is_stored_and_emitted_once` (second identical line → `None`), `effort_only_change_emits`, `unknown_effort_not_stored`. `commands`: `agent_dto_includes_effort`. `app_state`: `restart_args_adds_last_effort`, `restart_args_user_effort_flag_wins`, `restart_args_without_effort_unchanged`.
- [ ] **Step 2:** `cargo test -p hmux --features dev agent_model agent_dto restart_args` — FAIL.
- [ ] **Step 3:** Implement. `Store::set_agent_effort` runs under the existing store lock.
- [ ] **Step 4:** `cargo test --workspace --features hmux/dev` — PASS.
- [ ] **Step 5: Commit** `feat(app): track and restore agent effort`.

### Task 4: UI state and switching

**Files:** Create `ui/src/app/effort.ts`, `ui/src/app/effort.spec.ts`; modify `api.service.ts` (`AgentDto.effort?: string | null`, `AgentModelEvent.effort?: string | null`), `mock-api.ts`, `app.component.ts` (`onAgentModel` patch includes `effort` when present).

**Interfaces — Produces:**
- `export const EFFORTS: { value: string; label: string }[]` (low, medium, high, xhigh, max; labels `Low`, `Medium`, `High`, `Extra high`, `Max`).
- `export function showsEffort(agent: AgentDto): boolean` — `showsModel(agent)` and `effort` is one of `EFFORTS`.
- `@Injectable({providedIn:'root'}) class EffortSwitcher { readonly pending: Signal<Record<string, PendingEffort>>; display(agent: AgentDto, now?: number): { label: string; value: string; pending: boolean }; choose(agent: AgentDto, level: string): Promise<boolean> }` — `choose` refuses (false) unless `canSwitchModel(agent)` and `level !== agent.effort`; otherwise writes `/effort <level>` then, after the same Enter delay and attach retries as `ModelSwitcher`, `\r`, and records a pending pick `{value, from: agent.effort, at}`. `display` shows the pending level while `p.from === agent.effort` and `now - p.at < PENDING_MS`, else the reported level. Reuse `PENDING_MS`, `canSwitchModel`, `showsModel` from `model.ts`; share the write-with-retry helper by exporting it from `model.ts` (do not copy it).

- [ ] **Step 1: Failing tests** (`effort.spec.ts`, `app.component.spec.ts`): `shows_effort_only_for_claude_tabs_with_a_known_level`; `display_is_reported_level`; `pick_types_effort_command_then_enter` (`writePane` called with `/effort high`, then `\r`); `pick_while_busy_types_nothing`; `pick_of_current_level_types_nothing`; `pending_shows_picked_level_until_report_changes`; `pending_expires_after_30s`; app spec `agent_model_event_patches_effort`.
- [ ] **Step 2:** `cd ui && npx ng test --watch=false --include='**/effort.spec.ts'` — FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** `cd ui && npx ng test --watch=false` — PASS.
- [ ] **Step 5: Commit** `feat(ui): effort state and switcher`.

### Task 5: The picker, styled like the model selector

**Files:** Create `ui/src/app/picker-styles.ts`, `ui/src/app/effort-picker.component.ts`, `ui/src/app/effort-picker.component.spec.ts`; modify `model-picker.component.ts` (use the shared styles), `app.component.ts` (footer).

**Interfaces — Produces:** `export const PICKER_STYLES: string` — the pill-button, `.chev`, `.pending`, `.panel`, `.row`, `.row.active`, `.row:disabled`, `.check` rules currently inside `model-picker.component.ts`, moved verbatim so both components list it in `styles`. `hmx-effort-picker` with `agent = input.required<AgentDto>()` and `picked = output<void>()`, same host listeners/positioning logic as `hmx-model-picker`, rows from `EFFORTS`, ✓ on the displayed level, `role="listbox"`/`option`, active row starts on the current level, ↑/↓ wrap, Enter picks, Esc/outside click/resize close. Footer renders it right of `hmx-model-picker` inside `.pf-right` when `showsEffort(a)`; `(picked)="focusPane()"`.

- [ ] **Step 1: Failing tests** (`effort-picker.component.spec.ts`; the existing `model-picker.component.spec.ts` must stay green untouched): `renders_current_level_with_check`; `pill_label_and_aria`; `opens_upward_panel_with_five_rows_no_search`; `arrow_keys_enter_pick_a_level`; `escape_and_outside_click_close`; `busy_agent_rows_disabled_with_hint`; `pending_pill_is_dimmed`; `uses_the_same_style_block_as_the_model_picker` (both components' style strings contain `PICKER_STYLES`); app spec `footer_shows_effort_pill_only_when_a_level_is_reported`.
- [ ] **Step 2:** `cd ui && npx ng test --watch=false --include='**/effort-picker.component.spec.ts'` — FAIL.
- [ ] **Step 3:** Move the shared rules into `picker-styles.ts`, switch `model-picker.component.ts` to it, build the component, wire the footer.
- [ ] **Step 4:** `cd ui && npx ng test --watch=false` — PASS (model-picker spec unchanged and green).
- [ ] **Step 5: Commit** `feat(ui): effort picker beside the model pill`.

### Task 6: Check in hmux Dev (manual — ask before launching)

- [ ] **Step 1:** Ask the owner, then `scripts/build-dev.sh --open`.
- [ ] **Step 2:** In a Dev Claude tab: pill shows the level the statusline reports and ✓ matches it; pick another level while idle and watch `/effort <level>` run, the pill dim, then settle; try while busy (disabled); switch to a model without effort (pill disappears); restart the agent and confirm `--effort` is carried over; compare pill/panel side by side with the model picker.
- [ ] **Step 3:** Record results in `docs/phase4-notes.md`; commit `docs: effort picker manual QA`.

---

## Self-review

Spec coverage: live level + ✓ (T2–T4), type `/effort` idle-only + pending (T4), hidden when unreported (T4–T5), restart keeps it (T3), matches model selector (T5), non-goals untouched. Types: `valid_effort`/`with_effort`/`Agent.effort` (T1) used in T3; `UsageMessage.effort`/`agent_effort` (T2) used in T3; `AgentDto.effort`/`AgentModelEvent.effort` (T3) mirrored in T4; `EFFORTS`/`showsEffort`/`EffortSwitcher` (T4) used in T5. The spec's claim "no stored choice" holds: only the last *reported* level is stored, for restart.
