# Overview: remote as the foot of its workspace's box

**Goal:** On Overview, expanded and collapsed, one box is one workspace and its lighter foot is the linked remote.
**Spec:** `docs/superpowers/specs/2026-12-30-overview-remote-box-design.md` · **Mock:** `docs/design/overview-remote-states-mock.html`
**Constraints:** theme tokens only; shared CSS in `ui/src/styles.css`; the sidebar inside a workspace does not change.

- [x] **1. Model** (`overview/sidebar-model.ts`, spec beside it). `Counts` becomes `MachineCounts` (adds `needs`, the number of cards), summed over both machines; `TwinGroup.needs` goes. `clusters(rows, lines = true)` puts a line wherever the section changes; the remote passes `false`. Tests: counts with needs on each side, offline remote adds none, lines above tickets and terminals, none with `false`.
- [x] **2. Machine head** (`machine-head.component.ts`). Export `urgentMark(c)` and `countWords(c)`; input `of` (workspace name) adds "linked to …" to the collapsed label. Test: label with and without `of`.
- [x] **3. Both sidebars.** `.ws-box` and `.ws-foot` in `styles.css`, used by `overview-sidebar` and `overview-rail`; `--tab-ground` on `hmx-side-tab` so dots are cut out of the right fill. Amber count and dot on the workspace. No indent or guide line. Tests: an unfolded workspace has a box and a folded one none; the remote's tabs are in the foot; no lines among them; a folded tile is amber when one needs you.
- [x] **4. Look and finish.** Real UI in dark and light, wide and narrow, against the mock; `DESIGN.md`; full `npm test` once.

**Review focus:** only the remote has tabs · search opens a folded remote · the + menu is not clipped by the box · a split group inside the foot · light themes.
