# hmux

**Run a team of coding agents on your Mac. Step in only when one needs you.**

hmux is a macOS app for running many Claude Code, Codex and Grok Build agents at once. Put work on a board, and each ticket gets its own agent, git worktree and branch. hmux shows you which agents are working, which are done and which are waiting for you.

**[Download for Mac](https://github.com/sambbailey/hmux/releases/latest)** (Apple silicon, macOS 13 or later) · [Install](#install) · [All features](docs/features.md)

![Overview: three agents waiting for an answer, and a lead agent reporting on its sub-tasks](docs/screenshots/overview.png)

## hmux builds itself

I build hmux with hmux. From 3 to 31 December 2026, its agents took **154 tickets** from the board to a merge. **76 of them (49%)** needed no recorded answer, approval or send-back from me after they started.

Almost all of those tickets were for hmux itself, so your results may differ. The goal for early 2027 is 90%, and the [plan](docs/january-plan.md) is public.

## What you get

### A board that does the work

Add a ticket and an agent starts on it, in its own worktree and branch, so agents don't edit the same files. Set a check command and it must pass before a ticket can merge. Turn on the reviewer and a second agent reads each change first. Then you see the diff and choose **Approve & merge** or **Send back**.

Tickets can wait for each other, split into sub-tasks or run on a schedule. Merging without you is off until you turn it on. [More about the board](docs/ticket-board.md)

![The ticket board, with tickets in Backlog, In Progress, Review and Done](docs/screenshots/board.png)

### Your Mac and your servers in one window

Run hmux on a [Linux or macOS server](docs/remote-daemon.md) and its workspaces, chats, terminals, files and git appear beside your local ones. The connection is an ssh tunnel with your own keys, and hmux opens no port to the network.

- **Keep going with your Mac off.** Ticket agents and schedules run on the server, using the server's own logins.
- **Or use your Mac's Claude.** Your login never goes to the server, while files and commands stay there. These chats stop when your Mac disconnects.
- **Link the same project on both.** Tickets merged on the server come into your Mac's branch when you click **Bring in**, and you can undo that while it's safe.

![One project on a Mac and a linked server, with five merged tickets ready to bring in](docs/screenshots/remote.png)

### One list of what needs you

Every agent has a live status. When one asks a question or wants permission, it goes to the top of the list, and you can answer it there. You also get a macOS alert, and `⌘J` takes you to the agent.

![An agent asking for permission to run a database migration](docs/screenshots/needs-you.png)

### Agents that keep going

Agents run in the background, apart from the app window. Quit hmux, update it or let it crash: they carry on, and your tabs and chats are there when you come back.

### Agents that work together

Claude can start subagents, or a team that shares a task list and sends messages. Each teammate has its own tab, so you can watch it or talk to it. Agent teams are off by default.

![A lead agent with four teammates, one of them waiting for an answer](docs/screenshots/team.png)

### And the rest of the job

- **Git and files:** diffs, commits, branches, merges and an editor, without leaving the app.
- **Plan usage:** your session and weekly limits in the title bar. At a limit, Claude tabs wait and carry on after the reset.
- **iOS simulators:** agents can open one, tap through your app and check their own work. Needs Xcode.
- **Linked terminals:** link a terminal to a Claude tab, an SSH session too, and Claude types in it or walks you through it. Take over at any time; you type the passwords.
- **Voice:** hold `⌥Space` to dictate. Speech is recognised on your Mac.
- **Local models:** chat with an Ollama model that can't reach beyond your Mac.
- **15 themes**, light and dark.

See [everything hmux does](docs/features.md), including all keyboard shortcuts.

## Install

You need a Mac with Apple silicon and macOS 13 or later.

1. Install tmux 3.2 or later: `brew install tmux`
2. Install [Claude Code](https://claude.com/claude-code) and log in.
3. Download the `.dmg` from the [latest release](https://github.com/sambbailey/hmux/releases/latest) and drag hmux to Applications.

Open hmux, add a project folder and press `⌘T` to start a Claude tab, or `⌘B` for the board. hmux updates itself from inside the app.

To build it yourself, see [How hmux works, and how to build it](docs/development.md).

## Your code and your accounts

- hmux uses the logins you already have for Claude Code, Codex and Grok Build. It never handles your Claude tokens.
- Ticket data stays in hmux's own folder on your Mac, not in your repo.
- Until you say you trust a folder, hmux runs no git there and loads none of its Claude settings.
- Ticket agents edit files freely in their own worktree and ask before running commands, unless you change that.

## Beta: what to know first

hmux is one person's project and it changes quickly.

- **Force Quit can stop your agents.** Using Force Quit in the Dock on an app that an agent opened, such as Chrome, can stop every agent. hmux notices and brings them back, but the step they were on may be cut off. Quit the app normally instead.
- **The iPhone app isn't on the App Store.** It lists agents' questions so you can answer them away from your Mac, but you have to build and sign it with [your own Apple account](docs/remote-daemon.md#alerts-on-your-iphone).
- **Images don't reach Claude chats on a server yet.** Text does. Images work in chats on your Mac.
- **No pull requests yet.** The board merges into your local branch, and you push when you are ready.

Found a bug or want something? [Open an issue](https://github.com/sambbailey/hmux/issues).

## License

[MIT](LICENSE). File and folder icons: [vscode-icons](https://github.com/vscode-icons/vscode-icons), [CC BY-SA 4.0](ui/public/file-icons/LICENSE.md).

The screenshots show sample data. hmux is not made or endorsed by Anthropic, OpenAI or xAI.
