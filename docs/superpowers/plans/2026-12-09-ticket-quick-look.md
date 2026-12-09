# Ticket Quick Look + Ticket Tabs Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace the board's right-hand ticket and review drawers with one centred "quick look" modal (content left, short field rail right, prev/next through tickets), and let any ticket open in its own tab in the top strip.

**Architecture:** The two drawer components keep their logic; their layout changes to a two-column body (main + 220px rail) and gains a `layout` input (`'modal' | 'page'`). The board hosts them in a centred dialog with prev/next and key hints. A new frontend-only `TicketTabsService` keeps open ticket tabs per workspace (localStorage), the tab strip renders them after the agent tabs, and a new `hmx-ticket-page` shows the same drawer full height.

**Tech Stack:** Angular 22 signals, standalone components, Vitest via `@angular/build:unit-test` (`npm test` in `ui/`), theme lint (`scripts/check-themes.mjs`).

**Spec:** Concept 5 "Quick look" on the canvas https://claude.ai/artifact/YHrhmF8SMHWi8fUHVGCpmL (artboard `QuickLook.dc.html`), plus the owner's answers on 2026-12-09: one modal for every ticket state including Review; "Open in tab" adds a new ticket tab kind.

## Global Constraints

- Read `docs/design/DESIGN.md` first. Tokens only (`var(--text-3)`), never hex; `npm test` pretest lints this.
- Accent only for focus rings and drop targets. Selection by fill, not outline.
- Reuse `.hmx-pop`, `.hmx-pill`, `.hmx-tag`, `.mono`; shared CSS goes in `ui/src/styles.css`; component styles ~7 kB budget.
- Dialog: `pop-bg`, `border` hairline, radius 14, `shadow-pop`, width `min(820px, 100% - 48px)`, max-height `calc(100% - 96px)`, top-aligned 64px from the top. Backdrop `color-mix(in srgb, var(--shade) 55%, transparent)`. Motion 140 ms `var(--ease)`, none under reduced motion.
- Rail fields, in order: Status, Agent, Branch, Changes, Time (ticket); Status, Branch, Changes, Checks (review). Label 11.5px `text-3`, value 12.5px `text`; mono for branch, diff, time.
- Key hints footer copy, exactly: `Esc close · ← → prev / next · ⌘↵ open in tab`.
- Ticket tab label: `T-<id>` (mono, `text-3`) then title, status dot as agent tabs do.
- Every existing drawer feature keeps working: answer/permission/resume, edit, sub-tasks, screenshots, commits tab, checks, activity, review diff, approve, send back, reset, delete.

## Review Focus

1. Arrow keys while typing in an answer/edit textarea or input must move the caret, not step tickets (and Space/Esc in a field must not close).
2. A ticket that changes state while open (In progress → Review) swaps drawer kind in place; the modal stays open on the same ticket and its "n of m" updates.
3. ⌘↵ on a ticket already open in a tab focuses that tab; it never adds a duplicate.
4. A ticket deleted (or its workspace removed) while its tab is open: the tab disappears; if it was active, the view falls back to the workspace's last agent.
5. Switching workspace shows only that workspace's ticket tabs; the active ticket tab of the other workspace is remembered, not shown.

---

### Task 1: Ticket order and quick look shell on the board

**Files:**
- Modify: `ui/src/app/board/board.component.ts` (`.modal-backdrop` block ~lines 122-147, `byColumn` ~269)
- Modify: `ui/src/app/board/ticket-drawer.component.ts` (`DRAWER_STYLES`, head template, inputs/outputs ~395-405)
- Modify: `ui/src/app/board/review-drawer.component.ts` (head template, inputs/outputs ~178-182)
- Test: `ui/src/app/board/board.component.spec.ts`, `ui/src/app/board/ticket-drawer.component.spec.ts`

**Interfaces:**
- Produces: `export function ticketOrder(cols: TicketDto[][]): number[]` in `board.component.ts` (column order, then in-column order, as rendered).
- Produces on both drawers: `layout = input<'modal' | 'page'>('modal')`, `position = input<{ index: number; total: number } | null>(null)`, `step = output<-1 | 1>()`, `popOut = output<number>()` (ticket id). Existing `closed`, `openTab`, `openTicket` unchanged.
- Produces on board: `openTicketTab = output<number>()`.

- [ ] **Step 1: Failing tests**
  - `ticketOrder` returns `[3,1,7,5]` for cols `[[t3],[t1,t7],[t5],[]]`.
  - Board with tickets in two columns, selecting the first then dispatching `ArrowRight` on the dialog selects the second; `ArrowLeft` on the first stays on the first.
  - `ArrowRight` dispatched from inside a `textarea` in the drawer does not change the selection.
  - Drawer with `position {index:2,total:9}` renders text `3 of 9`; clicking the "Open in tab" button (aria-label `Open in tab`) emits `popOut` with the ticket id; `Meta+Enter` keydown on the host does the same.
  - The board renders a `[role=dialog]` inside `.modal-backdrop` that is horizontally centred (`justify-content: center`) and contains the hint text `Esc close · ← → prev / next · ⌘↵ open in tab`.
- [ ] **Step 2:** `cd ui && npx ng test --watch=false --include='src/app/board/**'` → new tests FAIL.
- [ ] **Step 3:** Implement. Board passes `position` from `ticketOrder(byColumn())`, handles `step` by selecting the neighbour (clamped), forwards `popOut` to `openTicketTab` and closes the modal. Drawer head: id, spacer, `n of m`, prev, next, open-in-tab, close (icon buttons, 28px, `aria-label`s `Previous ticket`, `Next ticket`, `Open in tab`, `Close ticket`). Hint footer is rendered by the drawer only when `layout() === 'modal'`. Arrow handling on the drawer host: ignore when `event.target` is `input`, `textarea`, `select` or contenteditable. Backdrop becomes centred per Global Constraints; drop `panel-in` slide for a 140 ms fade + 4px rise.
- [ ] **Step 4:** Same test command → PASS. `npm test` (runs theme lint) → PASS.
- [ ] **Step 5:** Commit `feat(board): centred quick look modal with prev/next and open-in-tab`.

### Task 2: Two-column body with field rail (ticket and review drawers)

**Files:**
- Modify: `ui/src/app/board/ticket-drawer.component.ts` (template body + footer, `DRAWER_STYLES`)
- Modify: `ui/src/app/board/review-drawer.component.ts` (template body + footer)
- Test: `ui/src/app/board/ticket-drawer.component.spec.ts`, `ui/src/app/board/review-drawer.component.spec.ts`

**Interfaces:**
- Consumes: Task 1's `layout` input.
- Produces: shared rail classes in `DRAWER_STYLES`: `.cols`, `.main`, `.rail`, `.field`, `.fk`, `.fv`, `.rail-actions`.

- [ ] **Step 1: Failing tests**
  - Ticket drawer for an in-progress ticket with branch `ticket/142-drag`, diffStat `[6,214,38]`, agent set: `.rail .fk` texts equal `['Status','Agent','Branch','Changes','Time']`; Branch value `ticket/142-drag`; Changes value contains `+214` and `−38`.
  - Backlog ticket with no branch: rail omits Branch and Changes rows (no empty values).
  - Review drawer: rail labels `['Status','Branch','Changes','Checks']`; Approve button lives inside `.rail-actions`.
  - Existing specs for answer, edit, sub-tasks, approve, send back, reset, delete still pass unchanged (selectors may move; fix selectors, not behaviour).
- [ ] **Step 2:** Run board specs → new tests FAIL.
- [ ] **Step 3:** Implement. Title + tabs (Overview/Commits) stay full width above `.cols`. `.main` holds everything that was in `.body`; `.rail` (220px, `border-left: 1px solid var(--hairline)`) holds fields then the footer's buttons stacked full-width (primary first, danger last). `layout='page'`: `:host` fills its container, `.cols` max-width 1040px centred, title 24px; `layout='modal'`: title 20px, `.main` scrolls, rail does not. The `.foot` row goes away except for errors and the no-check warning, which move into `.main`.
- [ ] **Step 4:** Board specs PASS; `npm test` PASS; component style sizes under budget (`ng build` warns otherwise: run `npx ng build` and check no budget warning for these two files).
- [ ] **Step 5:** Commit `feat(board): quick look body with field rail`.

### Task 3: TicketTabsService

**Files:**
- Create: `ui/src/app/board/ticket-tabs.service.ts`
- Test: `ui/src/app/board/ticket-tabs.service.spec.ts`

**Interfaces:**
- Produces (`@Injectable({ providedIn: 'root' })`):
  - `tabs(ws: string): number[]` (reads a signal; open order)
  - `active: Signal<{ ws: string; id: number } | null>`
  - `open(ws: string, id: number): void` (adds if missing, activates)
  - `activate(ws: string, id: number | null): void`
  - `close(ws: string, id: number): void` (deactivates if active)
  - `prune(ws: string, existing: ReadonlySet<number>): void`
  - `activeFor(ws: string): number | null` (remembered per workspace)
  - Storage key `hmux.ticketTabs.<ws>` → JSON `number[]`; constructor takes an optional `Storage` for tests, defaulting to `localStorage`, all access in try/catch.

- [ ] **Step 1: Failing tests:** open twice → `tabs` is `[42]` and `active` `{ws:'w',id:42}`; close active → `active` null and `tabs` `[]`; `prune('w', new Set([1]))` on `[1,2]` → `[1]` and clears active if it was 2; tabs persist across a new service instance on the same fake storage; workspace `a` tabs not listed for `b`; corrupt JSON in storage → `[]`.
- [ ] **Step 2:** `npx ng test --watch=false --include='src/app/board/ticket-tabs.service.spec.ts'` → FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Same command → PASS.
- [ ] **Step 5:** Commit `feat(board): ticket tabs service`.

### Task 4: Ticket tabs in the strip and the ticket page

**Files:**
- Create: `ui/src/app/board/ticket-page.component.ts`
- Modify: `ui/src/app/app.component.html` (tab strip after agent `@for`; mount beside `hmx-board` ~line 465), `ui/src/app/app.component.ts` (`setView`, `openGit`, `switchWorkspace`, `focusAgent`, selected-class conditions), `ui/src/styles.css` only if a class is shared
- Test: `ui/src/app/board/ticket-page.component.spec.ts`, `ui/src/app/app.component.spec.ts`

**Interfaces:**
- Consumes: Task 3 service; Task 1 `openTicketTab` output; drawers' `layout='page'`.
- Produces: `hmx-ticket-page` with `workspaceId = input.required<string>()`, `ticketId = input.required<number>()`, outputs `openTab: string` (agent id), `closed: void`. It calls `BoardService.open(workspaceId)` when `board()` is not that workspace's, and renders the ticket or review drawer for that ticket with `layout='page'` and no `position`.
- App computed `ticketTabOpen = computed(() => active()?.ws === workspace()?.id ? active()!.id : null)`.

- [ ] **Step 1: Failing tests (app.component.spec)**
  - Board emits `openTicketTab(42)` → strip contains a tab with text `T-42`, it has class `selected`, no agent tab has `selected`, `hmx-board` is gone and `hmx-ticket-page` is present.
  - Emitting `openTicketTab(42)` twice yields one `T-42` tab.
  - Clicking an agent tab hides `hmx-ticket-page` and keeps the `T-42` tab in the strip.
  - The tab's close button (`aria-label="Close T-42"`) removes it; if active, the last agent is selected.
  - Board refresh without ticket 42 → tab removed (`prune`).
  - Switching to workspace B hides A's ticket tabs; switching back shows them and re-activates `T-42` if it was active.
- [ ] **Step 2:** Run `npx ng test --watch=false --include='src/app/app.component.spec.ts'` → FAIL.
- [ ] **Step 3:** Implement. Ticket tab markup reuses `.tab` styling (30px, `radius-tab`), status dot via `ticketDot`, middle-click closes. Activating a ticket tab hides board, git, settings (mirror `setView`). `setView`, `openGit` and agent selection call `ticketTabs.activate(ws, null)`. Prune runs in an effect on `BoardService.board()` for its workspace. Ticket page `openTab` → `focusAgent`. Ticket tabs are not draggable and take no part in split groups.
- [ ] **Step 4:** All UI tests: `cd ui && npm test -- --watch=false` → PASS.
- [ ] **Step 5:** Commit `feat(board): open tickets in their own tab`.

### Task 5: Check in the real app

- [ ] Ask the owner before launching anything that may quit the running hmux (see memory: e2e scripts quit prod hmux). With OK, run the QA build and check: card click opens centred modal; ←/→ steps; typing in the answer box keeps arrows; ⌘↵ makes a `T-n` tab; reload keeps the tab; Review ticket shows diff + Approve in rail; Light and Nord themes read correctly.
- [ ] Full suite once before push (memory): `cd ui && npm test -- --watch=false` and `cargo test` at repo root.
