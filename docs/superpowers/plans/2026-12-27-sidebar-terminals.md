# Sidebar Terminals Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** In the sidebar, terminals sit in their own group under the agents, every one visible when collapsed, with a name label on hover.

**Architecture:** `stripItems` gains an option that puts terminal items last, so ⌘ numbers, ranges and drawing share one order. The sidebar draws the existing tab template in two groups. One new overlay component shows the hover label outside the scrolling list.

**Tech Stack:** Angular (`ui/`). No backend change.

**Spec:** `docs/superpowers/specs/2026-12-27-sidebar-terminals-design.md`. Mocks: [R3 collapsed](https://claude.ai/artifact/4LjpDh9TmyfVsZ5AMRhcaD#artboard-RailHover), [S1 open](https://claude.ai/artifact/4LjpDh9TmyfVsZ5AMRhcaD#artboard-SideOpen) (terminals move up, right under the agents).

## Global Constraints

- Title-bar tabs look and behave exactly as before. Gate every change on `sideTabs()`; `sideRail()` alone can be true while tabs are in the title bar.
- A terminal is a tab with `kind === 'shell'` (command tabs included). Never use `effectiveKind`: Claude running in a terminal must not move it.
- A split with any agent goes with the agents; an all-terminal split goes with the terminals.
- Rail stays 52px, open sidebar 240px. The line is 1px `var(--divider)`, 28px wide on the rail.
- Theme tokens only. Accent for focus rings and drop targets only. New shared CSS goes in `ui/src/styles.css`.
- Work in `.worktrees/sidebar-terminals`. Never launch or quit the owner's hmux.

## Review Focus

1. **Claude started inside a terminal.** The tab stays put and ⌘ numbers do not shift. `claude_in_a_terminal_stays_with_the_terminals` (Task 1).
2. **New-agent menu inside the scrolling list.** It must not be cut off. `sidebar_menu_is_fixed` (Task 2), and the look in Task 4.
3. **Hovered tab removed, or the list scrolled.** The label goes away instead of floating over nothing. `label_goes_with_its_tab`, `label_hides_on_scroll` (Task 3).
4. **Resting on a lead's burners.** Their list opens without the label on top of it. `burners_hide_the_label` (Task 3).
5. **No agents, only terminals.** The agents' + still shows, above the terminals. `only_terminals` (Task 2).

---

### Task 1: Terminals last in the sidebar's order

**Files:**
- Modify and test: `ui/src/app/strip.ts`, `strip.spec.ts`
- Modify and test: `ui/src/app/app.component.ts` (`stripItems`, ~1679), `app.component.spec.ts`

**Interfaces:**
- Produces: `stripItems(tops: AgentDto[], groups: GroupDto[], terminalsLast = false): StripItem[]`
- Produces: `isTerminalItem(item: StripItem): boolean`, true when every member's `kind` is `'shell'`

- [ ] **Step 1: Write failing tests.** In `strip.spec.ts`, with `t = (id) => agent(id, { kind: 'shell' })`:

```ts
it('terminals_go_last_and_are_numbered_as_shown', () => {
  const items = stripItems([t('t1'), agent('a'), t('t2'), agent('b')], [], true);
  expect(items.map((i) => [i.key, i.members[0].i])).toEqual([['a', 0], ['b', 1], ['t1', 2], ['t2', 3]]);
});
it('without_the_option_the_order_is_unchanged', () => {
  expect(stripItems([t('t1'), agent('a')], []).map((i) => i.key)).toEqual(['t1', 'a']);
});
it('a_mixed_split_goes_with_the_agents_and_an_all_terminal_one_with_the_terminals', () => {
  const tops = [t('t1'), t('t2'), t('t3'), agent('a')];
  const items = stripItems(tops, [pair('tt', 't1', 't2'), pair('mix', 't3', 'a')], true);
  expect(items.map((i) => [i.key, isTerminalItem(i)])).toEqual([['mix', false], ['tt', true]]);
  expect(items.flatMap((i) => i.members.map((m) => m.i))).toEqual([0, 1, 2, 3]);
});
it('claude_in_a_terminal_stays_with_the_terminals', () => {
  const claude = agent('t1', { kind: 'shell', claudeActive: true });
  expect(stripItems([claude, agent('a')], [], true).map((i) => i.key)).toEqual(['a', 't1']);
});
```

In `app.component.spec.ts`, `sidebar_numbers_agents_first`: workspace `[shell t1, claude a]`. ⌘1 selects `t1` with title-bar tabs; after `toggleSideTabs()`, ⌘1 selects `a` and ⌘2 selects `t1`.

- [ ] **Step 2:** `cd ui && npx ng test --watch=false` → the new tests fail.
- [ ] **Step 3:** Implement. Partition the items (stable within each group), then number the members. `AppComponent.stripItems` passes `this.sideTabs()`.
- [ ] **Step 4:** Same command → all pass.
- [ ] **Step 5:** Commit `feat(ui): sidebar orders terminals after agents`.

### Task 2: Two groups in the sidebar

**Files:**
- Modify and test: `ui/src/app/app.component.html` (`nav.agent-side` ~190, `stripTpl` ~387), `app.component.ts`, `app.component.spec.ts`
- Modify and test: `ui/src/app/new-agent-menu.component.ts` and its spec (create the spec if there is none)
- Modify: `ui/src/styles.css` (`nav.agent-side` block, ~1071)

**Interfaces:**
- Consumes: `isTerminalItem`, `stripItems` from Task 1
- Produces: `NewAgentMenuComponent.floating = input(false)`: the panel is `position: fixed`, placed from the + button's rect, 8px to its right, kept 8px inside the window
- Produces: in the sidebar's `.tabs`, in order: `.side-head` (open only), agent items, ticket tabs, `hmx-new-agent-menu`, then `.side-terms` (`role="group"`, `aria-label="Terminals"`) holding `.side-line`, its `.side-head` (open only), the terminal items and `button.new-term` (`aria-label="New terminal"`, `title="New terminal (⇧⌘T)"`)

- [ ] **Step 1: Write failing tests** in `app.component.spec.ts`:
  - `sidebar_groups`: with `[shell t1, claude a]`, `.side-terms [data-tab]` is only `t1`; `a` comes before `hmx-new-agent-menu`, which comes before `.side-terms`; the nav's `aria-label` is `Agents and terminals`.
  - `new_terminal_button`: clicking `.new-term` calls `createAgent(wsId, undefined, 'shell')`.
  - `no_terminals`: `.side-terms` is absent; the agents' + is there.
  - `only_terminals`: `hmx-new-agent-menu` is still there, before `.side-terms`.
  - `headings`: open shows `Agents` and `Terminals`; rail shows neither.
  - `title_bar_is_unchanged`: no `.side-terms`, `.side-head` or `.new-term`; `[shell t1, claude a]` keeps its order.
  - In the menu's spec, `sidebar_menu_is_fixed`: with `floating` true the open panel's computed or inline `position` is `fixed`.
- [ ] **Step 2:** `npx ng test --watch=false` → the new tests fail.
- [ ] **Step 3:** Implement. Pull the item loop into its own template and draw it once per group; the title bar draws it once with everything. When open, each + sits at the right of its heading; on the rail it follows its group. The whole of `.tabs` scrolls; `.side-collapse` stays outside it, at the bottom. Headings: 28px high, 12px (scaled by `--text-scale`), `var(--text-3)`, 12px in from the left. `.new-term` looks like the menu's `.new` button.
- [ ] **Step 4:** Same command → all pass.
- [ ] **Step 5:** Commit `feat(ui): terminals have their own group in the sidebar`.

### Task 3: Name label on the rail

**Files:**
- Create and test: `ui/src/app/rail-label.component.ts`, `rail-label.component.spec.ts`
- Modify and test: `ui/src/app/app.component.html`, `app.component.ts`, `app.component.spec.ts`
- Modify: `ui/src/styles.css` (`nav.agent-side.rail` rules)

**Interfaces:**
- Produces: `interface RailLabel { tab: HTMLElement; name: string; state: string; stopped: boolean; hint: string }`
- Produces: `RailLabelComponent`, selector `hmx-rail-label`, `label = input.required<RailLabel>()`, host `class="hmx-pop" role="tooltip"`, `position: fixed`, 8px right of the tab, centred on it, kept 8px inside the window, `pointer-events: none`
- Produces: `AppComponent.railLabel = signal<RailLabel | null>(null)`, drawn next to `hmx-burner-list`, outside the strip

Content: name in `var(--text)`; state in `.mono` `var(--text-3)`, or `var(--st-stopped)` when stopped; then the hint in `var(--text-3)`. State is `statusText(a)`. Hint is `⌘N` for the first nine, then `created by X` when set, joined with ` · `. Ticket tabs: name `T-42 <title>`, no state or hint.

- [ ] **Step 1: Write failing tests:**
  - `rail_label_shows_name_state_and_number`: rail, `pointerenter` on a stopped shell named `cargo test` in second place → text contains `cargo test`, `Stopped`, `⌘2`; the state has the stopped class. It shows with no timer.
  - `label_on_keyboard_focus`: `focusin` on the tab's `.tab-btn` shows it; `focusout` hides it.
  - `label_goes_with_its_tab`: the agent is removed while hovered → no label.
  - `label_hides_on_scroll`: a `scroll` event on `.tabs` → no label.
  - `burners_hide_the_label`: `pointerenter` on `hmx-burner-row` → no label, also once the burner list is open.
  - `no_label_while_renaming_or_dragging`.
  - `system_tooltip_only_off_the_rail`: `.tab` has no `title` on the rail; it has today's text in the open sidebar and in the title bar, also with `sideRail()` true there.
- [ ] **Step 2:** `npx ng test --watch=false` → the new tests fail.
- [ ] **Step 3:** Implement. For keyboard focus, the rail's `.tab-btn` must be focusable: replace its `display: none` with `position: absolute; inset: 0; opacity: 0`, below `.close` and the burners, and show the accent focus ring on the `.tab`. Keep the comments in the specs that say the rail hides `.tab-btn` true.
- [ ] **Step 4:** Same command → all pass.
- [ ] **Step 5:** Commit `feat(ui): collapsed sidebar names a tab on hover`.

### Task 4: Look at it, and docs

**Files:**
- Modify: `ui/src/app/mock-api.ts` (and the scenario list in `api.provider.ts`), `docs/design/DESIGN.md`

- [ ] **Step 1:** Add mock scenario `terminals`: the mock's three agents and five terminals (dev server, cargo test stopped, zsh, tauri dev, daemon logs), opened interleaved.
- [ ] **Step 2:** Serve the UI with `?mock=1` and that scenario, and compare with both mocks: rail and open, dark and light, 0, 1, 5 and 20 terminals. Open the + menu with the list scrolled, hover the first and last icon, tab through with the keyboard, rename on the rail, drag a terminal onto an agent, and check title-bar tabs. Fix what differs.
- [ ] **Step 3:** In `DESIGN.md`, add **Sidebar groups** (order, line, headings, both + buttons, what counts as a terminal) and **Rail label**, linking the R3 mock.
- [ ] **Step 4:** Run everything once: `cd ui && npm test -- --watch=false && npm run build` → all pass, no new style-budget warning.
- [ ] **Step 5:** Commit `docs: sidebar groups and rail label`, and send the owner screenshots of the rail and the open sidebar.
