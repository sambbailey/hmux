# hmux — Home Workspace — Design

*Date: 2026-12-01 · Status: approved by owner · Size: small change · Parent: `2026-11-28-agmen-workspaces-design.md` (the rail it describes has since become the title-bar project dropdown)*

## Intent

The owner wants a default place to just use Claude Code, rooted at `~/`, that isn't a project. Today `~` can only be added through ＋ like any project. It then gets initials, a colour, and can be renamed or removed, and the app opens on a first-run card when no workspace exists.

**Success:** hmux always has a **Home** workspace at `~`, pinned at the top of the project dropdown, and it's where you land on a fresh install.

## Goals, non-goals, anti-goals

**Goals**
- Home always exists. It is created at startup if missing. The first-run card is no longer shown in practice.
- Pinned first in the title-bar project dropdown (`hmx-project-menu`) with a house icon (no initials or hashed colour) and a separator below it. The command palette's Projects group shows the same house icon.
- Home can't be renamed, removed or reordered: hidden in the UI and refused by the backend. Its right-click / "…" menu shows Reveal in Finder only.
- In every other way it behaves like a normal workspace: agents and tabs, status badges, banners, remembered last agent.
- An existing `~` workspace **becomes** Home, keeping its agents (owner's decision).

**Non-goals**
- Choosing a different folder as Home.
- Home-specific settings or a different agent default.

**Anti-goals**
- Never disturb running agents in an existing `~` workspace when it becomes Home.
- Never duplicate `~` (two Home tiles).

## Approaches

| Option | Trade-off | Decision |
|---|---|---|
| **A. Detect Home by path.** Home is the workspace whose canonical path is the home dir. Backend ensures it exists and stays first; DTO carries `isHome`. | Smallest change; existing `~` becomes Home for free with no migration. Home is fixed to `~`. | **Chosen by owner** |
| B. Stored `home: true` flag on the workspace | Extra field plus migration; only useful if Home could move off `~` | Rejected |
| C. Separate Home slot outside `Store.workspaces` | Reworks every loop over workspaces (badges, ⌥⌘N, focus) | Rejected |

## Design

- **Backend (`hmux-core` store + `app_state`):**
  - `ensure_home(home_dir)` runs at startup after `Store::load`. It finds the workspace whose canonical path equals the canonical home dir. If none exists, it adds one named "Home". It then moves that workspace to index 0 and saves only if something changed.
  - An existing `~` workspace keeps its id and agents. Its name is set to "Home".
  - `is_home(ws)` compares canonical paths.
  - `remove_workspace` and `rename_workspace` error on Home. `reorder_workspaces` always keeps Home first, whatever order it is given.
  - `create_workspace` already dedupes by canonical path, so picking `~` with ＋ returns Home.
- **DTO:** `WorkspaceDto.isHome: bool`.
- **UI:**
  - The project dropdown renders the Home row first with a house tile and a separator after it.
  - The palette's Projects group shows Home with a house icon.
  - The workspace menu for Home shows Reveal in Finder only.
  - The sidebar header shows "Home" and `~`.
  - ⌥⌘1 = Home, so projects are ⌥⌘2–9. This is how project order already works, and needs no special casing.
- **Selection:** unchanged. The persisted `selected_workspace_id` is restored, and falls back to the first workspace (now Home).
- **Flavours:** dev and QA builds get Home too. Each has its own data dir, so there's no cross-talk.

## My calls (owner to check)

- Home is named "Home", not the folder name.
- The first-run card code stays as a fallback, used only if creating Home fails (e.g. home dir unreadable). It is not deleted.
- Tests inject the home dir into `ensure_home` instead of reading `dirs::home_dir()`. The e2e script sets `HMUX_DATA_DIR`, and any test that expects the first-run card or "no workspaces" is updated to expect Home.

## Left to the builder

- The house icon (inline SVG, matching the existing tile style) and the separator styling.
- Where exactly `ensure_home` is called in `lib.rs` startup.
- Mock mode: add Home as the first of its workspaces.
