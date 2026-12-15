# Theme Swatch List Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans. Steps use checkbox (`- [ ]`) syntax.

**Goal:** Replace the theme dropdown with the two-column swatch list from the approved mock.
**Architecture:** `ThemePickerComponent` keeps its public API (`value`, `pair`, `changed`, `pairChanged`, `previewed`, `previewEnded`). Its template becomes a radiogroup of swatch rows whose behaviour is restored from the pre-dropdown grid (`git show 9483f0d:ui/src/app/theme-picker.component.ts`), with COLS=2 and no filter.
**Tech Stack:** Angular signals/OnPush, Vitest via `npx ng test --include`.
**Spec:** `docs/superpowers/specs/2026-12-15-theme-swatch-list-design.md`

## Global Constraints
- Tokens only in CSS; swatch colours come from `TERMINAL_THEMES` bindings. Accent only on the focus halo.
- The component style budget is about 7 kB; shared CSS goes in `ui/src/styles.css`.
- Don't touch `ui/src/app/theme.ts`, `terminal-themes.ts`, or theme blocks in `styles.css`: the themes-dark-5 agent owns those.

## Review Focus
- When the themes-dark-5 branch lands, its new ids must appear in the list without picker changes (test: options equal `THEMES` order).
- Arrow Up/Down across the Dark→Light caption boundary should move by visual column, not skip or stop. Ruling: navigation runs over the flat option list (±2), and captions are not options.
- The swatch must stay visible on light themes (pane-bg white): the inset hairline uses a `--text` mix.

### Task 1: Swatch list picker
**Files:** `ui/src/app/theme-picker.component.ts`, `.spec.ts`; `ui/src/styles.css` (append `.hmx-theme-swatch`); `ui/src/app/settings-panel.component.ts` (row stack + note) and its spec; `ui/src/app/app.component.spec.ts` (theme preview tests); `docs/design/DESIGN.md`.
- [ ] Specs first. Picker: options are `[role=radio]` in THEMES order with `data-id`; the saved one is `aria-checked` and the only tabIndex 0; each non-System swatch's first bar has the background of `TERMINAL_THEMES[id].red`; System has a split swatch; captions "Dark"/"Light" exist; hover previews and mouseleave ends it; ArrowRight/ArrowDown move by 1/2 and preview; Enter saves and Escape drops the preview; click saves; the System pair test is unchanged. Settings: Theme row has class `stack`, note text "…Hover to preview…"; click saves; arrows preview; Esc keeps Settings open. App: hover preview applies to window/terminals, and closing Settings drops it.
- [ ] Run → RED.
- [ ] Implement. Run → GREEN.
- [ ] Full `npm test`, `npm run build`, render in the mock UI and compare it with the mock, then commit.
