# iOS Simulator Pane, Stage 2 (the pane) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A live iOS simulator as a tab in hmux, split beside any terminal or chat, that the owner can watch, tap, scroll and type in, with the simulators chosen per workspace.

**Architecture:** `hmux-sim`, a small Objective-C helper, shows one device and takes its input. The background server runs one helper per device and passes its video to the panes on the existing WebSocket. Tabs and choices live in the store; the device list, boot, shutdown and screenshots go through `simctl`.

**Tech Stack:** Objective-C (CoreSimulator, SimulatorKit, VideoToolbox), Rust, Angular 22 with signals, WebCodecs.

**Spec:** `docs/superpowers/specs/2026-12-28-simulator-pane-design.md`. Mocks: `docs/design/simulator-pane-mock.html` (A), `docs/design/simulator-settings-mock.html` (A and the picker). Measurements: `docs/qa/2026-12-28-simulator-pane-proof.md` on `spike/simulator-pane`.

## Global Constraints

- Branch `feat/simulator-pane` from `master`, in `.worktrees/simulator-pane-2`. `spike/simulator-pane` is never merged. Code may be copied from it, but each piece gets its test first and nothing keeps the name "proof".
- Read `docs/design/DESIGN.md` before any UI. Theme tokens only, `--accent` only for focus rings and drop targets, shared components instead of native controls, component styles under 7 kB, shared CSS in `ui/src/styles.css`. Build the mocks as drawn.
- Run the app only as hmux QA. Never start, stop or restart hmux, hmux Dev or their servers, or touch their data or tmux sockets. **The owner is using hmux QA and simulator `w-i17`: ask before replacing the QA build or using that device.**
- Never touch the simulator `hmux Proof iPhone`. Never quit Device Hub or Simulator.app.
- Typed and pasted text, and the server's token, are never logged or printed.
- An older hmux must still open the store: no new `AgentKind`, and every new field has `#[serde(default)]`.
- Run `simctl` as `$(xcode-select -p)/usr/bin/simctl`, never through `xcrun`, which can open Apple's install dialog.
- No simulator entry anywhere without Xcode, on Linux, or in a workspace on a remote.
- Limits: video at most 1400 px high; 128 kB queued per viewer; an unseen helper lives 30 s; device list refreshed every 15 s while a simulator tab exists and the window is active.
- Relevant tests while iterating; the full suite (`npm test`) once, in Task 10.

## Review Focus

1. **A keyboard that isn't US** (AZERTY, or `é`, emoji): the character typed is the one that arrives, in order. Tasks 1, 3 and 7.
2. **The pane goes away with a finger or key down** (tab switch, drag that leaves the picture, window loses focus): the device is left with nothing pressed. Tasks 1 and 7.
3. **The connection to the server drops and returns:** the picture comes back by itself, and a stopped picture is never left standing. Task 7.
4. **macOS refuses to let the background server write to the Desktop:** the pane says so; it doesn't claim to have saved. Tasks 4 and 7.
5. **An older hmux has saved the store:** simulator tabs and choices are gone, but no agent, terminal or other split is. Task 5.

## Decisions this plan makes

- **"Agents can use simulators" is added in stage 3.** Until agents have the tools, that switch would do nothing. The ✻ marks and "is using it" line come then too.
- **Splits keep one list.** A simulator tab's ID (`sim-…`) is a leaf like an agent's. An older hmux removes the leaf when it saves, so the split is lost there; nothing else is.
- **Simulators come after agents** in tab order unless split with one. Dragging can split them, not reorder them.
- **After a restart** the selected tab is an agent, as today, even if a simulator was selected.
- **Rotate depends on a private message nobody here has tried.** If Task 1 can't make it work, there is no Rotate button, and the owner is told.

## Files

| File | Responsibility |
|---|---|
| `tools/hmux-sim/{main,sim,video,wire,keys}.m` | The helper. Only `sim.m` touches private code; `keys.m` maps characters to keys |
| `crates/hmux-daemon/src/wake.rs` | A socket whose read is woken by queued output |
| `crates/hmux-daemon/src/sim.rs` | One helper per device, its viewers, restart, paste |
| `crates/hmux-runtime/src/simctl.rs` | Device list, boot, touch check and repair, shutdown, screenshot, paste |
| `crates/hmux-runtime/src/api/simulators.rs` | The commands |
| `crates/hmux-core/src/store.rs` | Simulator tabs and choices per workspace |
| `ui/src/app/sim/sim-wire.ts`, `sim-video.ts` | Message format; decoding and drawing |
| `ui/src/app/sim/sim-pane.component.ts`, `sim-picker.component.ts` | The pane and its device picker |
| `ui/src/app/sim/sim-store.ts` | Devices and their state in the window |
| `ui/src/app/sim/sim-settings.component.ts` | Settings › Simulators |

---

### Task 1: The helper

**Files:**
- Create: `tools/hmux-sim/{main.m,sim.h,sim.m,video.h,video.m,wire.h,wire.m,keys.h,keys.m,build.sh,test.sh}`, `tools/hmux-sim/{wire_test.m,keys_test.m,live_test.py}`
- Modify: `scripts/copy-hook.sh`, `scripts/check-bundle.sh`, `src-tauri/build.rs`, `src-tauri/tauri.macos.conf.json`, `.gitignore`, the bundle test `every_mac_bundle_has_the_daemon`

**Interfaces:**
- Produces: `hmux-sim check` prints `{ok, xcode, missing}`. `hmux-sim stream <udid> --max-height <px>` writes messages `u32 BE length, u8 kind, payload`: 1 info `{name, os, width, height, codec, description, orientation, input}`, 2 full picture, 3 delta (both start with `u64 BE` µs), 4 error `{code, message}`. Codes: `unsupported`, `not_found`, `shutdown`.
- Produces, one JSON line each on stdin: `{"t":"touch","phase":"down|move|up","x":0..1,"y":0..1}`, `{"t":"key","usage":n,"down":bool}`, `{"t":"text","s":"…"}`, `{"t":"home"}`, `{"t":"rotate"}`, `{"t":"size","maxHeight":n}`, `{"t":"video","on":bool}`, `{"t":"keyframe"}`, `{"t":"letgo"}`.

- [ ] **Step 1: Write failing tests** in `keys_test.m` and `wire_test.m`:

```objc
KeyPress k;
assert(key_for('a', &k) && k.usage == 4 && !k.shift);
assert(key_for('A', &k) && k.usage == 4 && k.shift);
assert(key_for('!', &k) && k.usage == 30 && k.shift);
assert(key_for('0', &k) && k.usage == 39 && !k.shift);
assert(key_for('\n', &k) && k.usage == 40);
assert(key_for('~', &k) && k.usage == 53 && k.shift);
assert(!key_for(0xE9, &k));   // é: the server pastes it
for (unichar c = 0x20; c < 0x7F; c++) assert(key_for(c, &k));
```

- [ ] **Step 2:** Run `tools/hmux-sim/test.sh`. Expected: build fails, `keys.h` not found.
- [ ] **Step 3: Implement** `BOOL key_for(unichar c, KeyPress *out)` (US layout, all of 0x20–0x7E, newline and tab), and the helper from the spike's files with these additions:
  - `text` presses and releases each character, with Shift only around those that need it.
  - `size` starts a new encoder and sends a new info message; `video` off stops encoding, on starts with a full picture.
  - Every 500 ms the helper reads the device's state. Not booted: error `shutdown`, then exit.
  - `letgo`, end of stdin and `video` off lift the finger and release every key that is down.
  - `input` in the info message is false when touch or key functions are missing; the picture still works.
- [ ] **Step 4:** Run `tools/hmux-sim/test.sh`. Expected: `ok`.
- [ ] **Step 5: Rotate.** Known approach, from memory of Meta's `idb` and to be checked against its source: a GSEvent of type 50 sent to the device's `PurpleWorkspacePort`, found with `SimDevice`'s `lookup:error:`; orientations 1 portrait, 2 upside down, 3 and 4 landscape. `rotate` goes a quarter turn left, as Device Hub does, and sends a new info message with `orientation` 0, 90, 180 or 270. If three different tries fail, stop: report orientation 0, answer nothing to `rotate`, and note it for the owner.
- [ ] **Step 6: Live test.** `live_test.py` creates its own device `hmux-sim-test` (iPhone 17, newest iOS), boots it, and deletes it at the end. It checks: first info within 5 s; a tap on Settings gives a new picture; `size` 700 gives info with height ≤ 700; `video` off gives no picture for 1 s while the screen changes; shutdown gives error `shutdown` within 2 s. Run: `python3 tools/hmux-sim/live_test.py`. Expected: `7 passed, 0 failed`.
- [ ] **Step 7: Bundle it.** `copy-hook.sh` builds and copies it on macOS as it does `hmux-voice`; add it to `externalBin`, `build.rs` stubs and `check-bundle.sh`. Run: `cargo test -p hmux --features qa every_mac_bundle_has_the_daemon`. Expected: PASS.
- [ ] **Step 8: Commit** `feat(sim): helper that shows an iOS simulator`

### Task 2: The server sends output at once

Today a connection looks for output every 30 ms. The proof polled every 2 ms instead. This task removes the wait for all connections, terminals included.

**Files:**
- Create: `crates/hmux-daemon/src/wake.rs`
- Modify: `crates/hmux-daemon/src/{hub,server,lib}.rs`, `crates/hmux-daemon/Cargo.toml` (`libc = "0.2"`)

**Interfaces:**
- Produces: `wake::pair() -> io::Result<(Waker, Wakes)>` (a non-blocking pipe, closed on exec). `Waker::wake(&self)` never blocks. `WakeStream::new(tcp: TcpStream, wakes: Wakes, wait: Duration)` implements `Read + Write`. Its `read` polls both ends: socket readable → reads it; woken or timed out → `ErrorKind::WouldBlock`.
- Produces: `ClientOut::channel(cap)` stays; `ClientOut::with_waker(self, Waker) -> ClientOut` makes every queued `push` wake.

- [ ] **Step 1: Failing tests** in `wake.rs`: `a_wake_ends_the_read_early` (wait 5 s, wake after 20 ms, read returns `WouldBlock` in under 1 s); `bytes_are_read_even_when_woken_too`; `many_wakes_never_block_and_end_one_read` (100 000 wakes, then one `WouldBlock`, then the next read waits its full 50 ms); `a_closed_socket_reads_zero`. In `tests/server.rs`: `output_leaves_without_waiting` (20 echoes on a quiet connection, middle one under 10 ms).
- [ ] **Step 2:** Run `cargo test -p hmux-daemon wake` and `cargo test -p hmux-daemon --test server output_leaves`. Expected: FAIL.
- [ ] **Step 3: Implement**, with `libc::poll`. The server loop changes to `WebSocket<WakeStream>`; handshake and `HELLO_WITHIN` stay as they are.
- [ ] **Step 4:** Run `cargo test -p hmux-daemon`. Expected: PASS.
- [ ] **Step 5: Commit** `perf(server): send output at once instead of every 30 ms`

### Task 3: One helper per device, many viewers

**Files:**
- Create: `crates/hmux-daemon/src/sim.rs`
- Modify: `crates/hmux-daemon/src/{protocol,server,lib}.rs`, `crates/hmux-daemon/tests/server.rs`

**Interfaces:**
- Consumes: Task 1's messages; `ClientOut`; `Simctl::paste` (Task 4) through `type Paste = Arc<dyn Fn(&str, &str) -> Result<(), String> + Send + Sync>` (udid, text), so this task can be tested alone.
- Produces: client frames `sim_open {id, udid, max_height}`, `sim_size {id, max_height}`, `sim_input {id, event}`, `sim_close {id}`. Binary frames to the client: `u32 id`, then the helper's kind and payload. Extra error code from the server: `ended`.
- Produces: `SimHub::new(helper: PathBuf, paste: Paste, on_state: Arc<dyn Fn(&str) + Send + Sync>)`, `open(&self, udid, max_height, id, out: ClientOut) -> io::Result<SimView>`; `SimView::{input(&Value), size(u32)}`, closing on drop. `on_state(udid)` runs when a device was shut down.

- [ ] **Step 1: Failing tests**, with a fake helper written in Python that logs its stdin:
  - `two_views_share_one_helper`, and the second gets the info message and a full picture first
  - `the_tallest_view_sets_the_size`, never above 1400
  - `a_slow_view_skips_to_the_next_full_picture_and_the_other_misses_nothing`
  - `a_lone_slow_view_holds_the_helper_back` at 128 kB
  - `terminal_output_is_not_held_up_by_a_slow_view`
  - `without_views_video_is_off_and_the_helper_ends_after_the_wait`; `reopening_in_time_reuses_it`
  - `a_crash_restarts_it_once_then_reports_ended`; the count starts again after 60 s without a crash
  - `shutdown_and_unsupported_are_not_retried`
  - `text_and_paste_keep_their_order`: `text "a"`, `text "é"`, `text "b"` reach the device in that order, `é` through paste
  - `a_view_that_closes_mid_touch_lets_go`
  - `an_id_that_is_not_a_udid_is_refused`
  - `the_helper_ends_with_the_server`
- [ ] **Step 2:** Run `cargo test -p hmux-daemon sim`. Expected: FAIL.
- [ ] **Step 3: Implement.** One input thread per device handles events in order. `text` with only 0x20–0x7E, newline and tab goes to the helper; anything else, and `{"t":"paste","s"}`, calls `paste`, then sends ⌘V (usages 227 and 25). `sim_input` errors never contain the event.
- [ ] **Step 4:** Run `cargo test -p hmux-daemon`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(sim): stream simulators through the server`

### Task 4: Devices through simctl

**Files:**
- Create: `crates/hmux-runtime/src/simctl.rs`, `crates/hmux-runtime/tests/fixtures/simctl-devices.json` (cut from real output: iOS, tvOS and watchOS runtimes, an unavailable device, an iPad; no home paths)
- Modify: `crates/hmux-runtime/src/lib.rs`

**Interfaces:**
- Produces:

```rust
pub struct SimDevice { pub udid: String, pub name: String, pub os: String /* "iOS 26.5" */,
    pub tablet: bool, pub state: SimState, pub last_booted_ms: Option<u64> }
pub enum SimState { Off, Starting, On, Stopping }
pub enum Touch { Works, Dead }
pub struct Simctl { /* path of simctl */ }
impl Simctl {
    pub fn find() -> Result<Simctl, String>;              // Err: why there are no simulators
    pub fn at(path: PathBuf) -> Simctl;                   // tests
    pub fn list(&self) -> Result<Vec<SimDevice>, String>; // running first, then last used, then name
    pub fn boot(&self, udid: &str) -> Result<(), String>; // returns when it is ready to use
    pub fn touch(&self, udid: &str) -> Result<Touch, String>;
    pub fn repair_touch(&self, udid: &str) -> Result<(), String>;
    pub fn shutdown(&self, udid: &str) -> Result<(), String>;
    pub fn screenshot(&self, udid: &str, name: &str, dir: &Path) -> Result<PathBuf, String>;
    pub fn paste(&self, udid: &str, text: &str) -> Result<(), String>;  // pbcopy, text on stdin
}
```

- [ ] **Step 1: Failing tests**, with a fake `simctl` script and the fixture: only available iPhones and iPads are listed, in that order; `boot` of a running device is fine; `boot` repairs dead touch by itself; a hanging `simctl` is ended after 10 s (180 s for boot) and says so; `screenshot` names the file `iPhone 17 2026-12-28 at 14.03.12.png`, adds ` 2` if taken, replaces `/` and `:` in the device name, and returns the error when the folder can't be written; `paste` puts the text on stdin and never in the arguments; `find` explains a missing Xcode and Command Line Tools alone in different words.
- [ ] **Step 2:** Run `cargo test -p hmux-runtime simctl`. Expected: FAIL.
- [ ] **Step 3: Implement.** Touch is dead if, since the device booted, `backboardd` logged a line that begins "Disconnecting service" and contains "ScreenTouchService", and it hasn't been restarted since. Repair: `simctl spawn <udid> launchctl kickstart -k user/foreground/com.apple.backboardd`, then wait for `bootstatus`. Everything is `spawn`ed without a shell.
- [ ] **Step 4:** Run the tests again. Expected: PASS.
- [ ] **Step 5: Commit** `feat(sim): list, start and stop simulators`

### Task 5: Simulator tabs and choices in the store, and the commands

**Files:**
- Create: `crates/hmux-runtime/src/api/simulators.rs`
- Modify: `crates/hmux-core/src/{store,settings}.rs`, `crates/hmux-runtime/src/{app_state,dto}.rs`, `crates/hmux-runtime/src/api/{mod,tests}.rs`, `src-tauri/src/{commands,lib,api_coverage}.rs`, `crates/hmux-daemon/src/server.rs` (makes the `SimHub` with `Simctl::paste`)

**Interfaces:**
- Produces in the store, on `Workspace`, both `#[serde(default)]`:

```rust
pub struct SimTab { pub id: AgentId /* "sim-<uuid>" */, pub udid: String, pub name: String }
pub struct SimChoice { pub allowed: Vec<SimRef>, pub first: Option<String>, pub last_used: Option<String> }
pub struct SimRef { pub udid: String, pub name: String }
// Workspace { sims: Vec<SimTab>, sim_choice: SimChoice }
Store::open_sim(&mut self, ws, udid, name, beside: Option<&AgentId>) -> Result<SimTab>
Store::set_sim_tab(&mut self, ws, tab: &AgentId, udid, name) -> Result<()>   // the picker
Store::close_sim(&mut self, tab: &AgentId) -> bool
Store::set_sim_choice(&mut self, ws, SimChoice) -> Result<()>
Store::first_sim(&self, ws, installed: &[String]) -> Option<String>
```

- Produces: `Settings.show_simulators: bool`, default true.
- Produces commands (camelCase args): `list_simulators {}` → `{available, reason, devices: SimDeviceDto[]}`; `open_simulator {workspaceId, udid?, besideId?}` → `SimTab`, returned before the boot is done; `switch_simulator {tabId, udid}`; `close_simulator {tabId}`; `boot_simulator {udid}`; `shutdown_simulator {udid}`; `repair_simulator {udid}`; `simulator_screenshot {udid}` → path; `set_simulator_choice {workspaceId, choice}`. `SimDeviceDto` is `SimDevice` plus `touch: 'works'|'dead'|null` and `bootError: string|null`. `WorkspaceDto` gains `sims` and `simChoice`. Event `simulators-changed` with the `list_simulators` payload, sent only when it differs.

- [ ] **Step 1: Failing store tests:**
  - `a_store_without_simulators_loads`, and one with them loads in a struct without the new fields (a copy of today's `Workspace` in the test)
  - `opening_twice_gives_the_same_tab`
  - `it_opens_at_the_right_of_the_tab_beside_it`; in a split of 4 it opens alone; beside a subagent it uses the lead's tab
  - `a_split_with_a_simulator_survives_a_restart`; `prune_groups` keeps its leaf
  - `closing_it_collapses_the_split`; `closing_the_agent_leaves_the_simulator_alone`
  - `first_sim`: Opens first, else last used, else the first allowed one, else the newest installed iPhone; one that isn't installed or isn't allowed is passed over
  - `set_sim_choice` refuses a `first` that isn't ticked when something is ticked
  - `switching_to_a_device_that_has_a_tab_here_is_refused` (the UI selects that tab instead)
- [ ] **Step 2:** Run `cargo test -p hmux-core sim`. Expected: FAIL. Implement. Run again. Expected: PASS.
- [ ] **Step 3: Failing API tests**, with a fake `simctl`: each command is in the dispatch table; `open_simulator` on a device that is off sends `simulators-changed` with `starting`, then `on`; a failed boot gives `bootError`; two boots of one device run once; `shutdown_simulator` only for a device named in the call; without Xcode `available` is false and the others fail with the reason; `show_simulators` off makes `list_simulators` unavailable without touching the stored tabs; the 15 s refresh runs only with a tab and an active window.
- [ ] **Step 4:** Run `cargo test -p hmux-runtime simulators`. Expected: FAIL. Implement; boots run on their own thread. For a device hmux didn't boot, check touch once per boot, on first open. Connect `SimHub`'s `on_state` to a refresh.
- [ ] **Step 5:** Run `cargo test -p hmux-core -p hmux-runtime -p hmux-daemon && cargo test -p hmux`. Expected: PASS.
- [ ] **Step 6: Commit** `feat(sim): simulator tabs and choices per workspace`

### Task 6: The tabs

**Files:**
- Create: `ui/src/app/sim/sim-store.ts` and spec
- Modify: `ui/src/app/{api.service,mock-api,workspace-store,strip,group-layout,rail-label.component,group-view.component,app.component}.ts`, `app.component.html`, their specs

**Interfaces:**
- Consumes: Task 5's commands, DTOs and event.
- Produces: `interface SimTabDto { id: string; kind: 'simulator'; udid: string; name: string }` (`kind` is added in `api.service.ts`); `type TabDto = AgentDto | SimTabDto`; `isSim(t: TabDto): t is SimTabDto`. `stripItems(tabs: TabDto[], …)`, `StripItem.members: { a: TabDto; i: number }[]`.
- Produces: `SimStore { available: Signal<boolean>; reason: Signal<string|null>; devices: Signal<SimDeviceDto[]>; device(udid): SimDeviceDto | null }` and `WorkspaceStore.selectedSim: Signal<SimTabDto | null>`.

- [ ] **Step 1: Failing tests:** in `strip.spec.ts`, a simulator alone or with a terminal is a terminal item, with an agent an agent item, and ⌘N numbers follow the drawn order; dropping a simulator on an agent's cell splits them; two simulators can share a split. In `app.component.spec.ts`: a selected simulator stays selected after a state fetch; `setFocusedAgent(null)` is sent while it has focus; ⌘W closes its tab and doesn't call `shutdown_simulator`; with `available` false its tab is hidden, a split of two shows its agent full size, and `saveGroups` isn't called. In `rail-label.component.spec.ts`: name, "off" and the ⌘ number.
- [ ] **Step 2:** Run `npm --prefix ui test -- --watch=false --include='**/{strip,app.component,rail-label.component,sim-store}.spec.ts'`. Expected: FAIL.
- [ ] **Step 3: Implement** as in mock A: phone or tablet icon and device name in the title bar, open side tabs and collapsed side tabs; muted name and "off" when shut down; icon faded when collapsed and off. Its tab menu has Close tab and Shut Down. The union type makes the compiler name each place that assumed an agent; agent-only actions skip simulators. `group-view` leaves out the veil for a simulator's cell and shows `<hmx-sim-pane>` there, an empty component until Task 7.
- [ ] **Step 4:** Run the tests again. Expected: PASS.
- [ ] **Step 5: Commit** `feat(sim): simulators as tabs`

### Task 7: The pane

**Files:**
- Create: `ui/src/app/sim/{sim-wire,sim-video,sim-pane.component,sim-picker.component}.ts` and specs
- Modify: `ui/src/app/{transport,transport-ws,transport-server,transport-routing,transport-tauri}.ts`, `api.service.ts`, `mock-api.ts`, `ui/src/styles.css`

**Interfaces:**
- Consumes: Task 3's frames, Task 5's commands, `SimStore`.
- Produces on `Transport`: `openSim(udid: string, maxHeight: number, onMsg: (m: SimMsg) => void): SimHandle`, `interface SimHandle { input(e: SimEvent): void; size(maxHeight: number): void; close(): void }`. Always the local server; `TauriTransport` answers with an `unsupported` error. After a reconnect `WsTransport` opens it again under a new ID.
- Produces: `SimMsg` = info, frame or error (as in Task 1); `parseSim(bytes)`; `keyEvent(e: KeyboardEvent): SimEvent | null`.

- [ ] **Step 1: Failing tests.**
  - `sim-wire.spec.ts`: each message kind; cut-off and unknown ones give error `bad_frame`. `keyEvent`: `e.key` `'1'` from AZERTY's shifted digit gives `{t:'text', s:'1'}`; `'é'` gives text; Backspace, arrows, Escape and Tab give keys 42, 79–82, 41 and 43; ⌘ anything, and dead keys, give null.
  - `transport-ws.spec.ts`: frames reach the right pane; terminals are unaffected; after a reconnect the pane opens again, and until then it has been told `reconnecting`.
  - `sim-video.spec.ts`: a delta before the first full picture is skipped; a new info message starts a new decoder; a decoder error asks for a full picture once, then reports.
  - `sim-pane.component.spec.ts`: closes its stream when hidden (tab, workspace or window) and opens it when shown; a click focuses it and Esc goes to the device; ⌘V sends paste; pointer up outside, blur and destroy send `letgo`; a click on the letterbox sends nothing; positions are right at 0, 90, 180 and 270 degrees; below 360 px wide Home, Screenshot and Rotate are in ⋯ and the version is gone; every state below; a screenshot shows "Saved to Desktop" for 3 s, or the error.
- [ ] **Step 2:** Run `npm --prefix ui test -- --watch=false --include='**/{sim/*,transport-ws}.spec.ts'`. Expected: FAIL.
- [ ] **Step 3: Implement** as in the mock. The picture is a canvas, as large as fits, asked for at `min(1400, height × devicePixelRatio)`, resized after 250 ms of quiet. The decoder uses `optimizeForLatency`; each picture is drawn when it is decoded. Moves are sent at most every 16 ms, with the last one before `up` always sent. ⋯ always has Shut Down and Simulator settings…. The wheel becomes a drag that lifts 80 ms after the last event.

| State | Text | Action |
|---|---|---|
| no simulator chosen | No simulator running | Start *name* |
| starting | Starting iPhone 17… | |
| boot failed | Couldn't start iPhone 17, and the reason | Try again |
| `shutdown`, or off | iPhone 17 was shut down | Start |
| deleted | iPhone 17 is not installed any more | picker |
| `unsupported`, `ended`, no picture for 10 s | Can't show the simulator. This Xcode version may not be supported yet. And the reason | Try again |
| no `VideoDecoder` | Showing simulators needs macOS 13.3 or later | |
| `reconnecting` | Reconnecting… | |
| `input` false | the picture, and: Taps don't work with this Xcode | |
| touch dead | the picture, and: Taps don't work on this simulator. Repairing closes its open apps | Repair |

- [ ] **Step 4: The picker** (`.hmx-pop`): the workspace's simulators, a line, the others with Add on hover, then "Simulator settings…". With nothing ticked, one list without Add. Picking one calls `switch_simulator`, or selects the tab that device already has here.
- [ ] **Step 5:** Run the tests again. Expected: PASS.
- [ ] **Step 6: Commit** `feat(sim): the simulator pane`

### Task 8: Opening one

**Files:**
- Modify: `ui/src/app/{palette-entries,palette,agent-kind-list.component,new-agent-menu.component,app.component}.ts`, `app.component.html`, their specs

**Interfaces:**
- Consumes: `open_simulator`, `SimStore`.
- Produces: `AppComponent.openSimulator(udid?: string): Promise<void>`, which opens beside the focused tab and selects the new one.

- [ ] **Step 1: Failing tests:** ⌘K has "Open simulator" and then the devices, running ones first; the + menu under Agents has "Simulator" as its last row, the + under Terminals doesn't, nor does the empty-workspace screen; none of them without `available`, or in a workspace on a remote; opening a device that has a tab selects it; from a split of 4 it opens as its own tab.
- [ ] **Step 2:** Run the specs of the changed files. Expected: FAIL. Implement. Run again. Expected: PASS.
- [ ] **Step 3: Commit** `feat(sim): open a simulator from ⌘K and the + menu`

### Task 9: Settings › Simulators

**Files:**
- Create: `ui/src/app/sim/sim-settings.component.ts` and spec
- Modify: `ui/src/app/settings-panel.component.ts` (section `simulators` after `board`), `app.component.html`, their specs

**Interfaces:**
- Consumes: `set_simulator_choice`, `Settings.showSimulators`, `SimStore`.
- Produces: `openSettings('simulators')` opens on the current workspace; the picker's last row uses it.

- [ ] **Step 1: Failing tests:** the switch saves `showSimulators`, and turned off, the rest of the section is hidden; "Settings for" opens on the current workspace and lists local ones only; ticking saves the ID and name; Opens first offers the ticked ones, or all when none is ticked; unticking the one that opens first clears it; a deleted device shows "not installed" and Remove; without Xcode the section shows `reason`, and in a remote workspace "Simulators run on this Mac, so they can't be used in a workspace on a remote".
- [ ] **Step 2:** Run `npm --prefix ui test -- --watch=false --include='**/{sim-settings,settings-panel}*.spec.ts'`. Expected: FAIL. Implement as in the settings mock, option A, without the agents switch. Run again. Expected: PASS.
- [ ] **Step 3: Commit** `feat(sim): choose simulators per workspace`

### Task 10: In the real app

**Files:**
- Create: `docs/qa/2026-12-28-simulator-pane.md` (date of the run)
- Modify: `docs/design/DESIGN.md` (simulator tab, pane header, never dims), `docs/qa/QA.md`, `README.md` (one line, and Xcode as optional)

- [ ] **Step 1: Ask the owner** before replacing the hmux QA build they are using. Then `npm run build:qa` and install it with `scripts/qa-server.sh`.
- [ ] **Step 2: Look at it** next to the mocks: title-bar tabs, side tabs open and collapsed, beside a chat and beside a terminal, narrow, dark and light, every state in Task 7's table, settings and picker. Fix what differs.
- [ ] **Step 3: Measure as in the proof.** Pass: first picture within 2 s of opening on a running device; at least 30 fps scrolling; Back-button tap to picture under 150 ms; terminal echo with the simulator scrolling at most 5 ms worse than without; `kill -9` on the helper recovers by itself once; no helper left 35 s after the pane closes, or after hmux QA quits.
- [ ] **Step 4: Trim the tap.** Time each step over 20 taps: page to server, server to helper, helper to the device's new picture, encode, server to page, decode and draw. Fix any step of ours over 10 ms that has a plain cause, and write the table down. Don't start on drawing without video; the owner decides that from the numbers.
- [ ] **Step 5: By hand:** iPhone and iPad; iOS 26, and iOS 18 if that runtime is installed (don't download one without asking); with and without Device Hub running, if the owner has closed it; Rotate; Return; `é` and an emoji; ⌘V; screenshot, with macOS's Desktop question answered No and Yes; restart of hmux QA with a split; a device shut down from Terminal; a device deleted.
- [ ] **Step 6: Signing.** A Developer ID build with hardened runtime shows the picture. Write down that notarization is only tested by the next release.
- [ ] **Step 7:** Run `npm test`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test -p hmux-daemon --test e2e`. Expected: all pass. Report any failure by name.
- [ ] **Step 8: Commit** `docs: simulator pane checks`, then the whole-branch review.

## After this plan

Stage 3, agent tools and control, gets its own plan. It uses `SimHub` for looking and tapping, `first_sim` and `sim_choice` for which device an agent gets, and adds the agents switch.
