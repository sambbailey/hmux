# Claude tab picker shortcuts — design

Short design (small change). Date: 2026-12-08.

## Intent

Change a Claude (SDK/ACP) tab's Model, Effort and Mode from the keyboard, both
mid-conversation and before the first message. Today they are mouse-only
`hmx-option-picker` pills in `chat-footer.component.ts`. Keys follow Claude
Code CLI muscle memory, so users of both tab kinds don't learn two sets.

## Goals

| Key | Where | Does |
|---|---|---|
| ⇧Tab | composer textarea focused | Cycle Mode: Manual → Accept edits → Plan → Manual |
| ⌥P | anywhere in the chat pane | Open the Model picker (keyboard lands in its list) |
| ⌥E | anywhere in the chat pane | Cycle Effort up one step, wrapping to the lowest |
| ⌥M | anywhere in the chat pane | Open the Mode picker (the only way to Auto / Bypass by key) |
| ⌘K | palette | "Model…", "Effort…", "Mode…" entries open the matching picker on the active Claude tab, with key hints |

- Pill tooltips name their key: "Model (⌥P)", "Effort (⌥E)", "Mode (⇧Tab, ⌥M)".
- After a cycle, the changed pill flashes briefly (fill contrast, not outline, not accent; no animation under reduced motion). No toast.

## Non-goals

- Claude Code terminal tabs: the CLI owns its own keys there.
- Rebindable shortcuts or a shared shortcut registry.
- Window-level (global) handling.

## Anti-goals

- ⇧Tab must never land on Auto or Bypass permissions. Those need a deliberate pick.
- ⇧Tab must not break reverse focus movement outside the composer.
- A shortcut must never fire into a terminal tab's xterm.

## Constraints and decisions

- **Cycle what the pill offers**, not hardcoded lists: choices come from the
  adapter once started (Cursor tabs differ) and from `START_CHOICES` before.
  Mode cycle = the offered modes filtered to `default`, `acceptEdits`, `plan`
  (in that order; skip any not offered). Effort cycle = offered order.
- **Shortcut mode changes affect this tab only.** A picker click keeps today's
  behaviour (also becomes the default for new tabs); a cycle does not.
- **Reuse the existing pick paths**: `choose` after start, `chooseAtStart`
  before. Pending dimming, adapter errors and the `failed` notice come free.
- While a picker is `disabled` (tab starting), the key does nothing and the
  pill shows its disabled hint as it does on hover.
- Match ⌥ keys on `e.code` (`KeyP`, `KeyE`, `KeyM`): on macOS ⌥P types `π`.
- ⌥P/⌥E/⌥M are ignored while the slash menu or actions menu is open; ⇧Tab is
  ignored while the slash menu is open.
- Shared CSS (the flash) goes in `ui/src/styles.css`: the chat pane's style
  budget is full.

## Approaches

1. **Pane-level keys; footer does the work (picked).** Chat pane handles keys
   on its host; calls new footer methods `cycle(category)` / `open(category)`.
   Small, works per split pane, reuses pick logic.
2. Window-level handler in `app.component`. Global ⇧Tab fights focus
   movement; must resolve the active pane across splits. Rejected.
3. Shared shortcut registry driving keys, palette hints and tooltips.
   Cleanest long-term but a refactor of every existing shortcut. Rejected
   for now (could be its own idea later).

## Left to the builder

- How the ⌘K entries reach the active pane's footer (e.g. a small injectable
  that the active chat pane listens on, keyed by agent id).
- Exact flash duration and token (within DESIGN.md).
- Tests: footer `cycle`/`open` unit specs (started and not started, Cursor
  options, mode filter, disabled), chat-pane key routing spec (`e.code`,
  menus open, ⇧Tab outside composer untouched).
