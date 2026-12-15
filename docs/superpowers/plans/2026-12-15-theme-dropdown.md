# Theme Dropdown Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace the Settings → Appearance theme card grid with one `hmx-select` dropdown on a normal settings row.

**Architecture:** `ThemePickerComponent` keeps its public inputs/outputs and swaps its template for one `hmx-select` (plus the existing System pair line). `settings-panel` moves the Theme row from `row stack` to `row`. Dead grid CSS and `.hmx-theme-mini` go.

**Tech Stack:** Angular (signals, standalone, OnPush), Vitest + TestBed.

**Spec:** `docs/superpowers/specs/2026-12-15-theme-dropdown-design.md`

## Global Constraints

- Reuse `hmx-select` (`ui/src/app/select.component.ts`) unchanged; no new dropdown/popover.
- Theme tokens only, no raw hex (theme lint in `npm test`).
- Options in `THEMES` order, names only: `system, dark, light, nord, tokyo-night, mocha, gruvbox, rose-pine, latte, solarized-light`.
- Hover does not preview; ↑/↓/Home/End while open previews; Esc/Tab/outside click reverts; pick saves.
- Component style budget ~7 kB; initial bundle must stay under the 1.5 MB error budget (`npm run build` passes).
- Shared checkout has another agent's uncommitted work (chat-pane, option-picker, acp_runtime, app.component defer edit…). Stage only files this plan names.

## Review Focus

- Esc inside the open theme list must close only the list and revert the preview, not close Settings (`app.component.ts:1550` already guards `hmx-select .panel`; Task 1 settings-panel test pins it).
- Switching to System while the list is open: the pair line appears after the pick; picking a non-System theme hides it.
- Saved theme not in options can't happen (`ThemeId` union), but `hmx-select` falls back to first label — no test needed.
- Reopening the list starts highlighted on the saved theme (existing `hmx-select.toggle` behaviour; Task 1 test pins it via first ArrowDown previewing the theme after the saved one).
- Narrow settings width: trigger width is `max-content`, row note wraps — checked visually in Task 2.

---

### Task 1: ThemePicker becomes a dropdown

**Files:**
- Modify: `ui/src/app/theme-picker.component.ts` (whole template/styles/class)
- Modify: `ui/src/app/settings-panel.component.ts:409-418` (Theme row)
- Test: `ui/src/app/theme-picker.component.spec.ts` (rewrite), `ui/src/app/settings-panel.component.spec.ts:263-330` (theme tests)

**Interfaces:**
- Consumes: `SelectComponent` — inputs `options: SelectOption[]`, `value`, `ariaLabel`; outputs `changed(string)`, `previewed(string)`, `previewEnded()`. `THEMES`, `ThemeId`, `ThemePair`, `ResolvedTheme` from `./theme`.
- Produces (unchanged public API): `hmx-theme-picker` inputs `value: ThemeId`, `pair: ThemePair`; outputs `changed: ThemeId`, `pairChanged: ThemePair`, `previewed: ThemeId`, `previewEnded: void`.

- [ ] **Step 1: Rewrite `theme-picker.component.spec.ts`** (keep the `Host`/`setup` harness; replace card helpers with `trigger = () => el.querySelector<HTMLButtonElement>('hmx-select button[aria-label="Theme"]')!`, `rows = () => [...el.querySelectorAll('[role=option]')]`, `panel = () => el.querySelector<HTMLElement>('[role=listbox]')!`, `key(k)` dispatching on `panel()`). Tests:
  - `shows one Theme dropdown labelled with the saved theme` — `setup('nord')`: `trigger().textContent` contains `Nord`; no `[role=radio]`, no `.hmx-theme-mini`.
  - `lists every theme in THEMES order` — click trigger; option labels equal `THEMES.map(t => t.label)`.
  - `arrow keys preview; Escape reverts without saving` — `setup('dark')`, open, `ArrowDown` ×2 → `h.previews` `['light','nord']`; `Escape` → last `null`; `h.changes` empty.
  - `hovering an option does not preview` — open, dispatch `pointerenter` on row 3 → `h.previews` empty.
  - `Enter saves the highlighted theme` — `setup('dark')`, open, `ArrowDown`, `Enter` → `h.changes` `['light']`.
  - `clicking an option saves it` — open, click option `Gruvbox` → `h.changes` `['gruvbox']`.
  - Keep existing `System shows pair pickers limited by kind; changing one emits the new pair` (adjust selectors to pair selects by aria-label `System dark theme` / `System light theme`); add `no pair line unless System` — `setup('nord')`: no `.pair`.

- [ ] **Step 2: Run, expect FAIL**

Run: `cd ui && npx vitest run src/app/theme-picker.component.spec.ts`
Expected: FAIL (no `aria-label="Theme"` select).

- [ ] **Step 3: Implement** in `theme-picker.component.ts`: template = `<hmx-select ariaLabel="Theme" [options]="options" [value]="value()" (changed)="changed.emit($any($event))" (previewed)="previewed.emit($any($event))" (previewEnded)="previewEnded.emit()" />` then the existing `@if (value() === 'system') { <div class="pair">…</div> }` unchanged. `options = THEMES.map(t => ({ value: t.id, label: t.label }))`. Delete: `#win` template, grid/card/seg markup, `Filter`, `COLS`, `filter`, `filters`, `kindLabel`, `shown`, `tabStop`, `previewing`, `preview`, `endPreview`, `onFocusOut`, `onKeydown`, `NgTemplateOutlet`, `ElementRef`/`viewChild`/`signal`/`computed` imports. Styles: `:host { display: flex; flex-direction: column; align-items: flex-end; gap: 8px; }` + existing `.pair` rule. Update doc comment (drop card/hover wording, drop mock reference).

- [ ] **Step 4: Run, expect PASS** — same command.

- [ ] **Step 5: Settings row.** In `settings-panel.component.ts` Theme row: `class="row stack"` → `class="row"`; note text → `Colours across hmux, including terminals. Use ↑/↓ in the list to preview. Claude Code tabs pick it up when (re)started.` Rewrite settings spec theme tests (`openTheme` helper now asserts `hmx-select button[aria-label="Theme"]` exists, opens it):
  - `Appearance shows a Theme dropdown` — trigger text contains `Dark` (DEFAULT_SETTINGS theme).
  - `picking a theme saves it immediately and shows Saved` — click option `Nord`; `api.updateSettings` called once with `{ ...DEFAULT_SETTINGS, theme: 'nord' }`; `.save-state` contains `Saved`.
  - `previewing with arrow keys emits and does not save; Escape drops it and keeps Settings open` — `ArrowDown` ×2 → `host.previews` `['light','nord']`; `Escape` → last `null`; not saved; `hmx-settings-panel` content (`h2` Appearance) still rendered.
  - `Enter commits the highlighted theme and saves it` — `ArrowDown`, `Enter` → saved with `theme: 'light'`.
  - Keep `Appearance section holds Theme above Font size` as is.
  - Delete remaining card-based theme tests that no longer apply.

- [ ] **Step 6: Run** `cd ui && npx vitest run src/app/settings-panel.component.spec.ts src/app/theme-picker.component.spec.ts` → PASS.

- [ ] **Step 7: Commit** (only these files)

```bash
git add ui/src/app/theme-picker.component.ts ui/src/app/theme-picker.component.spec.ts ui/src/app/settings-panel.component.ts ui/src/app/settings-panel.component.spec.ts docs/superpowers/specs/2026-12-15-theme-dropdown-design.md docs/superpowers/plans/2026-12-15-theme-dropdown.md
git commit -m "feat(settings): theme picker is a dropdown"
```

### Task 2: Remove dead CSS, update DESIGN.md, verify visually

**Files:**
- Modify: `ui/src/styles.css` — delete the `/* Theme picker mini-window */` comment and every `.hmx-theme-mini` rule (≈ lines 993–1021).
- Modify: `docs/design/DESIGN.md:58` — Theme picker entry.
- Delete: `docs/design/theme-picker-mock.html` only if tracked and no longer referenced (`grep -rn theme-picker-mock`); otherwise leave.

- [ ] **Step 1:** `grep -rn "hmx-theme-mini" ui/src` → only `styles.css` hits remain; delete them; grep again → no hits.
- [ ] **Step 2:** Replace DESIGN.md line 58 with: `- **Theme picker** — Settings → Appearance: a Theme row with an \`hmx-select\` listing every theme by name (System, then dark, then light). ↑/↓ in the open list previews the whole app; Enter / click saves; Esc, Tab or clicking away reverts. Hover does not preview. When System is chosen, a line under it picks the dark and light theme it switches between.`
- [ ] **Step 3:** `cd ui && npm test` → all pass (includes theme lint). `npm run build` → "Application bundle generation complete".
- [ ] **Step 4: Look at it.** Run the app's mock UI (see `run` skill / `docs/qa/AGENT.md` for the browser mock), open Settings → Appearance; screenshot closed, open list, System chosen with pair line. Check row alignment matches Font size, list not clipped by the settings panel. Fix anything off.
- [ ] **Step 5: Commit**

```bash
git add ui/src/styles.css docs/design/DESIGN.md
git commit -m "chore(themes): drop mini-window CSS; DESIGN.md theme dropdown"
```
