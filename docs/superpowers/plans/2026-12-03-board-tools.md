# Board Tools and Ticket Toasts Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A ticket toast or banner click opens that ticket's drawer on its project's board. The owner's lead Claude chat tab gets `board_*` tools for its own project; risky ones wait for an in-app Allow/Deny card.

**Architecture:** `AgentToastEvent` and `Banner` gain an optional `TicketRef`, and the UI turns it into "switch project → open board → select ticket". The board tools live in `src-tauri/src/tickets/board_tools.rs` over the existing command functions. A standalone `tickets/confirm.rs` registry (Mutex + Condvar, like `AskSlot`) blocks the asking tools until `board_confirm_respond`, a timeout, or a cancel (turn stopped or tab exited). The MCP bridge lists them under feature `board`; `acp_runtime/mcp.rs` authorises each call from the store (lead, never a ticket agent).

**Tech Stack:** Rust (Tauri 2, rusqlite), `hmux-hook` MCP bridge, Angular standalone components with signals, vitest via `ng test`.

**Spec:** `docs/superpowers/specs/2026-12-03-board-tools-design.md`

## Global Constraints

- Tool names: `board_list`, `board_get`, `board_changes`, `board_create`, `board_update`, `board_reorder`, `board_answer` (free); `board_start`, `board_resume`, `board_move`, `board_send_back`, `board_reset`, `board_delete` (ask first). There is no `board_approve`, and `board_move` with `to: "done"` is refused before any confirm with: `Only the user can approve and merge; ask them to press Approve in Review.`
- Board tools go only to a top-level ACP tab with no ticket run history, scoped to its own workspace. Teammates, subagents and ticket agents never get them, whether listed or called.
- Chat-created tickets: `proposed: true`, `created_by: CreatedBy::Chat` (db `"chat"`, label `"chat"`).
- Confirm error texts (verbatim):
  - Deny: `The user denied {verb} T-{id}. Do not retry; ask them in chat if you need to.`
  - Timeout: `No answer from the user within {n} minutes; nothing was changed. Ask them in chat before trying again.`
  - Cancel: `The request was cancelled (the turn was stopped or the tab closed); nothing was changed.`
  - `{verb}`: starting, resuming, moving, sending back, resetting, deleting.
- `confirm_timeout_secs` default 600, minimum 10, Board settings label "Chat confirm timeout", note "Seconds Claude chat waits for your Allow."
- Ticket id argument `id`: integer or `"T-4"` / `"4"`. Otherwise fail with: `give the ticket number, e.g. 4 or T-4`.
- Logs carry ids, tool names and decisions only, never ticket text, notes or conversation text.
- UI: existing tokens and shared classes only. The confirm card copies `question-card.component.ts`'s head row and spacing. All text is interpolated, never `innerHTML`.
- Do not touch the unrelated uncommitted files on master (`src-tauri/src/tickets/tests/engine_tests.rs`, `.impeccable/`, themes docs).
- Ask the owner before launching the app or `scripts/e2e-phase1.sh`: it can quit a running prod hmux.

## Review Focus

- **Two board tools called in parallel, both asking.** Two cards show, oldest first; each Allow/Deny resolves only its own call. Pinned by Task 7 `two_confirms_resolve_independently` and Task 12 `renders_one_card_per_pending_confirm_oldest_first`.
- **A ticket tab after its run ended, or a reloaded ticket tab.** It must get neither the `board` feature nor board calls. Pinned by Task 10 `ended_ticket_tab_gets_no_board_tools`.
- **Allow pressed after the call already timed out or was cancelled.** `board_confirm_respond` returns "That request is no longer open." and changes nothing. Pinned by Task 7 `respond_after_timeout_is_refused`.
- **Owner looking at the board when T-n blocks** (the old focused tab is under the overlay). The toast must still show. Pinned by Task 1 `overlay_open_means_no_pane_is_focused`.
- **Ticket toast clicked before the app state has loaded, or for a deleted ticket.** The first replays after load; the second opens the board with no drawer and no error. Pinned by Task 4 `ticket_toast_before_state_load_opens_after_load` and `ticket_toast_for_missing_ticket_opens_board_without_drawer`.

---

### Task 1: Overlay hides focus from alerts

**Files:**
- Modify: `src-tauri/src/app_state.rs` (`ViewState` at :31, `set_focused_agent` near :217, tests module at :1046)
- Modify: `src-tauri/src/hooks_runtime.rs:273`, `src-tauri/src/tickets/host.rs:195`
- Modify: `src-tauri/src/lib.rs` (register command)
- Modify: `ui/src/app/api.service.ts`, `ui/src/app/mock-api.ts`, `ui/src/app/app.component.ts`
- Test: `src-tauri/src/app_state.rs` tests, `ui/src/app/app.component.spec.ts`

**Interfaces:**
- Produces:
  - `ViewState { focused_agent, app_active, overlay_open: bool }`
  - `ViewState::pane_focused(&self, agent_id: &str) -> bool`
  - `AppState::set_overlay_open(&self, open: bool)`
  - Tauri command `set_overlay_open(open: bool)`
  - UI `HmuxApi.setOverlayOpen(open: boolean): Promise<void>`

- [ ] **Step 1: Write failing tests.**
  - Rust `overlay_open_means_no_pane_is_focused`: with `focused_agent = Some("a1")`, `pane_focused("a1")` is true; after `overlay_open = true` it is false; `pane_focused("a2")` is always false.
  - UI `reports_overlay_open_when_board_or_settings_shows`: spy on `setOverlayOpen`. `toggleBoard()` → called with `true`; `toggleBoard()` again → `false`; `toggleSettings()` → `true`.
- [ ] **Step 2: Run them and check they fail.** `cargo test -p hmux app_state::tests::overlay_open` and `cd ui && npm test -- --watch=false --include src/app/app.component.spec.ts`. Expect FAIL: field and method missing.
- [ ] **Step 3: Implement.**
  - Both `ViewCtx` builders use `v.pane_focused(id)`.
  - The command stores the flag and logs `view overlay_open={open}`.
  - In the UI, an `effect` in `AppComponent`'s constructor on `this.boardOpen() || this.settingsOpen()` calls `api.setOverlayOpen(v).catch(() => {})`.
  - The mock records the call.
- [ ] **Step 4: Run the tests again.** Expect PASS.
- [ ] **Step 5: Commit.** `git commit -m "fix: alerts treat a tab under the board or settings as unfocused"`

### Task 2: Ticket ref on toasts, and a shared alert helper

**Files:**
- Modify: `src-tauri/src/hooks_runtime.rs:53` (`AgentToastEvent`)
- Modify: `src-tauri/src/notify/mod.rs` (`Banner`, new `TicketRef`)
- Modify: `src-tauri/src/tickets/host.rs` (`TicketHost::alert`, `notify`), `src-tauri/src/tickets/tests/fake_host.rs`
- Modify: every `AgentToastEvent { .. }` / `Banner { .. }` literal (`hooks_runtime.rs:466` and :455, tests)
- Test: `src-tauri/src/hooks_runtime.rs` tests, `src-tauri/src/tickets/host.rs` (new `#[cfg(test)] mod tests`)

**Interfaces:**
- Produces:
  - `notify::TicketRef { pub workspace_id: String, pub ticket_id: u32 }`, deriving `Debug, Clone, PartialEq, Eq, Serialize` with camelCase.
  - `AgentToastEvent.ticket: Option<TicketRef>` with `#[serde(skip_serializing_if = "Option::is_none")]`.
  - `Banner.ticket: Option<TicketRef>`.
  - `TicketHost::alert(&self, agent_id: &str, title: String, body: String, kind: &str, ticket: Option<TicketRef>)`: checks banners/sound settings and surface, then emits the banner or toast (the body of today's `notify`).
  - `pub(super) fn ticket_alert(project: &str, ticket: &Ticket, state: TicketState) -> Option<(String /*title*/, &'static str /*kind*/, TicketRef)>`.
  - `FakeHost` records `HostCall::Alert { agent_id, title, kind, ticket: Option<u32> }`.

- [ ] **Step 1: Write failing tests.**
  - `toast_event_omits_ticket_when_none_and_camel_cases_it_when_set`: serialising with `ticket: None` gives no `ticket` key; with `Some(TicketRef{workspace_id:"w1",ticket_id:4})` it gives `{"ticket":{"workspaceId":"w1","ticketId":4}}`.
  - `ticket_alert_titles`: Blocked → `("T-4 needs you", "needs-you", ref w1/4)`; Review → `("T-4 is ready for review", "done", ..)`; InProgress → `None`.
- [ ] **Step 2: Run them and check they fail.** `cargo test -p hmux toast_event_omits ticket_alert_titles`.
- [ ] **Step 3: Implement.** `notify` becomes `ticket_alert` + `alert(..., Some(ref))`. Every other literal sets `ticket: None`.
- [ ] **Step 4: Run the tests again.** Expect PASS, and `cargo test -p hmux hooks_runtime` stays green.
- [ ] **Step 5: Commit.** `git commit -m "feat: ticket alerts carry the ticket they are about"`

### Task 3: Banner click opens the ticket

**Files:**
- Modify: `src-tauri/src/notify/mod.rs` (`ClickFn`, `BannerClick`, userInfo helpers), `notify/macos.rs` (:68, :91, :202), `notify/linux.rs` (:41)
- Modify: `src-tauri/src/lib.rs` (:57 `focus_agent`, :141 `on_click`)
- Test: `src-tauri/src/notify/mod.rs` tests

**Interfaces:**
- Consumes: `TicketRef`, `Banner.ticket` (Task 2).
- Produces:
  - `BannerClick { agent_id: String, ticket: Option<TicketRef> }`
  - `type ClickFn = Arc<dyn Fn(BannerClick) + Send + Sync>`
  - `pub fn banner_info(b: &Banner) -> Vec<(&'static str, String)>`, with keys `agentId`, plus `workspaceId` and `ticketId` when there is a ticket.
  - `pub fn click_from_info(get: impl Fn(&str) -> Option<String>) -> Option<BannerClick>`
  - `lib.rs` `fn on_banner_click(app: &AppHandle, click: BannerClick)`
  - Event `open-ticket { workspaceId, ticketId }`, struct `OpenTicketEvent` in `hooks_runtime.rs`.

- [ ] **Step 1: Write failing tests.**
  - `banner_info_round_trips_a_ticket`: `click_from_info` over a map built from `banner_info` gives back the same agent and ticket.
  - `click_without_ticket_keys_has_none`.
  - `bad_ticket_id_is_ignored_not_fatal`: `ticketId="x"` → `ticket: None`, agent kept.
- [ ] **Step 2: Run them and check they fail.** `cargo test -p hmux notify::`.
- [ ] **Step 3: Implement.**
  - macOS builds the `NSDictionary` from `banner_info`. `did_receive` uses `click_from_info`, reading `userInfo`, with the thread-identifier fallback kept for `agentId`.
  - Linux calls `on_click(BannerClick{..})`.
  - `on_banner_click`: when there is a ticket, show and focus the window, then emit `open-ticket`. Otherwise call `focus_agent`.
  - Update the `qa_driver.rs` fake notifier if it implements `ClickFn`.
- [ ] **Step 4: Run the tests again.** Expect PASS. Also run `cargo build -p hmux` (the macOS module compiles only on mac).
- [ ] **Step 5: Commit.** `git commit -m "feat: clicking a ticket banner opens the ticket"`

### Task 4: UI opens the ticket from a toast or `open-ticket`

**Files:**
- Modify: `ui/src/app/api.service.ts` (`AgentToastEvent.ticket?`, `OpenTicketEvent`, `onOpenTicket`), `ui/src/app/mock-api.ts`
- Modify: `ui/src/app/app.component.ts` (`openAgentToast` :977, new `openTicket`, `pendingTicket` in `applyState` ~:1724, listener ~:885)
- Test: `ui/src/app/app.component.spec.ts` (`describe('agent toasts')`)

**Interfaces:**
- Consumes: toast payload `ticket: { workspaceId, ticketId }` (Task 2); event `open-ticket` (Task 3).
- Produces:
  - `AppComponent.openTicket(workspaceId: string, ticketId: number): void`
  - `HmuxApi.onOpenTicket(cb: (e: { workspaceId: string; ticketId: number }) => void): Promise<Unlisten>`

- [ ] **Step 1: Write failing specs.** Add a `twoProjects` fixture: `twoAgents` plus workspace `w2` holding agent `b1`; start on `w1`.
  - `ticket_toast_click_opens_that_projects_board_with_the_drawer`: emit `{...ev(1,'needs-you'), ticket:{workspaceId:'w2',ticketId:4}}` and click `.toast-body`. Expect `workspace().id === 'w2'`, `boardOpen()` true, `BoardService.selectedId('w2') === 4`, and the toast dismissed.
  - `plain_toast_click_still_focuses_the_agent`: no `ticket` → `selectedId() === 'a2'`, `boardOpen()` false.
  - `open_ticket_event_opens_the_drawer`: `h['openTicket']({workspaceId:'w2',ticketId:4})` gives the same result as the toast click.
  - `ticket_toast_before_state_load_opens_after_load`: call `openTicket('w2',4)` before the first `getState` resolves; after it resolves the board shows `w2` with ticket 4 selected.
  - `ticket_toast_for_missing_ticket_opens_board_without_drawer`: ticket 99, not on the mock board → `boardOpen()` true, no `hmx-ticket-drawer` / `hmx-review-drawer` rendered.
- [ ] **Step 2: Run them and check they fail.** `cd ui && npm test -- --watch=false --include src/app/app.component.spec.ts`.
- [ ] **Step 3: Implement** as in the spec (section 1 Design). The mock adds an `openTicket` emitter to its test hooks.
- [ ] **Step 4: Run them again.** Expect PASS.
- [ ] **Step 5: Commit.** `git commit -m "feat(ui): ticket toasts open the ticket on its board"`

### Task 5: MCP bridge lists `board_*` under feature `board`

**Files:**
- Modify: `crates/hmux-hook/src/mcp.rs` (new `board_tools()`, `tools_for`, doc comment)
- Test: same file, `mod tests`

**Interfaces:**
- Produces: `fn board_tools() -> Vec<Value>` with the 13 tools in Global Constraints order. Schemas:
  - `id` is `{"type":["integer","string"]}`; `ids` is an array of the same; `to` is an enum `["backlog","in_progress","review"]`.
  - `title`, `description`, `acceptance`, `text`, `notes`, `note` are strings; `since_review` is a boolean.
  - `required` as in the spec table.

- [ ] **Step 1: Write failing tests.**
  - `board_tools_only_with_feature`: `listed("lead","board")` contains all 13 names in order. `listed("lead","")`, `listed("lead","tickets")` and `listed("teammate","teams,board")` contain none starting with `board_`.
  - `no_board_approve_and_move_cannot_target_done`: no `board_approve`; the `to` enum of `board_move` lacks `done`.
  - `asking_tools_say_they_wait_for_the_user`: the descriptions of start, resume, move, send_back, reset and delete contain `wait for the user to Allow` and `do not retry`; `board_create`'s contains `parked`.
  - Extend `no_description_suggests_asking_the_user_about_closing` to cover `listed("lead","board")`.
- [ ] **Step 2: Run them and check they fail.** `cargo test -p hmux-hook mcp`.
- [ ] **Step 3: Implement.** `if has("board") { tools.extend(board_tools()) }`.
- [ ] **Step 4: Run them again.** Expect PASS.
- [ ] **Step 5: Commit.** `git commit -m "feat(hook): board_* tools for the lead chat tab"`

### Task 6: Data: `CreatedBy::Chat`, any-run lookup, confirm timeout key

**Files:**
- Modify: `src-tauri/src/tickets/mod.rs:60` (`CreatedBy`), `tickets/commands.rs:169` (label), `tickets/db.rs` (`any_run_by_agent`), `tickets/config.rs` (key, default, validation)
- Modify: `ui/src/app/board/board-settings.component.ts:66` (row after `ask_timeout_secs`), its spec fixture
- Test: `db.rs` tests, `config.rs` tests, `mod.rs` (add a small test), `board-settings.component.spec.ts`

**Interfaces:**
- Produces:
  - `CreatedBy::Chat` (to_db `"chat"`); `from_db` maps unknown values to `User`.
  - `Db::any_run_by_agent(&self, agent_id: &str) -> Result<bool>`
  - `BoardConfig.confirm_timeout_secs: u64` (600; validate `>= 10` with message `must be at least 10`).

- [ ] **Step 1: Write failing tests.**
  - `created_by_chat_round_trips_and_unknown_is_user`.
  - `ticket_dto_labels_chat`: `created_by_label == Some("chat")`.
  - `any_run_by_agent_sees_ended_runs`: create a run for `a1`, end it → `run_by_agent` is `None`, `any_run_by_agent("a1")` is true, `("a9")` is false.
  - `confirm_timeout_default_and_min`: default 600; 5 → error on `confirm_timeout_secs`.
  - UI `shows_chat_confirm_timeout_row`.
- [ ] **Step 2: Run them and check they fail.** `cargo test -p hmux tickets::` and the board-settings spec.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run them again.** Expect PASS.
- [ ] **Step 5: Commit.** `git commit -m "feat(tickets): chat provenance, run history lookup, confirm timeout"`

### Task 7: Confirm registry

**Files:**
- Create: `src-tauri/src/tickets/confirm.rs` (with `#[cfg(test)] mod tests` inline)
- Modify: `src-tauri/src/tickets/mod.rs` (`pub mod confirm;`)

**Interfaces:**
- Produces:

```rust
pub enum ConfirmAction { Start, Resume { note: Option<String> }, Move { to: TicketState }, SendBack { notes: String }, Reset, Delete }
impl ConfirmAction { pub fn verb(&self) -> &'static str /* "starting".. */; pub fn kind(&self) -> &'static str /* "start","resume","move","send_back","reset","delete" */ }
pub struct ConfirmRequest { pub id: u64, pub agent_id: String, pub project: String, pub ticket_id: u32, pub ticket_title: String, pub action: ConfirmAction, pub expires_ms: u64 }
pub enum Decision { Allow, Deny, TimedOut, Cancelled }
#[derive(Default)] pub struct Confirms { .. }
impl Confirms {
    pub fn open(&self, req: ConfirmRequest /* id ignored */) -> u64;
    pub fn wait(&self, id: u64, timeout: Duration) -> Decision;   // removes the entry
    pub fn respond(&self, id: u64, allow: bool) -> bool;
    pub fn cancel_agent(&self, agent_id: &str) -> usize;
    pub fn pending(&self) -> Vec<ConfirmRequest>;                 // id order
}
```

- [ ] **Step 1: Write failing tests.**
  - `allow_wakes_the_waiter`: a thread calls `respond(id,true)` after 50 ms; `wait(id, 5s)` returns `Allow` in under 1 s.
  - `deny_wakes_the_waiter`.
  - `wait_times_out`: `wait(id, 50ms)` gives `TimedOut`, and `pending()` is empty afterwards.
  - `respond_after_timeout_is_refused`: after the timeout, `respond(id,true)` returns false.
  - `cancel_agent_cancels_only_that_agents`: two for `a1`, one for `a2` → returns 2; the `a2` entry is still pending.
  - `two_confirms_resolve_independently`: two waiters on threads, respond to the second only → the second returns `Allow`, the first is still pending.
  - `respond_twice_second_is_false`.
- [ ] **Step 2: Run them and check they fail.** `cargo test -p hmux tickets::confirm`.
- [ ] **Step 3: Implement** with one `Mutex<State>` and one `Condvar` (`notify_all` on every change), as in `tools_ask`.
- [ ] **Step 4: Run them again.** Expect PASS.
- [ ] **Step 5: Commit.** `git commit -m "feat(tickets): confirm registry for chat board actions"`

### Task 8: Free board tools

**Files:**
- Create: `src-tauri/src/tickets/board_tools.rs`
- Create: `src-tauri/src/tickets/tests/board_tools_tests.rs` (reuse `Env`, `run_git` and the fixtures style from `tests/tools_tests.rs`; copy the helpers, keeping them private)
- Modify: `src-tauri/src/tickets/mod.rs`

**Interfaces:**
- Consumes: `commands::{board_state, ticket_detail, ticket_changes, ticket_update, ticket_reorder, ticket_answer}`, `CreatedBy::Chat`.
- Produces:
  - `pub(crate) fn parse_id(v: Option<&Value>) -> Result<u32, String>`
  - `impl TicketEngine { pub fn board_call(&self, agent_id: &str, project: &str, tool: &str, args: &Value) -> Result<String, String> }`, which dispatches all 13 tools. The asking tools return `Err("not yet")` until Task 9.
  - `impl TicketEngine { fn chat_create(&self, project, title, description, acceptance) -> Result<Ticket> }`

- [ ] **Step 1: Write failing tests.**
  - `parse_id_accepts_int_and_t_forms`: `4`, `"T-4"`, `"t-4"` and `"4"` give 4; `"x"`, `-1` and missing give `give the ticket number, e.g. 4 or T-4`.
  - `board_create_is_parked_even_with_auto_start`: auto_start on, max_concurrent 2, nothing running → after `board_create`, the ticket is Backlog, `proposed`, `created_by == Chat`, no `HostCall::CreateTab`; the text contains `parked`.
  - `owner_create_still_auto_starts`: `commands::ticket_create` → InProgress (guards against regression).
  - `board_list_groups_by_column_with_flags`: tickets in Backlog (one proposed and from chat) and Review → the output has the `running 0/2` header, `T-1 [backlog] …{proposed, from chat}` and `T-2 [review]` lines.
  - `board_get_includes_open_question_verbatim`: a ticket blocked on ask "Use Postgres?" → the output contains `Use Postgres?`.
  - `board_update_refuses_non_backlog` (the engine message comes through), `board_reorder_sets_backlog_order`, `board_answer_delivers_to_open_ask` (as in the tools_tests answer test), `board_changes_lists_files`.
- [ ] **Step 2: Run them and check they fail.** `cargo test -p hmux tickets::board_tools`.
- [ ] **Step 3: Implement.** Text formats follow the spec table. `board_list` groups by `board_state().columns` order with states mapped to their column.
- [ ] **Step 4: Run them again.** Expect PASS.
- [ ] **Step 5: Commit.** `git commit -m "feat(tickets): read and edit board tools for chat"`

### Task 9: Asking board tools through the confirm

**Files:**
- Modify: `src-tauri/src/tickets/board_tools.rs`, `tickets/engine.rs` (hold `confirms: Confirms` in `Inner`; `pub fn confirms(&self) -> &Confirms`; `pub fn cancel_confirms(&self, agent_id)`)
- Modify: `tickets/host.rs` (`TicketHost::confirms_changed(&self, pending: &[ConfirmRequest])`; the `AppTicketHost` impl emits `board-confirms`), `tests/fake_host.rs` (records `HostCall::ConfirmsChanged(usize)`)
- Test: `tests/board_tools_tests.rs`

**Interfaces:**
- Consumes: `Confirms` (Task 7), `TicketHost::alert` (Task 2), `TicketHost::set_needs_you`, `BoardConfig.confirm_timeout_secs` (Task 6).
- Produces:
  - `TicketEngine::respond_confirm(&self, id: u64, allow: bool) -> Result<()>`. Errors `That request is no longer open.`
  - `TicketEngine::pending_confirms(&self) -> Vec<ConfirmRequest>`
  - `#[cfg(test)] TicketEngine::set_confirm_wait(Duration)`, mirroring `submit_wait`.

- [ ] **Step 1: Write failing tests.** Respond from a helper thread: poll `pending_confirms()` until it is non-empty, then respond.
  - `delete_allowed_deletes`: after the call, the ticket is gone. The host saw `SetNeedsYou(a,true)`, `Alert{kind:"needs-you", ticket:None, title:"Claude needs you"}`, `ConfirmsChanged(1)`, then `SetNeedsYou(a,false)` and `ConfirmsChanged(0)`.
  - `delete_denied_keeps_ticket_and_errors`: Err equals `The user denied deleting T-1. Do not retry; ask them in chat if you need to.`
  - `confirm_times_out_with_clear_error`: with `set_confirm_wait(50ms)` and `confirm_timeout_secs` 600, the error text says `10 minutes`; minutes are computed from config, not from the test wait. Nothing changed.
  - `cancel_confirms_ends_the_wait`: `cancel_confirms(agent)` from a helper thread → the Cancel text.
  - `move_to_done_refused_without_a_card`: Err is the approve text; no `ConfirmsChanged` call.
  - `send_back_empty_notes_refused_without_a_card`, `unknown_ticket_refused_without_a_card`.
  - `start_allowed_clears_proposed_and_starts`: a chat-created ticket → InProgress, `proposed == false`.
  - `move_allowed_to_review_uses_ticket_move`, `reset_allowed`, `resume_allowed_with_note`.
- [ ] **Step 2: Run them and check they fail.** `cargo test -p hmux tickets::board_tools`.
- [ ] **Step 3: Implement** the flow in spec section 2, "Confirm mechanism", steps 1–5. Validate before `open`. Clean up runs on every exit path (use a guard struct whose `Drop` does `set_needs_you(false)` and `confirms_changed`).
- [ ] **Step 4: Run them again.** Expect PASS.
- [ ] **Step 5: Commit.** `git commit -m "feat(tickets): chat board actions wait for the owner's Allow"`

### Task 10: Authorise and route board calls in the ACP runtime

**Files:**
- Modify: `src-tauri/src/acp_runtime/mod.rs:596` (`TicketTools` trait), `acp_runtime/subagents.rs:366` (`mcp_servers`), `acp_runtime/mcp.rs:151` (`handle`)
- Modify: `src-tauri/src/tickets/tools.rs:400` (`impl TicketTools for TicketEngine`)
- Modify: `src-tauri/src/acp_runtime/app.rs:128,140` (cancel on stop or exit)
- Test: `src-tauri/src/acp_runtime/tests.rs` (extend `FakeTicketTools` ~:5160)

**Interfaces:**
- Consumes: `TicketEngine::board_call`, `cancel_confirms`, `Db::any_run_by_agent`.
- Produces, as new `TicketTools` methods:
  - `fn has_ticket_history(&self, agent_id: &str) -> bool`
  - `fn board_call(&self, agent_id: &str, project: &str, tool: &str, args: &Value) -> Result<String, String>`
  - `fn cancel_confirms(&self, agent_id: &str)`
  - and `AcpRuntime::workspace_of(&self, agent_id: &str) -> Option<String>` (from the store).

- [ ] **Step 1: Write failing tests.**
  - `lead_chat_tab_lists_board_feature`: `mcp_servers(lead)` has an env `HMUX_MCP_FEATURES` containing `board` and not `tickets`.
  - `ticket_agent_gets_tickets_not_board`.
  - `ended_ticket_tab_gets_no_board_tools`: the fake has `history = [lead]` but `agents = []` → no `board` in features, and a `board_list` call gives `unsupported`.
  - `board_call_routes_with_callers_workspace`: the fake records `(agent, project, tool)`, and the project equals the lead's workspace id.
  - `board_tools_refused_for_subagent_and_teammate` (mirrors `ticket_tools_refused_for_subagent`): the plain subagent gets `!ok`, the teammate `unsupported`, and only the lead's call is recorded.
  - `no_ticket_engine_no_board_feature`: with `ticket_tools` unset, no `board` feature, and calls give `unsupported`.
  - `board_tool_error_is_a_tool_error`: the fake returns `Err("x")` → `Response.ok == false`, code `board`, message `x`.
- [ ] **Step 2: Run them and check they fail.** `cargo test -p hmux acp_runtime::tests::board`.
- [ ] **Step 3: Implement.**
  - In `handle`, add a `tool.starts_with("board_")` branch before the `ticket_` branch, with the checks from spec section 2, "Who gets them".
  - `AppAcpSink::turn_ended`: when `cancelled`, call `cancel_confirms`. `tab_exited` always calls it. Use the engine through whatever `ticket_event` uses.
- [ ] **Step 4: Run them again.** Expect PASS, and the existing `ticket_tools_*` tests stay green.
- [ ] **Step 5: Commit.** `git commit -m "feat: lead chat tabs get board tools for their own project"`

### Task 11: Confirm commands and event

**Files:**
- Modify: `src-tauri/src/tickets/commands.rs` (`BoardConfirmDto`, `confirm_dto`, `board_confirms`, `board_confirm_respond`, and `cmds::` wrappers)
- Modify: `src-tauri/src/tickets/host.rs` (`confirms_changed` emits `board-confirms {confirms}`), `src-tauri/src/lib.rs:385` (register)
- Test: `src-tauri/src/tickets/commands_tests.rs`

**Interfaces:**
- Produces:
  - `BoardConfirmDto { id, agent_id, workspace_id, ticket_id, ticket_title, action: String, to: Option<String>, notes: Option<String>, expires_ms }`, camelCase.
  - `pub fn board_confirms(eng) -> Vec<BoardConfirmDto>`
  - `pub fn board_confirm_respond(eng, id: u64, allow: bool) -> Result<()>`
  - The UI invokes `board_confirms` and `board_confirm_respond {id, allow}`.

- [ ] **Step 1: Write failing tests.**
  - `confirm_dto_fields`: a SendBack request maps to `action "send_back"`, `notes` set, `to` None; a Move maps to `to "review"`.
  - `respond_unknown_id_errors`: the message is `That request is no longer open.`
- [ ] **Step 2: Run them and check they fail.** `cargo test -p hmux tickets::commands`.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run them again.** Expect PASS.
- [ ] **Step 5: Commit.** `git commit -m "feat(tickets): commands to list and answer chat confirms"`

### Task 12: Confirm card in the chat tab

**Files:**
- Create: `ui/src/app/board/board-confirm.service.ts`, `ui/src/app/board/board-confirm-card.component.ts`, and its `.spec.ts`
- Modify: `ui/src/app/api.service.ts` (`BoardConfirmDto`, `boardConfirms()`, `boardConfirmRespond(id, allow)`, `onBoardConfirms`), `ui/src/app/mock-api.ts` (in-memory list plus an emit hook)
- Modify: `ui/src/app/chat-pane.component.ts` (render the cards next to `hmx-question-card`, ~:150), `chat-pane.component.spec.ts`

**Interfaces:**
- Consumes: commands and event from Task 11.
- Produces:
  - `BoardConfirmService` (root): `readonly all = signal<BoardConfirmDto[]>([])`; `forAgent(id: string): Signal<BoardConfirmDto[]>` (computed, sorted by `id`); `respond(id: number, allow: boolean): Promise<void>`. It initialises lazily on first use: one fetch, then it follows `board-confirms`.
  - `<hmx-board-confirm-card [confirm]="c" (decide)="svc.respond(c.id, $event)" />`. `decide` emits `boolean`.

- [ ] **Step 1: Write failing specs.**
  - Card `delete_reads_claude_wants_to_delete_with_title`: text contains `Claude wants to delete`, `T-4` and the title. Allow has class `danger`.
  - Card `send_back_shows_notes_as_text_not_html`: notes `<b>x</b>` render literally.
  - Card `move_names_the_target_column`: `to Review`.
  - Card `enter_allows_escape_denies_when_focused`.
  - Chat pane `renders_one_card_per_pending_confirm_oldest_first`: the mock emits two confirms for this agent and one for another → two cards, lower id first.
  - Chat pane `allow_calls_respond_and_card_goes_on_event`: click Allow → `boardConfirmRespond(7,true)`; the mock emits `[]` → no card.
  - Chat pane `respond_error_shows_inline_and_keeps_card`: a rejected respond shows the message under the card.
- [ ] **Step 2: Run them and check they fail.** `cd ui && npm test -- --watch=false --include 'src/app/board/board-confirm-card.component.spec.ts' --include src/app/chat-pane.component.spec.ts`.
- [ ] **Step 3: Implement.**
  - The head row and spacing are copied from `question-card.component.ts`: icon, title `Claude wants to {verb} T-{id}`, status `Waiting for you`.
  - Body: the ticket title, `to {Column}` for a move (column name from the action's state: Backlog, In Progress, Review), and notes in a `<blockquote>` for send back.
  - Buttons: Allow (`primary`, plus `danger` for delete and reset) and Deny (`secondary`).
- [ ] **Step 4: Run them again.** Expect PASS.
- [ ] **Step 5: Screenshot check.** Ask the owner before launching. Compare against a question card in a chat tab: same head height, padding and type.
- [ ] **Step 6: Commit.** `git commit -m "feat(ui): confirm card for Claude's board actions"`

### Task 13: Docs

**Files:**
- Modify: `README.md` "### Ticket board" (:36)
- Modify: `docs/superpowers/specs/2026-12-03-ticket-board-design.md` (one-line pointer to the new spec under its tools section)

- [ ] **Step 1: Add README bullets.**
  - "Clicking a ticket's toast or banner opens it on its board."
  - "In a Claude tab, Claude can read and edit its project's board (`board_list`, `board_get`, `board_changes`, `board_create`, `board_update`, `board_reorder`, `board_answer`). Tickets it creates wait in Backlog, marked proposed, until you start them. Starting, resuming, moving, sending back, resetting or deleting asks you first with an Allow/Deny card in the tab; approving and merging is always yours."
- [ ] **Step 2: Commit.** `git commit -m "docs: board tools and ticket toasts"`

### Task 14: Full suite

- [ ] **Step 1: Run the full suite once.**
  - `cargo test --workspace`
  - `cargo clippy --workspace --all-targets -- -D warnings`
  - `cd ui && npm test -- --watch=false`

  All must pass with zero warnings. Report any failure in full; do not skip it.
- [ ] **Step 2:** Fix anything found, rerun only the affected tests, then rerun the full command once.

### Task 15: Manual QA (owner)

Ask the owner before launching any build: launching can quit a running prod hmux. Use a dev or QA build (`scripts/build-dev.sh` or `scripts/build-qa.sh`) as the owner prefers.

- [ ] **Toast, other project:** project A open; T-1 in project B blocks → the toast shows. Click → project B, board open, T-1 drawer open; the drawer's "Open tab" reaches the agent tab.
- [ ] **Toast with the board open:** view T-2's tab, press ⌘B; T-2 blocks → the toast still shows (overlay fix).
- [ ] **Review toast** → opens the review drawer.
- [ ] **Banner:** app in the background, T-3 blocks → macOS banner; click → the app comes forward on B's board with the T-3 drawer.
- [ ] **Non-ticket toast** (a chat tab finishing) → opens that tab as before.
- [ ] **Chat:** "what's on the board?" → `board_list`; "add a ticket to fix X" → card in Backlog tagged proposed and from chat, not started even though nothing is running.
- [ ] **Chat:** "start it" → card in the chat tab, the tab shows needs you, and the toast shows if you look elsewhere. Allow → In Progress. Repeat with Deny → Claude reports the denial and does not retry.
- [ ] **Chat:** "delete T-n" → a danger-styled card; Allow deletes.
- [ ] **Chat:** "approve T-n" → Claude says only you can approve; no card.
- [ ] **Two deletes at once** → two cards; answer them separately.
- [ ] **Stop mid-confirm** → the card goes and the tool reports cancelled. **Close the tab mid-confirm** → no stuck card anywhere.
- [ ] **Timeout:** set "Chat confirm timeout" to 15 s and ignore the card → the card goes and Claude reports the timeout. Reset to 600.
- [ ] **Ticket agent tab** (an In Progress ticket): ask it to list the board → it has no `board_*` tools. A teammate likewise.
- [ ] **Bypass-permissions chat tab:** the confirm card still appears for start and delete.
