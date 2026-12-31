# Claude can ask an agent you @

Status: approved by the owner 2026-12-29. Builds on `2026-12-29-at-agents-design.md`, which left messaging out.

## Why

`@Codex` hands Claude a copy of that chat, but Claude can't reply to it. The owner wants agents to work together, for example Claude builds, Codex reviews, Claude fixes. It must not quietly burn through either account's usage.

## Behaviour

- `@` a chat tab (Claude, Codex or Grok) in a Claude tab: Claude still gets the copy, and may now also message that agent with a new tool, `ask_agent(agent, text)`.
- The message runs as a turn in the other agent's own tab, with its own model and permissions. If it is busy, the message is queued, except that a busy Claude tab takes it into the running turn (T-25, below).
- `ask_agent` returns at once. When that turn ends, its final message comes back to Claude and wakes it, as a background subagent's does today. A failed or stopped turn is reported too.
- Both tabs show the exchange, marked with who sent it.
- The other agent is told the message comes from another agent, not from the owner. Permission prompts and questions in its tab still go to the owner; Claude can't answer them.
- Without an `@` from the owner, Claude can't message a tab, unless the board setting below is on and the tab is building a ticket (T-54).

## Ticket agents without an @ (T-54)

The owner told a chat to message a ticket's agent and was refused, because only an `@` gave permission.

- **Setting:** "Chats can message ticket agents" (`chats_message_ticket_agents`), per workspace with a global default, off by default. Messages use the other agent's account. Read live on every call, so turning it off works at once and an open chat can use it at once.
- **Who may use it:** a Claude tab's lead that is a plain chat and never worked a ticket. Not ticket agents, reviewers, planners, plan checkers, mergers, subagents, teammates or other agent kinds.
- **Whom:** the agent of a ticket's active run (an epic's lead included) in the chat's own workspace.
- **Naming it:** by ticket (`T-44`, `T-18.1`; a bare number is not one), id or tab name. A ticket with no running agent, or no such ticket, is refused with a message saying so.
- **Limit:** 3 messages to an agent per message from the owner. Only the owner writing in the asking chat restarts the count. A reply's wake does not, although it is delivered as the owner's prompt, so two agents cannot keep each other going. With an `@` as well, the limit is still 3, not 6.
- **Unchanged:** an `@` works as before, setting on or off. So do the 90% usage stop, one open question per agent, the sender shown in both tabs, and permission prompts and questions going to the owner.
- **Texts:** the `ask_agent` description tells Claude to message a ticket agent only when the owner asks for it or has agreed to it. With the setting off, the refusal to such a chat names the setting.
- **Not included:** other workspaces, a setting for the limits. The linked workspace's other machine: see below.

## Usage

1. **Three messages per `@`.** After that the tool refuses and Claude reports to the owner. `@` it again for three more. This also stops endless back-and-forth. Under the board setting (T-54, below) it is three per message from the owner.
2. **Stop near a limit.** If any known window of the target's account is at 90% or more, and has not reset since, the message is not sent. Claude is told which limit and when it resets, and tells the owner. The owner can still type in that tab.
3. **Unknown never blocks.** Codex and Grok limits come from `agent_limits`, Claude's from `usage_poller`. The tool result says when usage is unknown.
4. **Claude sees what is left.** Each `ask_agent` result includes the target's usage, for example `Codex: session 41% used, week 63% used`, with the reading's age.
5. **Small messages.** The other agent is asked for a short answer. Replies are cut at 4,000 characters, as subagent replies are. Claude is told to point to files and branches, not paste them, and to read the chat copy only if it needs it.
6. **No polling.** Claude doesn't wait or check; the reply wakes it once.

One cost remains: a message to a tab with a long chat makes that agent process its whole context again. A new tab is cheaper for a self-contained job such as a review.

## Approaches

- **Message the tab the owner @-ed (chosen):** it already has the context, the owner sees everything, and the `@` is the permission. Costs more if that chat is long.
- **Let `spawn_agent` start a Codex subagent:** a clean, cheap context, but it knows nothing of the existing chat, and subagents are built for Claude only today. A good later step for reviews.
- **Claude runs `codex exec` in a shell:** almost nothing to build, but hidden from the owner, outside hmux's permission prompts and with no usage check.

## Build notes

- Tool in `hmux-hook/src/mcp.rs`, handled in `acp_runtime/mcp.rs`. Offered to a Claude tab's lead; not to subagents, teammates, ticket planners or reviewers. A planning chat can be asked (added 2026-12-30), but not ask; it has no `reply_agent`, so a question waits for its running turn to end.
- The grant (asker, target, messages left) is made when a message with an agent chip is sent, and saved so it survives a restart. The message tells Claude the target's id.
- `finish_turn` returns early for a tab with no parent, so the asker is saved with the turn, and the reply goes through the existing `pending_wakes`. A new `NoteKind` says "agent", not "subagent".
- Only the turn started by the ask is reported back, never turns the owner starts in that tab.
- Checked at send time: same workspace, target still open, grant left (or the board setting, T-54), usage. A refused or failed send does not use up a message.
- Marking the sender reuses the look of today's notes. Anything new gets a mock first.

## Checks

- Rust: no grant, used-up grant, other workspace, closed target, 90% refused, reset passed allowed, unknown allowed, busy target queued, reply wakes the asker once, owner's own turns not reported, restart in mid-ask.
- In the real app: Claude asks each of Codex, Grok and another Claude tab once.

## Not doing

- Codex or Grok starting a conversation: they don't get hmux's tools yet (step 2).
- Terminal tabs (still copy only), other workspaces, other machines.
- A settings page for the limits.

## Calls I made

- Three messages per `@`, and the stop at 90%.
- Replies wake Claude by themselves.
- One open question per agent: a second `ask_agent` to the same agent is refused until the first is answered (added while planning).

## A question that joins a running turn (T-25)

- A Claude tab on this Mac takes the question at its next step, as it does the owner's message. It answers with `reply_agent`; only that text goes back, and the turn's final message stays its own.
- A turn that ends with no reply is asked once more, then the asker is told it was not answered. A stopped or failed turn tells the asker at once.
- Where it can't join (another agent kind, a `run_on` tab, a session started before `reply_agent`, a turn already answering an agent, a stopped turn), it waits, and its queue row says why. A question that starts its own turn is answered by that turn's final message, as before.

## Agents on the linked machine (2026-12-31)

The owner wanted to message an agent on a linked remote as they do one here, with the same lines in the chat.

- **`@` on the Mac** lists the remote's tabs too while it can be reached, named `T-13 · Sporerack`. The copy of its chat is fetched from there. A chat on the remote can't `@` the Mac's tabs: the remote can't reach the Mac.
- **Same tool, same limits:** `ask_agent` goes to the machine the mentioned agent is on. Three messages per mention, one open question per agent, and the 90% usage stop, read on the machine that runs the agent.
- **Without an `@`:** `ask_agent` takes `machine`. The remote board's own "Chats can message ticket agents" decides, and whom it covers is checked there.
- **A plain ticket number is this machine's.** The other machine's always comes with its name.
- **How:** the Mac's server calls `hmux-hook link-board` over ssh (`link/board.rs`) with `agent_who`, `agent_tell`, `agent_wait` and `agent_chat`. The question and its answer are saved on the remote (`linked_asks`, kept 14 days). The Mac holds a request for the answer and asks again after a lost connection, sleep or a restart on either side. A question has a key, so one sent twice is asked once.
- **Needs** this version on both machines; an older one there is named in the refusal, and nothing is sent.
