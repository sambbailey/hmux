# Minimal Subagents Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Show plain subagents as names in the lead chat's bottom line, with a look at their work on hover and a count on the sidebar icon, instead of as tabs you can talk to.

**Architecture:** UI only. A root service, `SubagentNames`, holds each lead's subagents as the backend lists them; `AppComponent.refreshSubs` feeds it. The chat pane reads it directly (no new inputs through `group-view` / `agent-cell`) and hosts three small components: names, peek and cards. Routing in `AppComponent` sends every selection of a plain subagent to its lead.

**Tech Stack:** Angular 22 (signals, OnPush), vitest through `ng test`.

**Spec:** `docs/superpowers/specs/2026-12-26-minimal-subagents-design.md`. Mock: https://claude.ai/artifact/6Lj9w2aMB4BphVLz8inFvo, row G and sidebar count 3.

## Global Constraints

- Work in `.worktrees/minimal-subagents` on branch `feat/minimal-subagents`, from current `master`.
- Read `docs/design/DESIGN.md` first. Theme tokens only, no raw hex; `--accent` only for focus rings; reuse `.hmx-pop`, `.mono`.
- `chat-pane.component.ts` is at its ~7 kB style budget: add no styles there. New components carry their own; shared rules go in `ui/src/styles.css`.
- Font sizes scale: `calc(Npx * var(--text-scale, 1))`. Animations stop under `prefers-reduced-motion: reduce`.
- "Plain subagent" = `AcpSubagentDto` with `teammate === false`. Teammates and `reviewOf` tabs behave exactly as today.
- Showing a subagent never calls `acpResume`, `acpPrompt`, `setFocusedAgent` with its id, or anything else that starts or keeps its process.
- Terminal tabs: only the icon count changes. Their chips and panel stay.
- No Rust changes.
- One spec file: `cd ui && npx ng test --watch=false --include src/app/<file>.spec.ts`. Never run `e2e-*` or app-launching scripts.

## Review Focus

- A subagent asks for permission while the lead's chat is already on screen: the card shows, with no duplicate toast and no notification left unread (Task 5).
- Lead asks for permission while a subagent is pinned: the lead's card must not be covered (Task 4).
- A finished subagent whose name was cleared starts again through `message_agent`: its name comes back (Task 1).
- A subagent crashed or was logged out: no green check (Task 1, Task 2).
- The pinned subagent is removed or its name cleared: the view returns to the lead's chat, not a blank pane (Task 4).

---

### Task 1: The list of names

**Files:**
- Create: `ui/src/app/subagent-names.service.ts`, `ui/src/app/subagent-names.service.spec.ts`
- Modify: `ui/src/app/app.component.ts` (`refreshSubs`: call `update` right after `acpSubs.update`)

**Interfaces:**
- Consumes: `AcpSubagentDto` (`api.service.ts`)
- Produces:

```ts
export type SubState = 'working' | 'needs_you' | 'done' | 'failed';
export interface SubName { id: string; name: string; state: SubState; tab: AcpTabState }

@Injectable({ providedIn: 'root' })
export class SubagentNames {
  update(leadId: string, subs: AcpSubagentDto[]): void;
  names(leadId: string): SubName[];      // reads a signal; listing order
  working(leadId: string): number;       // state === 'working' only
  clearFinished(leadId: string): void;   // the owner sent the lead a message
  hideWhenDone(leadId: string, id: string): void; // the owner stopped it
}
```

Rules:
- Teammates are left out.
- `needsYou` → `needs_you`; `running` → `working`; `tab.type` of `crashed`, `not_logged_in` or `claude_not_installed` → `failed`; otherwise `done`.
- Hidden ids affect only `done` and `failed`. An id is hidden when it is already finished the first time it is seen (relaunch), by `clearFinished`, or by `hideWhenDone`. Changing from finished to working or needs-you un-hides it.

- [ ] **Step 1: Write the failing tests.** Helper `sub(id, over)` returns a running DTO.

```ts
it('lists plain subagents in order, without teammates', () => {
  s.update('c1', [sub('a'), sub('m', { teammate: true }), sub('b')]);
  expect(s.names('c1').map((n) => n.id)).toEqual(['a', 'b']);
  expect(s.names('other')).toEqual([]);
});
it('counts only the working ones', () => {
  s.update('c1', [sub('a'), sub('b'), sub('c')]);
  s.update('c1', [sub('a'), finished('b'), asking('c')]);
  expect(s.names('c1').map((n) => n.state)).toEqual(['working', 'done', 'needs_you']);
  expect(s.working('c1')).toBe(1);
});
it('a crashed one is failed, not done', ...)            // state 'failed'
it('one already finished when first seen is not listed', ...)
it('clearFinished drops finished names and keeps working ones', ...)
it('a cleared one that works again is listed, and stays when it finishes again', ...)
it('hideWhenDone keeps the name until it stops, then drops it', ...)
```

- [ ] **Step 2: Run** `--include src/app/subagent-names.service.spec.ts`. Expected: FAIL, module not found.
- [ ] **Step 3: Implement the service** and the `refreshSubs` call.
- [ ] **Step 4: Run again.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(ui): track the names of a lead's subagents`

---

### Task 2: Names in the bottom line

**Files:**
- Create: `ui/src/app/subagent-names.component.ts`, `ui/src/app/subagent-names.component.spec.ts`
- Modify: `ui/src/app/chat-pane.component.ts` (`.foot` row; `send()`), `ui/src/app/chat-pane.component.spec.ts`

**Interfaces:**
- Consumes: `SubagentNames`, `SubName`
- Produces: `<hmx-subagent-names>`:
  - `names = input.required<SubName[]>()`, `shown = input<string | null>(null)` (the pinned id)
  - `peek = output<string | null>()` (hover or focus in; `null` on leaving), `pin = output<string>()`, `stop = output<string>()`
  - `export function fit(widths: number[], room: number, moreWidth: number, keep: boolean[]): boolean[]`: which names are drawn. Fill left to right; reserve `moreWidth` when any is left out; `keep` ones (needs you) are always drawn, pushing out others from the right.

Markup and look:
- One `button.sn` per name, in the row's mono type, between `.f-status` and `.f-hint`. `aria-label` is `<name>, working|needs you|finished|stopped`; `aria-pressed` when pinned.
- Marks: working, a 6px `--st-running` dot pulsing at 1.8s; done, a check in `--st-done`; needs you, `!` in `--st-needs-you`; failed, a still dot in `--st-stopped`.
- Text `--text-3`; hovered, focused or pinned `--text`. No outline or box for pinned.
- Names cap at 200px with ellipsis and `title`. `+N` opens an upward `.hmx-pop` listing the rest; its rows peek and pin the same way. Measure with a `ResizeObserver`.
- Right-click opens a `.hmx-pop` with one item, `Stop`, only for `working` and `needs_you`. Esc or a click elsewhere closes it, and that Esc does not reach the pane (it would stop the lead).
- Hover peeks after 120ms so crossing the line does not flicker. Focus peeks at once. Leaving clears at once.

- [ ] **Step 1: Write the failing tests**

```ts
it('fit: all when there is room', () => expect(fit([50, 50], 100, 20, [false, false])).toEqual([true, true]));
it('fit: leaves room for +N', () => expect(fit([50, 50, 50], 120, 20, [false, false, false])).toEqual([true, true, false]));
it('fit: one that needs you is always drawn', () => expect(fit([50, 50, 50], 120, 20, [false, false, true])).toEqual([true, false, true]));
it('draws a mark and an accessible name for each state', ...)
it('hover peeks after 120ms, leaving clears', ...)        // fake timers; peek 's1' then null
it('focus peeks, click pins', ...)
it('right-click offers Stop only while it works', ...)    // emits stop 's1'; a done name opens nothing
it('Esc in the menu closes it and goes no further', ...)
```

In `chat-pane.component.spec.ts` (add `acpSubagents` data through `TestBed.inject(SubagentNames).update`):

```ts
it('shows subagent names after the status text', ...)
it('keeps the names while a subagent works and the lead is idle', ...)
it('with no subagents the bottom line is unchanged', ...)  // no hmx-subagent-names element
it('sending the lead a message drops finished names', ...)
it('Stop on a name cancels that subagent only', ...)       // acpCancel called once, with 's1'
```

- [ ] **Step 2: Run both spec files.** Expected: FAIL.
- [ ] **Step 3: Implement.** In the pane: `subNames = computed(() => (agent().parentId ? [] : names.names(agent().id)))`; `send()` calls `clearFinished` for both the queued and the direct path; `stop` calls `hideWhenDone`, then `acpCancel(id)`.
- [ ] **Step 4: Run again.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(ui): subagent names in the chat's bottom line`

---

### Task 3: A subagent's cards in the lead's chat

Before tabs go away, so no question is ever out of reach.

**Files:**
- Create: `ui/src/app/subagent-cards.component.ts`, `ui/src/app/subagent-cards.component.spec.ts`
- Modify: `ui/src/app/chat-pane.component.ts` (first thing inside `.composer`), `ui/src/styles.css` (extend the `hmx-chat-pane .permission`/`.p-*` selectors if the new host needs it)

**Interfaces:**
- Consumes: `SubName.tab` of type `permission` or `question`; `hmx-question-card` (`[card]`, `(answer)`, `(skip)`)
- Produces: `<hmx-subagent-cards [names]="subNames()" />`; it calls the API itself.

Copy: permission head is `<name> wants to <title>` with name and title bold. A question card gets the line `<name> asks` above it. The composer is a sibling of the chat area, so these cards stay visible while a subagent's work is shown. If they exceed half the pane they scroll within themselves.

- [ ] **Step 1: Write the failing tests**

```ts
it('shows a permission card headed with the subagent name', ...)  // text contains 'tests' and the title
it('answers the subagent, not the lead', ...)   // acpPermission('s1', 'r1', 'allow-once')
it('answers and skips a question', ...)         // acpAnswerQuestion('s1','q1','accept',content) / ('s1','q1','decline')
it('two at once are two cards, in list order', ...)
it('draws nothing when none asks', ...)
```

- [ ] **Step 2: Run.** Expected: FAIL.
- [ ] **Step 3: Implement.** Track cards by `request_id` so typed text survives a refresh.
- [ ] **Step 4: Run both spec files.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(ui): answer a subagent's cards in its lead's chat`

---

### Task 4: Seeing the work

**Files:**
- Create: `ui/src/app/subagent-peek.component.ts`, `ui/src/app/subagent-peek.component.spec.ts`
- Modify: `ui/src/app/chat-pane.component.ts`, `ui/src/app/chat-pane.component.spec.ts`

**Interfaces:**
- Consumes: `acpBlocks(id, from)`, `onAcpBlocks`, `buildView` (`transcript-view.ts`), `hmx-transcript-blocks`
- Produces: `<hmx-subagent-peek [agentId]="id" [name]="name" [running]="bool" />`

Behaviour:
- The peek is an opaque layer (`--pane-bg`) over the `.body` scroller. The scroller stays in the DOM, so its scroll position survives. Wrap both in one `position: relative` flex box, styled inline because of the style budget.
- It loads blocks from 0, refetches from `e.from` on `onAcpBlocks`, unsubscribes on destroy, drops a reply for an earlier id, and follows the bottom unless scrolled up.
- Head line: the subagent's name, centred, `--text-3`. No blocks: `Nothing to show yet.`
- In the pane: `pinned` and `hovered` signals; `peeked = computed(...)` = hovered, else pinned; null if the id is not in `subNames()` or if the lead's own `permission()` is open.
- Clicking the pinned name again, or the status text, unpins. While pinned, `.f-status` is a button; its text is `footStatus() || 'Back to chat'`. Not pinned, it stays the plain span.
- Sending a message unpins, so the owner sees their message land.

- [ ] **Step 1: Write the failing tests**

```ts
// peek
it('renders the subagent blocks and follows new ones', ...)
it('never resumes, prompts or focuses it', ...)   // acpResume, acpPrompt, setFocusedAgent not called
it('ignores a late reply for the one shown before', ...)
// pane
it('hover shows it, leaving returns; the lead scroller is the same element', ...)
it('click pins it; the status text returns', ...)
it('an idle lead shows "Back to chat" while pinned', ...)
it('the message box still sends to the lead and keeps its draft', ...)  // acpPrompt('a1', ...)
it("the lead's own permission card closes the peek", ...)
it('returns when the shown subagent is gone', ...)
```

- [ ] **Step 2: Run.** Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run both spec files.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(ui): see a subagent's work from the lead's chat`

---

### Task 5: No more tabs; every route lands on the lead

**Files:**
- Modify: `ui/src/app/app.component.ts` (`pickAgent`, `focusAgent`, `openSubTabs`, `subChips`, `hasSubTabs`, `refreshSubs`, the `onAgentToast` handler), `ui/src/app/acp-subagents.ts`, `ui/src/app/app.component.spec.ts`

**Interfaces:**
- Produces in `acp-subagents.ts`:

```ts
/** Where selecting `id` lands: a plain subagent, or one not listed yet, goes to its lead. */
export function landing(id: string, agents: AgentDto[], subs: AcpSubagentDto[]): string;
```

Rules:
- `openSubTabs`, `subChips` and `hasSubTabs` consider teammates and reviewers only. Remove the plain-subagent opening, tidying and `ownerTouched` branches from `refreshSubs`; keep the teammate ones.
- `pickAgent` and `focusAgent` go through `landing`.
- A remembered selection can be a plain subagent once, after upgrading: when a listing shows the selected agent is one, select its lead.
- An alert for a plain subagent is stored and shown under its lead's id. If that lead's chat is on screen (the condition the tab's `selected` class uses) and the alert is not an away one (`toast !== false`), pass `toast: false` and mark the lead read.

- [ ] **Step 1: Change the tests.** In `describe('Claude tab subagents')`, delete the cases about plain subagent tabs, chips, closing, removing and tidying; keep reviewers and teammates. Add:

```ts
it('a plain subagent has no tab and no chip', ...)        // names(f) toEqual ['Claude', 'agent 2']
it('a teammate still has its tab', ...)
it('a banner about a subagent opens its lead', ...)       // focusAgent('s1') → selected 'c1'
it('a remembered subagent selection moves to its lead', ...)
it('its alert is listed under the lead, and read once the lead is viewed', ...)
it('no toast and nothing unread when the lead is already on screen', ...)
it('a toast still shows when the board covers the lead', ...)
```

Plus unit tests for `landing`: plain → lead, teammate → itself, unlisted → lead, lead gone → itself, reviewer → itself.

- [ ] **Step 2: Run** the app and `acp-subagents` spec files. Expected: the new cases FAIL.
- [ ] **Step 3: Implement**, removing code that is now unused.
- [ ] **Step 4: Run again.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(ui)!: plain subagents are no longer tabs`

---

### Task 6: The count on the icon

**Files:**
- Modify: `ui/src/app/agent-icon.component.ts` and its spec, `ui/src/app/app.component.html` (icon input, screen-reader text, drop the `◯ N` badge), `ui/src/app/app.component.ts`, `ui/src/styles.css` (rail)

**Interfaces:**
- Consumes: `SubagentNames.working(id)` for `kind === 'acp'`, `chipState(a).running` otherwise
- Produces: `AgentIconComponent.count = input(0)`; `AppComponent.workingCount(a: AgentDto): number`

Rules:
- Digits at the icon's top right: mono, 11px, `--text`, on `--icon-cut`. Drawn only when `count > 0` and `status !== 'needs_you'`; the existing amber `!` pill takes over then.
- On change the new digit rolls in from below, 200ms `var(--ease)`; none with Reduce Motion.
- In the rail it hides on tab hover, like `.pill`, because the × sits in that corner.
- The tab's `.sr` text adds `, 1 agent working` / `, N agents working`.
- The background-task badge (`bg-badge`) is a different thing and stays.

- [ ] **Step 1: Write the failing tests**

```ts
it('shows the count, and nothing for 0', ...)
it('gives way to the ! when the tab needs you', ...)
// app
it('a Claude tab counts its working subagents, a terminal tab its running ones', ...)
it('says it to a screen reader', ...)                     // 'Running, 2 agents working'
```

- [ ] **Step 2: Run.** Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run again.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(ui): count of working subagents on the tab icon`

---

### Task 7: Look at it, then the full suite

**Files:**
- Modify: `ui/src/app/mock-api.ts` (a Claude tab with two working, one finished and one asking subagent, each with blocks), `docs/design/DESIGN.md` (names line and icon count)

- [ ] **Step 1: Add the mock data.** `acpSubagents`, `acpBlocks` and `acpState` answer for those ids.
- [ ] **Step 2: Compare with the mock** in the `ui-mock` preview: row G at rest, hovered and pinned; count 3; sidebar open and collapsed; tabs in the title bar; dark and light; a split at its narrowest (`+N`); a card while pinned; Reduce Motion. Fix differences, and save screenshots for the owner.
- [ ] **Step 3: Run everything once:** `cd ui && npm test -- --watch=false && npm run build`. Expected: all pass, no style budget error.
- [ ] **Step 4: Commit** `docs(design): subagent names and icon count`
- [ ] **Step 5: Ask the owner** before a real-Claude check (QA build only; it spends quota). It would cover: spawn two, hover, stop one, a permission from a subagent, relaunch.
