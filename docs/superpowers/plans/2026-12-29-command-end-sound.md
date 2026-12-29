# Command End Sound Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A saved command that ends on its own raises an alert with its own sound.

**Architecture:** Alerts carry a tone (agent or command) from the runtime to whatever plays them. The session watch raises one alert per command whose end it just recorded.

**Tech Stack:** Rust (hmux-runtime, hmux-daemon, src-tauri), Angular.

**Spec:** `docs/superpowers/specs/2026-12-29-command-end-sound-design.md`

## Global Constraints

- A payload without a tone means the agent sound.
- The command sound is always `hmux-command.wav`, whatever `alertSound` says.
- Exit codes 130 and 143 raise nothing. Nor does a command found ended at boot.
- Show banners, Play sound and the shared `sound_gate` apply.

## Review Focus

- A second tick after the end: no second alert (Task 2).
- The command's tab on screen: silent (Task 2).
- Banners off: notification center entry only (Task 2).
- An older server or remote that sends no tone: agent sound (Task 1).
- Agent sound set to macOS: the command sound is still the file (Task 1).

### Task 1: Alerts carry a tone

**Files:** `crates/hmux-runtime/src/{notify,host,hooks_runtime,tmux_recovery}.rs`, `crates/hmux-runtime/src/tickets/host.rs`, `src-tauri/src/{lib,commands,server_link,tauri_host}.rs`, `src-tauri/src/notify/macos.rs`, `src-tauri/tauri.conf.json`, `src-tauri/sounds/hmux-command.wav`, `ui/src/app/api.service.ts`

**Produces:** `notify::Tone { Agent (default), Command }`, serialized `"agent"` / `"command"`; `tone: Tone` on `Banner` and `AgentToastEvent`; `notify::sound_file(Tone) -> Option<&'static str>`; `notify::play_alert_sound(Tone)`; `Host::play_alert_sound(&self, Tone)`; `LinkEvent::Sound(Tone)`.

- [ ] Tests: the file for each tone, with `system` picked too; a banner's tone survives `banner_payload` and the link; a missing or unknown tone reads as `Agent`; a toast's tone reaches `LinkEvent::Sound`.
- [ ] Implement; `show_banner` takes an optional `tone`, and the UI type gets it.
- [ ] Run the notify and server_link tests; commit.

### Task 2: A command's end raises an alert

**Files:** `crates/hmux-runtime/src/{app_state,command_alert,tmux_recovery,lib}.rs`, `ui/src/app/{settings-panel.component,api.service}.ts`

**Produces:** `note_run_ends(..) -> Vec<EndedCommand { agent_id: String, end: RunEnd }>`; `command_alert::raise(host: &impl Host, ended: &EndedCommand)`; `command_alert::text(end: RunEnd) -> Option<(String, &'static str)>` giving body and kind (`done` or `failed`, which has the red mark).

- [ ] Tests: text for code 0, 1, 130 and 143; tick with a really ended command gives one alert with `Tone::Command`, none on the next tick, none with its tab on screen, only a notification center entry with banners off.
- [ ] Implement. Title is "<workspace> · <tab>", as for agents. Body: "Finished in 4m 12s" or "Failed (exit 1) after 3s".
- [ ] Settings notes: "When an agent needs you or finishes, or a command ends. The Dock badge is unaffected." and "With each banner or in-app toast (once per burst). Commands have their own sound."
- [ ] Run the runtime tests, then the full suite; look at the settings page; commit.
