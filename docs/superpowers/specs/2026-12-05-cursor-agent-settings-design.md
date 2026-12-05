# Cursor agent settings: design

## Intent

Settings has one "Agents" section that is all Claude. Cursor tabs exist now but have no settings, so a new Cursor tab starts on whatever `cursor-agent` picks. The owner wants (1) Claude and Cursor settings clearly separated and (2) a default model and a default mode for new Cursor tabs ("always that model, always Plan mode").

## Goals

- Left nav: the "Agents" entry becomes two entries, **Claude** and **Cursor**. Each holds only its own settings.
- Cursor page: **Default model** and **Default mode**.
- New Cursor tabs start on those. Resumed tabs keep what they had.

## Non-goals / anti-goals

- No change to what the Claude settings do or where their values are stored (existing `settings.json` keeps loading).
- Claude-only settings (hooks, skill, statusline, auto-compact, agent teams, usage, extra `claude` flags, use-default-settings) never appear on the Cursor page.
- A Cursor default must never be applied to a Claude tab, nor a Claude default (`defaultModel`) to a Cursor tab. Today `next_saved_set` (`acp_runtime/mod.rs`, ~3420) reads the Claude `default_model` for every tab; Cursor must not read it.
- No extra Cursor flags field in v1 (YAGNI).

## Constraints

- Real brand marks only (`brand-icons.ts`); the nav entries reuse the Cursor and Claude marks. See [[use-real-brand-icons]].
- Cursor's ids and names come from `cursor-agent` and are account-specific: never hard-code a model list.
- Settings validation lives in both `crates/hmux-core/src/settings.rs` and `ui/src/app/settings.ts`; keep them in step.

## Approaches

Layout: (A) own left-nav entry per agent, (B) Claude | Cursor switcher inside Agents, (C) stacked subheadings. **A chosen**: scales to more agents, no new widget, anchors already exist.

Model list: (A) live `cursor-agent models`, (B) free text. **A chosen**: no mistyped ids.

## Design

**Settings fields** (`Settings`, serde camelCase, defaults keep old files valid): `cursor_model: Option<String>` (None = Auto, i.e. "let Cursor choose"); `cursor_mode: String`, one of `agent | plan | ask`, default `agent`. Validate `cursor_mode` against that list and `cursor_model` against `MAX_PICK_LEN` and no whitespace/newlines.

**Model list command**: a Tauri command `cursor_models` runs the user's `cursor-agent models` (via `find_cursor_agent`, login `PATH`, scrubbed env, a timeout of a few seconds) and parses its `id - Name` lines (skip the "Available models" header) into `[{id, name}]`. Failure kinds the UI can tell apart: `not_installed`, `not_logged_in`, `failed`. The output never includes account details; do not log it.

**UI**: `sections` gets `claude` and `cursor` in place of `agents` (nav icons: the Claude and Cursor marks). The Claude page is today's Agents content moved as is, minus the "Claude Code" subhead rename. The Cursor page has two rows (Default model: `hmx-select` fed by `cursor_models`, first option "Auto"; Default mode: Agent / Plan / Ask). While the list loads or when it fails, the model row shows a short message ("cursor-agent isn't installed", "Log in with `cursor-agent login`") and keeps the saved value selectable. A saved model missing from the list is shown as-is.

**Applying**: on a Cursor tab's **new** session only (not `session/load`), after the adapter reports its models and modes, set the saved mode (if it differs from the session's current) and the saved model (if offered and different), through the same path the Cursor footer pickers use. Order: mode, then model. A value the adapter does not offer is skipped silently. Ticket-agent Cursor tabs use the same defaults.

**Persistence of picks**: a mode or model picked in a Cursor tab does not change these defaults (that is Claude's remembered-pick behaviour; Cursor has none in v1).

## Left to the builder

Exact nav icons and copy; the timeout and parsing details of `cursor-agent models`; how the existing Cursor footer pickers set model and mode (reuse it, don't add a second path); test fixtures (capture real `cursor-agent models` output, minus nothing sensitive: it lists model names only).

## Review focus

- Old `settings.json` with no Cursor fields loads and behaves as before (Auto, Agent).
- Cursor not installed / logged out: Cursor page is usable and the saved value survives.
- A saved model that Cursor later retires: new tab starts on Cursor's default, no error.
- Claude tabs and Claude defaults are untouched by every Cursor default, and vice versa.
- Resumed Cursor tab keeps its own model and mode.
