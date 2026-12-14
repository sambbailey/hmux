# Theme picker + six new themes Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace the Appearance theme dropdown with a live-preview card grid and add six themes plus a configurable System dark/light pair.

**Architecture:** Themes stay a pure token swap (`[data-theme]` blocks in `styles.css`). A metadata table on each side (UI `theme.ts`, backend `hmux-core` `settings.rs`) says each theme's id, label, kind (dark/light) and pane bg; everything else (window chrome, Claude `--settings` theme, terminals, pre-boot) reads from it. The picker's mini-windows scope `data-theme` per card, so they reuse the real tokens.

**Tech Stack:** Angular (signals, standalone components), Rust (hmux-core, Tauri), node contrast gate `scripts/check-themes.mjs`.

**Spec:** `docs/superpowers/specs/2026-12-14-theme-picker-design.md`; mock `docs/design/theme-picker-mock.html`.

## Global Constraints

- New ids exactly: `tokyo-night`, `mocha`, `gruvbox`, `rose-pine` (dark); `latte`, `solarized-light` (light).
- Labels exactly: Tokyo Night, Catppuccin Mocha, Gruvbox, Rosé Pine, Catppuccin Latte, Solarized Light.
- Picker order: System, Dark, Light, Nord, Tokyo Night, Catppuccin Mocha, Gruvbox, Rosé Pine, Catppuccin Latte, Solarized Light.
- New settings `themeDark` (default `dark`, dark themes only) and `themeLight` (default `light`, light themes only).
- Dark, Light, Nord values unchanged. No raw hex in components (theme lint). Accent = focus ring only. Selection = `--selected` fill + check.
- Every theme's `--pane-bg` equals its terminal `background` and its `window_theme` bg.

## Review Focus

1. Settings file with `theme: "system"`, `themeDark: "light"` (wrong kind) → that field alone resets to its default on load; save rejects it.
2. Preview then Esc / close Settings mid-hover → saved theme restored (no stuck preview).
3. Pre-boot with System + pair `mocha`/`latte` in dark OS → first paint is Mocha, not Dark.
4. Claude Code tab launched under a light new theme (`latte`) → `--settings {"theme":"light"}`.
5. Filter set to Light while Dark-kind theme is selected → selected card hidden but still saved; keyboard focus lands on first visible card.

---

### Task 1: Palettes + contrast gate

**Files:** Modify `ui/src/styles.css` (after the Nord block), `scripts/check-themes.mjs`, `scripts/check-themes.test.mjs`.

**Interfaces:** Produces `[data-theme='<id>']` blocks for the six ids, each defining every token Nord defines.

- [ ] Step 1: test in `check-themes.test.mjs`: `checkPalettes` on a CSS string with `[data-theme='rose-pine'] {…}` whose `--text-3` fails → error string contains `rose-pine: --text-3`. (Proves hyphenated ids are parsed and every block is checked.)
- [ ] Step 2: run `node --test scripts/check-themes.test.mjs` → FAIL.
- [ ] Step 3: `parseBlocks` regex id class `[\w-]+`; `checkPalettes` loops over `Object.keys(blocks)` instead of the fixed list.
- [ ] Step 4: add six token blocks, starting from mock values, filling every Nord token (`--pop-bg`, `--input-bg`, `--tag-*`, `--diff-*`, `--tool-*`, `--ident-home`, `--ident-strength` 100% dark / 60% light, `--shadow-pop` light-tinted for light themes, etc.). Rosé Pine `--st-done`/`--accent-fill` = foam.
- [ ] Step 5: `node scripts/check-themes.mjs` → `check-themes: ok` (tune values until it is); test passes.
- [ ] Step 6: commit `feat(themes): six new palettes, gate checks every theme`.

### Task 2: Backend theme table + System pair

**Files:** Modify `crates/hmux-core/src/settings.rs`, `crates/hmux-runtime/src/app_state.rs:291-297`, `src-tauri/src/window_theme.rs`, `src-tauri/src/lib.rs:168`, `src-tauri/src/commands.rs:892`.

**Interfaces:**
- Produces (hmux-core): `pub struct ThemeInfo { pub id: &'static str, pub dark: bool, pub bg: (u8, u8, u8) }`; `pub const THEMES: [ThemeInfo; 9]` (no `system`); `pub fn theme_info(id: &str) -> Option<&'static ThemeInfo>`; `Settings.theme_dark: String`, `Settings.theme_light: String`; `impl Settings { pub fn resolved_theme(&self, system_dark: bool) -> &str }`.
- `window_theme::chrome_for(s: &Settings, system_dark: bool) -> (Option<Theme>, (u8,u8,u8))`; `apply(app, &Settings)`.

- [ ] Step 1: tests in settings.rs: `theme_info("latte").unwrap().dark == false`; `validate` rejects `theme_dark: "latte"` and `theme_light: "mocha"`; load of `{"theme":"system","themeDark":"latte"}` → `theme == "system"`, `theme_dark == "dark"`; `resolved_theme(true)` with pair mocha/latte → `"mocha"`, `(false)` → `"latte"`; non-system returns `theme`. Rename the existing unknown-theme test value `"solarized"` → `"bogus"` (here and `app_state.rs:1662`).
- [ ] Step 2: `cargo test -p hmux-core settings` → FAIL.
- [ ] Step 3: implement; `check_theme` accepts `"system"` or a table id.
- [ ] Step 4: app_state: `dark = theme_info(s.resolved_theme(system_dark)).map_or(true, |t| t.dark)`. Test: `with("latte")` → LIGHT, `with("gruvbox")` → DARK, system + pair (mocha, latte) + `set_system_dark(false)` → LIGHT.
- [ ] Step 5: window_theme: appearance `None` for system else Dark/Light by `dark`; bg from `theme_info(resolved)`, unknown → Dark. Update its tests to cover `latte` and system-with-pair. Callers pass `&settings`.
- [ ] Step 6: `cargo test -p hmux-core -p hmux-runtime` and `cargo test --manifest-path src-tauri/Cargo.toml window_theme` → PASS. Commit `feat(themes): backend theme table, System dark/light pair`.

### Task 3: UI theme model + terminals + pre-boot

**Files:** Modify `ui/src/app/theme.ts`, `theme.spec.ts`, `terminal-themes.ts`, `terminal-themes.spec.ts`, `settings.ts` (+ DTO type and `DEFAULT_SETTINGS`), `mock-api.ts` if it builds settings, `ui/src/main.ts`, `app.component.ts:198-205,365`.

**Interfaces:**
- `ThemeId = 'system' | ResolvedTheme`; `ResolvedTheme` = 9 ids; `THEMES: readonly { id: ThemeId; label: string; kind: 'auto'|'dark'|'light' }[]`.
- `interface ThemePair { dark: ResolvedTheme; light: ResolvedTheme }`, `DEFAULT_PAIR = { dark: 'dark', light: 'light' }`.
- `resolveTheme(t: ThemeId, systemDark: boolean, pair: ThemePair = DEFAULT_PAIR): ResolvedTheme`.
- `readStoredPair(st?): ThemePair`, `mirrorPair(p, st?)` under key `hmux.themePair` (JSON; junk or wrong-kind → default).
- `SettingsDto.themeDark`, `SettingsDto.themeLight`.

- [ ] Step 1: tests: `resolveTheme('system', true, {dark:'mocha',light:'latte'}) === 'mocha'`; `readStoredPair` on `'{"dark":"latte","light":"latte"}'` → `{dark:'dark',light:'latte'}`; every `THEMES` non-auto id has a `TERMINAL_THEMES` entry whose `background` equals the `--pane-bg` in styles.css (extend the existing sync test) and whose ANSI text colours are ≥ 4.5:1 on it.
- [ ] Step 2: `cd ui && npx ng test --include='**/theme*.spec.ts' --include='**/terminal-themes.spec.ts'` → FAIL.
- [ ] Step 3: implement; six xterm palettes from each theme's canonical ANSI, darkened/lightened only where the 4.5:1 test fails. Settings validation message lists themes from `THEMES`. `main.ts` and `resolvedTheme` pass the pair; an effect mirrors the pair.
- [ ] Step 4: tests pass. Commit `feat(themes): UI theme table, terminal palettes, System pair`.

### Task 4: Theme picker component

**Files:** Create `ui/src/app/theme-picker.component.ts`, `theme-picker.component.spec.ts`. Modify `ui/src/styles.css` (shared `.hmx-theme-mini` CSS), `settings-panel.component.ts:405-417`, `settings-panel.component.spec.ts`.

**Interfaces:**
- `hmx-theme-picker` inputs `value: ThemeId`, `pair: ThemePair`; outputs `changed: ThemeId`, `pairChanged: ThemePair`, `previewed: ThemeId`, `previewEnded: void`.
- Settings panel wires `changed` → `patch({theme})`, `pairChanged` → `patch({themeDark, themeLight})`, `previewed`/`previewEnded` → existing `themePreview`.

- [ ] Step 1: spec tests: renders 10 `[role=radio]` cards, saved one `aria-checked=true`; `mouseenter` on Gruvbox emits `previewed('gruvbox')`; grid `mouseleave` emits `previewEnded`; ArrowRight moves focus and previews next, ArrowDown moves by 3; Enter on focused card emits `changed`; Esc emits `previewEnded`; filter Light shows System + Light + Catppuccin Latte + Solarized Light only, and focus goes to first visible card; pair selects appear only when `value === 'system'`, dark select lists only dark themes, changing it emits `pairChanged`.
- [ ] Step 2: run spec → FAIL.
- [ ] Step 3: implement per mock: radiogroup with roving tabindex, mini-window markup (sidebar, three tabs with ✻ and status dots, five terminal lines, ANSI swatch bar), System card split dark/pair-light. Mini-window text and swatches use existing tokens only (`--st-*`, `--accent`, `--brand-claude`, `--tag-qa`, `--text*`); no new tokens. Filter uses `.seg`-style buttons; pair selects reuse `hmx-select`. Component CSS under 7 kB; mini-window CSS in `styles.css`.
- [ ] Step 4: settings-panel spec: Appearance shows `hmx-theme-picker`, not a Theme `hmx-select`. Run both specs + `node scripts/check-themes.mjs` → PASS.
- [ ] Step 5: commit `feat(settings): theme picker with live previews`.

### Task 5: Docs, full suite, visual check

- [ ] Step 1: DESIGN.md Colour section lists all themes + picker pattern line.
- [ ] Step 2: `cd ui && npm test` and `cargo test --workspace` → all pass.
- [ ] Step 3: run app dev build in preview, open Settings → Appearance, hover each card, screenshot; compare to mock.
- [ ] Step 4: commit `docs(design): new themes and picker`.
