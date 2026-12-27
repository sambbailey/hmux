# Terminals apart from agents in the sidebar: design

*2026-12-27 · status: approved by the owner 2026-12-27*

Mock: [R3 on the canvas](https://claude.ai/artifact/4LjpDh9TmyfVsZ5AMRhcaD#artboard-RailHover) (collapsed). Open sidebar: [S1 open](https://claude.ai/artifact/4LjpDh9TmyfVsZ5AMRhcaD#artboard-SideOpen), with the changes listed below.

## Intent

Agents and terminals share one list today, mixed in the order they were opened. The owner wants terminals kept apart from agents, with every terminal visible when the sidebar is collapsed.

## Goals

1. In the sidebar, agents come first and terminals follow, with a line between them.
2. Collapsed, every terminal has its own icon. No count, no menu to open first.
3. Hovering an icon shows its name and state at once.

## Non-goals

- Tabs in the title bar. They stay mixed, as today.
- A terminal dock, a second sidebar, or a chat and terminal shown together (splits already do that).
- Short names or letters on the collapsed icons (R1, R2, R4).
- Showing a dev server's port. The mock's `:4200` was only an example; hmux does not know it.

## Collapsed (52px, as now)

From top to bottom:

1. Agents, then any open ticket tabs
2. **+** New agent: today's menu, unchanged (it still offers Terminal)
3. A 28px line in `divider`
4. Terminals, one icon each
5. **+** New terminal: opens a plain terminal straight away, like ⇧⌘T
6. The expand button, always at the bottom

- Clicking a terminal shows it in the main area, as today. The selected one gets the `selected` fill.
- A stopped terminal keeps today's red dot.
- With no terminals open, the line, the terminals and their + are all hidden.
- If the icons do not fit, 1 to 5 scroll as one list. The expand button stays put.

**Hover label.** A small `.hmx-pop` beside the icon: name, then state in `.mono` (`stopped` in `st-stopped`). It appears without the system tooltip's delay, also on keyboard focus. It must sit above the main area and not be cut off by the scrolling list. Agents get the same label, so the two groups behave alike; it replaces the system tooltip on the collapsed sidebar and keeps what that shows (⌘ number, who created it).

## Open (240px)

The same order, with an **Agents** and a **Terminals** heading, each with its + at the right. Unlike the S1 mock, terminals sit right under the agents, not at the bottom, so collapsing does not move them to the other end.

## Rules

- **What counts as a terminal:** a tab opened as one, including command tabs from ⌘K. If you run Claude inside it, it shows the Claude icon as today but stays in the terminals group, so it never jumps.
- **Splits:** a split stays together. If it holds any agent it goes with the agents; if it is all terminals it goes with the terminals.
- **⌘1 to ⌘9** follow the order on screen, so in the sidebar they count agents first. Shift-click ranges and "close others / below" follow the same order.
- Switching to title-bar tabs brings back the old order. Nothing about the order is saved.

## Approaches

Looks considered, all with every terminal showing:

| | Trade-off |
|---|---|
| R1 icon and short name | readable without hovering, but taller rows and shortened names |
| R2 two-letter tiles | compact, but the letters must be learned |
| **R3 icons under the agents, name on hover** | **picked by the owner**: closest to today; terminals look alike until hovered |
| R4 wider, names under everything | clearest, but takes 36px more |
| R5 terminals on the right edge | strongest separation, but a second bar where the Git pane opens |

Ways to build R3:

- **Sort the existing list into two groups (my pick).** The order comes from one function (`stripItems` in `ui/src/app/strip.ts`) that ⌘ numbers and ranges already use, so they stay in step. The sidebar draws the same tab template twice.
- **A separate terminals component.** Cleaner split, but it would copy selection, rename, drag, menu and close.
- **CSS ordering only.** Smallest, but ⌘ numbers and keyboard order would no longer match the screen.

No backend change.

## Checks

- Unit tests: group order, mixed and all-terminal splits, Claude running in a terminal, ⌘ numbers in both tab positions, no terminals.
- Look at the built sidebar next to the mock: collapsed and open, dark and light, with 0, 1, 5 and 20 terminals.
- Update the sidebar notes in `docs/design/DESIGN.md`.
