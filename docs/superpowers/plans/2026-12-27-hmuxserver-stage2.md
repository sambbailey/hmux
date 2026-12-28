# hmuxserver, stage 2 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Make the background server do everything the app's own runtime does today, then switch dev and prod to it.

**Architecture:** hmux QA stays the test bed: its app is a client of a bundled `hmux-daemon` that SMAppService runs. Part 1 closes the gaps between that client and a normal hmux, with no new UI. Part 2 adds stopping, opening the app when an agent needs the owner, and the new UI. Part 3 switches dev, then prod.

**Tech Stack:** Rust 1.100, Tauri 2.12, tungstenite 0.26, `objc2-service-management` 0.3, Angular, vitest.

**Spec:** `docs/superpowers/specs/2026-12-27-hmuxserver-design.md`. Results so far: `docs/qa/2026-12-27-hmuxserver-proof.md`.

## The parts

| Part | Works by itself as | Detail |
|---|---|---|
| **1. QA is a full client** (Tasks 1 to 8) | hmux QA on its server behaves like a normal hmux | Full, below |
| **2. Stop, alerts while closed, new UI** | The complete feature, in QA only | Outline; its own plan after Part 1 |
| **3. The switch** | Dev, then prod, on the server | Outline; its own plan after Part 2 |

Task 1 is built before the owner reads the rest, and depends on nothing else here.

## What reaches prod, and when

No task in Part 1 or 2 runs a server in prod. Prod changes only when this branch is merged **and** a new prod build is installed or released. These parts of it would then be in that build:

| From | Change in prod before the switch |
|---|---|
| Stage 1 (already on the branch) | Data-folder lock, earlier hook socket, command guard, one `server_connection` question at load, wider CSP |
| Task 1 | The UI repeats which tab is in front when a remote reconnects |
| Task 4 | Startup steps move into shared code; behaviour must stay the same. **The one to review hardest** |
| Task 5 | The UI repeats dark mode and the usage card when a remote reconnects |
| Task 6 | Finder, commands file and ticket files open from async commands |
| Task 7 | Remote terminals: a refused one fails alone and is not asked for again |
| Tasks 1, 2, 5, 6, 7 | Daemons on remote servers get the shared changes with their next release |
| Part 3 | **The switch itself** |

## Global Constraints

- Prod and dev keep running the runtime in the app until Part 3. Client mode stays compiled only with the `qa` feature on macOS.
- Agents and tests never launch, quit or force quit an app, never run `launchctl`, `scripts/qa-server.sh` or `hmux-daemon` by hand, and never use the tmux sockets `hmux`, `hmux-dev` or `hmux-qa`. Steps marked **(owner)** are done by the lead with the owner.
- Tests use their own `HOME`, data folder and tmux socket.
- The server listens on 127.0.0.1 only. The token is never logged, printed or put in a plist.
- Ports: prod 47600, dev 47601, QA 47602, test runs 47603. Label: `<app id>.server`.
- The app opens no store, board or tmux in client mode (`client_mode_never_opens_the_data` checks it).
- No new or changed UI in Part 1. New UI waits for the design gate in Part 2.
- `PROTOCOL_VERSION` stays 1: every change here only adds frames or optional fields, and a daemon that doesn't know a frame answers `invalid_frame` and carries on.
- The bundled plist does not change after this stage: launchd may keep using the old one until the agent is registered again.
- Work in `.worktrees/hmuxserver`, branch `feat/hmuxserver`. No merge, push or release without the owner.

## Review Focus

- Two quick tab switches must not reach the server in the wrong order: today each call runs on its own thread (Task 1).
- The page reloads and its old connection ends after the new one has reported: the new report must stay (Task 1).
- The app can't get the server to its own version: it must ask once, not restart it in a loop (Task 2).
- `launchctl print` fails for a reason other than "no such job": a running server must not be registered again (Task 3).
- The server starts while the window waits on an error: the window must recover by itself (Task 7).

---

# Part 1: QA is a full client

### Task 1: Window focus

Fixes what the owner saw three times in hmux QA: the green dot of a finished agent stays after its tab is opened, and banners and sounds come for the agent on screen. The server never hears that the window is active, so it treats every alert as "nobody is looking".

**Files:**
- Modify: `crates/hmux-daemon/src/protocol.rs`, `host.rs`, `server.rs` (`act`, `connection`)
- Modify: `src-tauri/src/server_link.rs`, `src-tauri/src/lib.rs` (`startup_client`, `on_window_event`), `src-tauri/src/lifecycle.rs`, `src-tauri/src/tauri_host.rs`
- Modify: `ui/src/app/pane-focus.ts`, `ui/src/app/app.component.ts`
- Test: `crates/hmux-daemon/tests/server.rs`, `server_link.rs`, `ui/src/app/pane-focus.spec.ts` (new), `app.component.spec.ts`

**Interfaces:**
- Consumes: `AppState::{set_app_active, set_focused_agent, set_overlay_open}`, `hooks_runtime::handle_msg_with`, `notify::{set_alert_sound, play_alert_sound}`.
- Produces:
  - `ClientFrame::AppActive { active: bool }`, on the wire `{"type":"app_active","active":true}`. No reply.
  - `DaemonHost::report_active(&self, conn: u64, active: bool)`, `DaemonHost::report_view<R>(&self, conn: u64, f: impl FnOnce() -> R) -> R`, `DaemonHost::connection_ended(&self, conn: u64)`.
  - `Link::set_active(&self, active: bool)`, passed through by `Client::set_active`; `LinkEvent::Sound`.
  - `lifecycle::window_active(app: &AppHandle) -> bool`: visible and focused.
  - `repeatPaneFocus(api: FocusApi): void` in `pane-focus.ts`.

- [ ] **Step 1: Write the failing server tests** in `tests/server.rs`. Give `fx()` a `HubNotifier` on the host's own hub (`DaemonHost::with_hub`) in place of `NoNotify`, so banners reach clients. Helpers:

```rust
/// A Claude tab that is working.
fn running_agent(f: &Fx) -> String {
    let mut store = f.host.state().store.lock().unwrap();
    let ws = store.workspaces[0].id.clone();
    let id = store.add_agent(&ws, None, AgentKind::Claude).unwrap();
    store.agent_mut(&id).unwrap().status = Status::Running;
    id.0
}

fn hook(f: &Fx, agent: &str, event: HookEvent) {
    let msg = HookMessage {
        agent_id: agent.into(), event, ts_ms: 1, pane: None, sub: None, origin: None,
    };
    handle_msg_with(&f.host.state().core, msg, &mut AppSink(f.host.clone()), &|_| true);
}

/// Every event sent before the answer to a `get_state` made now.
fn events(c: &mut Client) -> Vec<(String, Value)>;

fn status(f: &Fx, agent: &str) -> Status;
```

```rust
#[test]
fn opening_a_finished_agents_tab_clears_its_dot() {
    let f = fx();
    let a = running_agent(&f);
    let (mut link, mut page) = (Client::connect(f.handle.addr()), Client::connect(f.handle.addr()));
    link.hello();
    page.hello();
    page.send(ClientFrame::Subscribe);
    link.send(ClientFrame::AppActive { active: true });
    link.call(1, "get_state", json!({}));
    hook(&f, &a, HookEvent::Stopped { last_message: None });
    assert_eq!(status(&f, &a), Status::Done, "nobody was looking at it");
    events(&mut page);
    page.call(2, "set_focused_agent", json!({ "agentId": a }));
    assert_eq!(status(&f, &a), Status::Idle);
}

#[test]
fn the_agent_on_screen_raises_no_banner_and_no_sound() {
    let f = fx();
    let a = running_agent(&f);
    let (mut link, mut page) = (Client::connect(f.handle.addr()), Client::connect(f.handle.addr()));
    link.hello();
    page.hello();
    page.send(ClientFrame::Subscribe);
    link.send(ClientFrame::AppActive { active: true });
    link.call(1, "get_state", json!({}));
    page.call(1, "set_focused_agent", json!({ "agentId": a }));
    hook(&f, &a, HookEvent::PermissionRequested { tool_name: "Bash".into() });
    hook(&f, &a, HookEvent::PromptSubmitted);
    hook(&f, &a, HookEvent::Stopped { last_message: None });
    let seen = events(&mut page);
    assert!(!seen.iter().any(|(e, _)| e == "remote-banner" || e == "agent-toast"), "{seen:?}");
    assert_eq!(status(&f, &a), Status::Idle, "no green dot either");

    // The same ask with the window in the background does raise one.
    link.send(ClientFrame::AppActive { active: false });
    link.call(2, "get_state", json!({}));
    hook(&f, &a, HookEvent::PermissionRequested { tool_name: "Bash".into() });
    assert!(events(&mut page).iter().any(|(e, _)| e == "remote-banner"));
}
```

  And these, with the same helpers:
  - `a_dropped_connection_brings_the_banners_back`: active and in front as above, then drop `link`; within 5 s `view.app_active` is false and the next ask gives a `remote-banner`. In a second run drop `page` instead: within 5 s `view.focused_agent` is `None`, `view.overlay_open` is false, and a `Done` agent stays `Done`.
  - `an_old_connection_does_not_clear_the_next_ones_report`: connection 1 reports active and an agent in front, connection 2 reports the same, connection 1 drops; after 500 ms both are still set.
  - `tab_switches_are_taken_in_order`: 200 times send `set_focused_agent` null and then the agent without waiting for answers; after the last answer `view.focused_agent` is the agent.

- [ ] **Step 2: Write the failing link tests** in `server_link.rs`. Make the stand-in `Server` keep the frames it gets in `received: Mutex<Vec<ClientFrame>>` and accept `AppActive`.
  - `tells_the_server_whether_the_window_is_active`: `AppActive { active: false }` arrives after the first `Up`; `set_active(true)` arrives within 500 ms; setting the same value again sends nothing; after a server restart the current value is sent again.
  - `a_toast_with_a_sound_becomes_a_sound`: an `agent-toast` event with `"sound": true` gives `LinkEvent::Sound`, with `false` gives nothing.
- [ ] **Step 3: Write the failing UI tests.**
  - `pane-focus.spec.ts`: after `claimPaneFocus(api, 'a1')`, `repeatPaneFocus(api)` sends `a1` again; after `releasePaneFocus(api, 'a1')` it sends nothing.
  - `app.component.spec.ts`, `a_resync_repeats_what_is_on_screen`: with the board open and `claimPaneFocus(h.api, 'a1')` called, `h['resync']({})` calls `setOverlayOpen(true)`, and that call comes before `setFocusedAgent`.
- [ ] **Step 4: Run them.** `cargo test -p hmux-daemon --test server`, `cargo test -p hmux --features qa server_link`, `npm --prefix ui test -- --watch=false`. Expected: the new tests FAIL.
- [ ] **Step 5: Implement the server side.**
  - `act` runs `AppActive`, and calls to `set_focused_agent` and `set_overlay_open`, on the connection's own thread, in the order they came. All other calls keep their own thread.
  - `DaemonHost` remembers which connection last reported "active" and which last reported the view, under one mutex held while the report is applied.
  - `connection_ended` clears only what that connection reported last. For the view, clear the agent first and the overlay second: the other way round would mark the agent as looked at.
  - `window_active()` stays `None`, so `refresh_app_active` leaves the reported value alone.
- [ ] **Step 6: Implement the app side.**
  - The link sends `app_active` once it is up and whenever the value differs from the last one sent on this connection.
  - `on_window_event` passes `Focused` to `Client::set_active`. A thread also reads `window_active` every second and passes it on, because no focus event comes when the window is already active at launch. It must not be the link's thread, which may never wait for the main thread.
  - On `LinkEvent::Sound`, set the alert sound from the settings, as for banners, and play it. Without this, an alert for another tab would be silent once the window counts as active.
- [ ] **Step 7: Implement the UI side.** `onResync` calls `setOverlayOpen` with the current value, then `repeatPaneFocus`, then `refetch`.
- [ ] **Step 8: Run** the Step 4 commands, then `cargo test --workspace`, `cargo test -p hmux-daemon --features qa` and `cargo clippy -p hmux --features qa --all-targets -- -D warnings`. Expected: PASS.
- [ ] **Step 9: Update** "Known gaps" in the proof doc: remove window focus, the green dot and in-app sounds; keep dark mode. Commit `fix(qa): the server knows which agent is on screen`
- [x] **Step 10 (owner): Try it in hmux QA.** Build and install, run `scripts/qa-server.sh restart` once so the new server runs, then check:
  1. An agent finishes in another tab: green dot, in-app toast with sound. Opening its tab clears the dot.
  2. An agent finishes, or asks for permission, in the tab on screen: no banner, no sound.
  3. The same with another app in front: a banner.
  4. Restart the server with an agent on screen and repeat 2.

**Reaches prod builds:** only the UI repeat in Step 7. Prod's own runtime never signals a resync, so it runs there only when a remote reconnects.

### Task 2: Version and exit requests

**Files:**
- Create: `crates/hmux-core/src/build_id.rs`
- Modify: `crates/hmux-daemon/src/protocol.rs`, `server.rs`, `run.rs`, `main.rs`; `src-tauri/src/server_link.rs`; `src-tauri/src/updater.rs` (`parse_version` becomes `pub(crate)`)
- Test: beside each, `tests/server.rs`, `tests/e2e.rs`

**Interfaces:**
- Produces:
  - `ClientFrame::Control { token: String, ask: Ask }` with `enum Ask { Version, Exit }`, answered before or after `hello` by `ServerFrame::Control { version: String, protocol: u32, build: String }`. **This shape never changes again**, whatever happens to the rest of the protocol.
  - `hmux_core::build_id::of(exe: &Path) -> io::Result<String>`: `"<size>-<mtime in whole seconds>"`. The server reads its own at start, before the file can be replaced.
  - `server_link::verdict(mine: (&str, &str), theirs: (&str, &str), asked: bool) -> Verdict`, the pairs being version and build, with `enum Verdict { Use, Restart, Newer, StillOlder }`.
  - `Running::wait(self)`: blocks until an exit is asked for, then detaches panes and Claude tabs as the app does on quit.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn an_older_server_is_restarted_once_and_a_newer_one_never() {
    let v = |mine, theirs, asked| verdict(mine, theirs, asked);
    assert_eq!(v(("0.5.0", "b"), ("0.5.0", "b"), false), Verdict::Use);
    assert_eq!(v(("0.5.0", "b"), ("0.4.9", "a"), false), Verdict::Restart);
    assert_eq!(v(("0.5.0", "b"), ("0.4.9", "a"), true), Verdict::StillOlder);
    assert_eq!(v(("0.5.0", "b"), ("0.5.1", "c"), false), Verdict::Newer);
    // A rebuild with the same version (dev, QA).
    assert_eq!(v(("0.5.0", "b"), ("0.5.0", "a"), false), Verdict::Restart);
    assert_eq!(v(("0.5.0", "b"), ("0.5.0", "a"), true), Verdict::Use);
}
```

  - `protocol.rs`, `control_needs_only_the_token`: answered before `hello` and after it; a wrong token gives `unauthorized` and closes, and does not exit.
  - `protocol.rs`, `the_control_frames_are_spelled_out`: compare both with literal JSON strings, so a rename fails.
  - `build_id.rs`: a copy that keeps its mtime has the same id; other content does not.
  - `e2e.rs`, `a_daemon_asked_to_exit_leaves_its_agents`: start with one shell agent, send `exit`; the process ends with status 0 within 5 s; a new daemon on the same folder has the agent, with the same pane pid.
  - `server_link.rs`: against a stand-in with an older version, the link sends `exit` exactly once and is `Up` with the new one; against a newer one it sends neither `exit` nor `hello`, and `Client::connection` returns its error at once instead of after 15 s.
- [ ] **Step 2: Run** `cargo test -p hmux-core build_id`, `cargo test -p hmux-daemon`, `cargo test -p hmux --features qa server_link`. Expected: FAIL.
- [ ] **Step 3: Implement.** The link asks for the version first on every connection and says `hello` only after `Use`. Its own pair is `CARGO_PKG_VERSION` and the build id of the `hmux-daemon` beside the app. "Asked" lasts for one run of the app. After asking it keeps trying as for any lost server. A server built before this task answers `invalid_frame`: log that it needs `scripts/qa-server.sh restart` once. Only QA has such servers. The two errors, until the design gate sets the wording:
  - `The hmux server (<theirs>) is newer than this app (<mine>). Open the newer hmux.`
  - `The hmux server is still version <theirs>; this app is <mine>.`
- [ ] **Step 4: Run** the Step 2 commands. Expected: PASS.
- [ ] **Step 5: Commit** `feat(server): version and exit requests; the app restarts an older server`

**Reaches prod builds:** no. Remote daemons answer the new frame after their next release; nothing asks them.

### Task 3: Installing the server without gaps

The four points left from the review of the SMAppService fix, and the end of the second install method.

**Files:**
- Modify: `src-tauri/src/server_agent.rs`, `src-tauri/src/server_link.rs` (`choose_mode`, `switch`, `install`), `scripts/qa-server.sh`

**Interfaces:**
- Produces: `Launchctl::loaded(&self, label: &str) -> anyhow::Result<bool>`: exit status 113 ("could not find service") is `false`, any other failure an error.

- [ ] **Step 1: Write the failing tests**, with the existing fakes:
  - `an_unreadable_launchd_leaves_the_registration_alone`: Enabled, and `loaded` errs: `register` returns an error and calls neither `register` nor `unregister`.
  - `a_refused_unregister_still_registers`: Enabled without a job, `unregister` refused: `register` is called, and the result is `Ok` if the job then appears.
  - `a_first_registration_waits_for_its_job`: NotRegistered, and the job never appears: the "still not loaded" error.
  - `the_plist_method_is_for_test_runs`: `HMUX_QA_SERVER=plist` without `HMUX_DATA_DIR` is refused with a message naming `smapp`. A remembered `plist` starts as `smapp` and removes the old plist first.
  - Change `smapp_refuses_a_test_run` to check a function that takes the `Service`, so that no test reaches the real one.
- [ ] **Step 2: Run** `cargo test -p hmux --features qa server_`. Expected: FAIL.
- [ ] **Step 3: Implement.** The branch of `switch` that goes from smapp to plist goes away, and with it the failed removal that was never retried. `qa-server.sh open plist` prints that the method is for test runs only.
- [ ] **Step 4: Run** Step 2 again and `shellcheck scripts/qa-server.sh`. Expected: PASS, no warnings.
- [ ] **Step 5: Commit** `fix(qa): install the server only when launchd is sure it is gone`

**Reaches prod builds:** no.

### Task 4: The server does the app's startup work

**Files:**
- Move: `src-tauri/src/keep_awake.rs` to `crates/hmux-runtime/src/keep_awake/hold.rs` (`keep_awake.rs` becomes `keep_awake/mod.rs`)
- Modify: `crates/hmux-runtime/src/boot.rs`, `crates/hmux-runtime/Cargo.toml` (`objc2`, `objc2-foundation`, macOS only), `crates/hmux-daemon/src/run.rs`, `main.rs`, `src-tauri/src/lib.rs`
- Test: `boot.rs`, `run.rs`, `tests/e2e.rs`

**Interfaces:**
- Produces:
  - `Options.local: bool`: true with `--local`, or when the binary is in `<name>.app/Contents/MacOS`. Only a local server does the work below, so a daemon on a remote server doesn't change. No plist change is needed.
  - In `boot.rs`: `migrate_data(flavor: Flavor, overridden: bool) -> Vec<String>`; `open_tmux(paths: &Paths, flavor: Flavor, socket_override: Option<OsString>) -> anyhow::Result<Tmux>`; `claude_setup(flavor: Flavor, paths: &Paths, settings: &Settings, exe_dir: &Path)`, which links the `hmux` command, installs the hooks, repairs the status line and applies the skill, logging failures and never failing.
  - `keep_awake::hold::start<H: Host>(host: H)`.

- [ ] **Step 1: Write the failing tests**
  - `run.rs`, `local_is_the_flag_or_the_app_bundle`: `/A/hmux.app/Contents/MacOS/hmux-daemon` is local, `/usr/local/bin/hmux-daemon` is not, and is with `--local`.
  - `run.rs`: `default_data_dir_follows_the_feature` passes with `HMUX_DATA_DIR` set in the shell. Let the function take the variable's value.
  - `boot.rs`, `an_overridden_folder_is_never_migrated`.
  - `boot.rs`, `claude_setup_links_the_command`: with fake sidecars, `<data>/bin/hmux` points at the `hmux-cli` beside them; a missing sidecar is not an error.
  - `e2e.rs`, `a_local_daemon_sets_up_the_command`: with `--local` and a fake `hmux-cli` beside a copy of the binary, the link exists; without `--local` it doesn't.
  - `lib.rs`, `app_and_server_share_the_startup_steps`: `startup` and `run.rs` both call `boot::open_tmux` and `boot::claude_setup`, and neither calls `cli_link::`, `statusline_setup::` or `claude_skill_setup::` itself.
- [ ] **Step 2: Run** `cargo test -p hmux-runtime boot` and `cargo test -p hmux-daemon`. Expected: FAIL.
- [ ] **Step 3: Implement.** Order in the server: `migrate_data`, `claim`, everything else. The app calls the same functions at the same points as today; in client mode it calls none of them.
- [ ] **Step 4: Run** `npm test`, and clippy for `hmux` with no feature, `dev` and `qa`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(server): the local server sets up Claude Code and keeps the Mac awake`

**Reaches prod builds: yes.** Prod's startup now runs through the shared functions. Compare the log lines of a start before and after: same lines, same order.

### Task 5: Dark mode, theme and the usage card

**Files:**
- Modify: `crates/hmux-daemon/src/server.rs`, `host.rs`; `src-tauri/src/server_link.rs`, `src-tauri/src/lib.rs`; `ui/src/app/app.component.ts`, `ui/src/app/usage-meter.component.ts`
- Test: `tests/server.rs`, `server_link.rs`, the two UI specs

**Interfaces:**
- Consumes: `report_view` and `connection_ended` from Task 1.
- Produces: `LinkEvent::Settings(Settings)`, from the server's `settings-changed`.

- [ ] **Step 1: Write the failing tests**
  - `tests/server.rs`, `a_dropped_connection_closes_the_usage_card`: after `set_usage_card_open` true, dropping the connection makes the poller's card closed within 5 s. An old connection ending doesn't close a newer one's.
  - `server_link.rs`: a `settings-changed` event gives `LinkEvent::Settings` with its theme; data that doesn't parse gives nothing.
  - UI: a resync sends `setSystemDark` and `setUsageCardOpen` again with their current values.
- [ ] **Step 2: Run** the Step 4 commands of Task 1. Expected: the new tests FAIL.
- [ ] **Step 3: Implement.** `set_usage_card_open` joins the calls handled in order. On `Settings` the app sets the alert sound and calls `window_theme::apply` on the main thread without waiting for it. Dark mode is not cleared on a drop: the last known value is the best guess.
- [ ] **Step 4: Run** them again. Expected: PASS.
- [ ] **Step 5: Commit** `feat(server): dark mode, theme and the usage card follow the app`

**Reaches prod builds:** the two UI repeats, as in Task 1.

### Task 6: Finder, commands file, ticket files and remote banners

**Files:**
- Modify: `crates/hmux-runtime/src/api/mod.rs`, `api/workspaces.rs`; `src-tauri/src/server_link.rs`, `commands.rs`, `ticket_cmds.rs`, `command_guard.rs`, `api_coverage.rs`

**Interfaces:**
- Produces:
  - API methods that return a path: `workspace_path` and `commands_file` (`WorkspaceIdArgs`; the second creates the file when it is missing), and the existing `ticket_file_path` and `ticket_mock_path`.
  - `Link::call(&self, method: &str, args: Value, wait: Duration) -> Result<Value, String>`; it errs at once when the link is down.
  - `commands::path_from_runtime(app: &AppHandle, method: &str, args: Value) -> Result<PathBuf, String>`: the app's own runtime when there is one, else `Link::call` with 5 s.

- [ ] **Step 1: Write the failing tests**
  - `api/tests.rs`: each method returns the path for a known id and an error for an unknown one; `commands_file` creates `.hmux/commands.json`.
  - `server_link.rs`: two overlapping `Link::call`s each get their own answer, also when the answers come in the other order; an error answer comes back as its message; a dropped link ends a waiting call with an error; the needs-you count is only read from `get_state` answers.
  - `command_guard.rs`: `reveal_workspace`, `edit_commands_file`, `ticket_open_file` and `ticket_open_mock` are allowed with a runtime or with a client, and refused with neither.
  - `api_coverage.rs`: the four path methods are listed as used by the app and not by the UI.
  - `commands.rs`: `show_banner` without an `AppState` reaches the client's notifier. By reading, a remote's banner already works in client mode although the proof doc lists it as a gap; this test decides.
- [ ] **Step 2: Run** `cargo test -p hmux-runtime api` and `cargo test -p hmux --features qa`. Expected: FAIL.
- [ ] **Step 3: Implement.** The four commands become async, so the main thread never waits for the server. The app opens what the server names; it does not look for the file itself.
- [ ] **Step 4: Run** Step 2 again, and `cargo test -p hmux`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(server): open folders and files the server names`

**Reaches prod builds:** yes, the four commands run off the main thread there too.

### Task 7: Connections that recover

**Files:**
- Modify: `crates/hmux-daemon/src/protocol.rs`, `server.rs`; `ui/src/app/transport-ws.ts`, `transport-server.ts`
- Test: `tests/server.rs`, `transport-ws.spec.ts`, `transport-server.spec.ts`

**Interfaces:**
- Produces: `ServerFrame::Error` gets `stream: Option<u32>`, left out when `None` and set on every `pty_failed`.

- [ ] **Step 1: Write the failing tests**
  - `tests/server.rs`: a `pty_open` for an unknown agent gives `pty_failed` with `stream` set to its id.
  - `transport-ws.spec.ts`: with two opens waiting, `pty_failed` for the second rejects only that one. Without `stream` (an older remote daemon) all waiting opens are rejected, as today.
  - `transport-ws.spec.ts`: a terminal refused when it is asked for again after a reconnect is not asked for after the next one.
  - `transport-server.spec.ts`, `recovers_by_itself_after_a_failed_ask`: the first ask is rejected and nothing else is called; the next ask comes 2 s later; once it succeeds `resync$` fires once.
- [ ] **Step 2: Run** `cargo test -p hmux-daemon --test server` and the UI suite. Expected: FAIL.
- [ ] **Step 3: Implement.** After a failed ask, `LocalTransport` asks again every `ASK_EVERY_MS` until it gets an answer. The resync refetches, which clears "Could not load workspaces". This is the open question from check f: switch the login item on again and the window recovers without a restart.
- [ ] **Step 4: Run** them again. Expected: PASS.
- [ ] **Step 5: Commit** `fix: a refused terminal fails alone; the window recovers when its server comes up`

**Reaches prod builds:** yes, for terminals on remotes.

### Task 8: The checks still open **(owner)**

**Files:**
- Modify: `docs/qa/2026-12-27-hmuxserver-proof.md`, `scripts/qa-server.sh`, `src-tauri/src/lifecycle.rs` (one log line)

- [ ] **Step 1: Make check 6 readable afterwards.** `refresh_counts` logs `badge <count>` when the count changes, so nobody has to watch for it. In `qa-server.sh`: `status` carries on when the server ends while it is being read, and `close-tabs` succeeds when tmux ends as soon as its last tab closes. In the doc: "LATER than the server" is also untrue after extra checks e and g.
- [ ] **Step 2: Run the full suite** (`npm test`, clippy, fmt, `shellcheck`). Expected: PASS. Commit `chore(qa): check 6 can be read from the logs`
- [ ] **Step 3 (owner): Install the new build** and repeat Task 1's four tries. Then try Finder, the commands file, a ticket file, a theme change, and `hmux` inside a new agent. Then build and install once more with another `HMUX_QA_BUILD` and open the app without restarting the server: the server must restart by itself, with the agents kept. (The first install needs `qa-server.sh restart`, see Task 2.)
- [ ] **Step 4 (owner): Check 6 in full.** Turn off Sleep focus, set the agent to ask before commands, start the two sleeps from the doc, hide the window, and leave it for 10 minutes or more. Nobody has to wait beside it. Passes when `needs_you` in `events.log`, `banner posted` in `app.log` and `badge 1` in `app.log` are within 5 s of each other, and the owner sees both on return.
  If they are late, the client holds an `NSProcessInfo` activity (`UserInitiatedAllowingIdleSystemSleep`) while its window is hidden, and the check is repeated. **Prod does not switch until this passes.**
- [ ] **Step 5 (owner): Check 4, log out and in.** It ends prod's agents too, so the owner picks the moment. Steps and pass rule are in the proof doc. If it was done before this task, only copy the result.
- [ ] **Step 6: Write down the results** and commit `docs(qa): hidden window and login checks`

Part 1 is done when Steps 3 to 5 pass. If check 4 fails, stop and go back to the owner: running after a login is a goal of the spec.

---

# Part 2: Stop, alerts while closed, new UI (outline)

Its own plan: `2026-12-28-hmuxserver-stage2-part2.md`. QA only.

**Gate: design first.** Before any UI code in this part, draw a design canvas with options for all of these, following `docs/design/DESIGN.md`, and get the owner's pick. It can be drawn while Part 1 is being built.
- "Starting hmux…", and what shows while the app reconnects.
- The start error, full screen, with the reason, the log and Retry. Reasons: switched off in Login Items (with a button that opens those settings; today this appears above the first-run "Choose folder" card), port taken by another program (named), no answer, server newer than the app, server that stays older.
- "Stop hmux and all agents…" in the menu bar menu, and its confirmation with the number of working agents.
- The one-time alert on the first quit.

1. **Stop, in the server.** A `stop_all` request writes a "stopped" mark to the data folder first, so a crash half-way revives nothing. It stops every agent the way the owner's own Stop does (`api::stop_agent`), which already blocks a ticket as stopped by the owner, and it stops creating scheduled tickets. The app then unregisters the login item. Tests: after Stop and reopening, no agent or ticket starts by itself, conversations can be resumed, and each overdue schedule makes at most one ticket.
2. **Opening the app when an agent needs the owner.** The server decides, only when no app is connected, not within a grace period after its own start or an update, and never after Stop. It opens the app hidden (`open -g -b <app id> --args --background`) and keeps the alert until the app says it was shown; it drops the alert if the agent no longer needs the owner. `hmux-hook` opens the app itself whenever the socket is down, which includes every server restart, so it must stop doing that for agents of a server and keep doing it for prod until the switch. Tests are the spec's "App closed" line, for terminal tabs, chat tabs and tickets.
3. **Build the picked UI**, matching the canvas and looked at in the browser mock before it is called done. Reasons travel as a code plus text, not as text the UI has to read.
4. **Try it in QA (owner):** Stop and reopen, an ask with the app quit, the item switched off, the port taken.

# Part 3: The switch (outline)

Gets its own plan after Part 2. In this order:

1. **QA driver and `e2e-qa.sh` through the server.** The QA server passes `qa.*` on to the connected app. Test runs keep their own server (plist method, port 47603, label `….server.test`), with their own data folder and tmux socket, and remove it at the end.
2. **Client mode for every macOS build**, switched on per flavour, still only on for QA. Known traps:
   - Plists, `externalBin` and signing for dev and prod, also in `release.yml`. `copy-hook.sh` builds the daemon only when `HMUX_DAEMON_FEATURES` is not empty, and prod has no feature.
   - `migrate_data_dir` does nothing once the new folder exists, so a client that writes its log there first would hide a Mavvy or Agmen user's data. The client creates nothing in the folder before the server is up.
   - `HMUX_AUTOTEST_*` variables don't reach a server that launchd starts (`e2e-phase1.sh`).
   - "Could not start" texts say "hmux QA" today.
   - Check that an update of the bundled server is picked up without registering again.
   - The app's own runtime stays for Linux builds.
3. **QA for a day (owner):** app closed with an hourly schedule, Dock Force Quit, reboot, update through `HMUX_PREVIEW_UPDATE`, Stop.
4. **Dev (owner):** switch the dev build and use it for normal work.
5. **The owner's own hmux. This is where prod changes for the first time.** Before it: checks 4 and 6 have passed, the previous `hmux.app` is kept, and `store.json`, `hmux.db` and `settings.json` are copied. Going back: "Stop hmux and all agents…", then open the kept app. Prove that way back in QA first, with the previous version on the same data.
6. **Release**, only after the owner has used step 5 and says so. The notes give the going-back order, and say that Force Quit still ends agents until tmux next restarts.

---

## For the owner to decide

None of these blocks Task 1.

1. **Does a finished agent open a closed hmux?** The spec says "for the same events as today" but also "a finished agent doesn't". Today a finished terminal agent does open it. *Recommended: no, only an agent or ticket that needs you.* Needed before Part 2.
2. **macOS 13 or later.** The chosen method needs it, and with no fallback hmux would not run at all on older systems. Today's app has no such minimum. *Recommended: require 13 from the switch on, and say so in the release notes.* Needed before Part 3.
3. **When this branch goes into master.** Merging early puts the changes in "What reaches prod" into the next prod build, while prod still runs without a server. *Recommended: merge after Part 1 has passed in QA. Waiting for the switch would put all of it into prod at once. Your uncommitted UI edits on master touch files this plan also changes (`app.component.ts`, `usage-meter.component.ts` and their specs), so commit those first.*
4. **Remotes have the same focus problem.** A remote agent on screen still raises banners and its dot stays, in prod today. The spec leaves remotes out. *Recommended: a separate ticket after Part 1; the server half will already be there.*
5. **When to log out for check 4.** It ends prod's agents. *Recommended: at the end of Part 1, when nothing important is running.*

## Where the code and the spec differ

- **Finished agents:** see decision 1. `HookEvent::is_attention` includes `Stopped`.
- **"The server decides this now, not `hmux-hook`":** the hook opens the app whenever the socket is down, so without a change a server restart could open it, which the spec forbids. Part 2, item 2.
- **"Restarted if it exits unexpectedly":** `KeepAlive` is always on, so launchd restarts the server after any exit. That is what updates need, but Stop has to unregister the server rather than ask it to exit.
- **Version alone can't tell an old server from a new one** in dev and QA, where rebuilds keep the version. Task 2 also compares the file.

## Deferred items from stage 1, and where they went

| Item | Where |
|---|---|
| Four points on registering with SMAppService; raw `launchctl` error; test that reaches the real install | Task 3 |
| Test that fails with `HMUX_DATA_DIR` set | Task 4 |
| No `hmux` link; theme needs a restart | Tasks 4 and 5 |
| `pty_failed` without an id; refused terminal asked for again; a rejected ask is not retried; whether the open window recovers (check f) | Task 7 |
| Three points on `qa-server.sh` and its doc; long hidden wait; permission ask; Dock badge; check 4 | Task 8 |
| Endless retry with nothing on screen; login item error on the first-run screen | Part 2, design gate |
| QA driver; the update path and refused start in a real update | Part 3 |
| Accepted, no work: hook messages lost when a start fails; a very large hook message handled late; `HMUX_QA_SERVER=off` leaves the server installed | None |
| `a_spinner_after_a_flood` failing under load | Not part of this work |
