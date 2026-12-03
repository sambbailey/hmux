# Ticket Modal Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Ticket and review panels open as centered modals matching the app's other dialogs, not docked side drawers.

**Architecture:** `board.component.ts` wraps the selected drawer in a backdrop div (shared `.hmx-modal-backdrop` look); the drawer hosts swap docked styles for the shared `.hmx-modal` frame values. Drawer components, inputs and outputs stay unchanged.

**Tech Stack:** Angular (standalone, OnPush, signals), vitest/Angular TestBed specs in `ui/src/app/board/`.

**Spec:** `docs/superpowers/specs/2026-12-03-ticket-modal-design.md`

## Global Constraints

- Reuse shared modal values from `ui/src/styles.css:165-179`: backdrop `rgba(0, 0, 0, 0.55)`, `padding: 32px`, `z-index: 100`, `hmx-fade-in 140ms var(--ease)`; box `--sidebar-bg`, `1px solid var(--border)`, `border-radius: 14px`, shadow `0 24px 64px rgba(0,0,0,0.5), 0 2px 8px rgba(0,0,0,0.3)`, `hmx-pop-in`; reduced-motion disables animation.
- Ticket modal `width: min(1000px, 100%); height: min(720px, 100%)`. Review modal width `min(1100px, 100%)`, same height.
- Backdrop click closes; Esc closes; × stays. No new colors, no change to head/body/foot styles.

## Review Focus

- Click inside the modal (e.g. selecting text, pressing a button) must not close it: only a pointerdown whose target is the backdrop itself closes.
- Esc inside a modal textarea closes only the modal, not the whole board (existing `onEscape` calls `stopPropagation`; keep).
- A ticket moving between Review and other states while open swaps drawer component inside the same backdrop without the backdrop flashing/closing.

Deviation from spec: no `inert` on the board. The modal is rendered inside `hmx-board`, so `inert` on the board would also disable the modal; the full-screen backdrop already blocks pointer input to the board. Say so in the final summary.

---

### Task 1: Modal frame for both drawers

**Files:**
- Modify: `ui/src/app/board/ticket-drawer.component.ts:48-56` (`DRAWER_STYLES` `:host`)
- Modify: `ui/src/app/board/review-drawer.component.ts` (styles block: add a wider `:host` width override after `${DRAWER_STYLES}`)
- Modify: `ui/src/app/board/board.component.ts:91-97` (template), styles (`:host`/page area near line 103-120)
- Test: `ui/src/app/board/board.component.spec.ts`, `ui/src/app/board/ticket-drawer.component.spec.ts`, `ui/src/app/board/review-drawer.component.spec.ts`

**Interfaces:**
- Consumes: existing `selected()` computed, `svc.select(workspaceId, null)`, drawer `(closed)` outputs.
- Produces: `onBackdrop(e: PointerEvent): void` on `BoardComponent` (protected) emitting nothing; closes via `svc.select(this.workspaceId(), null)` when `e.target === e.currentTarget`.

- [ ] **Step 1: Write failing tests** in `board.component.spec.ts` (follow how existing tests open a ticket):
  - `'selected ticket renders inside a modal backdrop'`: after selecting a ticket, `.modal-backdrop` exists and contains `hmx-ticket-drawer`; for a Review-state ticket it contains `hmx-review-drawer`.
  - `'backdrop pointerdown closes the ticket modal'`: dispatch `pointerdown` on `.modal-backdrop` → `hmx-ticket-drawer` gone.
  - `'pointerdown inside the drawer does not close it'`: dispatch `pointerdown` (bubbles) on the drawer element → still present.

- [ ] **Step 2: Run to verify failure**

Run: `cd ui && npx ng test --include='src/app/board/board.component.spec.ts' --watch=false`
Expected: the three new tests FAIL (no `.modal-backdrop`).

- [ ] **Step 3: Implement in `board.component.ts`**: wrap the `@if (selected(); as t)` block's drawer in `<div class="modal-backdrop" (pointerdown)="onBackdrop($event)">…</div>` (keep the review/ticket `@if` inside); add `protected onBackdrop(e: PointerEvent)` as in Interfaces; add `.modal-backdrop` style with the backdrop values from Global Constraints (`position: fixed; inset: 0; display: grid; place-items: center`) plus `@keyframes` named locally (`fade-in`) and a `prefers-reduced-motion` rule, as `settings-panel.component.ts:401-410` does.

- [ ] **Step 4: Implement drawer host styles.** In `DRAWER_STYLES` `:host`: replace `flex: none; width: min(440px, 42%); border-left; background: var(--pane-bg)` with the box values from Global Constraints (`width: min(1000px, 100%); height: min(720px, 100%); overflow: hidden; background: var(--sidebar-bg); border: 1px solid var(--border); border-radius: 14px; box-shadow; animation: pop-in 160ms var(--ease)`), keep `display: flex; flex-direction: column; min-height: 0; outline: none; font-size`. Define `@keyframes pop-in` and the reduced-motion rule in `DRAWER_STYLES`. In `review-drawer.component.ts` styles, after `${DRAWER_STYLES}`, add `:host { width: min(1100px, 100%); }`.

- [ ] **Step 5: Update existing specs** that assert docked layout (grep `width`, `42%`, `border-left` in the three spec files) and add to both drawer specs `'escape closes'` if missing (ticket drawer spec has it at line ~223; confirm review spec has one).

- [ ] **Step 6: Run to verify pass**

Run: `cd ui && npx ng test --include='src/app/board/**/*.spec.ts' --watch=false`
Expected: all board specs PASS.

- [ ] **Step 7: Visual check.** Ask the owner before launching the app (memory: app-launching scripts quit the running hmux). If declined, state it was not visually verified.

- [ ] **Step 8: Commit**

```bash
git add ui/src/app/board docs/superpowers
git commit -m "feat(board): open tickets and reviews as modals"
```
