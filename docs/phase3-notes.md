# Phase 3 — Workspaces side rail: notes

Plan: `docs/superpowers/plans/2026-11-28-agmen-phase3-workspaces.md`.
Spec: `docs/superpowers/specs/2026-11-28-agmen-workspaces-design.md`.

## What shipped

- **Store** (agmen-core): selected workspace, last agent per workspace, a fallback
  to the first workspace and agent when the stored ids are stale, path dedupe
  (canonical path, so symlinks and trailing slashes count as the same folder),
  and rename, reorder and remove for workspaces.
- **Tauri**: workspace commands (`create`, `select`, `rename`, `reorder`, `remove`,
  `reveal`) plus `workspaces-changed` and `workspace-removed` events. Removing a
  workspace kills its sessions and emits `agent-removed` for each agent. It never
  touches files on disk. Reveal goes through `tauri-plugin-opener` from Rust.
- **UI**: a 56px side rail of project tiles. Tile states: needs-you count badge >
  done dot > working ring > quiet. Selection is shown by a pill and a fill. You
  can drag to reorder, and a native right-click menu offers Rename, Reveal in
  Finder and Remove (with a confirm). The ＋ tile and the first-run card open a
  folder picker. Shortcuts: ⌘1–9 switches workspace and ⌥⌘1–9 switches agent.
  They are matched on `KeyboardEvent.code` before xterm sees the key. A banner
  click for an agent in a hidden workspace switches to that workspace first.
- **AGMEN_TMUX_SOCKET** (new): overrides the tmux socket name, which defaults to
  `agmen`. `scripts/e2e-phase1.sh` now runs on a throwaway `agmen-e2e-<pid>`
  server and kills that server when it finishes, so it never creates sessions on
  the user's live `agmen` server.

## QA outcome

QA fixes, each in its own commit:

- Removing the workspace on screen no longer briefly mounts a pane for a sibling
  agent that is being removed. The fix clears the selection up front and has
  `dropAgent` skip selecting a neighbour while its workspace is being removed.
  Spec: `removing_workspace_never_selects_a_removed_agent`.
- A `workspaces-changed` refetch no longer reverts a newer `agent-status`. Status
  events that arrive while `getState` is in flight are re-applied on top of the
  snapshot. Spec: `refetch_keeps_newer_agent_status`.
- Removed the unused `opener:allow-reveal-item-in-dir` webview permission.
  Reveal is the `reveal_workspace` command.
- Rail visuals:
  - The needs-you badge pulses gently.
  - The working ring no longer rotates. It is a static ring at 0.6 alpha, inset
    4px, that breathes, and it no longer distorts or overflows the rail.
  - `overflow-x: hidden` on the rail.
  - Selection is a tinted fill plus a pill in the tile's colour, instead of an
    outline.
  - The badge and dot sit higher on the z-axis with more room.
  - Tiles start at titlebar + 12px, which lines up with the sidebar header.
  - The add tile's dashed border is `#666972`, about 3.1:1. The suggested
    `#5a5d66` measures 2.6:1.
  - The primary button fill is `#2b6be0`, which gives white text 4.9:1.
- Not changed, with reasons:
  - The first-run card already has a `data-tauri-drag-region` strip and
    `max-width: calc(100vw - 32px)`.
  - The terminal pane already refits on resize through a ResizeObserver. The
    "clipped banner" at 900×600 is xterm scrollback in the mock.

## Verification

- `cargo test --workspace` and `npm --prefix ui test -- --watch=false`: green.
- `SKIP_REAL_CLAUDE=1 scripts/e2e-phase1.sh`: E2E PASSED. The only warning is
  the skipped real-Claude step.
- Relaunch: built with `npm run build`, then quit and reopened Agmen.
  `events.log` shows `startup`, `tmux ok socket agmen`,
  `reconciled 1 live session(s)` and `attach afbdc0a`. The owner's Remux
  workspace and both of its agents are intact. The store migrated and now has
  `selected_workspace_id` and `last_agent_id`. tmux session
  `agm-w0d632d-afbdc0a` is still running.

## Screenshots (mock mode, headless Chrome)

- `/private/tmp/claude-501/-Users-sambailey-Development/c564adac-6e93-4677-9e62-69d0668d4c74/scratchpad/agmen-shots/p3-1280x800.png`
- `/private/tmp/claude-501/-Users-sambailey-Development/c564adac-6e93-4677-9e62-69d0668d4c74/scratchpad/agmen-shots/p3-900x600.png`
