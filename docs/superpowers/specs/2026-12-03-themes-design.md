# Built-in Themes: Design

**Date:** 2026-12-03
**Status:** Approved approach (owner decisions below); plan in `docs/superpowers/plans/2026-12-03-themes.md`.
**Supersedes:** the "themes out of scope" line in `2026-11-28-agmen-settings-design.md`.

## Intent

Agmen (hmux) ships one dark look. Other apps people use beside it (editors, terminals) offer Dark, Light and Nord, and users expect the same here. Add those three as fixed, built-in themes, chosen in Settings → Appearance, applied to the whole window including terminals.

## Goals

- Three themes: **Dark** (today's look, unchanged), **Light**, **Nord**.
- Every surface follows the theme: chrome, menus, popovers, settings, Claude (chat) tabs, board, transcript, and the xterm terminal palette.
- Status colours (`--st-running`, `--st-needs-you`, `--st-done`, `--st-idle`, `--st-stopped`, `--danger`, `--accent-fill`, …) are tuned per theme so text and dots stay readable (WCAG AA: 4.5:1 for text, 3:1 for non-text marks) on that theme's backgrounds.
- Choice persists in the existing settings file and applies at launch with no flash of the wrong theme.
- Switching applies live, including to open terminals; no restart.

## Non-goals

- User-defined or editable themes, theme import, per-project themes.
- "Follow macOS appearance" (auto). Not requested; possible later (open question).
- Changing the Dark look. Converting literals to variables must leave Dark pixel-identical (or within an alpha rounding of ≤ 0.01 where two near-identical washes are merged).
- Theming Claude Code's own TUI colours inside terminal tabs (Claude Code picks its 24-bit colours from its own `/theme`; see Open questions).

## Decisions (owner)

1. Three fixed built-ins: Dark, Light, Nord. Why: parity with other apps.
2. Status colours re-tuned per theme, not shared.
3. xterm palette follows the UI theme.
4. **Token swap.** `:root` in `ui/src/styles.css` stays Dark. `[data-theme='light']` and `[data-theme='nord']` blocks override the same CSS custom properties. The attribute lives on `<html>`.

## Approaches considered

| Approach | Verdict |
|---|---|
| **Token swap** (`:root` = Dark, `[data-theme=…]` overrides) | **Chosen.** One stylesheet, one set of names; a theme is just a value table. Components never know which theme is on. |
| Separate stylesheet per theme | Rejected: every new rule must be written three times; themes drift. |
| CSS `filter: invert()` / hue-rotate hack | Rejected: mangles status colours, images, and the terminal; no per-theme tuning. |

## Design

### Tokens

- Existing tokens keep their names. Dark values unchanged.
- ~80 hard-coded colour literals in component styles become tokens. Where a literal is a translucent version of a status colour (e.g. `rgba(245,165,36,0.3)`), it becomes `color-mix(in srgb, var(--st-needs-you) 30%, transparent)` — identical in Dark, automatically right in other themes.
- New tokens only where no existing token carries the meaning (pop-over background, input background, focus border/ring, switch off/knob, scrim, washes, primary hover/active, diff text, tag tones, tool-dot colours, badge text on amber, `--ident-strength`).
- `color-scheme` is set per theme so native scrollbars/form bits match.
- Identity hues computed in TypeScript (project tile colours, team member colours) keep their hex lists; CSS renders them through `color-mix(in oklab, var(--tint) var(--ident-strength), var(--text))`, where Dark uses 100% (unchanged) and Light/Nord darken or soften them for contrast.

### Palettes (proposed; contrast-checked)

Values with contrast against the theme's main backgrounds. A `scripts/check-theme-contrast.mjs` gate enforces the minimums in CI.

**Light**: pane `#ffffff`, sidebar `#f7f7f8`, surface `#ffffff`, pop `#ffffff`, input `#ffffff`, hairline `#ececef`, border `#e2e2e6`, divider `#dcdce0`, field-border `#8e8e96` (3.25:1), hover `#f2f2f4`, selected `#ececef`, text `#1b1b1f` (17:1), text-2 `#4d4d55` (8.4:1), text-3 `#66666e` (5.7:1; 4.8 on `#ececef`), accent `#4f4fd6` (6.1:1), primary `#1b1b1f`/`#ffffff`, accent-fill `#1f9d55` (3.5:1, non-text), danger `#c0303a` (5.6:1), st-running `#1b1b1f`, st-needs-you `#965400` (5.9:1), st-done `#177a40` (5.4:1), st-idle `#a3a3ab`, st-stopped = danger, badge text on amber `#ffffff` (5.9:1).

**Nord** (from the Nord palette, lightened where Nord's own values fail AA): pane `#2e3440` (nord0), sidebar `#292e39`, surface `#3b4252` (nord1), pop `#343a47`, input `#2e3440`, hairline `#3b4252`, border `#434c5e` (nord2), divider `#4c566a` (nord3), field-border `#7b88a1` (3.5:1), hover `#3b4252`, selected `#434c5e`, text `#eceff4` (nord6), text-2 `#d8dee9` (nord4), text-3 `#aab3c5` (5.9:1 on pane, 4.8 on surface), accent `#88c0d0` (nord8), primary `#88c0d0`/`#2e3440` (6.2:1), accent-fill `#a3be8c` (nord14), danger `#eb9aa1` (5.8:1; nord11 `#bf616a` is only 3.1:1), st-running `#eceff4`, st-needs-you `#ebcb8b` (nord13), st-done `#a3be8c`, st-idle `#5c667a`, badge text on amber `#2e3440` (8:1), switch knob `#2e3440`.

**Terminal palettes** (ANSI colours ≥ 4.5:1 on the pane, except `black`/`brightWhite` which are background-side colours):
- Dark: today's `TERMINAL_THEME`, unchanged.
- Light: fg `#1b1b1f`, red `#c0303a`, green `#177a40`, yellow `#8a5a00`, blue `#2f5fd0`, magenta `#9a3a9a`, cyan `#0b7285`, white `#6b6b73`, brightBlack `#66666e`, bright* = darker variants (`#a8262f`, `#13692f`, `#744b00`, `#2250b8`, `#86308a`, `#095e6e`), brightWhite `#8c8c94`.
- Nord: the Nord terminal palette with red/magenta lifted to AA: red `#de8790`, brightRed `#e0949b`, magenta `#c58fb8`, brightMagenta `#cba0c4`, brightBlack `#9aa4b8`; the rest per Nord (`#a3be8c`, `#ebcb8b`, `#81a1c1`, `#88c0d0`, `#e5e9f0`, …).

### Applying the theme

- `settings.json` gains `"theme": "dark" | "light" | "nord"` (default `dark`; unknown values on load fall back to `dark`, like every other field).
- The UI sets `<html data-theme="…">` from settings (Dark removes nothing: `:root` already is Dark, but the attribute is still set for clarity) and mirrors the choice to `localStorage`.
- **No flash:** `main.ts` applies the mirrored theme synchronously before Angular bootstraps (CSP forbids inline scripts in `index.html`). Rust also sets the native window background colour and macOS appearance (`set_theme`: Light → light, Dark/Nord → dark, which also fixes traffic-light and overlay title bar contrast) at startup, before the window is shown, and again on save.
- Terminals receive the theme as an input (like `fontSize`) and swap `term.options.theme` live.

### Settings UI

Settings → Appearance gains a **Theme** row above Font size, using the existing `hmx-select` (Dark / Light / Nord). Saves immediately, like every other setting.

## Risks

- **Claude Code TUI colours on Light.** Claude Code terminal tabs draw with their own 24-bit colours; in its dark theme some text is near-white and unreadable on a white pane. Mitigation is outside this feature (user sets Claude Code `/theme light`) unless the owner wants us to do more (open question).
- **Missed literals** leave dark patches in Light. Mitigation: a literal scan in the same CI script fails on any new hex/rgba in component styles outside an allowlist.
- **Angular component style budget** (`anyComponentStyle` warning at 7 kB): `color-mix(...)` strings are longer than hex; AppComponent is near its budget. Mitigation: move shared rules into `styles.css` as earlier features did.

## Open questions (owner)

1. Add a fourth "System" choice that follows macOS light/dark? (Out of scope now.)
2. On Light, should hmux nudge or set Claude Code's own theme for terminal tabs (e.g. pass a theme in the tab's environment/config), or leave it to the user with a note in Settings?
3. Theme picker: plain dropdown (planned), or swatch cards showing a preview of each theme?
4. Nord accuracy vs contrast: OK to lift Nord's red/magenta/comment colours to meet AA (planned), or keep canonical Nord values?
