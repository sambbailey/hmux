# Remember Picks and Auto-Compact Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans. Steps use checkbox syntax.

**Goal:** Claude tabs start with the last picked model/effort, and auto-compact near the context limit per `settings.json`.

**Architecture:** New `Settings` fields; the ACP runtime saves picks (generalising the existing mode pick) and applies saved values before a session goes Ready; at turn end it sends `/compact` when context >= threshold. UI adds two settings controls and one call in the handoff flow.

**Tech Stack:** Rust (`crates/hmux-core/src/settings.rs`, `src-tauri/src/acp_runtime/mod.rs`, `commands.rs`, `lib.rs`), Angular (`ui/src/app/{settings.ts,api.service.ts,mock-api.ts,settings panel,chat-pane.component.ts}`).

**Spec:** `docs/superpowers/specs/2026-12-01-remember-picks-auto-compact-design.md`

## Global Constraints
- Claude (ACP) tabs only. Defaults: `autoCompact` true, `autoCompactThreshold` 90, range 50..=95; invalid values on load fall back individually, `validate` rejects.
- A config option is "model" when its `category` is `model`, "effort" when `thought_level`, "mode" when `mode` (as the footer does).
- Never auto-compact twice in a row; never after the handoff brief turn; never with queued messages or a pending reload.
- Build/test in hmux Dev/QA only; ask before launching any app.

## Review Focus
- Saved model not offered by the adapter -> skipped, no error.
- A user pick during a session is not overwritten by the saved value.
- Context exactly at threshold compacts; one below does not; unknown context (None) does not.
- Auto-compact leaves context still >= threshold -> no second compact.
- `autoCompact` false -> never compacts.

### Task 1: Settings fields
**Files:** `crates/hmux-core/src/settings.rs`, its tests.
**Produces:** `Settings.claude_model: Option<String>`, `claude_effort: Option<String>` (`skip_serializing_if` none; trimmed, empty -> None, <=100 chars), `auto_compact: bool` (default true), `auto_compact_threshold: u8` (default `DEFAULT_AUTO_COMPACT_THRESHOLD = 90`; `MIN_AUTO_COMPACT_THRESHOLD = 50`, `MAX = 95`).
- [ ] Failing tests: `auto_compact_defaults_on_at_90`, `auto_compact_threshold_rejects_outside_50_95`, `bad_threshold_in_file_falls_back_alone`, `remembered_model_and_effort_round_trip_and_blank_is_none`.
- [ ] Run `cargo test -p hmux-core settings` — FAIL; implement (validate, normalized, load fallback); PASS.
- [ ] Commit `feat(settings): remembered model/effort and auto-compact settings`.

### Task 2: Remember and apply picks
**Files:** `src-tauri/src/acp_runtime/mod.rs`, `tests.rs`.
**Produces:** `Tab.pick: Option<(String, String)>` (category, value) replacing `mode_pick`; on `Pending::SetConfig` it saves: mode -> `claude_mode` (existing `save_mode`), model -> `claude_model`, thought_level -> `claude_effort` via a `save_pick(category, value)` that updates settings and calls `sink.settings_changed` only on change. `apply_saved_config(agent_id, tab)` called from `mode_set` before `Ready`: for each saved model/effort, if the tab has an option of that category, whose `options` contain the value and whose `current` differs, send `session/set_config_option` (no `pick`, so nothing is re-saved).
- [ ] Failing tests (fake adapter with `cfg_script()` options): `picking_a_model_saves_it_and_announces_settings`, `picking_effort_saves_claude_effort`, `a_new_session_applies_the_saved_model_and_effort` (fake sees `set_config_option` for each before the prompt), `a_saved_value_the_adapter_does_not_offer_is_skipped`, `applying_saved_values_does_not_save_again`.
- [ ] `cargo test -p hmux --features dev acp_runtime` — FAIL; implement; PASS.
- [ ] Commit `feat(acp): remember the last picked model and effort`.

### Task 3: Auto-compact
**Files:** `src-tauri/src/acp_runtime/mod.rs`, `tests.rs`, `src-tauri/src/commands.rs`, `src-tauri/src/lib.rs`.
**Produces:** `Tab.auto_compact_turn: bool`, `Tab.skip_auto_compact: bool`; `AcpRuntime::hold_auto_compact(&self, agent_id: &str)` sets `skip_auto_compact`; command `acp_hold_auto_compact(agent_id)`. In the `Pending::Prompt` completion, after `Ready` and before `send_next`: `let was_auto = take(auto_compact_turn); let skip = take(skip_auto_compact);` then if settings `auto_compact`, `!was_auto`, `!skip`, `!hold`, `!reload_after_turn`, queue empty, and stored `context_pct` rounded `>= threshold` -> `send_prompt(.., "/compact")`, `auto_compact_turn = true`, return (no Finished hook, as `send_next`).
- [ ] Failing tests: `auto_compact_sends_compact_when_context_reaches_the_threshold` (usage script 90%), `no_auto_compact_one_below_threshold`, `no_auto_compact_when_disabled`, `no_auto_compact_with_unknown_context`, `auto_compact_never_runs_twice_in_a_row` (context stays high after compact), `held_turn_is_not_auto_compacted`, `queued_message_goes_instead_of_auto_compact`.
- [ ] Run — FAIL; implement; PASS.
- [ ] Commit `feat(acp): auto-compact near the context limit`.

### Task 4: UI
**Files:** `ui/src/app/settings.ts`, `api.service.ts` (`Settings` type + `acpHoldAutoCompact`), `mock-api.ts`, the settings panel component that edits `claudeMode`, `chat-pane.component.ts`; their specs.
**Produces:** `Settings.claudeModel?: string; claudeEffort?: string; autoCompact?: boolean; autoCompactThreshold?: number`; `acpHoldAutoCompact(agentId): Promise<void>`; settings panel: checkbox "Auto-compact long conversations" and a number field "Compact at (%)" (50-95, disabled when off); `startHandoff` awaits `api.acpHoldAutoCompact(id)` before sending the brief prompt.
- [ ] Failing tests: settings panel toggles/saves `autoCompact` and a valid threshold, rejects 49 and 96; `handoff_holds_auto_compact_before_sending_the_brief_prompt` (call order).
- [ ] `cd ui && npx ng test --watch=false` — FAIL; implement; PASS.
- [ ] Commit `feat(ui): auto-compact settings; hold it during a handoff`.

### Task 5: Verification
- [ ] `cargo test --workspace --features hmux/dev`, `cargo clippy --workspace --features hmux/dev`, `cd ui && npx ng test --watch=false`: all green. Then `npm run dev:app` for the owner to try (dev build only).
