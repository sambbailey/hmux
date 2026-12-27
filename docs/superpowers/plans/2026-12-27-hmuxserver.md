# hmuxserver, stage 1 (groundwork and proof) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Make it safe to run a local server beside the app, then prove in hmux QA that real agents survive under it, before anything in prod changes.

**Architecture:** `hmux-daemon` gets build flavours and a data-folder lock shared with the app. hmux QA gets a client mode, off by default: it installs the bundled daemon as a LaunchAgent, starts no runtime of its own, and points the UI and a Rust connection at the server. The owner then runs six checks.

**Tech Stack:** Rust 1.100, Tauri 2.12, tungstenite 0.26, `objc2-service-management` 0.3 (new, macOS only), Angular, vitest.

**Spec:** `docs/superpowers/specs/2026-12-27-hmuxserver-design.md`

**Why only stage 1:** the spec says to stop if check 1, 2 or 3 fails, and their results decide how the server is installed. Stage 2 is outlined at the end and gets its own plan once the checks pass.

## Global Constraints

- Prod and dev keep running the runtime in the app. Client mode is compiled only with the `qa` feature on macOS and is off unless asked for.
- Never run `scripts/install-daemon.sh`, or a daemon with default options, on the owner's Mac: a daemon without the `qa` feature opens prod's data.
- Tests use their own `HOME`, data folder and tmux socket. Never touch the `hmux` tmux socket, prod's app or prod's data.
- Tests and agents never launch, quit or force quit an app. Task 7 is done with the owner, who does the clicking.
- The server listens on 127.0.0.1 only.
- The token is never logged, printed or put in a plist.
- Server ports: prod 47600, dev 47601, QA 47602, test runs 47603. Tunnels keep 47610 to 47625.
- LaunchAgent labels: `<app id>.server`, for example `com.hmux.app.qa.server`.
- No new or changed UI in this stage.
- Work in `.worktrees/hmuxserver`, branch `feat/hmuxserver`, cut from master.

## Review Focus

- A tmux server started by the runtime must not inherit the data lock, or no later start could ever take it (Task 2).
- A lock file left by a crash must not block the next start (Task 2).
- A hook event sent between binding the socket and serving it must be delivered, not lost (Task 3).
- The app moved to another folder: the plist's old path must be rewritten (Task 4).
- The server restarts while the UI is open: the terminal comes back and the UI refetches (Task 6).

---

### Task 1: Build flavours for the daemon

**Files:**
- Modify: `crates/hmux-daemon/Cargo.toml`, `crates/hmux-daemon/src/run.rs`, `crates/hmux-core/src/flavor.rs`
- Modify: `package.json` (`test`), and `.github/workflows/ci.yml` and `scripts/ci-local.sh` if they don't already go through it

**Interfaces:**
- Produces: cargo features `dev` and `qa` on `hmux-daemon`, forwarding to `hmux-runtime/dev` and `hmux-runtime/qa`; `Flavor::server_port(self) -> u16`; `Flavor::server_label(self) -> String`.

- [ ] **Step 1: Write the failing tests**

In `flavor.rs`:

```rust
#[test]
fn each_flavour_has_its_own_server_port_and_label() {
    assert_eq!(Flavor::Prod.server_port(), 47600);
    assert_eq!(Flavor::Dev.server_port(), 47601);
    assert_eq!(Flavor::Qa.server_port(), 47602);
    assert_eq!(Flavor::Qa.server_label(), "com.hmux.app.qa.server");
}
```

In `run.rs`, spelled out from the features rather than from `FLAVOR`:

```rust
#[test]
fn default_data_dir_follows_the_feature() {
    let want = if cfg!(feature = "qa") {
        "hmux-qa"
    } else if cfg!(feature = "dev") {
        "hmux-dev"
    } else {
        "hmux"
    };
    let o = Options { port: 1, data_dir: None };
    assert_eq!(data_dir(&o).unwrap().file_name().unwrap(), want);
}
```

- [ ] **Step 2: Run them.** `env -u HMUX_DATA_DIR cargo test -p hmux-daemon --features qa default_data_dir`. Expected: FAIL, no feature `qa`.
- [ ] **Step 3: Add the features and the two methods.** `DEFAULT_PORT` stays 7777 for remotes.
- [ ] **Step 4: Run** `cargo test -p hmux-core flavour`, then the Step 2 test with no feature, with `dev` and with `qa`. Expected: PASS.
- [ ] **Step 5: Add** `cargo test -p hmux-daemon --features dev` and `--features qa` beside the `hmux` flavour runs in `package.json`'s `test`, and to CI's test step if it doesn't run `npm test`.
- [ ] **Step 6: Commit** `feat(daemon): dev and qa builds with their own data`

### Task 2: One owner per data folder

**Files:**
- Create: `crates/hmux-core/src/data_lock.rs` (and `pub mod data_lock;` in `lib.rs`)

**Interfaces:**
- Produces: `DataLock::acquire(data_dir: &Path) -> anyhow::Result<DataLock>`. Creates the folder if needed, opens `<data_dir>/hmux.lock` with mode 0600, takes `File::try_lock`, and holds it until dropped. The file is never deleted.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn the_second_owner_is_refused_until_the_first_ends() {
    let d = tempfile::tempdir().unwrap();
    let first = DataLock::acquire(d.path()).unwrap();
    let e = DataLock::acquire(d.path()).unwrap_err().to_string();
    assert!(e.contains("another hmux is using"), "{e}");
    drop(first);
    DataLock::acquire(d.path()).unwrap();
}

#[test]
fn a_lock_file_left_behind_does_not_block() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("hmux.lock"), "").unwrap();
    DataLock::acquire(d.path()).unwrap();
}

#[test]
fn a_child_process_does_not_keep_the_lock() {
    let d = tempfile::tempdir().unwrap();
    let lock = DataLock::acquire(d.path()).unwrap();
    let mut child = std::process::Command::new("sleep").arg("30").spawn().unwrap();
    drop(lock);
    let again = DataLock::acquire(d.path());
    child.kill().unwrap();
    child.wait().unwrap();
    again.unwrap();
}
```

- [ ] **Step 2: Run** `cargo test -p hmux-core data_lock`. Expected: FAIL, module missing.
- [ ] **Step 3: Implement.** Only `TryLockError::WouldBlock` gives "another hmux is using <folder>"; other I/O errors pass through with context.
- [ ] **Step 4: Run it again.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(core): exclusive lock on the data folder`

### Task 3: Claim the folder and socket before reading anything

**Files:**
- Modify: `crates/hmux-runtime/src/boot.rs`, `crates/hmux-runtime/src/hooks_runtime.rs:797`, `crates/hmux-daemon/src/run.rs` (`start`), `src-tauri/src/lib.rs` (`startup`)
- Test: `boot.rs`, `crates/hmux-daemon/tests/e2e.rs`

**Interfaces:**
- Consumes: `DataLock::acquire`.
- Produces: `boot::Claim { pub lock: DataLock, pub hooks: HookServer }`; `boot::claim(paths: &Paths) -> anyhow::Result<Claim>` (lock first, then `HookServer::bind`); `hooks_runtime::start<H: Host>(app: H, server: HookServer) -> anyhow::Result<()>`, which no longer binds.

- [ ] **Step 1: Write the failing tests**

In `boot.rs`:
- `claim_refuses_while_an_older_hmux_holds_the_socket`: bind a `HookServer` on `paths.socket` without a lock; `claim` errs with "another hmux is running"; after dropping it, `claim` succeeds.
- `a_message_sent_between_claim_and_serving_is_delivered`: claim, `ipc::send` one `HookMessage`, then `spawn` on `claim.hooks`; the callback gets it within 2 s.

In `e2e.rs`:
- `a_second_daemon_refuses_before_touching_anything`: start one daemon and read the bytes of `store.json`, `hmux.db` and `daemon-token` (a missing file counts as missing). Run a second on the same data folder and `--port 0`: it exits with a failure status within 5 s, its stderr contains "another hmux", the three files are unchanged, and the first still answers `get_state`.

- [ ] **Step 2: Run** `cargo test -p hmux-runtime claim` and `cargo test -p hmux-daemon --test e2e a_second_daemon`. Expected: FAIL.
- [ ] **Step 3: Implement.** In `run.rs`, call `claim` right after the paths are known: before `ensure`, `eventlog::init`, the token, tmux and `Store::load`. In `lib.rs`, call it after the legacy data-folder move (which creates the folder) and before `ensure`. Keep the lock for the life of the process: in `Running` for the daemon, in `app.manage` for the app.
- [ ] **Step 4: Run** `cargo test --workspace`, then `cargo test -p hmux --features dev` and `--features qa`. Expected: PASS, including the existing daemon restart test.
- [ ] **Step 5: Commit** `fix: claim the data folder and socket before loading the store`

### Task 4: Bundle the daemon and install it as a LaunchAgent

**Files:**
- Create: `src-tauri/src/server_agent.rs`, `src-tauri/launchd/com.hmux.app.qa.server.plist`
- Modify: `scripts/copy-hook.sh`, `scripts/build-qa.sh`, `src-tauri/build.rs` (placeholder list), `src-tauri/tauri.qa.conf.json`, `src-tauri/Cargo.toml`, `src-tauri/src/lib.rs` (`mod`)

**Interfaces:**
- Consumes: `Flavor::server_port`, `Flavor::server_label`.
- Produces, in `server_agent.rs` (`#[cfg(all(target_os = "macos", feature = "qa"))]`):

```rust
pub enum Method { SmApp, Plist }
pub struct Spec {
    pub label: String,
    pub bin: PathBuf,
    pub port: u16,
    pub data_dir: PathBuf,
    /// Set for test runs only; launchd does not pass the app's environment on.
    pub tmux_socket: Option<String>,
    pub log: PathBuf,
}
pub fn plist(s: &Spec) -> String;
/// Writes only when the content differs. Whether it wrote.
pub fn write_plist(dir: &Path, s: &Spec) -> anyhow::Result<bool>;
pub fn install(m: Method, s: &Spec) -> anyhow::Result<()>;
pub fn uninstall(m: Method, s: &Spec) -> anyhow::Result<()>;
```

- [ ] **Step 1: Write the failing tests** (no launchd calls)
  - `the_plist_runs_the_bundled_daemon`: `ProgramArguments` is exactly `bin serve --port <port> --data-dir <dir>`; `RunAtLoad`, `KeepAlive` and `AbandonProcessGroup` are true; `AssociatedBundleIdentifiers` is the app id; the text has no "token".
  - `paths_are_escaped`: a data folder named `a & b <c>` parses back to the same string with `plutil -extract ProgramArguments json`.
  - `a_test_run_gets_its_own_tmux_socket`: `EnvironmentVariables.HMUX_TMUX_SOCKET` is there only when set.
  - `a_moved_app_rewrites_the_plist`: the same spec twice gives `true`, then `false`; a changed `bin` gives `true`.
- [ ] **Step 2: Run** `cargo test -p hmux --features qa server_agent`. Expected: FAIL.
- [ ] **Step 3: Implement.**
  - `Plist`: write to `~/Library/LaunchAgents`, then `launchctl bootstrap gui/<uid> <file>`. When the plist changed while loaded, `bootout` first. When it is loaded and unchanged, do nothing.
  - `SmApp`: `SMAppService::agentServiceWithPlistName` with register and unregister. `RequiresApproval` becomes the error "hmux QA is switched off in System Settings > Login Items". A spec with `tmux_socket` is refused, since the bundled plist is fixed.
  - Bundled plist: `BundleProgram` = `Contents/MacOS/hmux-daemon`, arguments `serve --port 47602`, the same three keys. Its data folder comes from the `qa` build.
- [ ] **Step 4: Bundle it for QA only.** `copy-hook.sh` builds `hmux-daemon` with the features in `HMUX_DAEMON_FEATURES`, only when that is set; `build-qa.sh` sets it to `qa`. `tauri.qa.conf.json` repeats the `externalBin` list with `binaries/hmux-daemon` added, and maps the plist through `bundle.macOS.files` to `Library/LaunchAgents/com.hmux.app.qa.server.plist`.
- [ ] **Step 5: Run** the Step 2 tests, `scripts/build-qa.sh` (without `--open`), then `codesign --verify --deep --strict` on the bundle. Expected: PASS; the bundle holds `Contents/MacOS/hmux-daemon` and the plist.
- [ ] **Step 6: Commit** `feat(qa): bundle the daemon and install it as a LaunchAgent`

### Task 5: QA client mode, Rust side

**Files:**
- Create: `src-tauri/src/server_link.rs`
- Modify: `src-tauri/src/lib.rs`, `src-tauri/src/lifecycle.rs`, `src-tauri/src/api_coverage.rs`, `src-tauri/Cargo.toml` (`tungstenite = "0.26"`; dev-dependency on `hmux-daemon`), the three `tauri*.conf.json` with a CSP

**Interfaces:**
- Consumes: `server_agent::{install, Method, Spec}`, `hmux_runtime::notify::{Banner, REMOTE_BANNER_EVENT}`, the daemon's JSON frames.
- Produces:
  - Mode switch: `HMUX_QA_SERVER=smapp` or `plist` in the app's environment; anything else is normal mode.
  - `server_link::Link::start(port: u16, token_file: PathBuf, on: impl Fn(LinkEvent) + Send + 'static) -> Link`, with `enum LinkEvent { Up { version: String }, Down, Banner(Banner), NeedsYou(usize) }`.
  - `server_link::needs_you(state: &serde_json::Value) -> usize`, counting agents with status `needs_you`.
  - Tauri command `server_connection() -> Option<{ port: u16, token: String }>`: `None` in normal mode; in client mode it waits up to 15 s for the server, then errs with the path of the log.

- [ ] **Step 1: Write the failing tests** in `server_link.rs`, against a small tungstenite server in the test:
  - `counts_agents_that_need_you`: two workspaces with `needs_you`, `running`, `needs_you` give 2.
  - `a_banner_event_becomes_a_banner`: every field of `banner_payload` survives, with and without a ticket.
  - `reconnects_after_the_server_restarts`: `Up`, server closes, `Down`, server returns on the same port, `Up` within 3 s.
  - `a_changed_token_is_read_again_on_reconnect`.
- [ ] **Step 2: Run** `cargo test -p hmux --features qa server_link`. Expected: FAIL.
- [ ] **Step 3: Implement the link** on its own thread. On `Up` it subscribes and calls `get_state`; after `agent-status`, `agent-removed`, `workspace-removed` and `workspaces-changed` it calls `get_state` again, at most every 500 ms. It retries every 500 ms.
- [ ] **Step 4: Implement `startup_client(app, method)`.** It keeps window state, updater, theme (settings are read only), notifier, remotes and voice, installs the agent and starts the link. It creates no `AppState`, claim, store, tmux, board, poller or keep-awake. Banners go to the platform notifier and the count goes to the tray title and Dock badge. With `HMUX_DATA_DIR` set, the spec gets label `com.hmux.app.qa.server.test`, port 47603, that folder and the tmux socket override, and the method must be `plist`.
- [ ] **Step 5: Pin the boundary.** Test `client_mode_never_opens_the_data`: the source of `startup_client` contains none of `Store::load`, `Tmux::new`, `Db::open`, `boot::`. Add 47600 to 47603 to each CSP, with a test that every `Flavor::server_port()` and 47603 is in all three files.
- [ ] **Step 6: Run** `cargo test -p hmux --features qa` and `cargo test -p hmux`. Expected: PASS.
- [ ] **Step 7: Commit** `feat(qa): run hmux QA as a client of its server`

### Task 6: QA client mode, UI side

**Files:**
- Create: `ui/src/app/transport-server.ts`, `ui/src/app/transport-server.spec.ts`
- Modify: `ui/src/app/api.provider.ts`, `ui/src/app/transport-ws.ts` (only if a test below needs it), `src-tauri/src/api_coverage.rs`

**Interfaces:**
- Consumes: `server_connection`, `TauriTransport`, `WsTransport`.
- Produces: `class ServerTransport implements Transport { constructor(app: Transport, server: Transport) }`; `APP_METHODS: ReadonlySet<string>` and `APP_EVENTS: ReadonlySet<string>`, exported.

- [ ] **Step 1: Write the failing tests**
  - App methods (`voice_start`, `clipboard_write_text`, `remotes_list`) go to `app`; `get_state`, `ticket_create` and `openPty` go to `server`.
  - `focus-agent`, `open-ticket`, `update-available` and `voice:event` come from `app`, every other event from `server`.
  - `remote-banner` from the server is dropped, since the Rust link shows it; one from a remote still arrives through `RoutingTransport`.
  - `state$` and `resync$` are the server's. After a reconnect `resync$` fires once and open terminals are asked for again.
  - Provider: `server_connection` returning null keeps the app's own runtime, and calls made before it answers are not lost.
  - Rust, in `api_coverage.rs`: `APP_METHODS` in the TypeScript file equals `APP_ONLY` minus `attach_pane`, and `APP_EVENTS` equals `APP_ONLY_EVENTS`.
- [ ] **Step 2: Run** `npm --prefix ui test -- --watch=false`. Expected: the new tests FAIL.
- [ ] **Step 3: Implement.** The provider passes `RoutingTransport` a local transport that waits for `server_connection`, then hands every call to `TauriTransport` or `ServerTransport`. The backoff for the local server is capped at 1 s.
- [ ] **Step 4: Run** the UI suite, `npm --prefix ui run build`, and `cargo test -p hmux api_coverage`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(qa): UI talks to the local server`

Known gaps in client mode, all stage 2: reveal in Finder, edit commands file, open ticket file or mock, a remote's banner, in-app sounds, focus and dark mode, the QA driver.

### Task 7: The six checks, with the owner

**Files:**
- Create: `scripts/qa-server.sh`, `docs/qa/2026-12-27-hmuxserver-proof.md`

**Interfaces:**
- Consumes: the QA bundle and `HMUX_QA_SERVER`.
- Produces: `scripts/qa-server.sh open smapp|plist`, `status` (server pid, tmux pid, agents and the program each runs, launchd state), `restart` (`launchctl kickstart -k`), and `remove` (uninstalls the agent and checks that it is gone). It refuses any app id but `com.hmux.app.qa` and never names the `hmux` or `hmux-dev` tmux sockets.

- [ ] **Step 1: Write the script.** Run `shellcheck scripts/qa-server.sh` and `status` with nothing installed. Expected: no warnings; "not installed".
- [ ] **Step 2: Ask the owner before launching anything**, then run the checks in this order, noting time, macOS version, build commit, `status` before and after, and the result:

| # | Check | Passes when |
|---|---|---|
| 1 | `smapp`, one shell agent, Dock Force Quit in the same session. Repeat with `plist`. | Server, tmux and agent keep the same pids. Note the name shown in Login Items |
| 2 | A real Claude agent, one short turn that reads and writes a file in a test folder under `~/Documents` | The turn finishes without signing in again. Note each prompt and the app name it shows |
| 3 | With that agent mid-turn, replace the bundle with a newer build in place, then `restart` | Same agent pid, the turn finishes, new version running |
| 4 | Log out and in | The server runs without opening hmux QA; the agent is recovered |
| 5 | Type, paste 200 lines and scroll, beside hmux as it is today | The owner says it feels the same |
| 6 | Hide the window for 10 minutes, then let an agent ask for permission | Banner and Dock badge within 5 s |

- [ ] **Step 3: Decide.**
  - Check 1: use `SMAppService` if it passed, otherwise the plist if that passed.
  - If check 1 fails both ways, or check 2 or 3 fails: stop, write down what happened and go back to the owner.
  - If 4, 5 or 6 fails: write it down as work for stage 2 and tell the owner.
- [ ] **Step 4: Clean up.** `scripts/qa-server.sh remove`, for each method used.
- [ ] **Step 5: Run the full suite** (`npm test`, clippy, fmt) and commit `docs(qa): hmuxserver proof results`.

---

## Stage 2 (its own plan, after the checks)

In this order. Prod switches last.

1. **Version and exit requests** answered with the token whatever protocol either side speaks; the app restarts an older server and refuses a newer one.
2. **Move the rest into the server:** hooks, status line, skill and CLI link setup, old data migrations, keep-awake.
3. **App state sent to the server:** window focus, usage card, dark mode; cleared when the connection drops. Do window focus first of all stage 2 work: until then a finished agent's green dot stays after its tab is opened, and banners and sounds come for the agent on screen (the owner hit both in the checks). Test both.
4. **App-only commands without a local runtime:** Finder, commands file, ticket files, banners, sounds.
5. **Stop hmux and all agents**, and what stays stopped afterwards, including tickets and one catch-up ticket per schedule.
6. **Opening the app hidden** when an agent needs the owner, decided by the server, with the alert kept until shown.
7. **New UI:** start error (also when switched off in Login Items: today that shows the first-run screen), menu item, confirmation, first-quit alert. Design canvas and the owner's pick first.
8. **QA driver and `e2e-qa.sh`** through the server.
9. **Switch:** QA for a day, then dev, then the owner's own hmux, then a release with the "going back" notes.
