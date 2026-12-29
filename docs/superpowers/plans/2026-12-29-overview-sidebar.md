# Overview Sidebar Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace Overview's wall with a sidebar of every agent, grouped under workspaces that fold, with what needs the owner on top and the picked agent on the right.

**Architecture:** One read-only server call adds the tickets of all workspaces; one small call marks agents viewed. A pure function turns workspaces, tickets and questions into the sidebar's cards and groups, and components only draw them. The app keeps its one title bar: Overview's sidebar lies over its left part and the bar starts beside it.

**Tech Stack:** Rust (`hmux-runtime`, `src-tauri`), Angular signals, Vitest.

**Spec:** `docs/superpowers/specs/2026-12-29-overview-sidebar-design.md`. Mock: boards F-open, F-folded, F-collapsed, E-empty of the canvas linked there.

## Changes to the spec (confirmed by the owner 2026-12-29)

1. **The merged summary has no diff size.** The branch is usually deleted at the merge, so the size cannot be read afterwards. The summary shows title, when it merged, time taken and Open ticket.
2. **The bar shows a branch only for an agent on a ticket.** Others work in the workspace's own checkout, whose branch Overview does not load.
3. **Sub-tasks never ask for your merge.** Their epic's lead merges them, so only top-level tickets become merge cards. Merged sub-tasks are not listed under completed either; the epic's row counts them.
4. **Update, Reconnecting and ⌘K stay in the bar.** The mock leaves them out.

## Global Constraints

- Work in `.worktrees/overview-sidebar` on `feat/overview-sidebar`, branched from `master`. Commit the spec and this plan there first.
- Read `docs/design/DESIGN.md` before any UI step. Theme tokens only, never raw hex; `--accent` only for focus rings and drop targets; selection by fill, not outline; Geist.
- Reuse `.hmx-pill`, `.hmx-pop`, `.hmx-tag`, `.mono`, `hmx-agent-icon`, `hmx-rail-label`, `hmx-confirm-dialog`, `hmx-new-agent-menu`. A component's styles stay under about 7 kB; shared CSS goes in `ui/src/styles.css`.
- Sidebar 320px by default, draggable 260 to 480; collapsed 52px. Below a 900px window it fills the window and an opened agent covers it.
- Looking at an agent never starts, resumes or resizes it.
- An older remote answers "no such method" to the new calls. That is not an error to show.
- `open_questions` keeps its meaning and shape: the iPhone app reads it.
- UI tests: `cd ui && npx ng test --include='<file>' --watch=false`. Rust: `nice cargo test -p hmux-runtime <filter>`. One build or test run at a time; the full suites run once, in Task 10.
- Do not run `e2e-phase1.sh` or anything else that quits the owner's hmux.

## Review Focus

1. A remote drops while its question is on screen: the card goes, and a click already on its way answers nothing (Task 6).
2. A ticket leaves Review while "Merge T-95 into master?" is open: Merge does nothing to another ticket, and the owner is told (Task 6).
3. Settings or Usage opens over Overview: the sidebar does not lie over it, and the bar is full width again (Task 5).
4. The open agent is removed, or its ticket is merged and its tab closes: the right side shows the merged summary or the next agent, never a blank (Task 7).
5. Storage is off or holds junk: folds, width and cleared tickets fall back to defaults without an error (Task 4).

## Files

| File | Role |
|---|---|
| `crates/hmux-runtime/src/tickets/open_tickets.rs` (new) | The tickets at work, waiting or just merged, for one workspace |
| `crates/hmux-runtime/src/api/tickets.rs`, `api/workspaces.rs`, `api/mod.rs`, `app_state.rs` | The two calls |
| `ui/src/app/workspace-tile.component.ts` (new) | The letter tile, once instead of three times |
| `ui/src/app/overview/open-tickets.service.ts` (new) | Those tickets from every machine; marks agents viewed |
| `ui/src/app/overview/sidebar-model.ts` (new) | Pure: cards, groups, order, search. Replaces `wall.ts` |
| `ui/src/app/overview/questions.ts` | `wall-questions.ts` renamed: `offerFor`, `Asked` |
| `ui/src/app/overview/overview-view.service.ts` | What is open, folds, width, collapsed, cleared |
| `ui/src/app/overview/overview-sidebar.component.ts`, `need-card.component.ts`, `overview-rail.component.ts`, `merged-summary.component.ts` (new) | The sidebar, a card, the collapsed sidebar, the summary |
| `ui/src/app/overview/overview.component.ts` | Rewritten: sidebar beside the panel |
| `ui/src/app/app.component.{ts,html,css}` | The bar beside the sidebar; ⌘\ |

---

### Task 1: The two server calls

**Files:**
- Create: `crates/hmux-runtime/src/tickets/open_tickets.rs`
- Modify: `crates/hmux-runtime/src/tickets/mod.rs`, `api/tickets.rs`, `api/workspaces.rs`, `api/mod.rs`, `app_state.rs`
- Test: `crates/hmux-runtime/src/tickets/commands_tests.rs`, `app_state.rs` tests

**Interfaces:**
- Produces: method `open_tickets` (no arguments) → `OpenTicket[]`, camelCase; method `mark_agents_viewed` `{ agentIds: string[] }` → null.

```rust
pub struct OpenTicket {
    pub workspace_id: String,
    pub id: u32,
    pub label: String,              // Ticket::label(), "T-90.1" for a sub-task
    pub title: String,
    pub kind: String,               // task | epic
    pub parent_id: Option<u32>,
    pub state: String,              // in_progress | blocked | review | done
    pub sub_status: Option<String>,
    pub progress: Option<String>,
    pub review_verdict: Option<String>,
    pub last_error: Option<String>, // the last approve's merge failure
    pub waits_for_owner: bool,
    pub nothing_to_do: bool,        // Done without a merge
    pub agent_id: Option<String>,
    pub reviewer_id: Option<String>,
    pub branch: Option<String>,
    pub base_branch: Option<String>, // from the run's config snapshot
    pub diff_stat: Option<[u32; 3]>,
    pub subtasks: u32,
    pub subtasks_merged: u32,
    pub since_ms: u64,              // when it entered this state
    pub active_ms: Option<u64>,     // Done only
}
pub fn open_tickets(eng: &TicketEngine, project: &str, now_ms: u64) -> Result<Vec<OpenTicket>>
```

- [ ] **Step 1: Write the failing tests** in `commands_tests.rs`, building tickets as the tests beside them do:
  - `open_tickets_leaves_out_backlog_archived_and_old`: one ticket per state, one Done archived, one Done entered 24 h and 1 ms ago → ids are exactly the in-progress, blocked, review and fresh Done ones.
  - `only_a_settled_top_level_review_waits_for_the_owner`: Review with `sub_status` `None` → `true`; with `reviewing`, `merging` or `waiting for main checkout` → `false`; queued for a reviewer (`review_queue_position` is `Some`) → `false`; a sub-task in Review → `false`.
  - `a_ticket_since_is_its_state_change_not_its_last_update`: enter Review at 1_000, bump `updated_ms` to 9_000 → `since_ms == 1_000`.
  - `a_done_ticket_keeps_the_agent_of_its_last_run`: the run has ended → `agent_id == Some(..)`, `diff_stat == None`.
  - `nothing_to_do_is_not_a_merge`: last run's outcome `nothing_to_do` → `nothing_to_do == true`.
- [ ] **Step 2: Run** `nice cargo test -p hmux-runtime open_ticket` → FAIL, function not found.
- [ ] **Step 3: Implement `open_tickets`.** `since_ms` is the ms of the newest `state` event, else `updated_ms`. Drop Done tickets by `updated_ms` before reading their events (it is never older than the state change). Reuse `last_review_verdict`, `last_merge_error`, `active_ms`, `review_queue_position`, `effective_base`. Run `git::diff_stat` outside the db lock, and only for tickets with `waits_for_owner`.
- [ ] **Step 4: Add the API functions.** `open_tickets` goes over every workspace in the store, as `questions::list` does; without a ticket engine it returns `[]`, and a workspace that fails is logged and skipped. Register both in `api/mod.rs`.
- [ ] **Step 5: Write the failing test** `mark_agents_viewed_settles_only_done_ones` in `app_state.rs`: agents Done, Running and NeedsYou, plus an unknown id → statuses Idle, Running, NeedsYou, no error, `last_agent_id` and the focused agent unchanged.
- [ ] **Step 6: Implement `CoreState::mark_agents_viewed(&self, ids: &[String], sink: &mut impl EventSink)`** over the existing `mark_viewed`.
- [ ] **Step 7: Run** `nice cargo test -p hmux-runtime open_ticket` and `nice cargo test -p hmux-runtime viewed` → PASS.
- [ ] **Step 8: Commit** `feat(runtime): tickets at work in every workspace, and marking agents viewed`

### Task 2: Tickets in the UI

**Files:**
- Create: `ui/src/app/overview/open-tickets.service.ts`, `open-tickets.service.spec.ts`
- Modify: `ui/src/app/mock-api.ts`, `src-tauri/src/api_coverage.rs`

**Interfaces:**
- Consumes: Task 1's methods.
- Produces: `interface OpenTicket` (Task 1's fields in camelCase, `T | null` for options) and `interface TicketAt { connection: string; t: OpenTicket }`, both exported from the service file; `OpenTicketsService` with `tickets: Signal<TicketAt[]>`, `watch(): () => void`, `refresh(): void`, `markViewed(agents: { connection: string; id: string }[]): Promise<void>`.

- [ ] **Step 1: Write the failing tests**, with the transport doubles of `open-questions.service.spec.ts`: asks this Mac and each connected remote; a remote that rejects with `no such method` adds nothing and shows no error; a remote that disconnects takes its tickets with it; a late answer never replaces a newer one; no call after the function `watch()` returned was called; `markViewed` groups ids by connection and resolves when an older remote rejects.
- [ ] **Step 2: Run** `--include='**/open-tickets.service.spec.ts'` → FAIL.
- [ ] **Step 3: Implement.** Look at once, on `board-changed` and on `resync$`, with the debounce of `OpenQuestionsService`. Not on `acp-state`: it fires all the time, and each look can run a git diff per waiting ticket.
- [ ] **Step 4: Mock.** Give `mock-api.ts` one ticket per state, one waiting for the owner, one epic with a sub-task, one merged whose agent is gone. Add both methods to `EACH_SERVER` in `api_coverage.rs` and the service file to the sources its test reads.
- [ ] **Step 5: Run** the spec and `nice cargo test -p hmux api_coverage` → PASS.
- [ ] **Step 6: Commit** `feat(ui): Overview knows the tickets of every workspace`

### Task 3: What the sidebar shows

**Files:**
- Create: `ui/src/app/overview/sidebar-model.ts`, `sidebar-model.spec.ts`
- Rename: `wall-questions.ts` → `questions.ts` (keep `Offer`, `offerFor`, `Asked`; the rest goes in Task 10)

**Interfaces:**
- Consumes: `TicketAt`, `Asked`, `WallContext` (moved here unchanged as `SidebarContext`).
- Produces:

```ts
export type RowState = 'quiet' | 'working' | 'done' | 'idle';
export interface WorkRow {
  key: string;                    // `t:${workspaceId}:${ticketId}` or `a:${agentId}`
  ws: WorkspaceDto;
  agent: AgentDto | null;         // null: a merged ticket whose tab is gone
  ticket: TicketAt | null;
  state: RowState;
  title: string;
  line: string;
  time: string;
  under: string | null;           // the lead's id, for a teammate
}
export interface NeedCard {
  key: string;                    // the question's key, `merge:${ws}:${id}` or `open:${agentId}`
  ws: WorkspaceDto;
  agent: AgentDto | null;
  ticket: TicketAt | null;
  title: string;
  sinceMs: number | null;
  ask: { kind: 'question'; asked: Asked; more: number } | { kind: 'merge' } | { kind: 'open'; line: string };
}
export interface Group { ws: WorkspaceDto; rows: WorkRow[]; idle: WorkRow[]; counts: { quiet: number; working: number; done: number } }
export interface SidebarModel { needs: NeedCard[]; groups: Group[] }
export function buildSidebar(workspaces: WorkspaceDto[], tickets: TicketAt[], asked: Asked[], cleared: ReadonlySet<string>, ctx: SidebarContext): SidebarModel;
export function search(m: SidebarModel, text: string): SidebarModel;
export function keepOrder<T extends { key: string }>(shown: T[], next: T[]): T[];
```

- [ ] **Step 1: Write the failing tests:**
  - A ticket with an agent and a reviewer is one row titled by the ticket; while the reviewer runs its line is `Reviewer: <last action>`.
  - An epic's lead and its running sub-task are two rows; the epic's line is `3 of 5 merged`.
  - An agent without a ticket is titled by its tab. A teammate has a row with `under` set; a plain subagent has none.
  - A permission from a plain subagent becomes its lead's card. Two asks of one agent are one card with `more: 1`. An agent and its ticket both asking are two cards.
  - A ticket with `waitsForOwner` is a `merge` card. A ticket or agent with a card has no row, and is not counted in its group.
  - A terminal that needs you, and a chat whose machine is too old to say what it asks, give `open` cards.
  - `needs` is longest wait first across workspaces, `null` last.
  - Rows go quiet, working (longest first), done (newest first). Idle and stopped agents are only in `idle`; one waiting for its usage limit counts as working.
  - A merged ticket whose tab is gone has `agent: null`, `line: 'Merged'`; with `nothingToDo` the line is `Nothing to do`. A key in `cleared` leaves it out.
  - Groups keep the order of `workspaces`, including those with no agents.
  - `search('t-95')`, `search('split')` and `search('storefront')` match label, title and workspace name; a workspace match keeps all its rows and cards; groups without a match go; matching idle agents show.
  - `keepOrder([a,b,c],[c,d,b])` → `[b,c,d]`, with the objects of `next`.
- [ ] **Step 2: Run** `--include='**/sidebar-model.spec.ts'` → FAIL.
- [ ] **Step 3: Implement.** Take row words and times from `rowOf` in `wall.ts`, and the lead of a plain subagent from `placeQuestions`.
- [ ] **Step 4: Run** → PASS. **Step 5: Commit** `feat(ui): group agents and tickets for Overview's sidebar`

### Task 4: The tile and what is remembered

**Files:**
- Create: `ui/src/app/workspace-tile.component.ts`, `.spec.ts`
- Modify: `project-menu.component.ts`, `command-palette.component.ts`, `workspace-order.component.ts`, `overview/overview-view.service.ts`
- Test: `overview/overview-view.service.spec.ts` (new)

**Interfaces:**
- Produces: `<hmx-workspace-tile [ws]="ws" [size]="18" />`, sizes 18, 24 and 26, `aria-hidden`, colour and letters from `rail.ts`, the house icon for Home. On `OverviewViewService`: `folds: Signal<Readonly<Record<string, boolean>>>` (true = folded), `isFolded(group: Group): boolean`, `toggleFold(group: Group): void`, `width: Signal<number>`, `setWidth(px: number | null): void`, `rail: Signal<boolean>`, `toggleRail(): void`, `cleared: Signal<ReadonlySet<string>>`, `clear(tickets: TicketAt[]): void`, `merged: Signal<string | null>` (row key), `showMerged(key: string): void`.

- [ ] **Step 1: Write the failing tests.** Tile: `hmux` → `Hm`, two words → both initials, Home → icon. Service: a workspace never folded by hand is folded exactly when its counts are all 0; `toggleFold` survives a new service instance; width is kept within 260 to 480, and `null` puts 320 back; junk JSON or a throwing `localStorage` gives the defaults; `clear` keys are `${connection}:${workspaceId}:${id}:${sinceMs}`, so a ticket reset and merged again shows; keys older than 24 h are dropped at start.
- [ ] **Step 2: Run** both specs → FAIL.
- [ ] **Step 3: Implement.** Keys: `hmux.overview.folds`, `.width`, `.rail`, `.cleared`. Remove `share` and `hmux.overview.panelShare`. Replace the three existing tiles and their CSS, keeping each one's size.
- [ ] **Step 4: Run** the two specs and those of the three changed components → PASS.
- [ ] **Step 5: Commit** `feat(ui): one workspace tile; Overview remembers folds and width`

### Task 5: The window and the sidebar

**Files:**
- Create: `ui/src/app/overview/overview-sidebar.component.ts`, `.spec.ts`
- Modify: `overview.component.ts`, `app.component.{ts,html,css}`

**Interfaces:**
- Consumes: Tasks 2 to 4.
- Produces: `<hmx-overview-sidebar [model] [now] [host] [agents] [simulators] (open)="WorkRow | NeedCard" (openWorkspace) (create) (createSim) (addAgent) (menuOpened) (clearDone)="Group">`; `OverviewComponent` exposes `title: Signal<{ ws: WorkspaceDto; branch: string | null; agent: AgentDto | null; name: string; ticket: TicketAt | null } | null>` for the bar.

- [ ] **Step 1: Write the failing tests:**
  - The head has "Search agents…"; ⌘F focuses it; Esc clears it first and closes Overview second.
  - A click on the heading, its tile or its chevron folds the group once; the heading is one `button` with `aria-expanded`; + and ⋯ are beside it, not inside it, and do not fold.
  - + offers the added kinds for that workspace; ⋯ offers exactly Open workspace and Clear completed.
  - A folded heading shows its counts; "2 idle" opens the idle rows; a group with no counts is greyed.
  - Search shows matches in folded groups and does not change the saved folds.
  - "Nothing needs you" shows when `needs` is empty.
  - With the pointer inside, or a row focused from the keyboard, a row that finishes keeps its place and a new one joins the end; the order settles on leaving.
  - An 80-character title is cut and does not widen the sidebar.
  - App: with Overview open and wide, `.chrome` starts at the sidebar's width; with Settings or Usage open the sidebar is hidden and the bar is full width; ⌘\ toggles Overview's own rail and leaves `hmux.sideRail` alone.
- [ ] **Step 2: Run** `--include='**/overview-sidebar.component.spec.ts'` → FAIL.
- [ ] **Step 3: Implement the sidebar** as `position: fixed` from the top of the window, its head `--titlebar-h` high, 96px clear on the left under `.mac`, `data-tauri-drag-region` on the head but not on the search field. Rows and headings as board F-open: heading 13/600 with an 18px tile, row title 13/500 over a 12px line, ID and time in `.mono` 11.5. The width handle works as today's panel handle does (drag, arrow keys, double click).
- [ ] **Step 4: Implement the bar.** In `app.component.html`, while Overview is visible: tile and workspace name (the existing `hmx-project-menu`), branch, agent icon, name, ticket label, then Open ticket and Open in workspace; Reconnecting, Update, meters and ⌘K stay as they are.
- [ ] **Step 5: Run** the spec and `--include='**/app.component*.spec.ts'` → PASS.
- [ ] **Step 6: Commit** `feat(ui): Overview's agents in a sidebar, by workspace`

### Task 6: Cards that ask

**Files:**
- Create: `ui/src/app/overview/need-card.component.ts`, `.spec.ts`
- Modify: `overview-sidebar.component.ts`, `overview.component.ts`

**Interfaces:**
- Consumes: `NeedCard`, `offerFor`, `OpenQuestionsService.answer`, `ApiService.ticketApprove`, `OpenTicketsService.refresh`.
- Produces: `<hmx-need-card [card] [now] [busy] [note] (reply)="Reply" (approve) (openTicket) (open)>`.

- [ ] **Step 1: Move the question tests** of `overview.component.spec.ts` (`describe('questions')`) to the new cards, keeping what each asserts: two agents asking each get their own answer; one click, one answer; a double click never answers the card that moves up; "Already answered" for 4 s; focus stays on the card; a failure says why.
- [ ] **Step 2: Add failing tests:**
  - A merge card shows `7 files +214 −38`, Approve and "Request changes…"; with `lastError` it shows that error.
  - Approve opens `hmx-confirm-dialog` titled `Merge T-95 into master?`, naming the ticket's `baseBranch`, else `Merge T-95?`; confirm label `Merge`. Cancel sends nothing.
  - Confirm looks the ticket up again by connection, workspace, id and `sinceMs`. If it no longer waits, nothing is sent and the card says `T-95 has moved on`.
  - One confirm sends one `ticketApprove(workspaceId, id)`; a rejection is shown on the card and Approve comes back.
  - A remote drops: its cards go, and an open confirm for one of them closes.
- [ ] **Step 3: Run** → FAIL. **Step 4: Implement**, moving `answer`, `busy`, `notes` and `hold` from `overview.component.ts`.
- [ ] **Step 5: Run** the card spec → PASS.
- [ ] **Step 6: Commit** `feat(ui): answer and approve from Overview's sidebar`

### Task 7: The right side

**Files:**
- Create: `ui/src/app/overview/merged-summary.component.ts`, `.spec.ts`
- Modify: `overview.component.ts`, `overview-panel.component.ts`, `app.component.ts`
- Test: `overview.component.spec.ts`

**Interfaces:**
- Consumes: `OverviewViewService.show`, `showMerged`; the panel's existing inputs.
- Produces: `<hmx-merged-summary [ticket]="TicketAt" [now] (openTicket)>`.

- [ ] **Step 1: Write the failing tests:**
  - Opening Overview picks the first card, else the last agent viewed in Overview if it still exists, else the first row, else nothing.
  - A finished agent that is opened keeps its row, in its place, until another is opened, though its status is now idle.
  - A merged row without an agent shows the summary: title, `Merged 31m ago`, `Took 1h 12m` when `activeMs` is known, Open ticket.
  - The open agent is removed: its merged ticket's summary, else the next pick.
  - Below 900px an opened agent covers the sidebar, a Back button returns, and nothing is opened by itself.
  - The picked agent counts as on screen for notifications, as the side panel does now.
- [ ] **Step 2: Run** `--include='**/overview/*.spec.ts'` → FAIL.
- [ ] **Step 3: Implement.** The panel fills the space left; its own head goes, since the bar has it, except below 900px. Remember the last agent in `hmux.overview.last`.
- [ ] **Step 4: Run** → PASS. **Step 5: Commit** `feat(ui): the picked agent beside Overview's sidebar`

### Task 8: Collapsed

**Files:**
- Create: `ui/src/app/overview/overview-rail.component.ts`, `.spec.ts`
- Modify: `overview.component.ts`, `app.component.{html,css}`

**Interfaces:**
- Consumes: `SidebarModel`, `isFolded`, `toggleFold`, `hmx-workspace-tile` at 24.
- Produces: `<hmx-overview-rail [model] [now] [selected] (open) (toggleFold)="Group">`.

- [ ] **Step 1: Write the failing tests:**
  - Cards' agent icons, a line, then one tile per workspace in order; no line without cards.
  - A click on a tile folds or unfolds it and does nothing else; the wide sidebar then shows the same.
  - An open workspace and its agents' icons are in one tray; idle agents are not shown.
  - A folded tile's mark is quiet before working before done, and none when all are 0; an open tile has no mark.
  - The label reads `storefront` and `2 running, 1 done`, on hover and on keyboard focus; an agent's reads its title and state.
  - The bar is full width and has the window buttons' space.
- [ ] **Step 2: Run** → FAIL. **Step 3: Implement** with 36px targets and `hmx-rail-label`. Marks use the shapes of `hmx-agent-icon`, moved to shared CSS if it cannot be reused as it is.
- [ ] **Step 4: Run** → PASS. **Step 5: Commit** `feat(ui): Overview's sidebar collapses to icons and workspace tiles`

### Task 9: Clearing and empty screens

**Files:**
- Modify: `overview-sidebar.component.ts`, `overview.component.ts` and their specs

**Interfaces:**
- Consumes: `markViewed`, `clear`, `hmx-new-agent-menu`.

- [ ] **Step 1: Write the failing tests:**
  - "Clear completed" calls `markViewed` with the group's done agents and `clear` with its merged tickets; it is off when there are none; other groups are untouched.
  - On an older remote the agents' rows are hidden in this window too.
  - No agents at all: `No agents yet`, the added kinds, Terminal and the workspace picker; a pick creates in the chosen workspace. All idle: the same under `No agents running`, with the workspaces still in the sidebar.
- [ ] **Step 2: Run** → FAIL. **Step 3: Implement**, as board E-empty; the picker is the shared menu, not a native `select`.
- [ ] **Step 4: Run** → PASS. **Step 5: Commit** `feat(ui): clear completed work; Overview without agents`

### Task 10: Finish

**Files:**
- Delete: `wall.ts`, `wall.spec.ts`, `wall-ask.component.ts`, unused parts of `questions.ts`, wall CSS
- Modify: `docs/design/DESIGN.md` (the Overview entry); replace `docs/design/overview-mock.html` with boards F-open, F-folded, F-collapsed and E-empty; mark `2026-12-28-overview-design.md` as replaced

- [ ] **Step 1: Remove the wall.** `grep -rn "wall" ui/src/app --include='*.ts'` finds nothing of Overview's.
- [ ] **Step 2: Look at it** on mock data, as existing UI checks do: 1440, 900 and 600 wide; open, folded, collapsed; 0, 1 and 30 agents; 20 workspaces; Dark, Light and one other theme. Compare each with its board and fix what differs.
- [ ] **Step 3: Run the full suites once:** `nice npm test` in the repo root (Rust, its `dev` and `qa` builds, then the UI). The daemon's `e2e` test fails in a workspace run made in a worktree with stub sidecars; run `--test e2e` by itself.
- [ ] **Step 4: Commit** `docs: Overview is a sidebar of agents by workspace`
- [ ] **Step 5: Ask the owner** before opening a real build. Then check there: the window buttons, dragging the window by the sidebar's head, and an older and a disconnecting remote.
