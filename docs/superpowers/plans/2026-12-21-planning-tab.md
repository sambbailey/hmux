# Planning Tab Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Every ticket lives in its sidebar tab: planning is chat-left / draft-right in that tab, hand-written and agent-drafted Backlog tickets are a single editable draft column, and the quick-look modal, the ⌘K planning split, the ⌘J planning panel and the ⌘K manual form are removed.

**Architecture:** Ticket tabs (`TicketTabsService` + `TicketPageComponent`) become the only ticket view. `TicketPageComponent` renders a new `BacklogPageComponent` for unapproved Backlog tickets (2C split when a planner exists, centred draft otherwise) and today's drawers in `layout="page"` for everything else. One new presentational `TicketDocComponent` replaces `plan-card`. ⌘K New ticket shrinks to one box that creates the ticket and opens its tab.

**Tech Stack:** Angular (signals, standalone, OnPush), Jasmine/Karma via `ng test`, theme lint `scripts/check-themes.mjs`.

**Spec:** `docs/superpowers/specs/2026-12-21-planning-tab-design.md` · Mock: `docs/design/planning-tab-mock.html` (sections 0 icon A, 1, 2C, 3, 4 M1, 5 R1).

## Global Constraints

- Read `docs/design/DESIGN.md` before any UI. Theme tokens only (`var(--text-3)`), never raw hex; `npm test` pretest lints this.
- Accent only for focus rings / drop targets. Selection and stage by contrast (fills), never outlines.
- Reuse `.hmx-pill`, `.hmx-pop`, `.hmx-tag`, `.mono`. Shared CSS in `ui/src/styles.css`; each component's styles ≤ ~7 kB.
- Every font size `calc(<n>px * var(--text-scale, 1))`.
- Real Claude logo only (`BRAND_ICONS.claude.path` / `hmx-claude-mark`), never the ✻ text glyph.
- Build as drawn in the mock; render it and look before calling a UI task done.
- Copy (exact): ⌘K footer `↵ plan with Claude` · `⌘↵ create as is` · `esc`; placeholder `What needs to happen?`; buttons `Approve and start`, `Start`, `Plan with Claude`; meta words `Draft` (proposed or planning), `Backlog`; card line `Planning`.
- Work in `.worktrees/planning-tab` on branch `feat/planning-tab` (never `../agmen-*`). Run full `cd ui && npm test` once at the end before push.

## Review Focus

1. **Planner still starting when the tab opens** (⌘K ↵ creates the ticket before `ticketPlanOpen` returns): tab must show the 2C split with an empty chat, not flash the solo draft. Test in Task 5.
2. **Ticket deleted or approved elsewhere while its tab is open** (another agent, board_move): Backlog page must fall through to the drawer page view, or "no longer on the board"; no stuck planner open loop. Test in Task 5.
3. **Two quick ⌘↵/↵ presses in the ⌘K box** create two tickets today if `busy` isn't checked first. Test in Task 6.
4. **Old saved drafts in localStorage** (`hmux.boardDraft.*` with `planTicket`/`mode`) must load without error after the fields are dropped. Test in Task 6.
5. **Notification / toast / needs-you click for a ticket in another workspace** must switch workspace then open the tab (not the board). Test in Task 7.

---

### Task 1: Planning helpers + planning badge on the agent icon

**Files:**
- Create: `ui/src/app/board/planning.ts`, `ui/src/app/board/planning.spec.ts`
- Modify: `ui/src/app/agent-icon.component.ts`, `ui/src/app/agent-icon.component.spec.ts`

**Interfaces:**
- Produces: `plannerOf(agents: readonly AgentDto[], ticketId: number): AgentDto | null` (agent with `planOf === 'T-' + id`); `isPlanning(t: TicketDto, planner: AgentDto | null): boolean` (= `t.state === 'backlog' && !t.planApprovedMs && planner !== null`).
- Produces: `hmx-agent-icon` shows an 8px "plan lines" badge (top-left, `.ic-plan`, same box as `.ic-term`) when `agent.planOf` is set; path `M1 1.5h4M1 3h4M1 4.5h2.5`, stroke 1, round caps, viewBox `0 0 6 6`.

- [ ] **Step 1: Failing tests** — `planning.spec.ts`: `plannerOf` finds `{planOf:'T-4'}` for 4 and returns null for 5; `isPlanning` true for backlog+planner+`planApprovedMs:null`, false when approved, when state `in_progress`, when planner null. `agent-icon.component.spec.ts`: `it('planner_tab_wears_plan_badge_not_terminal_mark')` — `{kind:'acp', planOf:'T-1'}` renders `.ic-plan` and no `.ic-term`.
- [ ] **Step 2:** `cd ui && npx ng test --include='**/{planning,agent-icon.component}.spec.ts' --watch=false` → FAIL.
- [ ] **Step 3:** Implement `planning.ts` and the badge.
- [ ] **Step 4:** Same command → PASS.
- [ ] **Step 5:** Commit `feat(board): planner helpers and planning badge`.

### Task 2: Ticket tab icon + sidebar wiring (R1)

**Files:**
- Create: `ui/src/app/board/ticket-tab-icon.component.ts` + `.spec.ts`
- Modify: `ui/src/app/app.component.html:590-600` (ticket tab), `ui/src/app/app.component.ts` (`ticketOf(id)`, `plannerFor(id)` helpers), `ui/src/styles.css` (rail rule near `nav.agent-side.rail` ~L1043)

**Interfaces:**
- Consumes: `plannerOf`, `isPlanning` (Task 1); `ticketDot` from `ticket-card.component.ts`.
- Produces: `<hmx-ticket-tab-icon [ticket]="TicketDto | null" [planner]="AgentDto | null" />`. Planning → `<hmx-agent-icon [agent]="planner">`. Otherwise a 14px card-outline SVG (`rect x2 y3 w12 h10 rx2` + lines `M5 7h6M5 10h3.5`, stroke 1.6, `color: var(--text-2)`) with a `.dot[data-dot]` from `ticketDot(ticket)` positioned like agent-icon's dot. `ticket === null` (board not loaded) → glyph with idle dot.

- [ ] **Step 1: Failing tests** — `shows_agent_icon_with_plan_badge_while_planning`; `shows_card_glyph_with_running_dot_for_in_progress`; `blocked_ticket_dot_is_needs_you`.
- [ ] **Step 2:** Run spec → FAIL.
- [ ] **Step 3:** Implement component; put it first inside `.ticket-tab` (outside `.tab-btn`, like `hmx-agent-icon` in agent tabs) so the rail rule `.tab .tab-btn { display:none }` leaves it visible; `title` stays `'T-' + tid + ' ' + title`.
- [ ] **Step 4:** Run spec → PASS. Add `app.component.spec.ts` case `ticket_tab_has_icon_in_rail` (rail on → `.ticket-tab hmx-ticket-tab-icon` present).
- [ ] **Step 5:** Commit `feat(sidebar): ticket tabs get an icon (planning badge or card glyph)`.

### Task 3: Board card "Planning" look

**Files:** Modify `ui/src/app/board/ticket-card.component.ts` + `.spec.ts`, `ui/src/app/board/board.component.ts` (pass input).

**Interfaces:**
- Produces: `TicketCardComponent.planning = input(false)`. When true: host class `planning` → dashed `border` hairline, transparent background; top line shows `hmx-claude-mark` (size 12) before the label and `· Planning` after it.
- Consumes: board passes `[planning]="isPlanning(t, plannerOf(agents, t.id))"` using `WorkspaceStore` agents for the board's workspace.

- [ ] **Step 1: Failing test** `planning_card_is_dashed_with_claude_mark` (host has `.planning`, contains `hmx-claude-mark`, text includes `Planning`); `agent_draft_keeps_draft_label` (proposed, not planning → `Draft`, no mark).
- [ ] **Step 2:** Run → FAIL. **Step 3:** Implement. **Step 4:** Run → PASS.
- [ ] **Step 5:** Commit `feat(board): planning tickets show as dashed Planning cards`.

### Task 4: `TicketDocComponent` (the draft column)

**Files:** Create `ui/src/app/board/ticket-doc.component.ts` + `.spec.ts`. Delete `plan-card.component.ts`/`.spec.ts` and `plan-stages.component.ts`/`.spec.ts` in Task 8 once unused.

**Interfaces:**
- Consumes: `PlanStepsComponent` (`mode="review"`), `renderMarkdown`, `ClaudeMarkComponent`.
- Produces: `hmx-ticket-doc` with inputs `ticket: TicketDto` (required), `mode: 'plan' | 'solo'` (required), `subtasks: TicketDto[] = []`, `plannerWorking = false`, `busy = false`, `queued = ''`, `error = ''`; outputs `approve`, `start`, `planWithClaude`, `markReady`, `remove` (all `void`), `edit: { field: 'title' | 'description' | 'acceptance'; value: string }`.
- Layout (mock 2C / 4-M1): meta line (`mono T-n` · `Draft` if `mode==='plan' || ticket.proposed` else `Backlog`; right side: plan mode → three 6px dots done/now/idle from `planStage` (talk 0, design 1, plan/approve/approved 2) + stage word `Talk|Design|Plan`; solo → `.hmx-pill` button `Plan with Claude` with `hmx-claude-mark`, then `⋯` button opening a `.hmx-pop` with `Mark ready` (only when `ticket.proposed`, the parked/draft flag) and `Delete`), title (20/600; `Naming…` in `text-3` when `ticket.naming`), then:
  - plan mode: `Design` (markdown or a `text-3` italic "Claude writes the design as you talk."), `Plan` (`hmx-plan-steps` or "Claude writes the steps once the design is agreed."), then `Approve and start ⌘↵` primary button **only when `plan.length > 0`**, disabled when `busy || plannerWorking || !!queued`; `queued`/`error` as one `text-3`/`danger` line under it.
  - solo mode: `Description`, `Done when` (placeholder `Add a check…`), `Start ⌘↵` primary.
- Inline edit (solo only): click title/description/acceptance → textarea in place, same type; blur or ⌘↵ emits `edit` if changed; Esc cancels. No edit in plan mode (Claude owns the draft).

- [ ] **Step 1: Failing tests** — `plan_mode_hides_approve_until_plan_exists`; `plan_mode_approve_disabled_while_planner_working`; `plan_mode_stage_dots_follow_planStage` (design → 2 filled, word `Design`); `solo_mode_shows_description_done_when_and_start`; `solo_edit_title_emits_on_blur_only_when_changed`; `proposed_ticket_meta_reads_Draft`; `menu_offers_mark_ready_only_for_proposed`.
- [ ] **Step 2:** Run → FAIL. **Step 3:** Implement (styles under 7 kB; reuse `kbd` look from plan-card). **Step 4:** Run → PASS.
- [ ] **Step 5:** Commit `feat(board): ticket doc column for planning and backlog tabs`.

### Task 5: `BacklogPageComponent` + ticket page routing + planning request

**Files:**
- Create: `ui/src/app/board/backlog-page.component.ts` + `.spec.ts`
- Modify: `ui/src/app/board/ticket-page.component.ts` + `.spec.ts`, `ui/src/app/board/ticket-tabs.service.ts` + `.spec.ts`

**Interfaces:**
- Produces: `TicketTabsService.open(ws, id, opts?: { plan?: boolean })`; `wantsPlan(ws, id): boolean`; `clearPlan(ws, id): void` (in-memory signal set, not persisted).
- Produces: `hmx-backlog-page [workspaceId] [ticketId]` with output `openTab: string` (agent id). Owns what `plan-dialog` did: loads `ticketDetail`, subscribes to `onBoardChanged`, calls `ticketPlanOpen` once when `wantsPlan` and no `planAgent` (guard with an in-flight flag, then `clearPlan`), approve via `ticketPlanApprove` (queued message → `queued`), start via `ticketStart`, edits via `ticketUpdate`, `ticketReady`, `ticketDelete` (behind existing `ConfirmDialogComponent`), `openMock`. Planner agent resolved from `WorkspaceStore` like plan-dialog's `agent` computed (fallback stub while the store catches up).
  - Planner present or requested → `.split` 50/50: `hmx-chat-pane [embedded]="true"` (placeholder `Reply…`, `Ask for a change…` once stage ≥ plan) left with `hairline` divider, `hmx-ticket-doc mode="plan"` right.
  - Otherwise → `hmx-ticket-doc mode="solo"` centred, `max-width: 720px`.
  - Keys: ⌘↵ outside the chat composer → approve (plan) or start (solo).
- `TicketPageComponent`: `t.state === 'backlog' && !t.planApprovedMs` → `hmx-backlog-page`; else today's drawers with `layout="page"`.

- [ ] **Step 1: Failing tests** — tabs service: `open_with_plan_marks_wantsPlan_until_cleared`. backlog page: `requested_plan_shows_split_before_planner_exists` (Review Focus 1); `opens_planner_once_even_with_board_events_in_flight`; `no_planner_renders_solo_doc`; `approve_queued_message_shows_and_keeps_tab`; `ticket_page_switches_to_drawer_after_approval` (Review Focus 2: flip `planApprovedMs`, expect `hmx-ticket-drawer`); `deleted_ticket_shows_gone_line`.
- [ ] **Step 2:** Run → FAIL. **Step 3:** Implement (move logic out of `plan-dialog.component.ts`; don't duplicate it). **Step 4:** Run → PASS.
- [ ] **Step 5:** Commit `feat(board): backlog tickets plan and edit in their tab`.

### Task 6: ⌘K New ticket is one box

**Files:**
- Rename `ui/src/app/board/plan-dialog.component.ts` → `new-ticket.component.ts` (selector `hmx-new-ticket`, class `NewTicketComponent`; keep exported `ticketTitle()`), spec likewise.
- Modify: `ui/src/app/app.component.html:330-352`, `ui/src/app/app.component.ts` (`newTicket`, `capture*`, `planMode`, `planWide`), `ui/src/app/board/board.service.ts` (`BoardDraft`, `loadDraft`, remove `planInDialog`/`planDraft`/`submitDraft`/`openDraft` and draft fields only used by the form), `ui/src/app/board/board.component.ts` (`+` button → `newTicket` output).
- Delete: `ui/src/app/board/ticket-draft.component.ts` + `.spec.ts`.

**Interfaces:**
- Produces: `hmx-new-ticket [workspaceId] [workspaceName]`, outputs `closed: void`, `created: { id: number; plan: boolean }`.
  - ↵ (no modifiers, not composing): `ticketCreate(ws, ticketTitle(text), text, '', shots, true, 'task', undefined, true)` → `created({id, plan:true})`.
  - ⌘↵: title = `ticketTitle(text)`, description = text after the first non-empty line (trimmed), `ticketCreate(ws, title, rest, '', shots, true)` → `created({id, plan:false})`.
  - Both no-op when `busy()` or empty; clear the stored text after success.
- `BoardDraft` becomes `{ description: string; screenshots: string[] }`; `loadDraft` ignores unknown keys (old `planTicket`, `mode`, `title`…).
- App: `(created)` → `closePalette(); openTicketTab(e.id, { plan: e.plan })`. `openTicketTab(id, opts?)` passes `opts` to `TicketTabsService.open`. Palette `[plan]`/`[wide]` inputs and their computeds go.

- [ ] **Step 1: Failing tests** — `enter_creates_naming_draft_and_emits_plan_true`; `cmd_enter_splits_first_line_title_and_emits_plan_false`; `double_enter_creates_once` (Review Focus 3); `footer_reads_plan_create_esc`; board.service `old_draft_with_planTicket_loads` (Review Focus 4); app `created_opens_ticket_tab_with_plan`; board `plus_opens_new_ticket_box`.
- [ ] **Step 2:** Run → FAIL. **Step 3:** Implement; remove dead palette/board code. **Step 4:** Run → PASS.
- [ ] **Step 5:** Commit `feat(palette): New ticket is one box; ⌘↵ creates as is`.

### Task 7: Every ticket click opens its tab

**Files:** Modify `ui/src/app/app.component.ts` (`openTicket` ~L1827, `focusAgent` ~L1838, `capturePlanned`), `ui/src/app/board/board.component.ts` (`cardClick` ~L445, sub-row L105, drawer block L130-135, `stepFrom`, `popOut`, `planFor`, selection backdrop L260), `ui/src/app/board/board.service.ts` (`select`/`selectedId`/`planFor` if now unused), `ui/src/app/board/needs-you.component.ts`, and their specs.

**Interfaces:**
- Consumes: `openTicketTab(id, opts?)` (Task 6).
- Produces: `AppComponent.openTicket(ws, id)` = switch workspace (waiting via `pendingTicket` if not loaded) then `openTicketTab(id)`. Board emits `openTicketTab: number` for card, sub-row and needs-you clicks; it no longer renders any drawer.

- [ ] **Step 1: Failing tests** — `card_click_emits_openTicketTab`; `board_renders_no_drawer`; app `notification_for_other_workspace_switches_then_opens_tab` (Review Focus 5); `focusAgent_on_planner_opens_its_ticket_tab`.
- [ ] **Step 2:** Run → FAIL. **Step 3:** Implement; delete selection/prev-next plumbing left unused. **Step 4:** Run → PASS.
- [ ] **Step 5:** Commit `feat(board): ticket clicks open the ticket tab; quick look removed`.

### Task 8: Gut the drawers

**Files:** Modify `ui/src/app/board/ticket-drawer.component.ts` + spec, `ui/src/app/board/review-drawer.component.ts` + spec, `ui/src/app/board/ticket-nav.component.ts`. Delete `plan-panel.component.ts`/spec, `plan-card.component.ts`/spec, `plan-stages.component.ts`/spec.

**Interfaces:**
- Drawers keep only `layout="page"` behaviour; remove the `layout` input's `'modal'` branch, `position`/`step`/`popOut`, `openPlan`, `planOpen`/`planBusy`/`planOpened`/`planAgent`/`planCard`/`togglePlan`/⌘J, the `hmx-plan-btn` header button, the `plan` action row, `hmx-plan-panel`, `hmx-plan-card`, and `isPlanKey`. Keep `plan-steps` building view, plan-change approve, Start, Edit, Delete for non-Backlog states.
- `ticket-nav`: keep only helpers still imported (`isTextField`, `quickKey` if page uses it); drop `TicketNavComponent` if unused.

- [ ] **Step 1:** Delete specs' modal/plan cases; add `drawer_has_no_planning_chat_or_plan_button`.
- [ ] **Step 2:** Run drawer specs → FAIL on the new case. **Step 3:** Remove code. **Step 4:** `cd ui && npx ng build` succeeds and drawer specs PASS; `grep -rn "plan-panel\|plan-card\|plan-stages\|hmx-plan-dialog\|ticket-draft" ui/src` → no hits.
- [ ] **Step 5:** Commit `refactor(board): drop quick-look modal and planning panel from drawers`.

### Task 9: Look at it, full suite

- [ ] **Step 1:** `cd ui && npm test` (theme lint + all specs) → all pass. Paste the summary line.
- [ ] **Step 2:** `cd ui && npx ng serve` and open `http://localhost:4200/?mock=1&scenario=full` (mock API, does not touch the running hmux). Walk: ⌘K → New ticket (box + footer), ↵ → planning tab 2C with planning icon; collapse sidebar (⌘\) → icon + dot; board → dashed Planning card, click → same tab; ⌘K ⌘↵ → solo draft, edit title, Plan with Claude → split; In Progress card → drawer page in tab, no Plan button. Screenshot each and compare to the mock sections; fix differences.
- [ ] **Step 3:** Commit fixes `fix(ui): match planning tab mock`. Do not run `e2e-phase1.sh` without asking the owner (it quits the running hmux).
