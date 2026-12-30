# Overview: a linked remote is the foot of its workspace's box

Approved by the owner on 2026-12-30. Mock: `docs/design/overview-remote-states-mock.html` (12 states, expanded and collapsed).

## Why

Inside a workspace a linked remote has a tray of its own. On Overview the tray is spent on the workspace, so the remote is a loose server icon in the middle of a list, and a line among its tabs looks like the bigger break. The owner wants to see at a glance that the remote belongs to its workspace, without clutter.

## Approaches

Mocks: `overview-remote-rail-mock.html`, `overview-remote-box-mock.html`.

- A, no box around a workspace, only the remote in a tray: closest to the workspace, but workspaces are parted by space alone.
- **B, the remote inside the workspace's box: picked**, as B1, the lighter foot of the same box. B2 repeated the workspace's tile (a second coloured tile); B3 joined two boxes (reads as two workspaces).
- C, one workspace open at a time: shortest, but not every agent is in view.

## Design

- One box is one workspace: `wash` at 3.5%, `hairline` inset, radius 10. An unfolded workspace has it in both the expanded and the collapsed sidebar; a folded one has none.
- The linked remote is the box's foot, edge to edge: a `divider` line on top and a lighter fill, sharing the box's bottom corners. The server mark leads it.
- Expanded, the remote's tabs line up with the workspace's own: the extra indent and the guide line go.
- Clicking the server heading folds the remote; clicking the workspace folds both.
- Folded, the remote keeps its counts (expanded) or its most urgent dot (collapsed).
- A workspace's counts and its folded dot include "needs you", first and in amber, for both machines. The cards on top stay.
- The selected tab on the foot is a step lighter than the foot, as elsewhere.
- Offline: the remote's tabs dim, no dots or counts; "offline" when expanded.
- Collapsed, pointing at the server mark shows the machine's name, then "linked to <workspace>" and its counts.
- Lines as inside a workspace: tickets and terminals each have one above them on the Mac; the remote's tabs have none.
- With nothing open on the Mac: the workspace's heading, then the foot. Without a linked remote: no foot.

## Not changing

The sidebar inside a workspace, the needs-you cards, the order of tabs, shortcuts, dragging.

## Left to the builder

The exact strength of the foot's fill and of its selected tab, checked in dark and light themes. Theme tokens only.
