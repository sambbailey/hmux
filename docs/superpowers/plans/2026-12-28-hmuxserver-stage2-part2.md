# hmuxserver, stage 2, Part 2 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** In hmux QA, stop everything from the menu bar, open hmux when an agent needs the owner, and show starting, reconnecting and start errors as picked.

**Architecture:** The server gets a "stopped" mark and a `stop_all` call; the app then removes the login item and quits. The server, not `hmux-hook`, decides when to open the app, and keeps an alert until the app says it was shown. Start failures travel from the app's Rust side to the UI as a code plus text.

**Tech Stack:** Rust 1.100, Tauri 2.12, tungstenite 0.26, objc2 (`objc2-app-kit` becomes a direct dependency), Angular, vitest.

**Spec:** `docs/superpowers/specs/2026-12-27-hmuxserver-design.md`. **Picked design:** `docs/design/server-states-mock.html`, options 1a A, 1b A, 2 A, 3a B, 3b A, 4 A (owner, 2026-12-28). **Before this:** `2026-12-27-hmuxserver-stage2.md`, Part 1.

## Global Constraints

- hmux QA only. Client mode stays compiled only with the `qa` feature on macOS; prod and dev keep the runtime in the app. A change that reaches prod is named in its task.
- Agents and tests never launch, quit or force quit an app, never run `launchctl`, `scripts/qa-server.sh` or `hmux-daemon` by hand, and never use the tmux sockets `hmux`, `hmux-dev` or `hmux-qa`. Steps marked **(owner)** are done by the lead with the owner.
- Tests use their own `HOME`, data folder and tmux socket.
- `PROTOCOL_VERSION` stays 1: only new calls, events and optional fields. The two `Control` frames never change.
- The token is never logged, printed, or sent anywhere but the server.
- The app opens no store, board or tmux in client mode (`client_mode_never_opens_the_data`).
- Words, order and timing are the canvas's, verbatim, with `FLAVOR.product_name()` for "hmux". Theme tokens only, no raw hex. Read `docs/design/DESIGN.md` before any UI code, and look at the result in the browser mock before calling it done.
- Work in `.worktrees/hmuxserver`, branch `feat/hmuxserver`. No merge, push or release without the owner.

## Review Focus

- The server is killed half-way through Stop and launchd starts it again: it must finish stopping, not revive anything (Task 1).
- After Stop and reopening, a finished subagent's stored report must not wake its stopped lead (Task 1).
- An agent asks while the app is quitting, updating or starting: hmux must not open twice, and the alert must not be lost or shown twice (Task 3).
- The Mac shuts down or logs out: neither the first-quit alert nor Stop's may hold it up (Task 5).
- Keys typed while reconnecting must not land in a terminal whose agent was started anew in the meantime (Task 6).

## Decisions in this plan

| Decision | Why |
|---|---|
| Queued tickets wait after Stop until the owner starts or resumes a ticket in that workspace | The spec says no ticket starts by itself, but boards with auto start would start them on reopening |
| A ticket made by the one catch-up run of a schedule may start | The spec's own exception |
| These open a closed hmux: an agent that asks, a blocked ticket, and "Agents stopped" or "Agents unreachable". A finished agent, a ticket ready for review and a usage alert do not | The app's own "needs you" and "done" kinds |
| With banners off in Settings, hmux is not opened | It is opened to show the alert |
| "Working" counts top-level agents that are running. Plain terminals and subagents are not counted | It is what the sidebar shows |
| After Stop, hmux quits | "Nothing starts again until you open hmux" |

---

### Task 1: Stop, in the server

**Files:**
- Create: `crates/hmux-runtime/src/stop_all.rs`
- Modify: `crates/hmux-runtime/src/{lib.rs, boot.rs, api/mod.rs, tmux_recovery.rs}`, `tickets/{engine.rs, reconcile.rs, review.rs, trigger_run.rs}`, `acp_runtime/subagents.rs`, `crates/hmux-daemon/src/run.rs`, `src-tauri/src/api_coverage.rs`
- Test: `stop_all.rs`, `crates/hmux-daemon/tests/e2e.rs`

**Interfaces:**
- Produces, in `stop_all`:
  - `struct Mark { at_ms: u64, reopened: bool, agents: BTreeSet<String>, projects: BTreeSet<String> }`, saved atomically as `<data dir>/stopped.json`.
  - `fn stop_all<H: Host>(host: &H) -> Result<StopReport, String>`, with `StopReport { stopped: usize, failed: Vec<String> }`.
  - `fn reopened<H: Host>(host: &H) -> Result<(), String>`: does nothing without a mark.
  - `CoreState::quiet() -> bool`: a mark exists and is not `reopened`.
- API calls `stop_all` and `reopened`, no arguments. Both are answered only on a local daemon (`Options.local`); elsewhere they are an error. The UI's `APP_METHODS` does not list them.

**Order inside `stop_all`:** write the mark with every agent and every project; set quiet; take the scheduler lock once, so that a start in flight ends first; `api::stop_agent` for each agent, subagents before leads; end sessions on the socket that belong to no agent in the store; clear `store.tmux_server`, so that the next start sees no tmux death.

**While quiet** nothing starts: `schedule_inner`, `schedule_reviewers`, `trigger_tick`, `limit_tick`, `revive_all`, `deliver_pending_all` and the delivery of queued chat messages return at once, and `start_if_free` answers "hmux is stopped".

**After `reopened`** the mark stays, with `reopened: true`, as the list of what is held: an agent leaves it when the owner starts or messages it, a project when the owner starts or resumes a ticket there. The file goes when both lists are empty. Schedules run again at once, and their catch-up tickets are not held.

- [ ] **Step 1: Write the failing tests**
  - `stopping_leaves_no_session_and_every_agent_stopped`: a Claude terminal, a shell and a chat tab; afterwards `tmux.live_sessions()` is empty, all are `Status::Stopped`, and each `session_id` is unchanged.
  - `the_mark_is_written_before_anything_stops`: a fake host whose first stop panics; `stopped.json` exists.
  - `a_restart_half_way_finishes_the_stop`: a mark with `reopened: false` and one live session; after `start` there is none, and nothing was revived.
  - `a_ticket_in_progress_is_blocked_as_stopped_by_the_owner`: `block_reason` kind is `BLOCK_STOPPED`, also with `on_restart: auto_resume`.
  - `queued_tickets_wait_until_the_owner_starts_one`: auto start on, two in Backlog; none starts after `reopened`; starting one by hand lets the other start when a slot is free.
  - `an_overdue_schedule_makes_one_ticket_after_reopening`: 3 h overdue, hourly; no ticket while quiet, exactly 1 after `reopened`, and it starts.
  - `a_stored_report_does_not_wake_a_stopped_lead`: `pending_wakes` is kept, no prompt is sent, and it is delivered after the owner starts the lead.
  - `without_a_mark_nothing_changes`: start with none; revival and `deliver_pending_all` behave as before.
- [ ] **Step 2: Run** `cargo test -p hmux-runtime stop_all && cargo test -p hmux-daemon --test e2e`. Expected: FAIL, `stop_all` not found.
- [ ] **Step 3: Implement** the interfaces above.
- [ ] **Step 4: Run** the same command, then `cargo test --workspace`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(server): stop every agent and stay stopped until reopened`

**Reaches prod builds:** the checks for a mark, which prod never writes.

### Task 2: Stop, in the app

**Files:**
- Create: `src-tauri/src/mac_alert.rs`
- Modify: `src-tauri/src/{lifecycle.rs, server_link.rs, lib.rs}`, `src-tauri/Cargo.toml`

**Interfaces:**
- Consumes: `stop_all`, `reopened`, `Client::call`, `server_agent::{uninstall, gone}`.
- Produces:
  - `mac_alert::ask(app: &AppHandle, a: Alert) -> bool`, true for the action button. `Alert { title, paragraphs: Vec<String>, cancel: String, action: String, default: Button, destructive: bool }`.
  - `server_link::working(state: &Value) -> usize`; `LinkEvent::NeedsYou(usize)` becomes `LinkEvent::Counts { needs_you: usize, working: usize }`.
  - `lifecycle::working_count() -> Option<usize>`: none while the link is down.

**Menu, client mode only** (3a B): `2 agents working` (disabled) · line · `Open hmux` · `Quit hmux, keep agents running` · line · `Stop hmux and all agents…`. The first row reads `1 agent working`, `No agents working`, or `Reconnecting…` while the link is down. Other modes keep today's two items.

**Confirmation** (3b A): title `Stop hmux and all agents?`; `2 agents are working. They will stop in the middle of what they’re doing.` (one: `1 agent is working. It will stop in the middle of what it’s doing.`; none: `No agents are working right now.`); `Terminals and schedules stop too. Conversations are kept, and nothing starts again until you open hmux.` Buttons `Cancel` (Return and Esc) and `Stop everything` (red). With the count unknown the first paragraph is left out.

**After "Stop everything":** `stop_all` with a 60 s wait → `uninstall(SmApp)` → wait for `gone` → quit, without the first-quit alert. If a step fails: log it, show an alert `hmux couldn’t stop everything` with the reason and `OK`, and stay open. On every normal start the app calls `reopened` at the first `Up`, never during a Stop.

- [ ] **Step 1: Write the failing tests**
  - `the_menu_rows_for_0_1_2_and_unknown`, on a pure `menu_rows(client: bool, working: Option<usize>)`.
  - `working_leaves_out_shells_and_subagents`, on a `get_state` value.
  - `the_stop_text_for_0_1_2_and_unknown`.
  - `stop_runs_in_order_and_ends_at_the_first_failure`, on a pure `run_stop(&dyn Steps)` with a fake: server, uninstall, gone, quit.
  - `reopened_is_sent_once_and_not_during_a_stop`.
- [ ] **Step 2: Run** `cargo test -p hmux --features qa`. Expected: FAIL.
- [ ] **Step 3: Implement.** Menu text changes are posted to the main thread, never made inline from an event listener (see `event_listeners_never_refresh_the_tray_inline`).
- [ ] **Step 4: Run** the same tests, then clippy with and without `qa`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(app): stop hmux and all agents from the menu bar`

### Task 3: Opening hmux when an agent needs the owner

**Files:**
- Create: `crates/hmux-daemon/src/attention.rs`
- Modify: `crates/hmux-runtime/src/{notify.rs, hooks_runtime.rs, tmux_recovery.rs}`, `tickets/host.rs`, `crates/hmux-daemon/src/{host.rs, server.rs, run.rs}`, `crates/hmux-hook/src/main.rs`, `src-tauri/src/{server_link.rs, lib.rs}`

**Interfaces:**
- `Banner` gains `needs_owner: bool`; `banner_payload` gains `needsOwner` and `alertId`. Both are optional when read.
- The app's link says `"client": "hmux-app-link"` in its hello, and calls `alert_shown { alertId }` once `Notifier::notify` has returned.
- `attention::Attention::new(open: Box<dyn Opener>, clock: Arc<dyn Clock>)`, with `raised(Banner)`, `link_up()`, `link_down()`, `shown(id)`, `tick()`. `trait Opener { fn open(&self); }`; the real one runs `/usr/bin/open -g -b <app id> --args --background`. With `HMUX_DATA_DIR` set there is no opener.
- The local server writes an empty `<data dir>/server-owned` at start; the app's uninstall deletes it.

**Rules, all in `Attention`:**
1. Every banner goes to connected clients as today. One with `needs_owner` is also kept until `shown`.
2. With no app link, no mark from Stop, and 20 s since the server started and since the last link went down: open the app. Try again every 2 s, at most 6 times, until a link is up. Then wait for a new alert.
3. On `link_up`, kept alerts are sent. One whose agent no longer needs the owner, or whose ticket is no longer blocked, is dropped first.
4. `alertId` makes a repeat harmless: the app shows an id once.

`hmux-hook` does not open the app when `server-owned` lies beside its socket. Without that file it does what it does today.

- [ ] **Step 1: Write the failing tests**, with a fake clock and opener
  - `an_ask_with_no_app_opens_it_and_the_alert_follows` (terminal tab, chat tab and blocked ticket)
  - `a_finished_agent_a_review_and_a_usage_alert_open_nothing`
  - `a_connected_app_is_never_opened`
  - `a_server_start_or_a_lost_link_waits_20_s` (19 s: 0 opens, 20 s: 1)
  - `opening_is_tried_6_times_then_waits_for_a_new_alert`
  - `an_alert_that_is_no_longer_needed_is_dropped`
  - `an_alert_not_confirmed_before_the_link_drops_is_sent_again_and_shown_once`
  - `nothing_opens_after_stop`
  - in `hmux-hook`: `agents_of_a_server_never_open_the_app` and `without_a_server_it_opens_as_before`, through `HMUX_RELAUNCH_CMD`
- [ ] **Step 2: Run** `cargo test -p hmux-daemon attention && cargo test -p hmux-hook`. Expected: FAIL.
- [ ] **Step 3: Implement.** `Attention` ticks on its own thread and holds no core lock when it asks whether an agent still needs the owner.
- [ ] **Step 4: Run** `cargo test --workspace`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(server): open hmux when an agent needs you`

**Reaches prod builds:** one file check in `hmux-hook`, and the new optional fields.

### Task 4: Start errors as a code

**Files:**
- Create: `src-tauri/src/start_error.rs`
- Modify: `src-tauri/src/{server_link.rs, server_agent.rs, commands.rs, command_guard.rs, api_coverage.rs, lib.rs}`, `ui/src/app/{api.provider.ts, transport-server.ts}`

**Interfaces:**
- `struct StartError { code: Code, message: String, app: String, server: Option<String>, port: u16, program: Option<String>, log: Vec<String> }`, camelCase in JSON; `Code` is `none | off | port | newer | older`, lower case. `app` and `server` are versions; `log` is the last 200 lines.
- `server_connection` rejects with this object, not a string.
- App commands `server_retry()` (installs again and forgets the refusal, so an older server is asked to restart once more), `open_login_items()` (`SMAppService::openSystemSettingsLoginItems`), `show_server_log()` (reveals it in Finder), `quit_app()`. All four join `APP_METHODS`.
- UI: `LocalTransport.startError$: Observable<StartError | null>`, null again once connected; `LocalTransport.retry(): void`.

**Which code:** `off` when the service needs approval; `newer` and `older` from `Verdict`; `port` when another program listens on the port, named by `lsof -nP -iTCP:<port> -sTCP:LISTEN -F pcn`, and it is not `hmux-daemon`; else `none`. Lines with the token in them are left out of `log`.

- [ ] **Step 1: Write the failing tests:** `each_cause_has_its_code`, `the_port_owner_is_read_from_lsof` (fixtures: node, hmux-daemon, empty output), `the_log_never_holds_the_token`, `a_retry_asks_an_older_server_once_more`; in vitest `a rejected ask is a start error`, `it clears when the server answers`, `retry asks at once`, `an unknown rejection is code none`.
- [ ] **Step 2: Run** `cargo test -p hmux --features qa start_error` and `npx vitest run src/app/transport-server.spec.ts` in `ui`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** both again. Expected: PASS.
- [ ] **Step 5: Commit** `feat(app): say why the server did not start`

### Task 5: The first quit

**Files:**
- Modify: `src-tauri/src/{lifecycle.rs, lib.rs, updater.rs, qa_driver.rs}`

**Interfaces:**
- Consumes: `mac_alert::ask`, `working_count`.
- Produces: `lifecycle::quit_asked(app: &AppHandle)`, used by the menu bar item and ⌘Q; `quit_note(working: Option<usize>) -> Alert`. Shown once: `<data dir>/quit-note-shown`, written when the owner chooses `Quit hmux`.

**Words** (4 A): title `Your agents will keep running`; `Quitting hmux only closes the window. 2 agents are still working, and schedules still run.` (one: `1 agent is still working`; none or unknown: `Quitting hmux only closes the window. Schedules still run.`); `To stop them, open hmux, click its icon in the menu bar and choose “Stop hmux and all agents…”.` Buttons `Cancel`, and `Quit hmux` as default.

- [ ] **Step 1: Find out what a quit from the Dock reaches.** Read tao's and tauri's macOS app delegate in the versions in `Cargo.lock`, and write in the report whether `ExitRequested` comes for ⌘Q, Dock Quit and a logout, and how a logout differs (`kAEQuitReason` on the current Apple event). If a Dock quit can't be told apart from a logout, or can't be held, it quits without the alert, and the alert waits for the next menu bar quit or ⌘Q.
- [ ] **Step 2: Write the failing tests:** `the_quit_note_for_0_1_2_and_unknown`, `shown_once_and_not_after_cancel`, `an_update_a_stop_and_a_logout_never_ask` (on a pure `should_note(reason, shown)`), `other_modes_never_ask`.
- [ ] **Step 3: Run** `cargo test -p hmux --features qa lifecycle`. Expected: FAIL.
- [ ] **Step 4: Implement**, with a ⌘Q item of our own in client mode.
- [ ] **Step 5: Run** it again. Expected: PASS.
- [ ] **Step 6: Commit** `feat(app): say once that agents keep running after a quit`

### Task 6: Starting, reconnecting and the error card

**Files:**
- Create: `ui/src/app/server-state.ts` (timing), `ui/src/app/start-screen.component.ts` (1a and 2), with specs
- Modify: `ui/src/app/{app.component.ts, app.component.html, transport-server.ts, transport-ws.ts, mock-api.ts, api.provider.ts}`

**Interfaces:**
- Consumes: `startError$`, `retry()`, the four app commands of Task 4.
- Produces: `serverPhase(state$, startError$, clock): Observable<Phase>`, with `Phase = 'quiet' | 'starting' | 'slow' | 'reconnecting' | 'error' | 'ok'`.

**Timing**

| | 0 to 1 s | 1 s | 5 s | 15 s |
|---|---|---|---|---|
| First start | nothing | `Starting hmux…` | adds `This is taking longer than usual.` | error card |
| Link lost later | nothing | pill `Reconnecting…` in the title bar, last screen stays | same | error card |

`off`, `newer`, `older` and `port` show the card at once. The first-run "Choose folder" card never shows before the first answer. The card's words, buttons and order are the canvas's `R` table; the log is open for `none`, folded for the others, with `Copy` and `Show in Finder`. Real versions, port and program names fill its examples.

**What is typed while reconnecting is kept:**
- Terminals: `pty_input` is held per terminal, in order, up to 64 KiB, and sent after `pty_opened`. It is thrown away when the error card shows, when the terminal ended, or when `pane-restarted` came for its agent.
- Chat: `acp_prompt` made while the link is down is held and sent after the resync. A call already sent when the link dropped is **not** sent again: it fails as today, and its text stays in the message box.
- Both only for this Mac's server (`WsOptions.holdInput`). Remotes keep today's behaviour.

- [ ] **Step 1: Write the failing tests:** the table above with fake timers; `a 0.9 s restart shows nothing`; `each code shows its card and buttons`; `the first-run card waits for the first answer`; `keys typed while reconnecting arrive in order after pty_opened`; `they are dropped when the agent was restarted`; `a sent prompt is never sent twice`; `a remote holds nothing`.
- [ ] **Step 2: Run** `npx vitest run` in `ui`. Expected: the new tests FAIL.
- [ ] **Step 3: Implement.** Mock: `?mock=1&server=starting|slow|reconnecting|none|off|port|newer|older`.
- [ ] **Step 4: Run** `npm test`. Expected: PASS, with the theme lint.
- [ ] **Step 5: Look at every state** in the browser mock, dark and light, beside the canvas. Differences are fixed, or written in the report with the reason.
- [ ] **Step 6: Commit** `feat(ui): starting, reconnecting and start error screens`

### Task 7: Try it in hmux QA **(owner)**

- [ ] **Step 1:** Full suites (`npm test`, `cargo test --workspace`, clippy with and without `qa`, fmt, shellcheck) and a new QA build. `qa-server.sh status` also prints the Stop mark.
- [ ] **Step 2 (owner):** Stop with two agents working, a terminal open and a ticket in progress. hmux closes. Open it again: all stopped, conversations there, nothing starts by itself. Resume one of each.
- [ ] **Step 3 (owner):** Quit hmux QA (the note shows, once), with an agent about to ask. The alert comes, and the menu bar icon is back with a 1.
- [ ] **Step 4 (owner):** Switch hmux QA off in Login Items and open it; use the card's button; switch it on; Try again.
- [ ] **Step 5:** The lead takes port 47602 with a small listener of their own and the owner opens hmux QA: the card names the program. End the listener, Try again.
- [ ] **Step 6:** Write the results in `docs/qa/2026-12-27-hmuxserver-proof.md` and commit `docs(qa): stop, alerts while closed and start errors`

## Order

Task 1 → 2 → 3 → 4 → 5 → 6 → 7. Task 2 needs 1; 3 needs the mark from 1; 5 needs the alert from 2; 6 needs 4. Tasks 1 and 3 get the strongest reviewer.

## Not in this part

- The switch of dev and prod, the QA driver through the server, and the release (Part 3).
- Another hmux holding the data folder shows as "No answer", with the reason in the log. It has no card of its own in the picked design.
