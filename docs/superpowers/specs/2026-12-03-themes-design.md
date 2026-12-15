# Built-in Themes: Design

**Date:** 2026-12-03
**Status:** Approved approach; owner decisions below, amended 2026-12-04 (System choice, per-process Claude Code theme, live arrow-key preview, lifted Nord); plan in `docs/superpowers/plans/2026-12-03-themes.md`.
**Supersedes:** the "themes out of scope" line in `2026-11-28-agmen-settings-design.md`.

## Intent

Agmen (hmux) ships one dark look. Other apps people use beside it (editors, terminals) offer Dark, Light and Nord, and users expect the same here. Add those three as fixed, built-in themes, chosen in Settings → Appearance, applied to the whole window including terminals.

## Goals

- Three themes: **Dark** (today's look, unchanged), **Light**, **Nord**, plus a **System** choice that follows macOS light/dark (resolves to Dark or Light, never Nord).
- Every surface follows the theme: chrome, menus, popovers, settings, Claude (chat) tabs, board, transcript, and the xterm terminal palette.
- Status colours (`--st-running`, `--st-needs-you`, `--st-done`, `--st-idle`, `--st-stopped`, `--danger`, `--accent-fill`, …) are tuned per theme so text and dots stay readable (WCAG AA: 4.5:1 for text, 3:1 for non-text marks) on that theme's backgrounds.
- Choice persists in the existing settings file and applies at launch with no flash of the wrong theme.
- Switching applies live, including to open terminals; no restart.

## Non-goals

- User-defined or editable themes, theme import, per-project themes.
- Changing the Dark look. Converting literals to variables must leave Dark pixel-identical (or within an alpha rounding of ≤ 0.01 where two near-identical washes are merged).
- Restyling Claude Code's own TUI beyond choosing its built-in dark or light theme (see *Claude Code terminal tabs*).

## Decisions (owner)

1. Three fixed built-ins: Dark, Light, Nord. Why: parity with other apps.
2. Status colours re-tuned per theme, not shared.
3. xterm palette follows the UI theme.
4. **System** (2026-12-04). A fourth choice, stored as `"theme": "system"`. The UI resolves it with `matchMedia('(prefers-color-scheme: dark)')` to `dark` or `light` (never Nord) and re-resolves live when macOS changes. `data-theme` on `<html>` always holds the *resolved* id. For System, Rust sets the native window appearance to follow the system (no override).
5. **Claude Code tabs follow the resolved theme** (2026-12-04), per process, without touching the user's global config. See *Claude Code terminal tabs*.
6. **Picker** (2026-12-04): stays the existing `hmx-select` dropdown, with live preview (see *Settings UI*). Options order: System, Dark, Light, Nord.
7. **Nord** (2026-12-04): red/magenta/comment colours are lifted to meet AA as proposed under Palettes (not canonical Nord values).
8. **Token swap.** `:root` in `ui/src/styles.css` stays Dark. `[data-theme='light']` and `[data-theme='nord']` blocks override the same CSS custom properties. The attribute lives on `<html>`.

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

### Five more dark themes (2026-12-15)

Kanagawa Wave, Kanagawa Dragon, Everforest, GitHub Dark Dimmed and Gruvbox Material, in picker order after Rosé Pine. Each is a `[data-theme]` block with every token Dark defines, plus an xterm palette whose background equals `--pane-bg`. Accent stays for focus rings and drop targets. Colours below were lifted to meet AA (`scripts/check-themes.mjs`, and 4.5:1 for ANSI text in `terminal-themes.spec.ts`); original value first.

**Kanagawa Wave** (sumiInk/fujiWhite/oldWhite): pane `#1f1f28` (sumiInk3), sidebar `#1a1a22`, border `#363646` (sumiInk5), text `#dcd7ba` (fujiWhite), text-2 `#c8c093` (oldWhite), accent `#7e9cd8` (crystalBlue), done `#98bb6c`, needs-you `#e6c384`, danger `#e46876` (waveRed). Lifted: text-3 fujiGray `#727169` → `#a09d88`; `--tag-qa` oniViolet `#957fb8` → `#a48fc6`. Terminal: red `#c34043` → `#cf676a`, brightRed `#e82424` → `#ec4f4f`, brightBlack `#727169` → `#888780`.

**Kanagawa Dragon** (dragonBlack/dragonWhite/dragonGray): pane `#181616`, sidebar `#12120f`, text `#c5c9c5`, text-2 `#a6a69c` (dragonGray), accent `#8ba4b0` (dragonBlue2), done `#87a987`, needs-you `#e6c384`, danger `#e46876`. Lifted: field-border dragonBlack6 `#625e5a` → `#67635f` (2.8 → 3:1); text-3 `#8f8f86` chosen for 4.5:1 rather than dragonAsh `#737c73`; brand-claude dragonOrange `#b6927b` → `#d4a98c`. Terminal palette is the upstream one unchanged (all ANSI ≥ 4.5:1).

**Everforest** (Dark Medium, official palette, not the iTerm2 file whose bg is Dark Hard `#232a2e` and whose brights 9–14 are the light variant's): pane `#2d353b` (bg0), sidebar `#232a2e` (bg_dim), surface `#343f44` (bg1), border `#3d484d` (bg2), divider `#475258` (bg3), text `#d3c6aa`, accent `#7fbbb3` (blue), done `#a7c080`, needs-you `#dbbc7f`. Lifted: text-2 grey2 `#9da9a0` → `#bcc5bc` (4.44:1 on surface, and raised so text-3 stays below it); text-3 grey1 `#859289` → `#adb6af` (3.6:1 on surface); danger red `#e67e80` → `#eda0a1` (3.95:1 on surface). Terminal: black `#7a8478`, white `#f2efdf`; brights 9–14 are lighter versions of the normal colours (`#f0969a`, `#b9d194`, `#e6cd96`, `#98cdc5`, `#e3b0c8`, `#9ad3a8`); brightBlack grey1 `#859289` → `#939f97`.

**GitHub Dark Dimmed**: Primer dimmed values used, not the iTerm2 file's `#212830`/`#d1d7e0`: pane `#22272e` (canvas.default), sidebar `#1c2128` (canvas.inset), surface `#2d333b` (canvas.overlay), border `#373e47`, divider `#444c56`, text `#adbac7` (fg.default). Lifted: text-3 fg.muted `#768390` → `#9fa9b3`; text-2 `#a6b2bf`; danger `#e5534b`/`#f47067` → `#f68880`; done `#57ab5a` → `#70b873`; accent `#539bf5` → `#6daaf7`; `--tag-qa` `#b083f0` → `#bc96f2`; field-border `#636e7b` → `#66717e` (all on `#2d333b`, or 3:1 for the border). The ANSI blue, green, red keep Primer values on the pane. Terminal: brightBlack `#768390` → `#838f9b`.

**Gruvbox Material** (Dark, medium): pane `#282828` (bg0), sidebar `#1d1d1d`, border `#3a3735`, divider `#45403d`, text `#d4be98` (fg0), text-3 `#a89984` (grey2), accent `#7daea3` (blue), done `#a9b665`, needs-you `#d8a657`. Lifted: danger red `#ea6962` → `#ee8781` (4.37:1 on surface). Terminal: brights 9–14 are lighter than 1–6 (`#f08079`, `#b8c474`, `#e3b570`, `#92bdb2`, `#dd9bae`, `#9cc496`); brightBlack grey1 `#928374` → `#9a8c7e`.

### Applying the theme

- `settings.json` gains `"theme": "system" | "dark" | "light" | "nord"` (default `dark`; unknown values on load fall back to `dark`, like every other field). `system` is valid in Rust and the UI validator.
- The UI resolves the setting to a concrete id (`system` → `dark`/`light` via `matchMedia`, listening for `change`), sets `<html data-theme="…">` to the resolved id (Dark removes nothing: `:root` already is Dark, but the attribute is still set for clarity) and mirrors the **setting** (`system` included) to `localStorage`.
- **No flash:** `main.ts` reads the mirrored setting, resolves it synchronously (for `system`, via `matchMedia`) and sets `data-theme` before Angular bootstraps (CSP forbids inline scripts in `index.html`). Rust also sets the native window background colour and macOS appearance (`set_theme`: Light → light, Dark/Nord → dark, which also fixes traffic-light and overlay title bar contrast; **System → `set_theme(None)`**, follow the system) at startup, before the window is shown, and again on save. For System the background colour is taken from the window's current system theme (dark `#0a0a0b` / light `#ffffff`).
- Terminals receive the *resolved* theme as an input (like `fontSize`) and swap `term.options.theme` live.

### Claude Code terminal tabs

Claude Code tabs in a terminal draw with Claude Code's own 24-bit colours, which are unreadable on a white pane in its dark theme. hmux therefore launches each Claude Code process with `--settings '{"theme":"light"}'` when the resolved hmux theme is Light and `{"theme":"dark"}` otherwise (Nord = dark).

- **Spike result (2026-12-04, Claude Code 2.1.336):** `theme` is a documented settings key valid in any settings file; `--settings <json>` is applied per session, above user/project files and below managed policy, and writes nothing to disk. This is the per-process mechanism. It does not touch `~/.claude.json` or `~/.claude/settings.json`. Not used: `COLORFGBG` (only drives Claude Code's `auto` choice, which may not be selected) and any global write.
- Rust keeps the resolved theme: explicit themes come from settings; for `system` the UI reports the macOS appearance (`set_system_dark`), seeded at startup from the window theme.
- The flag is added in `launch_args` (new tabs and restarts). Skipped when the user's own `claude` flags already contain `--settings`. Already-running Claude Code tabs keep the theme they launched with until restarted (a running process cannot be re-themed without writing global config); Settings notes this.
- Managed (organisation) settings that pin `theme` still win; that is Claude Code's policy order.
- Terminals receive the theme as an input (like `fontSize`) and swap `term.options.theme` live.

### Settings UI

Settings → Appearance gains a **Theme** row above Font size, using the existing `hmx-select`, options in order **System, Dark, Light, Nord**. Committing a choice saves immediately, like every other setting.

**Live preview** (generic, in `hmx-select`): the component gains optional `(previewed)` and `(previewEnded)` outputs. While the list is open, ArrowUp/ArrowDown/Home/End move the highlight and emit `previewed` with that option's value; the Theme row applies it to the whole window and terminals **without saving**. Enter or click commits (`changed`, saved). Escape, Tab or an outside click closes without committing and emits `previewEnded`, and the row reverts to the saved theme. Hover does not preview. Selects that do not bind the outputs behave exactly as before. A previewed theme never writes the `localStorage` mirror or the native window appearance until committed.

## Risks

- **Claude Code TUI colours on Light.** Mitigated by the per-process `--settings` theme (see *Claude Code terminal tabs*). Residual: running tabs keep their launch theme until restarted; a managed policy `theme` wins.
- **Missed literals** leave dark patches in Light. Mitigation: a literal scan in the same CI script fails on any new hex/rgba in component styles outside an allowlist.
- **Angular component style budget** (`anyComponentStyle` warning at 7 kB): `color-mix(...)` strings are longer than hex; AppComponent is near its budget. Mitigation: move shared rules into `styles.css` as earlier features did.

## Open questions (owner): resolved 2026-12-04

1. Fourth "System" choice: **yes**, resolves to Dark or Light.
2. Claude Code theme on Light: **hmux sets it per process** (not a global write, not a note).
3. Picker: **existing dropdown** with live arrow-key preview, no swatch cards.
4. Nord: **lift** red/magenta/comment colours to AA (as in Palettes).
