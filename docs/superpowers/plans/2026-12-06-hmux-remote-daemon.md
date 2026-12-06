# hmux daemon Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `hmux-daemon` runs the full hmux runtime headless on a server; the desktop app connects to it as a remote and uses it like a local workspace.

**Architecture:** Extract the Tauri-free runtime from `src-tauri` into `crates/hmux-runtime`. Every Tauri command becomes one plain function defined once (a macro generates the Tauri wrapper and the RPC dispatch arm). `crates/hmux-daemon` serves the dispatch table and an event/pty stream over WebSocket on `127.0.0.1`. The UI's `HmuxApi` gets a transport interface with Tauri and WebSocket backends. The app reaches a remote through `ssh -L`.

**Tech Stack:** Rust workspace (`hmux-core`, `hmux-hook`, `src-tauri`), blocking `tungstenite` (runtime is thread based, no tokio), Angular UI in `ui/`, tmux-hosted agents.

**Spec:** `docs/superpowers/specs/2026-12-06-hmux-remote-daemon-design.md`

## Global Constraints

- Daemon binds `127.0.0.1` only; token file mode `0600`, owner-readable.
- Wire format: JSON over WebSocket; pty bytes as binary frames. Remote access only via SSH tunnel.
- Linux and macOS servers; no Windows.
- One runtime code path: the desktop app's local mode uses `hmux-runtime`, no second copy.
- Desktop behaviour unchanged after Phase 1 (same tests green, `dev` and `qa` flavours still build).
- Test gate: `npm test` (= `cargo test --workspace && cargo test -p hmux --features dev && cargo test -p hmux --features qa && npm --prefix ui test -- --watch=false`).
- Per repo practice: run the full suite once at the end, before pushing; watch CI to the end after pushing.

- UI and code name for a server the app connects to: **Remote** ("Add remote", Settings → Remotes). Never "Host" (the runtime trait).

## Review Focus

- App and daemon on different versions: a protocol-version handshake must fail with a clear message, not garbled calls.
- Wrong or missing token: connection refused, no state leaked.
- Connection drops mid-stream, then reconnects: UI state is refetched, pty output not duplicated or lost.
- Daemon restarts while tmux sessions are still alive: agents re-adopted, not killed or duplicated.
- Two clients attached to one agent: both receive the same stream; a slow client does not stall the other (bounded buffers).

## File Structure

- `crates/hmux-runtime/` (new): `AppState`, runtimes, tickets, git panel, term ops, usage, plus `api/` (command functions + `rpc_commands!` macro + dispatch), `events.rs` (serializable `Event` + `EventBus` trait), `pty_stream.rs`.
- `crates/hmux-daemon/` (new): `src/main.rs` (`hmux-daemon serve`), `src/server.rs` (WebSocket, auth, subscriptions), `src/service/` (systemd/launchd unit templates).
- `src-tauri/src/` (shrinks): Tauri wrappers, `AppSink`, window/tray, updater, clipboard, notify, lifecycle, `ssh_tunnel.rs` (new), `remotes.rs` (new).
- `ui/src/app/`: `transport.ts` (new interface), `transport-tauri.ts`, `transport-ws.ts`, `remotes.service.ts`, settings remote screen; `api.service.ts` routes through the transport.

---

## Phase 1: Extract `hmux-runtime`

Finding that makes this tractable: Tauri references sit mainly in `commands.rs` (122), `tickets/commands.rs` (50), `lib.rs`, `updater.rs`, `lifecycle.rs`. The runtime already reports through the `EventSink` trait (`hooks_runtime.rs:25`); `AppSink(AppHandle)` is the only Tauri impl.

### Task 1: Decouple the stragglers in place

**Files:** Modify `src-tauri/src/{hooks_runtime.rs,agent_model.rs,acp_runtime/app.rs,tickets/host.rs,usage_poller.rs,teams_runtime.rs,subagents_runtime.rs}`

**Interfaces:**
- Produces: no `tauri`/`AppHandle` reference in any file listed above except `AppSink` (stays in `src-tauri`). Where a file needs to emit or notify, it uses an existing or new trait method on `EventSink`; where it needs the window, it takes a closure or trait object.

- [ ] **Step 1:** `grep -nE 'AppHandle|tauri::' ` each listed file; for each hit decide: already behind `EventSink` (move `AppSink` impl out), or needs a new `EventSink` method / injected trait.
- [ ] **Step 2:** Add the needed trait methods with default empty bodies so existing test sinks keep compiling.
- [ ] **Step 3:** Move `AppSink` and its `impl EventSink` into `src-tauri/src/app_sink.rs`.
- [ ] **Step 4:** Run `cargo test -p hmux --features dev` → PASS. Run `cargo build -p hmux` → OK.
- [ ] **Step 5:** Commit `refactor: runtime modules no longer reference tauri`.

### Task 2: Create the crate and move the modules

**Files:** Create `crates/hmux-runtime/{Cargo.toml,src/lib.rs}`; modify root `Cargo.toml` (member + `hmux-runtime` workspace dep), `src-tauri/Cargo.toml`, `src-tauri/src/lib.rs`.

**Interfaces:**
- Produces: `hmux_runtime::{app_state, acp_runtime, agent_model, eventlog, git_panel, hooks_runtime, subagent_transcript, subagents_runtime, tab_mcp, teams_runtime, term_ops, tickets, usage_history, usage_poller}` with the same public items as today. `src-tauri` re-exports nothing; it imports from `hmux_runtime`.

- [ ] **Step 1:** Scaffold the crate (deps copied from `src-tauri/Cargo.toml` minus `tauri*`, `objc2*`, `notify-rust`; keep `libc`, `rusqlite`, `base64`).
- [ ] **Step 2:** `git mv` the modules listed above (and their tests, `testdata` they use) one module at a time, in dependency order; `cargo check --workspace` after each.
- [ ] **Step 3:** Leave in `src-tauri`: `commands.rs`, `tickets/commands.rs`, `lib.rs`, `lifecycle.rs`, `updater.rs`, `clipboard.rs`, `window_theme.rs`, `notify/`, `qa_driver.rs`, `cli_link.rs`, `*_setup.rs`, `app_sink.rs`. If one of these turns out to be Tauri-free and used by the runtime, move it.
- [ ] **Step 4:** Run `npm test` → PASS (same counts as before the move, record them in the commit body).
- [ ] **Step 5:** Commit `refactor: extract hmux-runtime crate`.

### Task 3: The command API (define once)

**Files:** Create `crates/hmux-runtime/src/api/{mod.rs,macros.rs}`; test `crates/hmux-runtime/src/api/tests.rs`.

**Interfaces:**
- Produces:
  - `pub struct ApiCtx { pub state: Arc<AppState>, pub sink: Arc<dyn EventBus>, pub caller: ClientInfo }`
  - `pub type ApiResult = Result<serde_json::Value, ApiError>`; `pub struct ApiError { pub code: String, pub message: String }` (serialisable)
  - `rpc_commands! { fn name(ctx: &ApiCtx, args: ArgsStruct) -> Ret; ... }` generating `pub fn dispatch(ctx: &ApiCtx, method: &str, args: Value) -> ApiResult` and `pub const METHODS: &[&str]`.
  - Client-side concerns (dialogs, clipboard, window, updater) are **not** in this table.

- [ ] **Step 1:** Test `dispatch_unknown_method_is_not_found`: `dispatch(&ctx, "nope", json!({}))` → `Err(ApiError{code:"not_found",..})`.
- [ ] **Step 2:** Test `dispatch_bad_args_is_invalid`: known method, wrong arg shape → `code == "invalid_args"`, message names the field.
- [ ] **Step 3:** Run both → FAIL (not defined).
- [ ] **Step 4:** Implement the macro and `dispatch`; one real command (`get_state`) goes through it as the proof.
- [ ] **Step 5:** Run → PASS. Commit `feat(runtime): rpc_commands macro and dispatch`.

### Tasks 4–9: Migrate commands by domain

One task per group, each with the same loop: for each `#[tauri::command]` in the group, move its body into an `api` function taking `(&ApiCtx, Args)`, list it in `rpc_commands!`, and make the Tauri command a thin generated wrapper that builds the `ApiCtx` from `State<AppState>` and `AppSink`. Existing tests for the command keep passing unchanged (they call the same function). Add one test per group: `dispatch("<method>", args)` equals the direct call.

- [ ] **Task 4:** workspaces and agents (`commands.rs` create/rename/delete/select/state).
- [ ] **Task 5:** settings, usage, models, themes.
- [ ] **Task 6:** Claude/ACP tabs (send, config, queue, subagents, teams, bg tasks).
- [ ] **Task 7:** tickets and board (`tickets/commands.rs`, 50 refs).
- [ ] **Task 8:** git panel.
- [ ] **Task 9:** terminals: attach/resize/input/close. The Tauri `Channel` becomes `trait PtyOut { fn send(&self, bytes: &[u8]); fn closed(&self) -> bool }` in `pty_stream.rs`; Tauri wrapper implements it over `Channel`.

After each task: `cargo test --workspace` and `cargo test -p hmux --features dev` PASS, commit `refactor: migrate <group> commands to api`.

### Task 10: Event bus

**Files:** Create `crates/hmux-runtime/src/events.rs`; modify `src-tauri/src/app_sink.rs`.

**Interfaces:**
- Produces: `#[derive(Serialize, Deserialize, Clone)] #[serde(tag="event", content="data")] pub enum Event { AgentStatus(..), AgentRemoved(..), AgentUpdated(..), AgentModel(..), AcpBlocks(..), AcpState(..), UsageChanged(..), SettingsChanged(..), SubagentsChanged(..), AgentToast(..), OpenTicket(..), … }` with one variant per `on…` subscription in `ui/src/app/api.service.ts` (names must match the string the UI listens on); `pub trait EventBus: Send + Sync { fn publish(&self, e: Event); }`.
- Client-only events (`file-drop`, `update-available`, `focus-agent`) stay Tauri-side.

- [ ] **Step 1:** Test `event_names_match_ui`: parse every `listen('<name>'` string out of `ui/src/app/api.service.ts` (fixture list kept next to the test) and assert each serialises from an `Event` variant.
- [ ] **Step 2:** Run → FAIL. Implement `Event` and make `AppSink` publish through an `EventBus` that `emit`s to Tauri.
- [ ] **Step 3:** Run `npm test` → PASS. Commit `refactor: typed event bus`.

---

## Phase 2: Daemon and RPC

### Task 11: Protocol and handshake

**Files:** Create `crates/hmux-daemon/{Cargo.toml,src/protocol.rs}`.

**Interfaces:**
- Produces:
  - `pub const PROTOCOL_VERSION: u32`
  - Client frames: `Hello{protocol:u32, token:String, client:String}`, `Call{id:u64, method:String, args:Value}`, `Subscribe`, `PtyOpen{id:u64, agent_id:String, cols:u16, rows:u16}`, `PtyInput`/`PtyResize`/`PtyClose`.
  - Server frames: `Welcome{protocol:u32, daemon_version:String}`, `Result{id, ok:Value}` / `Error{id, code, message}`, `Event(Event)`, binary frame `[stream_id:u32][bytes]` for pty.

- [ ] **Step 1:** Tests: `hello_wrong_protocol_is_rejected_with_message` (message contains both versions), `hello_wrong_token_closes_without_welcome`, `call_before_hello_is_rejected`.
- [ ] **Step 2:** Run → FAIL. Implement frame types and the handshake state machine (pure, no sockets).
- [ ] **Step 3:** Run → PASS. Commit.

### Task 12: WebSocket server

**Files:** Create `crates/hmux-daemon/src/server.rs`.

**Interfaces:**
- Consumes: `hmux_runtime::api::{dispatch, ApiCtx}`, `EventBus`, `PtyOut`.
- Produces: `pub fn serve(ctx: ApiCtx, bind: SocketAddr, token: String) -> io::Result<ServerHandle>`; `ServerHandle::addr()`, `::shutdown()`. Refuses a non-loopback `bind` with an error.

- [ ] **Step 1:** Tests (real loopback sockets): `refuses_non_loopback_bind`; `call_get_state_round_trips`; `two_clients_both_receive_events`; `slow_client_is_dropped_not_blocking` (bounded per-client queue; overflow closes that client only).
- [ ] **Step 2:** Run → FAIL. Implement thread-per-connection with `tungstenite`; per-client bounded `mpsc` for events and pty frames.
- [ ] **Step 3:** Run → PASS. Commit.

### Task 13: Token file and `hmux-daemon serve`

**Files:** Create `crates/hmux-daemon/src/{main.rs,token.rs}`.

**Interfaces:**
- Produces: `pub fn load_or_create_token(dir: &Path) -> io::Result<String>` (256-bit random, hex, file `0600`, created atomically); CLI `hmux-daemon serve [--port N] [--state-dir P]` (default port stored in state dir; prints `listening 127.0.0.1:PORT` and token file path).

- [ ] **Step 1:** Tests: `token_file_is_0600`, `token_is_stable_across_restarts`, `token_file_with_loose_mode_is_tightened_or_rejected`.
- [ ] **Step 2:** Run → FAIL; implement; run → PASS.
- [ ] **Step 3:** Headless wiring in `main.rs`: build `CoreState`/`AppState` as `src-tauri/src/lib.rs` does (flavour, paths, store, tmux, hook socket, runtimes), with a no-op notifier and no window. Reconcile existing tmux sessions on start.
- [ ] **Step 4:** Commit.

### Task 14: End-to-end harness

**Files:** Create `crates/hmux-daemon/tests/e2e.rs`.

- [ ] **Step 1:** Test `daemon_end_to_end`: spawn the binary with a temp state dir and a unique tmux socket; connect; `Hello`; call create-workspace, create terminal agent; `PtyOpen`; send `echo hi\n`; assert bytes contain `hi`; kill the client; reconnect; `get_state` shows the agent still running (**restart case**: kill and restart the daemon process, agent re-adopted, no duplicate).
- [ ] **Step 2:** Run → FAIL until wired; fix; PASS. Commit.
- [ ] **Step 3:** Run the Claude-tab path with the existing ACP mock (see `acp_runtime/tests.rs`) over the daemon to prove chat events stream.

---

## Phase 3: App connects to a remote

Detailed steps for Phase 3 and 4 are refined after Phase 2 lands, because the exact method and event names come from Tasks 4–10. Deliverables and checks are fixed now.

### Task 15: Transport interface in the UI

**Files:** Create `ui/src/app/{transport.ts,transport-tauri.ts,transport-ws.ts}`; modify `api.service.ts`, `api.provider.ts`, mock.

**Interfaces:** `interface Transport { call<T>(method: string, args: object): Promise<T>; on(event: string, cb: (data: unknown) => void): Promise<() => void>; openPty(agentId: string, cols: number, rows: number, onBytes: (b: Uint8Array) => void): Promise<PtyHandle>; state$: Observable<'connected'|'reconnecting'|'offline'> }`.

- [ ] Tests (`transport-ws.spec.ts` with a fake WebSocket): handshake sends `Hello`; version mismatch surfaces the server message; reconnect with backoff re-subscribes and refetches; pty bytes are delivered once in order across a reconnect. Existing `api.service.spec.ts` unchanged and green.

### Task 16: Remotes, tunnel and routing

**Files:** Create `src-tauri/src/{remotes.rs,ssh_tunnel.rs}`, `ui/src/app/remotes.service.ts`.

**Interfaces:** `Remote { id, name, ssh_host, ssh_user?, daemon_port, token_ref }` stored in local settings (token in macOS Keychain, not plaintext). `ssh_tunnel::open(remote) -> Tunnel { local_port, status }` spawns `ssh -N -L 127.0.0.1:<free>:127.0.0.1:<daemon_port>` with `ServerAliveInterval`, restarts on exit. Every workspace carries a `connection_id` (`local` or a remote id); `HmuxApi` picks the transport by it.

- [ ] Tests: tunnel argv is built correctly (no shell, host validated), tunnel restart on exit, workspace routing picks the right transport, a dead remote does not affect local workspaces.

### Task 17: Connect UI and client-side concerns

- [ ] Settings → Remotes: add/edit/remove, test connection, status chip per remote in the workspace list (connected / reconnecting / offline).
- [ ] Daemon method `fs_list(path)` and a remote folder browser replacing the native picker for remote workspaces; "reveal in Finder" hidden for remotes.
- [ ] Remote `AgentToast`/done events fire the **local** notification and sound while a client is connected.
- [ ] Tests: spec per component; QA run via the `hmux-qa` agent (`docs/qa/AGENT.md`) against a local daemon.

---

## Phase 4: Server operations

### Task 18: Install, service, docs

**Files:** Create `crates/hmux-daemon/src/service/{hmux-daemon.service,com.hmux.daemon.plist}`, `scripts/install-daemon.sh`, `docs/remote-daemon.md`.

- [ ] `install-daemon.sh` copies the binary, writes the unit (systemd user unit with `Restart=always`, launchd agent with `KeepAlive`), enables linger on Linux so it runs at boot without a login, prints the token path.
- [ ] Doc covers: first-run sign-in to Claude and Cursor on the server, connecting from the app, upgrading the daemon (stop, replace, start; agents survive because they run in tmux), troubleshooting version mismatch.
- [ ] Release workflow builds `hmux-daemon` for `x86_64`/`aarch64` Linux and macOS; CI jobs watched to completion.
- [ ] Run the e2e on a real Linux box or container before release.

---

## Self-review

- Spec coverage: runtime extraction (T1–3), one code path (T3–9), daemon headless (T13), SSH-only access and loopback bind (T12, T16), reconnect/catch-up (T15), remote picker/clipboard/notifications (T17), login and install (T18), two-client behaviour (T12 test), alerts-while-disconnected non-goal (not built). Spec open question (Linux) answered by Global Constraints.
- Decisions made here, not in the spec: blocking `tungstenite` instead of tokio; token in Keychain; protocol handshake (spec silent, added from Review Focus); daemon binary named `hmux-daemon`.
- Known risk: Task 2 and Tasks 4–9 are large moves. Mitigation: one module or domain per commit, tests green after each.
