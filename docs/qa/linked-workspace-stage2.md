# Linked workspaces, stage 2: checks in the running app

## Checked in the browser mock (2026-12-30)

`npx ng serve`, then `?mock=1&link=ready` (or `link=offline`) in headless Chromium, at 1280×800 and 760×700, against `devbox-busy-mock.html`. The mock's devbox has two chats, a terminal and a split.

- Sidebar: open, collapsed, folded, collapsed and folded, offline (open and collapsed).
- Overview: remote section open and folded, scrolled into view; collapsed list (wide); offline; Needs you card says "tallycsv · devbox".
- Board of the remote with the This Mac / devbox switch; Git side pane opened and closed beside it without leaving it.
- Light theme was forced with `data-theme`, so terminals stay dark there.
- Seen, not from this change: in a narrow window the chat footer draws over the Git pane's last line (an unlinked workspace does the same).

## Not checked

**Nothing below has been run in the real app or against a real remote** (the ticket forbids opening the app). Automated tests cover the behaviour with fake remotes.

Set-up: a remote connected in Settings › Remotes, a Mac workspace linked to it (Settings › Board › Machines › Also runs on), with two or three tabs on each (an agent, a terminal, a split of two, an open ticket tab). Mocks: `docs/design/devbox-clickable-mock.html`, `devbox-busy-mock.html`.

Repeat 1–5 in a wide window and one under 760px, sidebar open and collapsed (⌘\\), dark and light.

1. **One row.** The title-bar menu lists the workspace once; its status words cover both machines. Overview lists it once.
2. **Sidebar section.** Under the Mac's tabs: divider, server mark, remote's name, chevron, counts. Pointing at it shows + in the counts' place; the menu has no simulator. Splits keep their box. Collapsed: line, mark and name (cut with "…"), staying at the top while the remote's tabs scroll; folded, its most urgent mark.
3. **Folding** in the sidebar shows in Overview and the other way; quit and reopen: still folded.
4. **Overview.** ↓n on the heading equals the pill's tickets. Remote tabs are indented along a 1px line. With the section folded, make a remote agent ask: the card is in Needs you, with the remote's name. Collapsed rail: the section box is inside the workspace's.
5. **Machine of the tab.** On a remote tab: status line, Files, Git view, Git side pane and branch pill name the remote and show its files and branch. The "from devbox" pill is unchanged.
6. **⌘1–9** count the Mac's tabs, then the remote's, also with the section folded.
7. **Board.** ⌘B on a remote tab opens the remote's board; the This Mac / devbox switch flips it. Open a remote ticket from Overview and from a toast.
8. **Offline.** Stop the remote's server. Heading says "offline", tabs dim, + goes, an open remote tab says it can't be reached. Quit and reopen hmux while it is down: the section is still there. Start the server: everything returns and terminals attach.
9. **Unlink** (on the Mac tab, then again while a remote tab is on screen): two workspaces again, nothing deleted.
10. **Bring in** from the pill still works from a Mac tab and from a remote tab.
11. An unlinked local and an unlinked remote workspace look as before.
