# Theme picker + six new themes

Approved mock: `docs/design/theme-picker-mock.html` (owner: "yes build it", 2026-12-14).

## Why

The Appearance theme dropdown shows names only: you can't see a theme until you apply it. And three themes (Dark, Light, Nord) is a thin choice.

## Goals

- Settings → Appearance → Theme becomes a grid of cards, each a live mini-window drawn with that theme's real tokens (sidebar, tabs, Claude mark, terminal ANSI, status dots).
- Hover or arrow-key a card previews the whole app (existing `themePreview` path). Click / Enter / Space saves. Leaving the grid or Esc reverts.
- All / Dark / Light filter above the grid.
- Six new themes: Tokyo Night, Catppuccin Mocha, Gruvbox, Rosé Pine (dark); Catppuccin Latte, Solarized Light (light).
- System picks which dark and which light theme it switches between (two small selects under the grid, shown while System is chosen). Defaults Dark / Light, so nothing changes for existing users.

## Non-goals

- User-defined / imported themes.
- Changing Dark, Light or Nord.

## Anti-goals

- Accent outlines on the selected card (selection = `selected` fill + check; accent ring only on keyboard focus).
- A theme that fails the contrast gate.

## Approaches

1. **Card grid in Settings, tokens scoped per card** (picked). Each card's mini-window sits under its own `data-theme` so it reuses the real tokens; no duplicated palette data in TS.
2. Keep the dropdown, add a large preview panel beside it. Rejected: one preview at a time, still name-first.
3. Swatch strips instead of mini-windows. Rejected: doesn't show how the app reads.

## Design

- **Theme metadata**, one table per side:
  - UI `theme.ts`: `THEMES` gains `kind: 'dark' | 'light' | 'auto'`; `ResolvedTheme` gains the new ids. `resolveTheme(t, systemDark, pair)` uses the pair for `system`.
  - Backend `hmux-core` `settings.rs`: `THEMES` table with id, dark?, pane bg. `theme_is_dark(id)`, `theme_bg(id)`. New settings `themeDark` (default `dark`, must be a dark theme) and `themeLight` (default `light`, must be light); invalid values reset alone on load.
- **Ids**: `tokyo-night`, `mocha`, `gruvbox`, `rose-pine`, `latte`, `solarized-light`.
- **Palettes**: full token blocks in `styles.css`; each passes `scripts/check-themes.mjs` (which now checks every block and accepts hyphenated ids). Rosé Pine's done status uses foam (teal); it has no green.
- **Terminals**: one xterm palette per new theme in `terminal-themes.ts`, ANSI text colours ≥ 4.5:1 on the pane.
- **Window chrome** (`window_theme.rs`): appearance and background from the backend table; `system` uses the pair.
- **Claude Code tabs**: `--settings {"theme": dark|light}` from the resolved theme's kind (System via pair + OS).
- **Pre-boot**: `main.ts` mirror also stores the pair so the first paint is right.
- **Picker**: new `hmx-theme-picker` component (radiogroup, roving tabindex, arrows move by grid column). Mini-window CSS shared in `styles.css`.

## Left to the builder

Exact palette values (start from the mock, adjust to pass the gate), card grid sizing at narrow widths.
