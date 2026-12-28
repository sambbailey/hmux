# hmux design system

The source of truth is `ui/src/styles.css`; the browsable version, with every token and its usage note, is the hmux design system artifact: https://claude.ai/artifact/JKYJ8eGZ93UkQgCgdnzniG. Change a token in `styles.css` first, then update this doc and the artifact.

hmux is a quiet, dark desktop app for running coding agents side by side. The interface is a frame around terminals and chats: it should recede, so what the agents are doing reads first. This system is taken straight from the app's stylesheet (`ui/src/styles.css`) and is the default look for anything new in hmux, in code and in design mocks.

## Principles

- **Neutral first.** Greys do almost all the work. Colour is spent on state (status dots, needs-you amber, danger red) and on the Claude mark, never on decoration.
- **Accent is for focus and drop targets only.** `accent` marks a keyboard focus ring or where a dragged tab will land. It never marks a resting state: no accent outlines, fills or labels on things at rest.
- **Show state by contrast, not by lines.** A selected tab is a slightly lighter fill (`selected`); a focused split pane is the one left bright while the others sit under a `shade` veil. Avoid outlines that sit on top of edges and dividers.
- **One ground.** The window, terminals and chats share `pane-bg` so no seams show. Raised things (menus, popovers, the grouped-tab pill) step up to `surface` / `pop-bg` with a `border` hairline.
- **Small, calm type.** Geist Sans at 13px for body, 12px for controls, 11–11.5px for meta. Geist Mono for timers, paths, commands and counts. No heavy weights beyond 600.
- **Motion is short and optional.** 120–160 ms with the `ease` curve (`cubic-bezier(0.2, 0, 0, 1)`); every animation is off under `prefers-reduced-motion`.

## Colour

Fifteen themes: **Dark** (default), **Light**, **Nord**, **Tokyo Night**, **Catppuccin Mocha**, **Gruvbox**, **Rosé Pine**, **Kanagawa Wave**, **Kanagawa Dragon**, **Everforest**, **GitHub Dark Dimmed**, **Gruvbox Material**, **Cutie Pro**, **Catppuccin Latte** and **Solarized Light**, plus **System**, which follows macOS between a chosen dark and light theme. Components never name a theme: they use tokens, and a theme swaps the token values (`[data-theme]` blocks in `styles.css`; Dark is `:root` and `[data-theme='dark']`). Every token is written `var(--<name>)` in code. A new theme needs: a token block that passes `scripts/check-themes.mjs`, an xterm palette in `terminal-themes.ts`, and an entry in both theme tables (`theme.ts`, `hmux-core` `settings.rs`).

- Grounds: `pane-bg` (window, terminal, chat) → `sidebar-bg` / `nav-bg` → `surface` / `pop-bg` (raised).
- Lines, quietest first: `hairline` → `border` → `divider` → `field-border`.
- Text: `text` (primary), `text-2` (secondary, inactive tabs), `text-3` (muted meta, still AA on `pane-bg`).
- Interaction: `hover`, `selected`, `hover-strong`, `row-active`, `button-hover`.
- Status: `st-running`, `st-needs-you`, `st-done`, `st-idle`, `st-stopped`. Needs-you is the only status that may tint a whole row or banner (`needs-you-bg`).
- Translucent washes are mixed in code, not stored: `color-mix(in srgb, var(--shade|--wash) N%, transparent)`. Same for halos: `color-mix(in srgb, var(--accent) 18%, transparent)`.

## Type

| style | size | use |
| --- | --- | --- |
| title | 20 / 600 | dialog and page titles (rare) |
| heading | 15 / 600 | panel headings |
| body | 13 / 400, 1.45 | chat, settings copy |
| menu | 12.5 | popover and menu items |
| control | 12 | pills, buttons, tab meta |
| meta | 11.5 | hints, reset times, muted lines |
| caption | 11 | the smallest readable text |
| tag | 9 / 600 caps, 0.08em | `.hmx-tag` only |
| mono | 12 | timers, paths, commands, counts |
| terminal | 13 (setting) | JetBrains Mono at line height 1.0 with 2px around it, as in Ghostty; terminals only |

Every size in code is written `calc(<n>px * var(--text-scale, 1))` so the Appearance font-size setting scales text without moving layout.

## Space and shape

Spacing steps 4 / 8 / 12 / 16 / 24. Radii: 3 tags, 6 chips and menu items, 8 tabs and pills, 10 popovers and the grouped-tab pill, 14 dialogs, full for dots.

## Patterns

- **Tab** — 30px tall, `radius-tab`, `text-2`; hover `hover`, selected `selected` + `text`. Agent icon, name, mono timer, status dot.
- **Command tab** — a Terminal tab opened from ⌘K Commands, named after the command. Its icon is a filled bolt, no window (`COMMAND_ICON`). The command runs once and no prompt follows. Dot: running pulses (`st-running`), done `st-done`, failed or stopped `st-stopped`. A 14px stroke ⟳ sits left of the ×: `text-3`, `hover-strong` fill on hover, no accent. While the command runs it shows on hover and restarts it; once it has ended it stays in view (Run again), in the same place. Under the output of an ended command, a 38px line on a `hairline`: dot, "Done", "Failed" or "Stopped" with the time taken ("exit 1 · 3s") in mono `text-3`, and Run again at the right. ⌘K on an ended command runs it again in its tab. Mock: `docs/design/command-tab-mock.html` (option D).
- **Add command form** — the `.hmx-cmd` capture (as New ticket): title row, Name / Command (mono) / Folder / Env (mono, KEY=value per line) fields, Cancel / Add footer. Field errors sit under the field in `danger`. Mock: `docs/design/add-command-mock.html`.
- **Grouped tabs (split)** — members fused in one pill: `surface` fill, `border` inset hairline, `radius-pop`, a 1px `border` line between members, led by a 16×12 glyph that draws the split's shape with the focused pane filled `text`. The selected member uses `hover-strong`. No accent, no label. In the sidebar, open or collapsed, the members stack in the same box without the glyph or the lines, each row as tall as a tab outside it.
- **Team tray** — a lead and its teammates in a rounded tray: `wash` at 3.5%, `hairline` inset.
- **Subagent names** — a Claude tab's plain subagents have no tabs. They are names at the start of its bottom line, after the status text: mono, `text-3`, a 6px dot (`st-running`, pulsing), a ✓ (`st-done`) or a bold `!` (`st-needs-you`) before each; names that don't fit go behind "+N". Resting on one (120 ms) lays its work over the chat, `text` marks the name; a click keeps it, Esc or the status text goes back. What one asks is the usual amber card, led by its name, above the message box. Teammates and reviewers keep their tabs.
- **Sidebar groups** — agents (then ticket tabs) first, a 1px `divider` line, then every terminal; the whole list scrolls, the collapse button stays at the bottom. A terminal is a tab opened as one (command tabs too), even while Claude runs in it; a split with any agent goes with the agents. ⌘1–9 follow this order. Open (240px): **Agents** and **Terminals** headings (12px, `text-3`, 28px high), each with its + at the right. Collapsed (52px): no headings, each + follows its group. The agents' + is the new-tab menu, the terminals' + opens a plain terminal. No terminals: no line, heading or second +. Title-bar tabs stay mixed. Mock: [R3 on the canvas](https://claude.ai/artifact/4LjpDh9TmyfVsZ5AMRhcaD#artboard-RailHover).
- **Rail label** — on the collapsed sidebar, `hmx-rail-label` (an `.hmx-pop`, 28px high) beside the hovered or keyboard-focused tab, with no delay and in place of the system tooltip: name, state in mono (`st-stopped` when stopped), then ⌘ number and who created it in `text-3`. It gives way to renaming, dragging, a press and the burner list.
- **Burners** — in the sidebar, one 5px `.hmx-heat` dot per working subagent, in the order they started; they leave when it finishes. Most leads have one or two, so up to three get a dot each; four or more become one dot, in their most urgent state (needs you, quiet, active, slow, limited), and a mono number. Open, they sit before the timer on the tab's own line; collapsed, centred under the icon (the tab is 44px high instead of 36). A click on them selects the tab, like the rest of it. Resting on them (120 ms), focus or Enter opens an `.hmx-pop` 400px wide beside the tab: Needs you, Gone quiet, Active, Slow, Waiting for limit (a still, hollow `text-3` dot), each row with its name, last action (mono) and time since it was heard from; a click opens its work. A terminal lead whose subagents have all finished shows "✓ 2" there instead. Mocks: `docs/design/rail-subagents-mock.html` (option A) for the dots, `docs/design/agent-heat-mock.html` (option B) for the list.
- **Agent count** — in the title bar, where burners have no room, how many subagents work for a tab; resting on it opens the burners' list: 11px mono in `text` at the top right of its icon, on the background's own colour. It rolls when it changes (200 ms); nothing for 0; the amber `!` takes its place.
- **Focused split pane** — unfocused panes get a `shade` veil at 45% (70% of that on hover); the focused pane has none. No outline.
- **Ticket card** — on the board, columns are trays (`sidebar-bg`, `hairline`, radius 10, count at the right) holding raised cards (`surface`, `border`, radius 8; hover border `field-border`). Title 13 / 600 first; then the Claude mark, who has it (Claude, Reviewer, Lead) and the mono ID at the right; then one status line with the timer, diff or time taken at the right. A ticket that needs you turns amber in place (`needs-you-bg`, `needs-you-line`) with its question in `text-2`. ✓ in `st-done` for Reviewer passed and Merged. Only an epic has a 2px bar (`text-2` on `border`), because its merged count is real. Being planned: dashed, no fill. Mock: `docs/design/ticket-card-mock.html` (option B).
- **Agent toast** — bottom right, up to three, newest at the bottom: status dot, title 600, message in `text-2`, ×. Only the newest shows `⌘J` (mono 11, `text-3`) before the ×, the key that opens it. Mock: `docs/design/toast-jump-hint-mock.html` (option A).
- **Pill (`.hmx-pill`)** — 30px, `border` hairline, `radius-tab`, `text-3`; hover border `field-border`. Used by the usage meter, model picker, background-task menu.
- **Popover (`.hmx-pop`)** — `pop-bg`, `border`, `radius-pop`, `shadow-pop`, 140 ms drop-in. Always the class, never a one-off.
- **Tag (`.hmx-tag`)** — tinted hairline pill in tight caps: DEV, QA, BETA.
- **Segmented (`.hmx-seg`)** — a `border` hairline pill of 24px buttons, `text-3`; the picked one (`aria-checked`/`aria-pressed`) gets `selected` + hairline + `text`. Used by Settings › Sound (Pop · Knock · macOS) and Settings › General › Keep this Mac awake (Off · While working · Always; mock: `docs/design/keep-awake-setting-mock.html`, option A).
- **Checkbox (`.hmx-check`)** — 14px box, `field-border` hairline at rest (`focus-border` on hover); on, it fills `text-2` (`text` on hover) with a ✓ or, part-way, a dash in `pane-bg`. A hidden native input under it keeps keyboard, label clicks and the accent focus ring. Markup in `styles.css`.
- **Theme picker** — Settings → Appearance: a two-column list of radio rows under the Theme label. Each row is a `.hmx-theme-swatch` (the theme's terminal background with red / green / yellow / blue bars, bound from `TERMINAL_THEMES`) and the name; System first (its dark/light pair split diagonally), then Dark and Light groups with a caption each. Selected: `selected` fill + ✓; hover `hover`; keyboard focus the accent halo. Hover or arrow keys preview the whole app; click / Enter saves; leaving or Esc reverts. When System is chosen, a line under the list picks its dark and light theme. Mock: `docs/design/theme-swatch-list-mock.html`.
- **Voice (dictation)** — hold ⌥Space or click the mic `.hmx-pill` at the right of a Claude tab's footer. Recording fills the pill (`hover-strong`, `field-border`) with a `.hmx-rec-dot` (`danger`, the only colour), a five-bar `.hmx-wave` level meter and a mono `m:ss` timer; words stream into the box. Terminal tabs show the live text in a bottom bar (`pop-bg`, `border`, radius 10, `shadow-pop`) and type it on release. Local Claude Code tabs have their own `/voice`, so no mic. The ⌘K New ticket box has the same pill at the right of its footer and the same ⌥Space hold. Mock: `docs/design/voice-input-mock.html` (option B).
- **Workspace menu** — title-bar switcher (`.hmx-pop`-style panel). A 42px "Search workspaces…" box on top is focused on open and filters by name, path or machine (name matches first, no headings, "No workspaces match “x”" in `text-3`); Esc clears it, then closes. The box and the "Add workspace…" rows stay pinned while the list scrolls. Mock: `docs/design/project-menu-search-mock.html` (option A). Workspaces with tabs that need you, just finished or are running sit first under **Active**, in ⌘K's order (needs you → done → running, newest change first), with status in words on the right: "2 need you" in `st-needs-you`, a `st-done` dot + "Done · 2m ago", a pulsing `st-running` dot + "Running". When tabs still run behind a needs-you or done status, a second line says so: a pulsing `st-running` dot + "3 running" (mock: `docs/design/project-menu-mixed-status-mock.html`, option A2). The rest follow under Workspaces (or per-machine headings). ⌥⌘N stays fixed per workspace. The current workspace says "current" in `text-3` after its name. Mock: `docs/design/project-menu-active-mock.html` (option A). **Favorites** come above Active and never move: saved order, status in words on the row, no star at rest. The row under the pointer shows a 13px stroke star (`text-3`; filled when it is a favorite) that adds or removes it, and the ⋯ menu has Add to / Remove from Favorites. ⌥⌘N does not change. Mock: `docs/design/workspace-favorites-mock.html` (option B). **Reorder** (`text-2`, right of the Workspaces heading) swaps the panel for one list in saved order, Active ones included, with six-dot grips: drag a row (lifted on `hover-strong` + `shadow-pop`, `accent` drop line) or ⌥↑ / ⌥↓; Done, Enter or Esc goes back. Home stays first and a workspace moves only within its machine; the row's ⋯ menu has Move Up / Move Down too. Mock: `docs/design/workspace-reorder-mock.html` (option C).
- **Pane ⋯ menu** — a 26px ⋯ at the right end of each pane's status line, after the path (the pane's top-right corner, one per split). An `.hmx-pop` 260px wide: an account card (initial avatar, email, org · plan, never wrapping) with Switch Account… / Log Out, then Model / Effort / Mode with the current value in `text-3`, then Rename… / Reload Agent (chat) or Restart (terminal) / Stop, then Remove Agent in `danger`. Rows 28px, 12.5px, 14px stroke icons in `text-3`, hover `row-active`, hairline separators. Claude chats, Claude Code tabs and Terminals share it; a Terminal has only the agent rows. Mock: `docs/design/agent-more-menu-mock.html` (option A).
- **Trust question** — adding a workspace whose folder isn't trusted opens the shared confirm dialog (`hmx-confirm-dialog`): "Trust this folder?", why in two or three sentences, the path in mono, Not now / Trust folder. After Not now a neutral `.hmx-pill` reading "Not trusted" stands where the git pill would be and reopens it; Git and Board buttons are hidden, Files stays.
- **Schedules** — a `.hmx-pill` with a clock icon in the board header, left of New ticket; `selected` while open, `st-needs-you` text when a schedule's last ticket needs you. It opens a 410px `.hmx-pop` list: per schedule the name, when it runs, the last result (its reason on hover), the next time (`Off` when off) and a switch; a row opens the form, and "Add schedule…" sits under a `hairline`. Only a last ticket that needs you is amber. Mock: `docs/design/scheduled-tickets-mock.html` (option B).
- **Status dot** — 6–7px circle in a status token; running pulses (1.8 s), off under reduced motion. A running agent shows its heat (`.hmx-heat`): active, heard from in the last 15 s (`st-running`, 0.9 s pulse); slow, silent up to 3 min (`text-3`, 2.8 s pulse); quiet, silent longer (still, hollow, `st-needs-you`), with `quiet 9m` in place of its timer. Quiet never says "stuck" and never tints a row. Waiting for the usage limit: a still 7px hollow dot (`text-3`, 1.5px), and the tab timer becomes the reset time with an 11px clock. Mock: `docs/design/usage-limit-wait.html` (option B).

## Icons

Inline stroke SVG, 1.6–1.8 stroke, round caps, `currentColor`, 10–16px. No emoji in UI. The Claude mark is ✻ in `brand-claude`. Terminal is a filled window with the prompt cut out (`TERMINAL_ICON` in `terminal-icon.ts`), in `icon-dim`. Mock: `docs/design/terminal-icon-mock.html` (option C).

## For Claude Code (and anyone writing hmux UI)

- Use tokens: `var(--text-3)`, never a raw hex. A theme lint (`npm test` pretest) checks this.
- Reuse the shared classes (`.hmx-pill`, `.hmx-pop`, `.hmx-tag`, `.mono`) before writing new CSS.
- Component styles have a ~7 kB budget; shared or cross-component CSS goes in `ui/src/styles.css`.
- Mocks and design canvases use these tokens and Geist, not system-ui.

