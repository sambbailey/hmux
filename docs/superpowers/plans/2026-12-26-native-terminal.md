# Native terminal Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Terminal tabs keep their own history and selection in xterm.js, fed by tmux control mode, and can look like the owner's Ghostty.

**Architecture:** `tmux -C attach-session` over pipes replaces the `tmux attach` PTY. A parser turns its lines into events; a session follows one pane, rebuilds it from a snapshot, then streams live. During a flood it pauses tmux, repaints only the visible screen, and takes one full snapshot when output calms.

**Tech Stack:** Rust (hmux-core, hmux-runtime, hmux-daemon, Tauri), Angular, xterm.js 6, tmux 3.2+.

**Spec:** `docs/superpowers/specs/2026-12-26-native-terminal-design.md`

## Global Constraints

- Work in `.worktrees/native-scrollback`. Never quit, relaunch or `pkill` prod hmux; never run `scripts/e2e-phase1.sh`. App checks use the QA build with a throwaway `HMUX_DATA_DIR` and `HMUX_TMUX_SOCKET`.
- tmux tests use a private `-L` socket and clean it up.
- History: 10,000 lines in xterm and in the snapshot; tmux keeps 50,000.
- Release-build targets, both modes in the same run: typing no worse than Classic; 17 MB file within 20% of Classic; longest stall 50 ms; Ctrl-C in a flood 100 ms.
- UI colours are theme tokens, never raw hex (palette files excepted). JetBrains Mono is for the terminal only.
- No visual change is coded before the owner picks from the mock (Task 7).
- The uncommitted trial code is the starting point; each task replaces its part.

## Verified on tmux 3.5a

- `refresh-client -A '%N:pause'` stops output at once while tmux keeps reading the pane; `'%N:continue'` resumes it.
- Paused flood of 17 MB: 0.65 s (1.33 s unpaused). Full 10,000-line snapshot: 91 ms, contiguous.
- Switching panes sends `%window-pane-changed @W %N`, then `%layout-change`.
- `refresh-client -r '%N:<OSC 10 or 11 reply>'` changes the colour tmux reports.
- tmux answers DA1, DA2, cursor position, XTVERSION, OSC 10 and OSC 11 itself. It does not answer mode queries (DECRQM), so xterm must.

## Review Focus

1. The session ends or tmux dies while paused or mid-snapshot: the tab shows "session ended", never a frozen screen. (Task 2)
2. A character or escape sequence is split across two `%output` lines: it renders whole. (Task 1)
3. Program output that looks like protocol (`%end 1 2 1`, `%output`): shown as text, in a snapshot and live. (Task 1)
4. A large paste (1 MB): arrives complete and in order. (Task 2)
5. A resize during a flood: the final screen matches tmux at the new size. (Task 2)

## Files

| File | Responsibility |
| --- | --- |
| `crates/hmux-core/src/control/mod.rs` | `ControlSession`: process, threads, write / resize / colours |
| `crates/hmux-core/src/control/parser.rs` | control-mode lines to `Event`s; unescape; title filter |
| `crates/hmux-core/src/control/snapshot.rs` | snapshot commands and replay bytes |
| `crates/hmux-core/src/control/flow.rs` | when to pause, repaint and resume (pure) |
| `crates/hmux-core/tests/control_it.rs` | against real tmux |
| `crates/hmux-runtime/src/app_state.rs`, `api/terminals.rs`, `pty_stream.rs` | choose the mode, report it |
| `crates/hmux-daemon/src/{protocol,server}.rs`, `ui/src/app/transport*.ts` | negotiate it remotely |
| `ui/src/app/terminal-native.ts` | query handling and chunked writes |
| `scripts/bench-terminal.sh`, `scripts/bench-terminal.js` | the benchmark |

---

### Task 1: Parser and snapshot

**Files:** Create `control/{mod,parser,snapshot}.rs` from the trial's `control.rs` (delete it). Tests inline.

**Interfaces — Produces:**

```rust
pub enum Event {
    Output { pane: String, data: Vec<u8> },
    Reply { lines: Vec<Vec<u8>>, ok: bool }, // our commands only (flags field 1)
    PaneChanged { pane: String },
    LayoutChanged,
    Exit,
}
impl Parser { pub fn line(&mut self, line: &[u8]) -> Option<Event>; }
impl TitleFilter { pub fn push(&mut self, data: &[u8], out: &mut Vec<u8>); }
/// Number of replies `commands` produces.
pub const REPLIES: usize;
pub fn commands(target: &str) -> String;
pub struct Snapshot { pub pane: String, pub panes: u32, pub zoomed: bool, pub bytes: Vec<u8> }
pub fn build(replies: &[Vec<Vec<u8>>]) -> anyhow::Result<Snapshot>;
```

- [ ] **Step 1: Write the failing tests**
  - Keep the trial's three tests, adapted to the new types.
  - `block_end_must_match_its_begin`: inside `%begin 5 9 1`, the lines `%end 1 2 1` and `%output %0 x` are body; only `%end 5 9 1` ends it.
  - `live_output_that_looks_like_protocol_is_text`: `%output %3 %end 5 9 1` gives `Output { pane: "%3", data: b"%end 5 9 1" }`.
  - `utf8_split_across_outputs_survives`: `❯` cut after its first byte over two lines concatenates to the original bytes.
  - `snapshot_starts_with_a_reset`: `build(..).bytes` starts with `\x1bc`.
  - `alternate_screen_restores_the_shell_under_it`: history, saved screen, `\x1b[?1049h`, then the app's screen, in that order.
- [ ] **Step 2:** `cargo test -p hmux-core --lib control::` — expect compile failures.
- [ ] **Step 3: Implement.** Match `%end` / `%error` on both the time and number of their `%begin`. Add `#{pane_id} #{window_panes} #{window_zoomed_flag}` to the metadata. `\x1bc` lets a later snapshot replace the terminal's content in-band, with no new message type.
- [ ] **Step 4:** Run again — expect all pass.
- [ ] **Step 5:** Commit `feat(terminal): parse tmux control mode and rebuild a pane`.

### Task 2: Session with flood control (go / no-go)

**Files:** Create `control/flow.rs`, `tests/control_it.rs`, `scripts/bench-terminal.{sh,js}` (port `/tmp/hmux-bench/{run.sh,suite.js,integrity.js}`). Modify `control/mod.rs`, `crates/hmux-runtime/src/pty_stream.rs`.

**Interfaces — Produces:**

```rust
pub enum Action { None, Pause, Repaint, Resume }
impl Flow {
    pub fn on_output(&mut self, bytes: usize, backlog: usize, now: Instant) -> Action;
    pub fn on_tick(&mut self, screen_changed: bool, backlog: usize, now: Instant) -> Action;
}
pub fn spawn(attach_argv: &[String], cols: u16, rows: u16,
    on_data: impl FnMut(&[u8]) + Send + 'static,
    backlog: impl Fn() -> usize + Send + 'static,
    on_exit: impl FnOnce() + Send + 'static) -> anyhow::Result<ControlSession>;
impl ControlSession {
    pub fn write(&self, data: &[u8]) -> anyhow::Result<()>;
    pub fn resize(&self, cols: u16, rows: u16) -> anyhow::Result<()>;
    pub fn set_colors(&self, fg: [u8; 3], bg: [u8; 3]) -> anyhow::Result<()>;
}
// pty_stream.rs
trait PtyOut { fn send(&self, bytes: &[u8]); fn backlog(&self) -> usize { 0 } }
```

Decisions:
- Pause when more than 256 KB arrives within 50 ms, or `backlog` exceeds 256 KB.
- While paused, tick every 50 ms and capture the visible screen; send it only if it changed. Resume after two equal captures and a backlog under 32 KB: `continue` and the full snapshot go in one command line.
- Pane switch: on `PaneChanged`, snapshot the new pane, then accept only its output; keys go to that pane id. If `panes > 1 && !zoomed`, send `resize-pane -Z` first, so the pane fills the tab.
- Resize: send the size; if paused, the resume snapshot covers it.

- [ ] **Step 1: Write the failing `Flow` tests:** `keystrokes_never_pause`, `a_flood_pauses_once`, `a_slow_client_pauses`, `resumes_after_two_equal_screens`, `stays_paused_while_backlogged`.
- [ ] **Step 2: Write the failing integration tests** with a helper that collects `on_data` bytes and compares them with `capture-pane`:
  - `attach_replays_history_then_live`: 300 numbered lines before attach and 300 after, each exactly once and in order.
  - `flood_ends_with_the_last_10000_lines`: after 200,000 numbered lines, the bytes after the last `\x1bc` hold a contiguous run ending at the final line.
  - `follows_the_active_pane`: two panes print `LEAD` and `MATE`; after `select-pane`, output after the last reset has only the selected pane's text, and a written key reaches only that pane.
  - `a_1mb_paste_arrives_complete`: written to `cat > file` in raw mode; the file's bytes are equal.
  - `resize_during_a_flood_matches_tmux`.
  - `kill_session_while_paused_calls_on_exit` within 2 s.
  - `drop_keeps_the_session`.
- [ ] **Step 3:** Run both — expect failures.
- [ ] **Step 4: Implement** `Flow`, then the session.
- [ ] **Step 5:** `cargo test -p hmux-core control` — expect all pass.
- [ ] **Step 6: Benchmark.** Build the QA flavour in release mode, run `scripts/bench-terminal.sh` (typing, 17 MB, stall, Ctrl-C, six 9,000-line integrity runs, Native and Classic, three rounds). It prints a table and exits 1 if a target is missed.
- [ ] **Step 7: Gate.** If a target is missed after tuning the thresholds, stop and report the numbers to the owner. Otherwise commit `feat(terminal): control-mode session with flood control`.

### Task 3: Use it for local tabs

**Files:** Modify `crates/hmux-core/src/{settings,tmux}.rs`, `crates/hmux-runtime/src/app_state.rs`, `api/terminals.rs`, `src-tauri/src/commands.rs`, `src-tauri/src/lib.rs`, `src-tauri/src/api_coverage.rs`.

**Interfaces — Produces:**

```rust
pub struct AttachPaneArgs { agent_id, cols, rows, #[serde(default)] pub native: bool }
#[derive(Serialize)] pub struct Attached { pub gen: u64, pub native: bool }  // attach_pane(_as) returns this
pub struct PaneColorsArgs { agent_id: String, fg: String, bg: String }       // "#rrggbb"; method `pane_colors`
impl Tmux { pub fn supports_native(&self) -> bool; }                         // cached `tmux -V` >= 3.2
```

Setting: `native_terminal: bool` (`nativeTerminal`), default `true`, also when missing from an old file. No Settings UI.

- [ ] **Step 1: Failing tests:** `native_only_when_asked_enabled_and_supported` (all eight combinations), `parses_tmux_versions` (`3.5a`, `3.2`, `next-3.6` true; `3.1c` and garbage false), `older_settings_files_default_native_on`, `pane_colors_rejects_bad_hex`, `pane_colors_is_a_no_op_for_classic`.
- [ ] **Step 2:** Run — expect failures.
- [ ] **Step 3: Implement.** Replace the trial's tab-name check with `args.native && settings.native_terminal && tmux.supports_native()`. Keep `PaneConn`. If the control client fails to start, log it and attach Classic. `pane_colors` applies to every native attach of the agent.
- [ ] **Step 4:** `cargo test -p hmux-core && cargo test -p hmux-runtime && cargo test -p hmux` — expect pass.
- [ ] **Step 5:** Commit `feat(terminal): native attach for local tabs`.

### Task 4: Terminal pane

**Files:** Create `ui/src/app/terminal-native.ts` and its spec. Modify `terminal-pane.component.ts`, `agent-cell.component.ts` (remove the `native` input), `transport.ts`, `transport-tauri.ts`, `api.service.ts`, `mock-api.ts`, and their specs.

**Interfaces — Produces:**

```ts
export const NATIVE_SCROLLBACK = 10_000;
export function swallowQueries(term: Terminal): IDisposable;
export function writeChunked(term: Pick<Terminal, 'write'>, bytes: Uint8Array): void; // 32 KB pieces
interface PtyHandle { gen: number; native: boolean; /* … */ }
paneColors(agentId: string, fg: string, bg: string): Promise<void>; // HmuxApi
```

- [ ] **Step 1: Failing tests** (real `Terminal` from xterm for the first two):
  - `swallows_only_what_tmux_answers`: DA1, DA2, `CSI 6n`, XTVERSION, OSC 10/11 `?` produce no `onData`; `CSI ? 2004 $ p` still does; setting OSC 11 still works.
  - `queries_stay_swallowed_after_a_reset`: the same after `\x1bc`.
  - `writes_large_output_in_32k_pieces_in_order`.
  - `falls_back_when_the_stream_is_classic`: a handle with `native: false` sets scrollback to 0 and disposes the handlers.
  - `sends_theme_colours_on_attach_and_theme_change`; a rejected call is ignored.
- [ ] **Step 2:** `npx ng test --watch=false --include=…` — expect failures.
- [ ] **Step 3: Implement.** Start as native, because bytes can arrive before the reply, then fall back if the reply says Classic. Keep `__hmxTerm` for now.
- [ ] **Step 4:** Run the four affected specs — expect pass.
- [ ] **Step 5: Check in the QA app:** highlight survives release and new output; ⌘C, ⌘V, ⌘-click, ⌥-drag and dictation still work; vim scrolls and selects itself; tab reopen and split panes keep the screen. Screenshot each and look at it.
- [ ] **Step 6:** Commit `feat(terminal): history and selection in the terminal itself`.

### Task 5: Remote connections

**Files:** Modify `crates/hmux-daemon/src/{protocol,server}.rs`, `ui/src/app/transport-ws.ts`, and their tests.

**Interfaces:** `PtyOpen` gains `#[serde(default)] native: bool`; `PtyOpened` gains `#[serde(default)] native: bool`. `StreamOut::backlog()` returns the bytes queued for that client.

- [ ] **Step 1: Failing tests:** `pty_open_without_native_is_classic`, `opened_reports_the_mode`, `backlog_counts_queued_bytes_and_falls_as_they_are_sent` (Rust); `a_daemon_that_does_not_say_is_classic`, `asks_for_native_again_after_a_reconnect` (UI).
- [ ] **Step 2:** Run — expect failures. **Step 3:** Implement. **Step 4:** Run `cargo test -p hmux-daemon` and the ws spec — expect pass.
- [ ] **Step 5:** Commit `feat(daemon): native terminal streams`.

### Task 6: Real-use check

- [ ] **Step 1:** In the QA app: a Claude Code tab (its input box, scrolling, links, copy); an agent team (open a teammate, return to the lead, no mixed output); a light theme (programs see a light background); quit and reopen the app.
- [ ] **Step 2:** Against a local daemon on throwaway data: open, flood, drop the connection, reconnect. Then an older released daemon: it must work as Classic.
- [ ] **Step 3:** Fix what fails, with a regression test each. The owner tries it on their own trackpad before the look work starts.

### Task 7: Look — mock and pick

- [ ] **Step 1:** Read `docs/design/DESIGN.md`. Create `docs/design/ghostty-look-mock.html`: the same Claude Code and shell content as (A) today, (B) JetBrains Mono with line height 1.0 and 2px padding, (C) B plus Cutie Pro over the whole app window.
- [ ] **Step 2:** Show the owner next to a Ghostty screenshot. **Wait for their pick.** Commit the mock.

### Task 8: Look — build the pick

**Files:** `ui/package.json`, `ui/angular.json` (`@fontsource/jetbrains-mono` 400, 700, and italics), `terminal-pane.component.ts`, `terminal-themes.ts`, `theme.ts`, `styles.css`, `crates/hmux-core/src/settings.rs`, `docs/design/DESIGN.md`.

Cutie Pro (`cutie-pro`, dark) starts from Ghostty's file: background `#181818`, foreground `#d5d0c9`, cursor `#efc4cd`, selection `#363636`; ANSI 0-15: `#000000 #f56e7f #bec975 #f58669 #42d9c5 #d286b7 #37cb8a #d5c3c3 #88847f #e5a1a3 #e8d6a7 #f1bb79 #80c5de #b294bb #9dccbb #ffffff`.

- [ ] **Step 1: Failing tests:** the theme appears in both tables with background `(0x18, 0x18, 0x18)`; the terminal font starts with `"JetBrains Mono"` and `lineHeight` is 1.
- [ ] **Step 2:** Run — expect failures.
- [ ] **Step 3: Implement** the picked option. Padding goes on the host's wrapper, not the element FitAddon measures. Load the font before the first fit. Change a colour only where `check-themes.mjs` fails.
- [ ] **Step 4:** `npm --prefix ui test -- --watch=false` — expect pass, including the theme check. Compare a QA screenshot with the mock.
- [ ] **Step 5:** Commit `feat(ui): JetBrains Mono terminal and Cutie Pro theme`.

### Task 9: Finish

- [ ] **Step 1:** Run the benchmark one last time, then remove `__hmxTerm` (the benchmark script notes how to add it back) and every `SPIKE` comment (`grep -rn SPIKE crates ui/src src-tauri` prints nothing).
- [ ] **Step 2:** Document `nativeTerminal` and the fallback in `README.md`; update the spec's status and its numbers.
- [ ] **Step 3:** Full suite: `cargo test --workspace`, the `dev` and `qa` feature runs, and the UI tests. Expect all pass.
- [ ] **Step 4:** Commit. Pushing and merging wait for the owner.
