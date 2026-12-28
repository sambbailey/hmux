# hmuxserver, stage 2 part 3: the switch. Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** hmux Dev, then the owner's normal hmux, run their agents in the background server that hmux QA already uses.

**Architecture:** The client code is compiled into every macOS build. One function, `Flavor::uses_server()`, says which flavours use it, so each switch is a one-line commit that can be reverted. Every macOS bundle carries its own server and login item.

**Tech Stack:** Rust, Tauri 2.12, SMAppService, bash, GitHub Actions.

**Spec:** `docs/superpowers/specs/2026-12-27-hmuxserver-design.md`. Results so far: `docs/qa/2026-12-27-hmuxserver-proof.md`.

## Global Constraints

- Normal hmux does not change how it runs agents before Task 5, and nothing is pushed or released before the owner says so.
- Ports: prod 47600, dev 47601, QA 47602, test runs 47603. Label: `<app id>.server`.
- The server listens on 127.0.0.1 only. The token is never logged, printed or put in a plist.
- Never two runtimes on one data folder. Linux builds and unbundled runs (`npm run dev`) keep the runtime in the app.
- Agents and tests never launch, quit or force quit an app, never run `launchctl` or `scripts/qa-server.sh`, and never use the tmux sockets `hmux`, `hmux-dev` or `hmux-qa`. Steps marked **(owner)** are done by the lead with the owner.
- macOS 13 or later. The store stays readable by 0.5.0, which is the way back.

## Review Focus

- `HMUX_SERVER=off` in a normal hmux: it must not run agents in the app beside the server (Task 1).
- An old Mavvy or Agmen data folder at the first start as a client: it must be moved, not hidden by a new empty one (Task 1).
- A bundle with another flavour's launch agent, or a daemon that opens another flavour's data: the build must fail (Task 2).
- tmux answers slowly during Stop: a server that still has sessions must not be ended (Task 3).
- `install-prod.sh` while the server runs: the login item must still work afterwards (Tasks 2 and 4).

---

### Task 1: Client mode in every macOS build, chosen per flavour

**Files:** Modify `crates/hmux-core/src/flavor.rs`, `src-tauri/Cargo.toml`, `src-tauri/src/{lib,commands,lifecycle,server_link,server_agent}.rs`, `scripts/qa-server.sh`, `.github/workflows/ci-macos.yml`. Tests beside the code.

**Interfaces, produces:**
- `Flavor::uses_server(self) -> bool`: true for `Qa` only.
- `struct Run { flavor: Flavor, test: bool, bundled: bool }`, `choose_mode(env: Option<&str>, data_dir: &Path, run: Run) -> anyhow::Result<Mode>`.
- `MODE_ENV` is `HMUX_SERVER` (was `HMUX_QA_SERVER`).

`choose_mode` answers, first match wins:

| Case | Result |
|---|---|
| not bundled | in the app |
| test run (`HMUX_DATA_DIR`) | `plist` if asked for, else in the app |
| flavour without the server | in the app |
| QA, `HMUX_SERVER=off` | in the app, remembered as `off` in `server-mode` |
| QA, `HMUX_SERVER=smapp` | server, remembered |
| QA, nothing asked | what `server-mode` says; server without that file |
| Dev or prod | server. `server-mode` is not read; `off` is ignored with a logged note |

- [ ] **Step 1: Failing tests:** `each_case_has_its_mode` (the table), `off_is_ignored_outside_qa`, `an_unbundled_run_keeps_its_runtime`, `a_client_moves_an_old_data_folder_first`, `switched_off_names_the_flavour`.
- [ ] **Step 2: Run** `cargo test -p hmux` and `cargo test -p hmux --features qa`. Expected: FAIL.
- [ ] **Step 3: Implement.** Replace `all(target_os = "macos", feature = "qa")` with `target_os = "macos"`, except around `qa_driver`. The three optional macOS crates become normal ones. Code that depended on the feature asks whether a `Client` is managed: menu, quit note, ⌘Q, `is_stopping`. `SWITCHED_OFF` uses `FLAVOR.product_name()`.
- [ ] **Step 4: Old data.** Before a client creates its data folder it calls `boot::migrate_data(FLAVOR, overridden)` and logs the lines. The server's own call then finds nothing to do.
- [ ] **Step 5: Run** both suites and clippy both ways. Expected: PASS. A normal hmux's menu rows and startup steps are unchanged.
- [ ] **Step 6: Commit** `feat(app): every macOS build can use the server; only QA does`

### Task 2: Every macOS bundle carries its server

**Files:** Create `src-tauri/launchd/com.hmux.app{,.dev}.server.plist`, `scripts/check-bundle.sh`. Modify `src-tauri/tauri.{macos,dev,qa}.conf.json`, `scripts/{copy-hook,build-dev,build-prod,build-qa,install-prod}.sh`, `.github/workflows/release.yml`, `src-tauri/src/lib.rs` (config tests), `docs/dev-vs-prod.md`, `README.md`.

- [ ] **Step 1: Failing tests** in `lib.rs`, replacing `qa_adds_only_the_daemon_to_the_sidecars` and `only_qa_ships_the_launch_agent`: `every_mac_bundle_has_the_daemon`, `each_flavour_ships_only_its_own_launch_agent` (merges the configs as Tauri does), `each_plist_has_its_flavours_label_and_port`.
- [ ] **Step 2: Implement.** `tauri.macos.conf.json` gets the full `externalBin` list with `hmux-daemon`, `minimumSystemVersion: "13.0"` and prod's plist. The dev and QA overlays set prod's plist entry to `null`, or a merge would ship both. The plists copy QA's, with their own label and port.
- [ ] **Step 3:** `copy-hook.sh` always builds the daemon on macOS; `HMUX_DAEMON_FEATURES` picks the flavour, empty is prod. `build-dev.sh` passes `dev`.
- [ ] **Step 4:** `check-bundle.sh <app> <bundle id> <data folder name>` fails unless the id fits, the daemon's `token-path` is in that folder, exactly one launch agent is there with label `<id>.server`, and `claude-agent-acp` starts. All three build scripts and `release.yml` call it.
- [ ] **Step 5:** `install-prod.sh` copies into the existing bundle with `rsync -a --delete --checksum`, as the in-app update and the tested `--in-place` do. Today it swaps the folder, which was never tried under a running server.
- [ ] **Step 6: Run** the tests, shellcheck and all three builds (building launches nothing). Expected: PASS.
- [ ] **Step 7: Commit** `build: every macOS bundle carries its server`

### Task 3: What could still end or lose an agent

**Files:** Modify `crates/hmux-core/src/{migrate,tmux}.rs`, `crates/hmux-runtime/src/{stop_all.rs,acp_runtime/host.rs}`, with their tests.

- [ ] **Step 1: Failing tests:**
  - `a_socket_that_answers_slowly_is_not_stale`: `tmux_answers` failing with a timeout leaves the socket file alone.
  - `a_session_that_started_late_counts_as_started`: when `new_session` times out and the session exists, it returns its pane id.
  - `a_host_that_could_not_be_ended_keeps_its_folder`: for Stop and Remove, as `launch` and `sweep` already do. The next start clears it.
  - `a_stop_ends_an_empty_tmux`, `a_stop_leaves_a_tmux_with_sessions` and `a_stop_leaves_a_tmux_that_does_not_answer`.
- [ ] **Step 2: Run** the hmux-core and hmux-runtime suites. Expected: FAIL.
- [ ] **Step 3: Implement.** `stop_everything` calls `Tmux::kill_server` only after `list_sessions` answered with none. The next agent then starts a new tmux under the server. **This is how the owner gets Force Quit protection without restarting the Mac:** until tmux is new, it still belongs to the old app.
- [ ] **Step 4: Run** both suites. Expected: PASS.
- [ ] **Step 5: Commit** `fix(server): leftovers that could end or lose an agent`

### Task 4: hmux Dev, and the checks in QA **(owner)**

- [ ] **Step 1:** Full suites. Build and install hmux QA. It must start as a client with no `HMUX_SERVER` set.
- [ ] **Step 2: Restart the Mac**, without opening hmux QA. Expected: its server starts at login and the agents come back as a normal hmux brings them back after a restart.
- [ ] **Step 3: The way back, in QA.** Copy the QA data. Stop hmux QA, install the 0.5.0 build (`e602093`), start it with `HMUX_QA_SERVER=off`. Expected: same workspaces, chats and board. Then install the new build again.
- [ ] **Step 4: Overnight:** hmux QA quit, with an hourly schedule. Expected in the morning: one ticket an hour.
- [ ] **Step 5:** `uses_server()` is true for `Dev` too. Commit `feat(dev): hmux Dev runs its agents in the server`. Build and open hmux Dev. Expected: running agents are kept, there is one Login Items entry, the menu has Stop, and a Dock Force Quit after one Stop and reopen leaves new agents running. Note any folder prompt.

### Task 5: The owner's normal hmux **(owner)**

**Prod changes here for the first time.** Needs the owner's yes on the day.

- [ ] **Step 1: Save the way back.** Copy `/Applications/hmux.app` to `~/Applications/hmux 0.5.0 backup/hmux.app`, and `store.json`, `settings.json` and `hmux.db` (with `sqlite3 .backup`) to a dated folder.
- [ ] **Step 2:** `uses_server()` is true for all three. Commit `feat: hmux runs its agents in the server`. Full suites, then `scripts/install-prod.sh`.
- [ ] **Step 3:** The owner quits hmux and opens it. Expected: agents still running, chats and board there, "Quit hmux, keep agents running" and "Stop hmux and all agents…" in the menu.
- [ ] **Step 4:** When the agents can be ended: Stop, then open. From then on a Dock Force Quit leaves them running. Check it once with a spare agent.
- [ ] **Going back:** Stop hmux and all agents, put the kept app back, open it. Chats are kept; agents are resumed by hand.

### Task 6: Test tools through the server

After the owner's switch, because nothing before it needs them; before a release, so that the tests drive what ships.

**Files:** Modify `crates/hmux-daemon/src/{protocol,server,host}.rs`, `src-tauri/src/{server_link,qa_driver,tauri_host}.rs`, `scripts/{e2e-qa,e2e-phase1,bench-terminal}.sh`.

- [ ] **Step 1: Failing tests:** `a_qa_request_reaches_the_app_and_its_answer_comes_back`, `a_qa_request_without_an_app_fails_at_once`, `only_a_qa_build_passes_requests_on`.
- [ ] **Step 2: Implement:** the QA server sends a `qa.*` request to the app's link and waits up to the driver's own timeout for the answer. The e2e scripts use `HMUX_SERVER=plist` and remove that server at the end, also when they fail. The server's plist for a test run carries `HMUX_AUTOTEST_*`.
- [ ] **Step 3: Run** the suites; the e2e scripts only with the owner's OK. Expected: PASS.
- [ ] **Step 4: Commit** `test(qa): the driver and e2e runs go through the server`

### Task 7: Release **(owner)**

Only after some days of normal use in Task 5, and on the owner's word.

- [ ] **Step 1:** Release notes: agents keep running after Quit; Stop in the menu bar; macOS 13 or later; a new background item; Force Quit is safe after one Stop and reopen, or a restart of the Mac; to go back, Stop first and then install the older version.
- [ ] **Step 2:** Push and watch CI and Release. On the owner's Mac, update from the locally signed app to the released one. The certificates differ, so check that the login item still starts the server.

## For the owner to decide

1. **macOS 13 or later.** The login item needs it. On macOS 12 or older the update would not start. *Recommended: yes. Dictation already needs 13.*
2. **"Keep this Mac awake: Always" also after hmux is quit.** The server does it now, so it would last until Stop. *Recommended: yes, with the setting's text saying "Also while hmux is closed."*

## Left out

- The window can show again if hmux runs but loses its server for 20 s: rare, harms nothing.
- `supports_native` remembering a wrong "no", teammates missing for one poll, and a hook message lost while tmux is slow: they correct themselves or need one restart.
- A separate ticket: the same focus problem on remote servers.
