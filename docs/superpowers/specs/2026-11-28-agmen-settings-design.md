# Agmen — Settings (Phase 4a) — Short design

*Date: 2026-11-28 · Status: approved by owner ("yes just to start some settings off") · Parent: `2026-11-28-agmen-design.md`*

## Intent
A starter settings area so the owner can tune Agmen without editing code. Small, a few switches; grows later.

## Placement (owner-approved)
- ⚙ button pinned to the **bottom of the side rail** (bottom-left corner), below the workspace tiles. Active state when open.
- **⌘,** toggles settings (window-level, like ⌘1–9; never reaches xterm). **Esc** or ⚙ again closes. Selecting a workspace/agent also closes.
- Settings **replaces the main pane area** (sidebar stays). The terminal pane unmounts while open (tmux keeps running), remounts on close.
- Version (`v0.1.0 · sha`) moves from the sidebar footer into Settings → About.

## Settings v1 (designer's calls)
| Section | Setting | Type / default | Effect |
|---|---|---|---|
| Agents | Extra `claude` flags | string, default `""` (e.g. `--dangerously-skip-permissions`) | Appended to `exec claude …` for **new agents and restarts** only. Max 500 chars, no newlines. Running agents untouched. Shows preview `claude <flags>`. |
| Notifications | Show banners | bool, `true` | Off → no banners at all (tray/Dock badge unaffected). |
| Notifications | Play sound | bool, `true` | Off → banner content has no sound. |
| Terminal | Font size | int 10–20, `13` | Applies live to the open pane (refit + resize). |
| Claude Code hooks | Status | read-only: installed ✓ / not installed, settings path | "Reinstall hooks" button re-runs the installer. |
| About | Version | read-only | `v{version} · {sha}` |

Changes save immediately (no Save button). Invalid input shows inline error and isn't saved.

## Backend
- `crates/agmen-core/src/settings.rs`: `Settings { claude_args: String, banners: bool, sound: bool, font_size: u8 }`, all `#[serde(default)]` with the defaults above; `load(path)` (missing/corrupt → defaults, never fails startup), `save(path)` atomic; `validate()` (clamps nothing — rejects out-of-range font, args with `\n`/`\r` or >500 chars).
- File: `<data dir>/settings.json` (`Paths.settings`). Separate from `store.json`.
- `tmux::agent_command_with(shell, args)` / resume variant append `args` after `claude` (before `--resume`).
- `AppState.settings: Mutex<Settings>`; spawn/restart read `claude_args`; hooks_runtime checks `banners`; notifier `notify(Banner{.., sound})`.
- Commands: `get_settings() -> SettingsDto`, `update_settings(settings) -> SettingsDto` (validate, save, emit `settings-changed`), `hooks_status() -> { installed: bool, settingsPath: string|null }`, `reinstall_hooks() -> HooksStatus`.

## UI
- `settings-panel.component.ts` (sections above), ⚙ in `workspace-rail.component.ts` (emits `openSettings`), `matchShortcut` gains `{kind:'settings'}` for ⌘, (`code === 'Comma'`), app toggles `settingsOpen` signal.
- Terminal pane takes `fontSize` input from settings.
- Mock mode: settings + hooks status mocked.

## Non-goals
Full agent command override, per-workspace settings, themes, font family, SSH hosts, a separate Settings window.

## Anti-goals
Changing a setting never restarts or disturbs running agents. A corrupt settings file never blocks startup.
