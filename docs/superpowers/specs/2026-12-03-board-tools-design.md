# Board tools for the chat tab, and ticket toasts that open the ticket

Date: 2026-12-03. Status: section 2 (board tools) implemented in T-18; section 1 (toast click) shipped in T-20; terminal Claude Code tabs shipped in T-19.

**Terminal Claude Code tabs (T-19):** a Claude-kind tab launches and restarts with `claude --mcp-config '<data>/mcp/<agent>.json' <user flags>`. The file (0600, dir 0700) runs `hmux-hook mcp` with `HMUX_MCP_ROLE=tab`, `HMUX_MCP_FEATURES=board` and a fresh per-launch token; role `tab` lists only the `board_*` tools and forwards them as `tab.<tool>`. `tab_mcp::handle` checks the token against that file (terminal tabs live in tmux and outlive hmux, so the token must survive a restart), then serves only a `Claude`-kind agent with no ticket history, on its own workspace. The confirm card renders over the terminal (`hmx-board-confirm-stack`); the toast and needs-you dot work as for chat tabs, and the tab goes back to Running after the answer. Open confirms are cancelled when the tab is stopped, closed or restarted, or when its lead Claude submits a new prompt or starts/ends a session (an Esc-interrupted call must not stay answerable). The file is deleted when the tab is removed.

**As built, differs from below:** `board_move` takes `to: backlog | in_progress` only. The state machine allows manual moves only to Backlog (a reset) or Done (approve), so `in_progress` starts a Backlog ticket or resumes a blocked one, and `review` is refused before any card ("A ticket reaches Review when its agent submits; it cannot be moved there."). Confirm alerts pass `ticket: None`, so a click opens the chat tab holding the card.
Builds on `docs/superpowers/specs/2026-12-03-ticket-board-design.md`.

Two related changes:

1. **Ticket toast click opens the ticket.** A "T-4 needs you" or "T-4 is ready for review" toast (or macOS banner) switches to the ticket's project, opens the board and opens that ticket's drawer. The drawer's "Open tab" still reaches the agent's tab.
2. **`board_*` tools for the lead Claude chat tab.** The owner's own Claude tab can read and edit its project's board. Risky actions wait for the owner's Allow in an in-app confirm card. Approve & merge is never available from chat.

---

## 1. Toast click opens the ticket

### What happens today

- `TicketHost::notify` (`src-tauri/src/tickets/host.rs:174`) fires on Blocked ("T-n needs you") and Review ("T-n is ready for review"). It picks the surface with `alert_surface(ViewCtx { pane_focused, app_active })`, then sends either a macOS/Linux banner (`notifier.notify(Banner { agent_id, .. })`) or an `agent-toast` event (`AgentToastEvent { agent_id, title, body, kind, sound }`).
- `openAgentToast` (`ui/src/app/app.component.ts:977`) calls `focusAgent(agentId)`. That closes the board and selects the agent tab. A banner click goes through `lib.rs::focus_agent` and the `focus-agent` event to the same `focusAgent`.
- The board's drawer is chosen by `BoardService.select(ws, id)`. It is stored per workspace (`drawers` signal), so it can be set before the board for that workspace is shown, and `BoardComponent.selected` picks it up once the board loads.
- Showing a project's board takes `switchWorkspace(ws)` followed by `setView(true)`. `BoardComponent` then calls `svc.open(workspaceId)`.

### Do toasts show for other projects and unfocused tabs?

`alert_surface` (`crates/hmux-core/src/status.rs:98`) returns **Toast** whenever the app is active and the alerting agent is not the focused pane. **Banner** shows when the app is inactive, and **None** only when that exact agent is focused while the app is active. Nothing checks the project, so a ticket in another project gets a toast. Verified.

**Gap found.** `focused_agent` is set by the chat pane on init (`chat-pane.component.ts:621`) and by `select_workspace`. It is **not** cleared when the board or Settings covers the tabs (the pane under it stays mounted). Example: the owner looks at T-4's tab, presses ⌘B, and T-4 then blocks. The surface is `None`, so there is no toast and no banner. Before, the amber strip covered this case; now nothing does. The fix is part of this work:

- Add `overlay_open: bool` to `ViewState` (`app_state.rs:31`), set by a new command `set_overlay_open(open)`. The UI calls it from an effect on `boardOpen() || settingsOpen()`.
- Add `ViewState::pane_focused(&self, agent_id) -> bool`, true when `focused_agent == agent_id && !overlay_open`. Both callers (`hooks_runtime.rs:273` and `tickets/host.rs:195`) use it.

### Design

- Rust `AgentToastEvent` gets `ticket: Option<TicketRef>`, where `TicketRef { workspace_id: String, ticket_id: u32 }` is serialised camelCase. In the UI that is `ticket?: { workspaceId: string; ticketId: number }`. Including the workspace means the click works even if the agent tab is gone by then (an archive race), and the UI does not need the agent to find the project. Only `TicketHost::notify` sets it; every other toast leaves it `None`, and `skip_serializing_if` keeps their payloads unchanged.
- `Banner` gets the same `ticket: Option<TicketRef>`.
  - On macOS, `notify` writes two more `userInfo` keys, `workspaceId` and `ticketId` (strings). `did_receive` reads them back.
  - On Linux, the closure already owns the `Banner`.
  - `ClickFn` changes from `Fn(String)` to `Fn(BannerClick)`, with `BannerClick { agent_id: String, ticket: Option<TicketRef> }`.
  - `lib.rs` gets `fn on_banner_click(app, click)`: with a ticket it brings the window forward and emits `open-ticket {workspaceId, ticketId}`; without one it calls `focus_agent` as today.
  - **Cost:** about 30 lines across `notify/{mod,macos,linux}.rs` and `lib.rs`. The macOS userInfo encode/decode goes through a pure helper so it can be unit tested. **In scope.**
- UI: `AppComponent.openTicket(workspaceId, ticketId)`:
  1. If the workspace is unknown (state still loading), keep it as `pendingTicket` and replay it from `applyState`, like `pendingFocus`.
  2. Otherwise: `boardSvc.select(ws, ticketId)`, close Settings, `switchWorkspace(ws)`, `setView(true)`.
- `openAgentToast(t)`: when `t.ticket` is set, call `openTicket(...)`; otherwise `focusAgent(t.agentId)` as before. The `open-ticket` event (banner path) calls `openTicket` too.
- If the ticket is gone (deleted), the board opens with no drawer, because `selected` resolves to null. Acceptable; no error.
- Backend focus is not changed on a ticket click, because the overlay is open.

---

## 2. `board_*` tools for the lead chat tab

### Who gets them

A **lead chat tab** is a top-level Claude (ACP) tab (`caller_role == Lead`) that has **never** been a ticket agent. Teammates, plain subagents and ticket agents never get the tools. They are scoped to the caller's own workspace (project). There is no `project` argument, so one tab cannot touch another project's board.

- **Feature flag:** `board` in `HMUX_MCP_FEATURES`. `AcpRuntime::mcp_servers` (`subagents.rs:366`) adds it for a lead when `ticket_tools()` is set and `!tools.has_ticket_history(agent_id)`. The existing `tickets` flag is pushed only when `is_ticket_agent`, so the two flags never appear together.
- **Ticket tabs must be excluded for good.** `run_by_agent` only sees *active* runs. A ticket tab whose run ended but which is not archived yet (for example after a Done with `archive_tab_on_done` off), or one reloaded after a restart, would otherwise pass as a chat tab. New `Db::any_run_by_agent(agent_id) -> Result<bool>` (any run, ended or not) backs `TicketTools::has_ticket_history`.
- **Request-time check** in `acp_runtime/mcp.rs::handle`. A tool named `board_*` is served only when:
  - the token is valid (existing check);
  - `caller_role == Lead`;
  - `ticket_tools()` is set;
  - `!has_ticket_history(lead)`;
  - the caller's workspace resolves.

  Anything else returns `unsupported` with "board tools are not available here". The env flag only decides what is *listed*. Authorisation never trusts it, matching the existing comment ("Authorised by what the store says the caller is").
- **No user setting** (see open question Q1). The tools appear in every lead chat tab once the ticket engine has started.

### Tool list (final proposal)

The ticket id argument is `id`. It accepts an integer `4` or a string `"T-4"` / `"4"`. Anything else fails with "give the ticket number, e.g. 4 or T-4".

| Tool | Tier | Args | Engine call | Returns |
|---|---|---|---|---|
| `board_list` | free | none | `board_state` | One line per ticket, grouped by column in board order: `T-4 [blocked: ask] Title (progress line) {proposed, from chat}`. A header shows `running n/max` and `git: yes/no`. |
| `board_get` | free | `id` | `ticket_detail` | Title, state and sub-status, blocked kind and detail (the open question, verbatim), description, acceptance, branch, diff stat, last check result (exit code plus 20-line tail), send-back notes, merge error. |
| `board_changes` | free | `id`, `since_review?` | `ticket_changes` | `M path (+a -d)` lines, or "No changes yet." |
| `board_create` | free | `title`, `description?`, `acceptance?` | new `chat_create` | "Created T-n in Backlog. It is parked (proposed) until the user starts it or you call board_start." |
| `board_update` | free | `id`, `title?`, `description?`, `acceptance?` | `ticket_update` | "Updated T-n." (Backlog only; the engine refuses other states.) |
| `board_reorder` | free | `ids` (array of `id`) | `ticket_reorder` | "Backlog order: T-3, T-1, …" |
| `board_answer` | free | `id`, `text` | `ticket_answer` | "Answered T-n." Errors when T-n is not blocked on a question. |
| `board_start` | **asks** | `id` | `ticket_start` (clears `proposed`) | "Started T-n." |
| `board_resume` | **asks** | `id`, `note?` | `ticket_resume` | "Resumed T-n." |
| `board_move` | **asks** | `id`, `to` (`backlog`, `in_progress`, `review`) | `ticket_move` | "Moved T-n to Review." `to: "done"` is refused **before** any confirm: "Only the user can approve and merge; ask them to press Approve in Review." |
| `board_send_back` | **asks** | `id`, `notes` | `ticket_send_back` | "Sent T-n back with your notes." |
| `board_reset` | **asks** | `id` | `ticket_reset` | "Reset T-n to Backlog." |
| `board_delete` | **asks** | `id` | `ticket_delete` | "Deleted T-n." |

Deliberately left out:

- `board_approve`: never from chat. `board_move` to Done is refused, because `ticket_move(Done)` *is* approve.
- `board_config_*` and `board_git_init`: these are the owner's settings and repo.
- `board_resume` is not on the owner's list. It is proposed here as **asks** because it restarts agent work, like start (open question Q2).

Tool descriptions say plainly that the asking tools "wait for the user to Allow in hmux; if they deny, do not retry". `board_create` says tickets start parked.

### Parking chat-created tickets (Backlog auto-start)

What happens today:

- `TicketEngine::schedule_inner` (`engine.rs:297`) runs after every change (`after()`). When `auto_start` is on (the default), it starts Backlog tickets from the top until `max_concurrent` (default 2) are In Progress.
- It **already skips `proposed` tickets**. That flag exists for agent-created follow-ups (`agent_ticket_mode = hold`).
- `ticket_start` (the manual Start, also reached by dragging Backlog → In Progress) accepts a proposed ticket and clears the flag once the start succeeds.
- The card already shows a `proposed` tag and a `from <label>` tag.

**Design:** chat creates with `proposed: true`, so no new mechanism is needed. The ticket stays parked until the owner presses Start or drags the card to In Progress, or the chat calls `board_start` and the owner Allows it.

New `CreatedBy::Chat` (stored as `"chat"`) gives provenance, and `created_by_label` returns `"chat"`, so the card reads "proposed · from chat". **Compatibility:** `row_ticket` (`db.rs:119`) fails the whole row on an unknown `created_by`. A downgraded build would therefore fail to load a board that holds a chat ticket. From now on `from_db` maps unknown values to `User` instead of failing, so this cannot recur for future variants. The one-off downgrade risk is accepted (the app auto-updates forward).

`chat_create` lives in `tickets/board_tools.rs`, not `commands::ticket_create`. The owner's own create path stays `proposed: false` and keeps auto-starting.

### Confirm mechanism

Follows the `ticket_ask` waiting pattern (`tools.rs:199`), reduced to a standalone, unit-testable registry.

```
tickets/confirm.rs
  pub enum ConfirmAction { Start, Resume, Move { to: TicketState }, SendBack { notes }, Reset, Delete }
  pub struct ConfirmRequest { id: u64, agent_id, project, ticket_id: u32, ticket_title, action, created_ms, expires_ms }
  pub enum Decision { Allow, Deny, TimedOut, Cancelled }
  pub struct Confirms { state: Mutex<HashMap<u64, (ConfirmRequest, Option<Decision>)>>, cv: Condvar, next: AtomicU64 }
    open(req_without_id) -> u64
    wait(id, timeout: Duration) -> Decision      // removes the entry on return
    respond(id, allow: bool) -> bool             // false if unknown or already decided
    cancel_agent(agent_id) -> usize              // Cancelled for every open one of that agent
    pending() -> Vec<ConfirmRequest>
```

How a call runs (`board_tools.rs`):

1. Resolve the ticket. Refuse at once anything the engine would refuse anyway (`board_move` to done, `board_send_back` with empty notes, unknown ticket), so the owner never sees a card for an impossible action.
2. `open` the request, then make three host calls:
   - `host.confirms_changed(&pending)` emits `board-confirms` with the full pending list.
   - `host.set_needs_you(agent_id, true)` puts the tab's "needs you" dot in the sidebar. `set_status_direct` raises no alert by itself.
   - New `TicketHost::alert(agent_id, title, body, kind, ticket)`, factored out of `notify`'s surface choice and banner/toast emit and shared with it, sends the alert: a `needs-you` toast or banner for the **chat** agent with title "Claude needs you", body e.g. "Delete T-4?", and `ticket: None`. Clicking it opens the chat tab where the card is.
3. `wait(id, timeout)`.
4. Clean up: `set_needs_you(agent_id, false)`, which goes back to Running because the turn is still live, then `confirms_changed`.
5. `Allow`: run the engine call and return its result text (an engine error is a tool error). `Deny`: tool error `"The user denied deleting T-4. Do not retry; ask them in chat if you need to."` `TimedOut`: tool error `"No answer from the user within 10 minutes; nothing was changed. Ask them in chat before trying again."` `Cancelled`: tool error `"The request was cancelled (the turn was stopped or the tab closed); nothing was changed."`

The wording is verbatim and is a constraint for the plan.

- **Timeout:** new `BoardConfig.confirm_timeout_secs`, default **600** (10 minutes, same as `ask_timeout_secs`), with validation `>= 10`. It shows in Board settings as "Chat confirm timeout". This follows the board rule that limits live in `BoardConfig::default()`. The bridge's `CALL_TIMEOUT` (4 h) is far above it. The adapter's MCP tool timeout is also far above it (Claude Code's default is very large); the plan's QA checks that a 10-minute wait comes back.
- **Permission mode:** the confirm sits inside hmux's tool handler. It shows regardless of the tab's permission mode, bypass included. If the tab is in a mode that prompts for MCP tools, the owner may see Claude Code's own permission card first and then hmux's confirm. That is acceptable and documented.
- **Parallel calls:** several confirms may be open for one tab at once (Claude can issue parallel tool calls; `serve` runs each on its own thread). The card stack shows them oldest first, each with its own Allow/Deny.
- **Where the card renders:** only in that **chat tab**, above the composer, where the question card goes. The sidebar's needs-you dot and the toast lead there.
  - It is not also shown on the board. Two places to answer the same thing invites double clicks and needs dedupe for little gain; the board still shows the ticket's normal state.
  - If the board is open and the owner is looking at it, the toast still fires because of the overlay fix in section 1.
- **Card look:** new `board-confirm-card.component.ts`, using `question-card.component.ts`'s head row (icon + "Claude wants to…" title + "Waiting for you" status) and its spacing tokens.
  - Body: one sentence, for example "Delete T-4 · Fix login redirect". For a move it reads "to Review"; for send back, the notes follow in a quoted block. All text is interpolated, never HTML.
  - Buttons: **Allow** (primary; `danger` style for delete and reset) and **Deny** (secondary). ↵ = Allow only when the card has focus; Esc = Deny.
- **The tab is closed mid-confirm.** Closing removes the agent and stops the adapter, so `AcpSink::tab_exited` fires. `AppAcpSink::tab_exited` also calls `engine.cancel_confirms(agent_id)`, which wakes the waiter with `Cancelled`. The bridge process is gone anyway; this stops the backend thread from sleeping for 10 minutes and removes the card.
- **The owner presses Stop mid-confirm:** `turn_ended(cancelled = true)` → `cancel_confirms(agent_id)`, same as above.
- **The app restarts mid-confirm:** confirms are in memory only. The bridge's socket request fails with "hmux is closed; try again when it is open", which is the tool result. After restart there is nothing pending and no card. Nothing is persisted, so a stale confirm can never be Allowed later.
- **The UI reloads (webview refresh):** a new `ConfirmService.init()` fetches `board_confirms()` once, then follows `board-confirms` events.
- **Logging:** ids, tool name and decision only (`board confirm 7 a000003 T-4 delete -> allow`). Never ticket text or notes.

### Commands and events (new)

- `board_confirms() -> Vec<BoardConfirmDto>`
- `board_confirm_respond(id: u64, allow: bool) -> Result<(), String>`. Errors "That request is no longer open." when it is unknown or already decided.
- Event `board-confirms { confirms: BoardConfirmDto[] }`
- `set_overlay_open(open: bool)` (section 1)
- Event `open-ticket { workspaceId, ticketId }` (section 1)

`BoardConfirmDto` fields (camelCase): `id, agentId, workspaceId, ticketId, ticketTitle, action ('start'|'resume'|'move'|'send_back'|'reset'|'delete'), to?: string, notes?: string, expiresMs`.

---

## Out of scope (follow-ups)

- **Readable ticket questions.** Today a `ticket_ask` question renders as one block of text with one answer box. The plan is structured questions reusing `question-card.component.ts`: `ticket_ask` gains an optional `options`/`questions` schema, and the drawer renders the card.
- **Ticket wording changes** (card and drawer copy).
- Showing pending confirms on the board as well.
- A Settings toggle to turn board tools off (see Q1).

## Open questions for the owner

- **Q1.** Should board tools be always on for chat tabs, or behind a Settings switch (Settings → Board, "Let Claude chat use the board", default on)? The design assumes always on.
- **Q2.** `board_resume`: "asks" as proposed, or free? Resume only unblocks an agent that is already running the ticket.
- **Q3.** Should `board_answer` stay free? It replies to a ticket agent's question on your behalf; you approved it as free, so this is only a confirmation.
- **Q4.** Is a 10-minute confirm timeout right, given it is configurable?
