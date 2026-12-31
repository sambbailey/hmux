# One workspace on two machines

Status: approved by the owner 2026-12-29. Stage 1 is planned first.
Mocks: `docs/design/devbox-clickable-mock.html` (click through it), `devbox-busy-mock.html` (every sidebar state), `devbox-work-mock.html` (option A, the cards, ticket field and settings).

"devbox" stands for any remote. "master" stands for the workspace's base branch.

## Why

The owner usually has the same project on the Mac and on a server. Today those are two workspaces, and switching between them is annoying. The owner wants to hand tickets to the server, close the Mac, and come back to finished work. Today that work is reviewed and merged into the server's master, where the owner can't get at it from the Mac.

## What the owner decided

- The devbox keeps reviewing and merging into its own master. The Mac then collects the work.
- Finished work shows as a pill in the title bar (option A), with a list and **Bring in**.
- Pushing to GitHub is a choice per workspace, off unless turned on.
- One workspace row, with devbox as its own section in the sidebar. The section folds like a workspace in Overview.
- In Overview, devbox folds inside its workspace. Collapsed, it is a thin line, the server icon and its name inside the workspace's box (option B).
- Splits and simulators must still read well in a busy workspace.

Everything below that isn't in this list is a proposal.

## Goals

1. Link a Mac workspace to the same project on a remote, and see them as one.
2. Choose per ticket where it runs.
3. Get the devbox's merged work into the Mac's master in one click, without GitHub.
4. Nothing reaches GitHub unless the owner pushes or has turned pushing on for that workspace.

## Not in this work

- More than one remote per workspace.
- Syncing uncommitted files.
- Moving a ticket that has already started.
- A ticket that starts after one on the other machine.
- A Mac agent putting tickets on the devbox by itself (see Later).
- A devbox agent using a Mac simulator.
- Changes to the iPhone app.
- Split support in Overview, which is being built separately.

It has failed if work is lost on either machine, if something is pushed that the owner didn't allow, or if the owner types into a terminal believing it is on the other machine.

## Approaches

| | Approach | Trade-off |
|---|---|---|
| **1 (picked)** | Devbox merges, Mac collects | Tickets build on each other while the Mac is closed. Work arrives as a batch, and a clash with the Mac's own commits shows up then. |
| 2 | Devbox reviews, Mac merges each ticket | Most control. A ticket that needs another waits until the Mac is back. |
| 3 | A side branch on GitHub | Works with the devbox off. The devbox needs GitHub access, and the push can start CI. |

## How it works today

- Each machine runs its own hmux with its own store, board database, board settings and reviewer. The UI merges their state (`ui/src/app/transport-routing.ts`) and sends each call to the machine that owns the workspace or agent.
- Approve merges a ticket's branch into the local base branch (`tickets/merge.rs`). The merge commit isn't recorded on the ticket.
- Remotes are reached over the owner's own SSH setup (`crates/hmux-remotes`).
- Board settings already have overrides per workspace (Settings › Board › Settings for).
- Ticket numbers count up per workspace on each machine, so both machines have a T-41.

## Design

### Linking

- Settings › Board › (workspace) › **Machines** has **Also runs on**: pick a connected remote, then one of its workspaces or a folder. The Mac workspace's ⋯ menu has **Link to a remote…**, which opens it.
- Linking checks that both are git repos, both are trusted, their base branches share history, and the Mac can reach the folder with git over SSH. Each failure says what to do.
- The link is stored on the Mac: the local workspace, the remote and the remote workspace. Both stores stay as they are.
- **Unlink** gives back two workspaces. It deletes nothing, and says so if work is still waiting to be brought in.
- An older hmux on the remote can't be linked: "Update hmux on devbox to link it."

### Moving commits

Only commits move, always started by the Mac, directly between the two folders over SSH. The devbox never contacts the Mac or GitHub.

- **Collecting:** the Mac fetches the devbox's master into a private ref (`refs/hmux/<remote>/…`), when the remote connects, when a devbox ticket merges, and before Bring in. Fetching changes no branch and no files.
- **Sending:** the Mac pushes its master to a private ref on the devbox. The devbox then merges that into its own master with the merge code tickets use, one merge at a time. This happens when a ticket is put on devbox, just before a devbox ticket starts, and after Bring in. A waiting devbox ticket starts by itself, so the devbox asks the connected Mac first and waits up to 10 seconds. If the Mac isn't connected or doesn't answer, the devbox carries on from what it has.
- If sending clashes with devbox work that hasn't been brought in, the devbox's master stays as it is, the ticket starts from it, and the pill shows the clash.
- **Commits already sent count as pushed.** If the owner amended or undid one on the Mac, the devbox would still have the old version and Bring in would return it. So the Git view refuses to undo or amend a sent commit, as it does for pushed ones. If master was rewritten in a terminal instead, Bring in notices that a sent commit is gone, and asks before merging.
- Bring in and sending fast-forward or make a merge commit. They never squash, whatever the merge style, because a squash would make the same work look new next time.

### Bring in

The pill sits left of the branch pill: a down arrow and "5 from devbox". It is there only while there is something to bring in or something to say. Its card has these states:

| State | Card |
|---|---|
| Ready | "devbox finished 5 tickets", the list with IDs and diff sizes, See changes, Bring in. Commits that belong to no ticket are counted under the list. |
| Working | "Bringing in…" or "Running checks…" |
| Done | "5 tickets are in your master. Nothing was pushed.", Undo, Push… |
| Being fixed | After a clash or failed checks: "T-49 is bringing devbox's work in", where that ticket is, "Your master has not changed", Try again, Open T-49 |
| Clash, with no ticket open | The files, "Your master has not changed", See changes, Let Claude fix it |
| Checks failed, with no ticket open | The end of the output, "Your master has not changed", Let Claude fix it |
| Push failed | Git's message, Try again. Never forced. |
| Offline | When it was last seen and what was running, Try again |

- If the Mac's master hasn't moved, it fast-forwards. The code was already checked on the devbox.
- If both moved, the merge is made in a temporary worktree under `.worktrees/` and the workspace's check command runs there. Master moves only if it passes.
- Uncommitted changes on the Mac are kept. If they overlap, nothing is merged and the files are named, as when approving a ticket.
- **Undo** puts master back while it is still exactly the merged result and hasn't been pushed. Otherwise the button is gone.
- **A clash or failed checks** get a ticket by themselves, one at a time per workspace. It starts by the board's own rules. While it is open, "bring in by itself" waits for it. **Let Claude fix it** is left for when no ticket could be made or it was deleted.
- That ticket is on the Mac, and its branch holds the merge. It goes through checks and review like any ticket, and always lands as a merge commit.
- **See changes** opens the Git view on the difference between the two masters.
- A ticket's merge commit is now recorded, so the list can tell which tickets are not on the Mac yet.

### Tickets and the board

- A ticket lives on the machine it runs on. The linked board shows both machines' tickets in the same four columns, with the machine's name on each card. The running count is the sum.
- **Runs on** (This Mac / devbox) is on the ticket until it starts. Changing it moves the ticket: created there first, then removed here, with its text, plan and screenshots. It gets a new number.
- The ticket page says devbox uses the last commit, and how many uncommitted files stay behind.
- "Start after" lists only tickets on the same machine. Sub-tasks run where their epic runs.
- Done devbox tickets say "Merged on devbox" until they are brought in, then "Merged".
- **Numbers:** when linking, the devbox's counter jumps to the next round thousand above both, so new devbox tickets are T-1001 and up. Older tickets keep their numbers.
- **Offline:** devbox tickets already loaded stay on the board, dimmed and read-only. Runs on can't be set to devbox.

### Settings

The Machines group: Also runs on, **New tickets run on** (This Mac), **Bring in finished work by itself** (off), **Push master after bringing work in** (off).

- Bringing in by itself happens when the Mac is connected and nothing clashes or fails. Otherwise the card waits.
- Push sends everything on the Mac's master, the owner's own unpushed commits included. The setting's note says so.
- One settings page covers both machines. The Mac's values are copied to the devbox when linking (the link dialog says this) and on each change, or at the next connection. The worktree folder is not copied, because paths differ. Limits such as "Run at once" apply to each machine.

### Sidebar and Overview

As in the mocks. The rules behind them:

- Workspace sidebar: Agents and Terminals are the Mac's. Then a `divider` line and devbox: server icon in the tabs' icon column, name, chevron, then counts for needs you, running and done. Pointing at it shows + in the counts' place, which opens the new-tab menu for devbox, without simulators.
- Its tabs are one list, agents before terminals. ⌘1–9 count the Mac's tabs first, then devbox's.
- Overview: the workspace is listed once. Its counts cover both machines, and ↓5 means five tickets to bring in. devbox's tabs are indented under its heading on a 1px guide line.
- Folding is shared between the two views and remembered. A question is still in Needs you when devbox is folded.
- Collapsed: a line, the server icon and the name (cut with "…"), staying in view while devbox's tabs scroll. Folded, it keeps its most urgent mark.
- Offline: the heading says "offline", the tabs dim, + goes, and an open devbox tab says it can't be reached.
- Collapsed splits get 4px of room inside, in the app too. Inside a workspace's box they are a fill without an outline. Splits in Overview are being added separately (owner, 2026-12-29): this work uses what is there and doesn't build it.
- **A split across machines** sits with the Mac's tabs, its devbox tab marked with a small server icon. It is stored on the Mac. Store clean-up (`prune_groups`) must not drop its devbox member, also while devbox is offline.

### Which machine you are on

- A pane's status line starts with the server icon and "devbox" for a devbox tab.
- Files, the Git view and the branch pill follow the selected tab's machine, and name it when it is devbox. On the board they are the Mac's.
- The "from devbox" pill is always about bringing work to the Mac, whichever tab is open.

## Stage 3 as built

- **Run at once** is one value per machine, set in two fields on the Mac's settings page.
- A workspace **linked before** stage 3 copies no settings until "Use this Mac's settings", which first lists what would change.
- The **base branch** and worktree folder are never copied.
- A ticket that loses a **Start after** tie in a move waits as a draft; the move asks first.
- **Holds:** a moving ticket is held on the side it leaves until the other side has it, so it never starts twice. "Keep it here" releases it while the other machine is away. Unlinking releases the Mac's side at once; the Mac remembers the pair and finishes the remote's side at the next connection. An unlink during a running move from the Mac leaves the ticket on the Mac; the remote's copy is dropped.

## Stages

Each ships by itself.

1. **Link and Bring in.** Linking, moving commits, the pill and its cards, Undo, push and its settings. The two workspaces still show separately. This already ends the "I can't get my work" problem.
2. **One workspace.** One row, the sidebar section, Overview, Files and Git per machine, offline.
3. **One board.** Both boards together, Runs on, numbering, shared settings.
4. **Splits across machines.**

## Tests

- **Moving commits**, with two real repos: neither, one or both sides moved; a clash each way; Bring in twice; a devbox ticket merging during Bring in; the connection dropping part way; uncommitted changes that do and don't overlap; Undo before and after another commit and after a push; a sent commit amended in a terminal.
- **Pushing:** with the setting off, no path runs `git push` to origin. With it on, a refused push leaves master alone and shows the message.
- **Tickets:** moving one keeps its text, and a failure part way never loses it; the list of unbrought tickets after Bring in, Undo, and a manual merge.
- **Sidebar:** order and ⌘1–9, folding shared and remembered, a question while folded, offline and back, a split across machines surviving a restart with devbox offline.
- **In the running app**, against a real remote: Mac closed while two devbox tickets run, one after the other, then opened and brought in. Wide and narrow windows, collapsed, dark and light.

## Later

- Mac agents choosing where the tickets they create run, so a planning chat can split five plans between the machines. Until then, tickets go to "New tickets run on" and the owner switches them one by one.
- More than one remote per workspace.

## Left to the builder

- Where the link and the git work live in the Mac's code, and the new calls' names.
- How a finished devbox ticket tells the Mac to fetch.
- How long private refs and temporary worktrees are kept.

## Calls I made (owner to check)

- devbox tickets start at a round thousand, such as T-1001, so numbers don't clash.
- Files and Git follow the tab you are on.
- Commits sent to devbox can no longer be undone or amended in the Git view.
- Checks run on the Mac before Bring in only when both sides have new commits.
- Linking overwrites the devbox's board settings for that workspace with the Mac's.
- "Push master after bringing work in" covers Bring in only. Tickets that merge on the Mac still wait for you to push.
- Bring in comes first, before the joined sidebar.
