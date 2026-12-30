# Linked workspaces, stage 2: One workspace

> **For agentic workers:** executed natively (superpowers:executing-plans), one review at the end. Steps use `- [ ]`.

**Goal:** A linked Mac workspace and its remote twin are listed and worked in as one.

**Architecture:** The two stores stay two `WorkspaceDto`s. The UI only *presents* them as one: `linked.ts` pairs them; lists show the Mac one (`home`) and draw the remote one (`twin`) as a section inside it. `workspace()` stays "the workspace of the selected tab", so Files, Git, the branch pill and the board follow the tab's machine by themselves. No Rust changes.

**Spec:** `docs/superpowers/specs/2026-12-29-linked-workspace-design.md` ("Sidebar and Overview", "Which machine you are on", "Tests"). Mocks: `docs/design/devbox-clickable-mock.html`, `devbox-busy-mock.html`.

## Global Constraints

- Stage 2 only: no joined board, Runs on, numbering, shared settings (3), no splits across machines (4).
- Devbox board (option A of `docs/design/linked-board-mock.html`; the owner has not picked yet): `This Mac | <remote>` `.hmx-seg` in the board header; ⌘B opens the board of the selected tab's machine.
- Workspaces that are not linked render and behave as before.
- Theme tokens only; component styles ≤ ~7 kB (shared CSS in `ui/src/styles.css`).
- Copy: heading says `offline`; open remote tab: `Can’t reach <name>. This tab carries on there and comes back when it reconnects.`

## Review Focus

- Remote connected but its workspace removed there: no section, no ghost.
- hmux restarts with the remote offline: section with "offline" and dimmed tabs, no agent calls sent to this Mac for them.
- Unlink while a remote tab is on screen: that workspace becomes its own row and stays selected.
- Remove the Mac workspace while linked: the remote workspace reappears by itself; nothing deleted there.
- Remote workspace ids never collide logic: two links to the same remote pair only their own `remoteWorkspaceId`.

## Files

- Create `ui/src/app/linked.ts` (+ spec): pure pairing and offline snapshot.
- Create `ui/src/app/linked.service.ts` (+ spec): home/twin/fold/offline as signals.
- Create `ui/src/app/server-mark.component.ts` if `server-icon.component.ts` does not fit (reuse first).
- Modify: `app.component.{ts,html,css,spec.ts}`, `overview/sidebar-model.ts`, `overview/overview-sidebar.component.ts`, `overview/overview-rail.component.ts`, `overview/overview.component.ts`, `overview/overview-view.service.ts` (fold key is the twin's id), `project-menu.component.ts`, `board/board.component.ts`, `agent-cell`/`group-view` (status line, offline notice), `styles.css`.

### Task 1: Pairing and offline snapshot (`linked.ts`)

**Produces:**
- `twinsOf(list: WorkspaceDto[]): Map<string /*home id*/, WorkspaceDto /*twin*/>` — twin = `connectionId === link.remoteId && id === link.remoteWorkspaceId` of a local ws with `link`.
- `listed(list): WorkspaceDto[]` — list without twins (order kept).
- `homeOf(list, id): string` — home id for a twin id, else `id`.
- `withOffline(fetched, saved: Record<string, WorkspaceDto>, connected: (remoteId) => boolean): { list, saved }` — for each link whose remote is not connected and twin is absent, append the saved copy with `offline: true`, agents idle, no sims; connected remote refreshes/drops the saved copy. `WorkspaceDto.offline?: boolean` (UI only).

Tests: pairs only the named remote+id; unlinked list unchanged; offline ghost appended with idle statuses; connected-and-gone leaves no ghost and forgets the copy; unlink forgets the copy.
- [ ] test → fail → implement → pass → commit

### Task 2: `LinkedService` and app selection

**Consumes:** Task 1. `LinkService` (names, state), `RemotesService.status`, `WorkspaceStore`.
**Produces (`LinkedService`, root):** `twins`, `listed`, `home` (computed: listed ws holding the selected one), `twin` (of `home`), `homeOf(id)`, `lastSide` memory so picking a home from a list returns to the side last shown; `apply(fetched)` persisting snapshots in `localStorage['hmux.linked.offline']`.

App: `applyState` uses `apply`; `pickWorkspace(homeId)` goes to last side; `switchWorkspace(exact)` unchanged; title bar/menu use `home()`; link pill gets `home()` id on either machine; simulators open on home; branch pill on the board is home's; offline twin tabs can't be closed, renamed or started on.

Tests (app.component.spec): linked workspaces give one menu row; unlinking gives two; offline keeps the twin's tabs and returns on reconnect; restart offline restores from storage.
- [ ] test → implement → pass → commit

### Task 3: Sidebar section (open and collapsed), ⌘1–9

Divider, then heading: server icon in the tabs' icon column, name, chevron, counts (needs you, running, done) or `offline`; hover/focus shows `+` in the counts' place (no simulators; none offline). Rows: one list, chats, ticket agents, ticket tabs, terminals; same `hmx-side-tab` and split cluster. Collapsed: line, server icon + name (ellipsis), sticky while its tabs scroll; folded keeps its most urgent mark. Fold = `OverviewViewService.isFolded(twin.id)`. Offline: `.off` rows dimmed (opacity .45). ⌘1–9 count home's `numbered` tabs then twin's.

Tests: order and ⌘1–9 across both; fold persisted and shared; folded heading marks needs you; offline heading, dimmed, no `+`; unlinked sidebar has no section.
- [ ] test → implement → pass → commit

### Task 4: Pane status line, offline tab, board switch

Status line of a twin tab starts with server icon + remote name. Offline twin selected: notice instead of the pane (cell and group). Board header seg shows when linked; picking switches side keeping the board open; unreachable remote disabled.

Tests: seg present only when linked, switches workspace; offline notice text; status line machine.
- [ ] test → implement → pass → commit

### Task 5: Overview

`Group.twin?: { ws, name, offline, rows, counts }`; `buildSidebar` takes listed workspaces plus `twins`; needs cards include twin's; ⌘N and ⌥⌘N count as above. Heading counts cover both, `↓n` = tickets to bring in (`LinkService.state(home).tickets.length`). Twin heading indented; its rows under a 1px guide line; shares fold. Rail: section box inside the workspace's tray. Unfolding on `go()` unfolds both levels.

Tests (sidebar-model, overview-sidebar, rail): listed once, counts summed, question in Needs you while folded, offline, ↓5.
- [ ] test → implement → pass → commit

### Task 6: Workspace menu and palette

Menu gets `listed`; a row's status/counts include the twin; current = home; reorder of the remote machine keeps twin ids in the call. Palette: one workspace entry; twin agents say `<home> · <remote>`.

Tests: one row, its status from the twin's agents; palette entries.
- [ ] test → implement → pass → commit

### Task 7: Files and Git name the remote; QA notes; rebase; full run

Files and Git headers show the remote's name when the tab's workspace is a twin. Write not-run real-app checks in `docs/qa/linked-workspace-stage2.md`. Rebase on master; `hmux full-run -- scripts/ticket-checks.sh`.
