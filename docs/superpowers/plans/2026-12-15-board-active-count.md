# Board Active Count Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans.

**Goal:** Show the current project's active ticket count on the title-bar board icon.
**Spec:** `docs/superpowers/specs/2026-12-15-board-active-count-design.md`

## Global Constraints
Tokens only (theme lint). Accent never at rest. Don't grow `app.component.css` (it's already over budget), so the badge CSS goes in `styles.css`.

## Review Focus
- Switching project quickly must not show the previous project's count (sequence guard; test).
- A change event for another project must not refetch (test).
- The home workspace shows no badge (test).

### Task 1: count + service
`ui/src/app/board/board-count.service.ts` (+spec): `activeTicketCount(tickets: TicketDto[]): number`; `BoardCountService { readonly count: Signal<number>; watch(ws: string | null): void }`.
- [ ] Spec: the count excludes done, proposed and parentId tickets and includes blocked. `watch` fetches, a change event for the same project refetches and for another project doesn't, a stale fetch is ignored, and null gives 0. RED, implement, GREEN.

### Task 2: badge in the app
`app.component.ts/.html` (an effect calls `watch` with the workspace id when `boardAvailable()`, else null), `styles.css` `.hmx-count-badge`, app spec.
- [ ] Spec: the badge shows the count from the mock board, the title includes "active tickets", 0 means no badge, and home means no badge. RED, implement, GREEN. Full `npm test` + build. Render it and look. Commit.
