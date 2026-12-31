# hmux features

What hmux does today, taken from the code on master (67e5ff64, version 0.5.0) on 2026-12-30.
A feature listed here is in the code. That does not mean it has been checked in the real app: for that, see [qa/QA.md](qa/QA.md).

- [Agents](#agents)
- [Workspaces, tabs and layout](#workspaces-tabs-and-layout)
- [Chat tabs](#chat-tabs)
- [Terminals and commands](#terminals-and-commands)
- [Status and alerts](#status-and-alerts)
- [Subagents and teams](#subagents-and-teams)
- [Ticket board](#ticket-board)
- [Remote work](#remote-work)
- [iPhone app](#iphone-app)
- [Git](#git)
- [Files](#files)
- [iOS simulators](#ios-simulators)
- [Linked terminals](#linked-terminals)
- [Voice](#voice)
- [Usage, context and machine load](#usage-context-and-machine-load)
- [Staying alive](#staying-alive)
- [Privacy and safety](#privacy-and-safety)
- [Appearance](#appearance)
- [Keyboard shortcuts](#keyboard-shortcuts)
- [Tools agents get](#tools-agents-get)
- [Not built yet](#not-built-yet)

## Agents

| Agent | How it runs |
| --- | --- |
| **Claude** | Chat tab on your own Claude Code install and login |
| **Codex** | Chat tab on your own Codex install |
| **Grok Build** | Chat tab on your own Grok Build install |
| **Local** | Chat with an Ollama model on this Mac, through OpenCode, in a sandbox that reaches nothing beyond the Mac |
| **Claude Code in a terminal** | Run `claude` in a Terminal tab; hmux still tracks its status through hooks |

- One Agents page in Settings to add, install, sign in to and remove agents.
- Default model and mode per agent; default effort for Claude.
- Claude tabs can load your own Claude Code settings, plugins, skills, hooks and `CLAUDE.md`, or run without them.
- **About you:** agents suggest rules about how you like to work. You approve each one, and they apply in every project.

## Workspaces, tabs and layout

- A workspace is a folder, on this Mac or on a remote. **Home** (`~`) is always there.
- Search, reorder, rename and favourite workspaces. Tabs and history come back when you reopen the app.
- Sidebar of tabs grouped as Chats, Tickets and Terminals.
- **Split groups:** agents and terminals side by side. Drag tabs, or select several at once.
- **Overview** (`⌥⌘0`): every workspace and its agents in one view. Open, answer, split and start agents there.
- **Command palette** (`⌘K`): busy tabs first, then workspaces, saved commands, new tickets and actions.
- Tabs are named from the session's title, unless you name them yourself.

## Chat tabs

- Streaming replies, grouped tool calls, permission cards and question cards.
- `/` command menu, `@` for files and folders, and `@` another agent to hand over its chat or let Claude message it.
- Paste or drop images.
- Queue messages while an agent works; edit, remove or send one now. Queued messages survive a restart of hmux.
- Pick model, effort and mode in the footer, before or after the tab starts.
- Compact by hand, or automatically at a percentage you set. Choose the context window size.
- **New session with handoff:** Claude writes a brief, you edit it, and a fresh session starts from it.
- Background commands in their own panel, with output and stop.
- Restart waits until the tab's work is done.
- At a session or weekly usage limit, Claude tabs wait and carry on after the reset.
- Find in the chat (`⌘F`), copy buttons on code blocks.

## Terminals and commands

- Terminal tabs run in tmux. hmux keeps 10,000 lines of scrollback and handles scrolling and selection itself.
- Find in the terminal (`⌘F`).
- **Saved commands:** from `.hmux/commands.json`, `.zed/tasks.json` and `.vscode/tasks.json`. Run them from `⌘K` in named tabs, with an alert when one ends.
- **Saved servers:** hmux keeps an SSH connection to each server you save, so a terminal there opens at the prompt. Open one from the arrow beside Terminals or `⌘K`. Your remotes' machines are offered in Settings › Servers too. Nothing is installed on the server; keys, ports and jump hosts come from your SSH config.
- **`hmux` command line**, inside any hmux tab:
  - `hmux term new | ls | read | send | close` opens, reads and types into terminal tabs.
  - `hmux full-run -- <command>` queues full test runs, one at a time unless the [machine's settings](machine-settings.md) allow more. Every Claude, Codex and Grok chat in every workspace is told to use it, with a switch and the number of runs at once in Settings › General ([who is told](machine-settings.md#which-chats-are-told-to-queue)).
- An optional Claude Code skill teaches agents to use `hmux term`.

## Status and alerts

- Live status on every tab: running, needs you, done or idle.
- macOS banners, in-app toasts, a Dock badge and a choice of sounds. Clicking an alert, or `⌘J`, jumps to the agent.
- hmux tracks how long each working agent has been silent.
- Alert when plan usage turns red.
- A menu bar item, which can also stop hmux and all agents.

## Subagents and teams

- Claude can start subagents. Each has a live transcript you can open.
- **Agent teams** (off by default): teammates that stay around, message each other and share a task list. Each has its own tab and a character of its own.
- Subagents and teammates can share the folder or get their own git worktree.
- Messages between agents arrive at the next step of a busy agent.

## Ticket board

Each git workspace has a board: Backlog, In Progress, Review, Done.

**From ticket to merge**

- Each ticket gets its own agent, git worktree and branch.
- Tickets start by themselves up to a limit (2 at once to start with). A ticket can wait for other tickets and for local branches; it starts once they are all done or merged.
- A ticket's card shows the latest commit when it is newer than the agent's note.
- **Plan with Claude:** plan a ticket in a chat, with steps, a design and mocks, then approve the plan.
- Attach screenshots, and set "Done when".
- An optional setup command runs for a new worktree.
- An optional check command and an optional reviewer start together on submit, and both must pass before a merge. Failed checks stop the review and go back to the agent, up to a retry limit; a reviewer's send-back stops the checks.
- Review shows the diff, commits, checks and the agent's summary. **Approve & merge** or **Send back** with notes.
- What you approve is what lands: a commit added later is not merged until it is checked and approved again.
- Merges are local: merge commit, squash or fast-forward only.

**Questions**

- Agents rate each question from 1 to 11 and settle the easier ones. You set the level (6 to start, 10 at most).
- Level 11 always reaches you: passwords, money, or anything that interrupts you.
- A question can show its designs, so you can pick one by looking.
- Planners and plan checks see your earlier answers from the same workspace. An earlier yes to a must-ask action is never reused.

**More agents on the board**

- **Reviewer** (off by default): reads the change, passes it, sends it back or raises tickets. It can merge by itself if you allow it.
- **Merger:** settles merge conflicts that hmux can't combine. Its changes to your files can be undone for 7 days.
- **Advisor** (off by default): works on a cheaper model and moves to a stronger one when checks fail or the agent has to ask.
- **Epics:** a lead agent splits work into sub-tasks, merges them together and answers their questions.
- **Chats can message ticket agents** (off by default): tell a chat to message the agent building T-44, with no `@`.
- **Let a chat manage the board:** tell it to, and it can answer planners' questions and approve finished plans (`board_answer`, `board_approve_plan`). It is told to leave questions about money, publishing, security, secrets, data loss and interrupting you to you. With agent tickets on **Hold for me**, only you approve plans.
- **A linked machine's board, from a chat on the Mac:** the board tools take `machine: "<its name>"` and work on the tickets there: list, read, create, start, resume, answer, message, approve and so on. The app need not be open; the Mac goes over ssh, as it does for code. The other machine's own board settings decide: where agent tickets are on **Hold for me**, what needs your OK has to be done there, and messages need its **Chats can message ticket agents**. New tickets follow **New tickets run on**: they are made on the Mac when the other machine is away, and the reply says which machine has the ticket. A ticket's Activity on the other machine shows what a chat on the linked Mac did. Both machines need this version of hmux.

**Running without you**

- **Unattended:** one switch for tickets that run, get reviewed and merge with nobody there.
  - It can be on in the defaults, and takes effect in each workspace that has a check command. A workspace without one stays attended.
  - Tickets a reviewer raises are planned, checked and started, unless agent tickets are on **Hold for me** or you took the ticket out of the queue.
  - Questions within your level are decided and logged, also ones already open when you raise the level or turn Unattended on.
  - A merge that loses the race with other merges keeps trying, and the longest-waiting one lands first.
  - Must-ask questions still reach you.
- **Schedules:** create tickets every few hours, daily, on weekdays or on chosen days. Claude can list, add, change, pause, run and delete them from a chat.
- **Stops log:** each time a ticket stopped, why, for how long and who settled it.

**Settings:** defaults for every workspace, with overrides per workspace. These cover prompts, column names, branch names, merge messages, models, limits and timeouts.

Chats can read and edit the board too. A ticket made from a chat starts by itself when a slot is free, unless you set agent tickets to **Hold for me**. If a chat wants to start, move, send back, merge, reset or delete an existing ticket, it asks you first.

## Remote work

Full guide: [remote-daemon.md](remote-daemon.md).

- **`hmux-daemon`** runs hmux without a window on a Linux or macOS server. Agents, the board and schedules keep going while your Mac is off.
- Remote workspaces, tabs, terminals, files and git sit beside your local ones in the same window.
- Connection is an ssh tunnel with your own keys, plus a token. The daemon listens on `127.0.0.1` only.
- **Run Claude on:** choose whose Claude a remote's chat tabs use.
  - *The remote:* its own account. Agents keep working without your Mac.
  - *This Mac:* your Mac's account, with files and commands on the remote. Your login is never sent there. The agent stops when the Mac disconnects.
- **Linked workspaces:** the same project on your Mac and a remote, shown as one workspace. **Bring in** collects tickets merged on the remote, by a click or by itself, and **Undo** takes them out while that is safe. Nothing is pushed to GitHub unless you push or turn that on.
- Install with one command. Restarting or upgrading the daemon does not end agents.

## iPhone app

- One list of open questions from your connected machines. Answer with a tap or a line of text.
- Also lists, for every workspace, a planner's open questions and Backlog tickets whose plan waits for your approval: pick or type an answer, approve, or request changes, as on the ticket page. An entry that was answered, approved or revised meanwhile says it is no longer waiting. These alert you and keep the computer awake like any question, and show in the Mac's Overview.
- Alerts when an agent needs you, but not while you are at the Mac.
- Needs your own Apple push key and an app signed with your own Apple account.
- It only answers questions: no chats, terminals or board, by design.

## Git

A full view (`⌘G`) and a side pane (`⇧⌘G`):

- Changes, diffs, commit, commit and push, amend, undo the last commit. Claude can write the commit message.
- History graph, with the whole of any commit.
- Branches: switch, create, rename, delete (several at once), restore, and see which are merged.
- Merge a branch, see conflicts, abort.
- Stashes: view, apply, pop, drop.
- Fetch, pull and push.

## Files

- Browse, search and edit the workspace's files (`⌘E`), with syntax colours and file icons.
- Names are coloured by git state.
- If a file changes on disk while you edit it, choose to keep yours or reload.

## iOS simulators

Needs Xcode.

- A live simulator beside a chat or terminal: tap, scroll, type, rotate, press Home, take screenshots.
- Agents can open one, look, tap, swipe and type to check their own work. You can take over at any time.
- Choose which simulators each workspace uses.

## Linked terminals

- Link a plain terminal to a Claude tab from its ⋯ menu. Claude sees what is on it and can type, press keys and wait for a command to end. Works for a local shell, an SSH session and full-screen programs.
- Drag a terminal into a split with a Claude tab, or the tab onto the terminal, and it is linked by itself.
- Drive: Claude types. Guide: you type and Claude watches.
- Take over stops Claude until you hand back; typing in the terminal takes over too.
- When it asks for a password, only you can type it. Claude goes on afterwards.
- Claude can wait for a long command after its turn has ended, and carries on when it is done.
- After hmux restarts, terminals you linked are in Guide.
- Everything shown in a linked terminal can be sent to the agent's model. Settings › Agents › Claude switches the feature off.

## Voice

- Dictate into chats and terminals: hold `⌥Space` or click the mic. Words appear as you speak, and nothing is sent until you send it.
- Dictate a new ticket from `⌘K`.
- Speech is recognised on the Mac, using Apple's speech engine.

## Usage, context and machine load

- Rings for your plan's session and weekly usage; the meter follows the agent in the open tab.
- Forecast of whether the session will run out, based on your usual pace.
- Usage history per Claude account: burn per day, last week against this week, and a projection.
- Context meter per tab.
- CPU and memory in the title bar, and which tabs use them.
- An optional hmux status line for Claude Code.

## Staying alive

- Agents run apart from the app window, so they survive it quitting, crashing or updating.
- If the tmux server itself dies, hmux notices and brings the agents back.
- **Keep this Mac awake:** off, while agents or the ticket board work, or always. Closing the lid still sleeps the Mac.
- Updates install from inside the app.

## Privacy and safety

- **Workspace trust:** until you trust a folder, hmux runs no git there and loads none of its Claude settings.
- hmux uses each agent's own login and never handles your Claude tokens.
- Ticket agents ask before running commands unless you choose Bypass permissions.
- Ticket data stays in hmux's data folder, never in your repo.

## Appearance

- 15 themes, light and dark, with a live preview. They cover terminals too, and can follow macOS.
- Text size for the whole app.

## Keyboard shortcuts

| Shortcut | Action |
| --- | --- |
| `⌘K` | Command palette |
| `⌥⌘0` | Overview |
| `⌘B` / `⌘G` / `⌘E` | Board / Git / Files |
| `⇧⌘G` | Git side pane |
| `⌘\` | Show or hide the sidebar |
| `⌘T` / `⇧⌘T` | New Claude tab / Terminal |
| `⌥⌘C` / `⌥⌘G` | New Codex / Grok Build tab |
| `⌘1`–`⌘9` | Tab N |
| `⌥⌘1`–`⌥⌘9` | Workspace N |
| `⌥⌘←` / `⌥⌘→` | Previous / next teammate |
| `⌥P` / `⌥E` / `⌥M` | Model / effort / mode |
| `⌥Space` (hold) | Dictate |
| `⌘F` | Find in the chat or terminal |
| `⌘J` | Go to the newest alert |
| `⌘O` | From Overview to the agent's workspace |
| `⌘R` / `⌘W` | Restart / close the tab |
| `⌘,` | Settings |

## Tools agents get

Which tools an agent has depends on its role and your settings.

| Group | Tools |
| --- | --- |
| Subagents | `spawn_agent`, `message_agent`, `wait_agent`, `stop_agent`, `close_agent`, `list_agents` |
| Teams | `team_message`, `team_roster`, `team_tasks`, `task_add`, `task_claim`, `task_done` |
| Other agents | `ask_agent`, `reply_agent` |
| Board, from a chat | `board_list`, `board_get`, `board_changes`, `board_create`, `board_update`, `board_reorder`, `board_answer`, `board_approve_plan`, `board_message`; asking you first: `board_start`, `board_resume`, `board_move`, `board_send_back`, `board_approve`, `board_reset`, `board_delete` |
| Schedules, from a chat | `board_schedule_list`, `board_schedule_get`; asking you first: `board_schedule_create`, `board_schedule_update` (turning one off never asks), `board_schedule_run_now`, `board_schedule_delete` |
| Ticket agent | `ticket_get`, `ticket_progress`, `ticket_step_done`, `ticket_ask`, `ticket_answer`, `ticket_plan_change`, `ticket_create`, `ticket_nothing_to_do`, `ticket_submit_for_review` |
| Planner | `plan_*` |
| Reviewer | `review_pass`, `review_send_back`, `review_raise_ticket` |
| Merger | `merge_context`, `merge_resolved`, `merge_give_up` |
| Epic lead | `epic_*` |
| Simulator | `sim_open`, `sim_close`, `sim_look`, `sim_tap`, `sim_swipe`, `sim_type`, `sim_press`, `sim_steps` |
| Linked terminal | `term_open`, `term_look`, `term_type`, `term_press`, `term_wait` |
| Rules | `suggest_rule` |

## Not built yet

Planned or noted, but not in the app:

- Creating pull requests, and showing PR or CI status.
- Copying files such as `.env.local` into new worktrees, and a port per worktree.
- Cherry-pick, revert, reset, tags, per-hunk staging, blame and comparing branches.
- **Proof:** running what a ticket built and keeping evidence before it merges. Only a Linux trial exists.
- Local models as ticket workers.
- Images in Claude tabs that run on a remote.

See [ideas.md](ideas.md) and [roadmap.md](roadmap.md). The roadmap dates from 2026-12-09, so parts of it are out of date.
