# Cursor Agent Settings Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Split Settings → Agents into separate Claude and Cursor pages, and give new Cursor tabs a saved default model and default mode.

**Architecture:** Two new `Settings` fields (`cursor_model`, `cursor_mode`) mirrored in the UI; a `cursor_models` Tauri command that runs `cursor-agent models`; the runtime applies the saved Cursor defaults after a **new** Cursor session starts, through the same `set_config_option` / `set_mode` calls Claude tabs use, while keeping Claude and Cursor defaults apart. UI: the "Agents" nav entry becomes "Claude" and "Cursor".

**Tech Stack:** Rust (`crates/hmux-core`, `src-tauri/src/acp_runtime/`, `src-tauri/src/commands.rs`), Angular (`ui/src/app/`).

**Spec:** `docs/superpowers/specs/2026-12-05-cursor-agent-settings-design.md`

## Global Constraints

- One board ticket for this whole plan; work tasks in order, one commit per task.
- Old `settings.json` files (no Cursor fields) must load unchanged: Cursor model `None` (Auto), Cursor mode `"agent"`.
- Cursor mode values: `agent | plan | ask`. `cursor_model` is an opaque id string (`MAX_PICK_LEN`, no whitespace or newlines).
- A Cursor default never applies to a Claude tab, and `default_model` (Claude's) never applies to a Cursor tab.
- Brand marks only from `ui/src/app/brand-icons.ts` (`BRAND_ICONS.claude`, `BRAND_ICONS.cursor`).
- Never log `cursor-agent` output; never quit or relaunch prod hmux (verify in `hmux Dev` only).

## Review Focus

- Old settings file with no Cursor fields → Auto + Agent (Task 1 test).
- `cursor-agent` missing or logged out → Cursor page still usable, saved value kept (Tasks 2 and 4 tests).
- Saved model Cursor no longer offers → new tab starts on Cursor's own default, no error (Task 3 test).
- Claude tab with Cursor defaults saved, and Cursor tab with a Claude `defaultModel` saved → neither is touched (Task 3 tests).
- Resumed (`session/load`) Cursor tab keeps its own model and mode (Task 3 test).

---

### Task 1: Cursor settings fields

**Files:**
- Modify: `crates/hmux-core/src/settings.rs` (fields next to `claude_mode` ~line 78, defaults ~111, `validate` ~202, `load` fallback ~243; add `CURSOR_MODES: [&str; 3] = ["agent","plan","ask"]`, `DEFAULT_CURSOR_MODE = "agent"`)
- Modify: `ui/src/app/settings.ts` (defaults, `validateSettings`, and a `CURSOR_TAB_MODES` list of `{value,label}` Agent/Plan/Ask), `ui/src/app/api.service.ts:373` (`SettingsDto` gains `cursorModel?: string | null`, `cursorMode?: string`), `ui/src/app/mock-api.ts` settings defaults
- Test: `settings.rs` tests, `ui/src/app/settings.spec.ts`

**Interfaces:**
- Produces: `Settings { cursor_model: Option<String>, cursor_mode: String }` (serde camelCase `cursorModel`, `cursorMode`); TS `SettingsDto.cursorModel`, `.cursorMode`; `CURSOR_TAB_MODES`.

- [ ] **Step 1: Failing tests:** `cursor_defaults_are_auto_and_agent` (default `Settings`), `old_settings_file_without_cursor_fields_loads_with_defaults` (`{"sound":false}`), `cursor_mode_rejects_unknown_modes_and_bad_one_falls_back_alone` (`"yolo"` falls back to `agent`, other fields kept), `cursor_model_rejects_whitespace_and_newlines`; TS: `settings.spec.ts` `cursor_mode_and_model_validate` mirroring them.
- [ ] **Step 2:** `cargo test -p hmux-core settings::` and `cd ui && npx ng test --include src/app/settings.spec.ts --watch=false`; expect FAIL.
- [ ] **Step 3:** Implement the fields, defaults, validation and load fallback exactly as `claude_mode` does.
- [ ] **Step 4:** Same commands; expect PASS. **Commit** `feat(settings): cursor default model and mode fields`.

### Task 2: `cursor_models` command

**Files:**
- Create: `src-tauri/src/acp_runtime/cursor_models.rs` (declare `pub mod cursor_models;` in `acp_runtime/mod.rs` next to `cursor_auth`)
- Modify: `src-tauri/src/commands.rs` (command next to `cursor_auth_status`), `src-tauri/src/lib.rs:509` (register), `ui/src/app/api.service.ts` (`cursorModels()`), `ui/src/app/mock-api.ts`
- Test: `cursor_models.rs` tests

**Interfaces:**
- Produces: `pub struct CursorModel { pub id: String, pub name: String }` (serialize); `pub fn parse(text: &str) -> Vec<CursorModel>` (skips the `Available models` header and blank lines; a line is `<id> - <name>`; a trailing ` (default)` / ` (current)` marker is part of the name and dropped); `pub fn list(path_env: Option<&OsStr>, home: Option<&Path>) -> Result<Vec<CursorModel>, ModelsError>` with `enum ModelsError { NotInstalled, NotLoggedIn, Failed }` (serialized as `"not_installed" | "not_logged_in" | "failed"`); Tauri `cursor_models() -> Result<Vec<CursorModel>, String>` where the `Err` string is that kind; TS `cursorModels(): Promise<{ id: string; name: string }[]>` rejecting with the kind.

- [ ] **Step 1: Failing tests:** `parse_reads_id_and_name_lines` (fixture: capture real `cursor-agent models` output once; it lists model names only, no account data), `parse_skips_header_and_blanks`, `parse_keeps_bracketed_ids`, `list_without_cursor_agent_is_not_installed` (empty `PATH`/home).
- [ ] **Step 2:** `cargo test -p hmux --lib cursor_models::`; expect FAIL.
- [ ] **Step 3:** Implement. Run via `find_cursor_agent` (`launch.rs`), scrubbed env + login `PATH`, a 10 s timeout, in `spawn_blocking`; map "not logged in" output (see `cursor_auth::parse_status`) to `NotLoggedIn`; never log output.
- [ ] **Step 4:** PASS. **Commit** `feat: cursor_models command`.

### Task 3: Apply Cursor defaults to new Cursor sessions

**Files:**
- Modify: `src-tauri/src/acp_runtime/mod.rs` (`set_mode` ~3310 and `next_saved_set` ~3420)
- Test: `src-tauri/src/acp_runtime/tests.rs` (use `fx_cursor`; the fake adapter's `config` script)

**Interfaces:**
- Consumes: Task 1 `Settings.cursor_model`, `.cursor_mode`.
- Produces: for a Cursor tab whose session came from `session/new`: send `session/set_mode` with `cursor_mode` when it differs from the session's current mode and the adapter offers it, then set `cursor_model` via `session/set_config_option` on the `model` category when offered and different; skip silently otherwise. `session/load` sessions get neither. `next_saved_set` uses `cursor_model` for Cursor tabs and `default_model` only for Claude tabs.

- [ ] **Step 1: Failing tests:** `new_cursor_session_gets_saved_mode_then_model`, `saved_cursor_model_not_offered_is_skipped_quietly`, `cursor_mode_already_current_sends_nothing`, `resumed_cursor_session_keeps_its_own_model_and_mode` (store has a session id, adapter `load: true`), `claude_tab_ignores_cursor_defaults`, `cursor_tab_ignores_claude_default_model` (`default_model = "claude-sonnet-5-5"` saved; no `set_config_option`).
- [ ] **Step 2:** `cargo test -p hmux --lib acp_runtime::`; expect FAIL.
- [ ] **Step 3:** Implement. The `is_claude` branch in `set_mode` stays for Claude; the Cursor branch replaces the current "its own stands" no-op using the adapter's mode list (read from the session reply the way the Cursor footer pickers do). Ticket-agent Cursor tabs go through the same path.
- [ ] **Step 4:** whole `cargo test -p hmux --lib` PASS. **Commit** `feat(acp): new Cursor sessions start on the saved model and mode`.

### Task 4: Split the settings pages

**Files:**
- Modify: `ui/src/app/settings-panel.component.ts` (`SETTINGS_SECTIONS` ~36: replace `agents` with `claude` ("Claude") and `cursor` ("Cursor"); nav icons use `BRAND_ICONS`; default `section` signal ~569 and `initialSection` users in `app.component.ts` (`'agents'` → `'claude'`); move the existing Agents content under `@case ('claude')`; add `@case ('cursor')`)
- Test: `ui/src/app/settings-panel.component.spec.ts`

**Interfaces:**
- Consumes: Task 1 settings fields and `CURSOR_TAB_MODES`; Task 2 `api.cursorModels()`.

- [ ] **Step 1: Failing tests:** `nav_lists_claude_and_cursor_not_agents`, `claude_page_has_claude_settings_and_cursor_page_has_none_of_them` (no hooks/skill/teams/auto-compact/flags on Cursor), `cursor_page_model_options_come_from_cursor_models_with_auto_first`, `cursor_page_picking_saves_cursor_model_and_mode` (patch calls), `cursor_not_installed_shows_message_and_keeps_saved_value`, `cursor_not_logged_in_shows_login_hint`, `saved_model_missing_from_list_is_still_shown`. Existing tests that open `'agents'` are updated to `'claude'`.
- [ ] **Step 2:** `cd ui && npx ng test --include src/app/settings-panel.component.spec.ts --watch=false`; expect FAIL.
- [ ] **Step 3:** Implement. Cursor page = one group, two rows (Default model `hmx-select`, Default mode `hmx-select`), copy: model note "For new Cursor tabs. Auto lets Cursor choose."; mode note "New Cursor tabs start in this mode."; load models when the page first shows.
- [ ] **Step 4:** Full `cd ui && npm test -- --watch=false` PASS. **Commit** `feat(ui): separate Claude and Cursor settings pages`.

### Task 5: Verify in the real app

**Files:** `docs/qa/QA.md` (add a Cursor-settings section)

- [ ] **Step 1:** `npm test` (full cargo + UI) passes.
- [ ] **Step 2:** `./scripts/build-dev.sh` (no `--open`). Do NOT open or launch any app: ticket agents never do. Write these checks in `docs/qa/QA.md` as "not run (owner to check in hmux Dev)" with the exact steps: Settings shows Claude and Cursor; pick a model and Plan; a new Cursor tab starts with both applied; reopen the app and the resumed tab is unchanged; with `cursor-agent` off `PATH` the Cursor page shows the not-installed message.
- [ ] **Step 3:** Fix divergences, each with a failing test first. **Commit** `docs(qa): cursor settings checks`.
