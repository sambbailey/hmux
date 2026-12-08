# Show a remote project in the title bar

Small change. Mock: `.superpowers/brainstorm/56090-1796762401/content/remote-trigger-a.html` (approved).

## Why

Every remote has its own Home, so a remote "Home" and the local "Home" look identical in the title bar. The machine only shows once the project menu is open. You should see at a glance that you are on another machine, which one, and whether its link is up.

## Goals

- The project switcher trigger shows when the current project is remote, the machine's name, and its connection state.
- Local projects look exactly as they do today.

Non-goals: changing the open menu, the remotes panel, or tabs. Anti-goal: colour on a resting state (tinting the bar, accent anywhere).

## Approaches

- **A. Dot and machine name in the trigger (picked).** `● Home · devbox ⌄`. Shows remote, which machine, and link state without opening the menu. Costs a wider trigger, so both names truncate.
- B. An `.hmx-tag` beside BETA. Uppercase 9px mangles host names, two tags clutter the bar, and tags mean build flavour today. No link state.
- C. Tint the title bar for remotes. Loudest, breaks neutral-first (colour on a resting state), and does not say which machine.

## Design

- In `ProjectMenuComponent`, when the current workspace's `connectionId` matches one of `remotes()`, the trigger shows, in order: `.hmx-conn-dot` with `data-state` from that remote, the project name, then the machine name, then the chevron.
- Machine name: weight 400, `var(--text-3)`, prefixed with a `·` separator. Truncates with an ellipsis.
- Trigger max width goes from 220px to 260px when a machine is shown. At the narrow breakpoint (`@container chrome (max-width: 800px)`) the machine name gives way first; the dot stays.
- The dot reuses the existing `.hmx-conn-dot` states: connected green, reconnecting amber, offline red.
- `aria-label` and `title` name the machine and state, e.g. "Switch project, current Home on devbox (reconnecting)".
- Local trigger: unchanged. A remote dropping while you are on a local project shows nothing on the trigger; that stays in the open menu (my call: the trigger describes the current project only).

## Left to the builder

Exact flex-shrink split between project and machine names; spec tests for local, each remote state, and the label.
