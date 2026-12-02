# Claude Tabs in tmux Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Claude (ACP) tabs run their adapter inside tmux through a small relay, so they keep working when hmux quits and hmux reconnects to them on relaunch.

**Architecture:** `hmux-hook acp-host` (new) owns the adapter on pipes, logs both directions to `log.jsonl`, and serves one client on `host.sock`. The app gets a host launcher (tmux session per tab) behind the existing `Launcher` → `Spawned` seam, plus an attach path used at startup. The ACP runtime's reader understands the relay's prefixed lines and replays the log quietly (no alerts) before going live; quit disconnects instead of killing.

**Tech Stack:** Rust (std only for the relay: `UnixListener`, `std::process`), tmux via `hmux_core::tmux::Tmux`, Tauri app crate `hmux` (src-tauri), `hmux-hook` crate.

**Spec:** `docs/superpowers/specs/2026-12-02-claude-tabs-in-tmux-design.md`

## Global Constraints

- No conversation text in `events.log` (log ids, line counts, states only).
- Socket paths stay under `hmux_core::paths::MAX_SOCKET_PATH` (100 bytes).
- The relay uses std + existing hmux-hook deps only (`libc`, `serde_json`); its wire format is versioned (`"hello": 1`) and a newer app must accept an older relay's version.
- tmux sessions for Claude tabs must not match `hmux_core::ids::SESSION_PREFIXES` (`hmx-`, `mvy-`, `agm-`), so terminal-tab reconcile and orphan checks ignore them. Use prefix `hmc-`.
- ACP agents keep `Agent::has_tmux() == false`.
- Accepted costs (spec non-goals): no banners/toasts/sounds/wakes/lead reports for what happened while hmux was closed; a reconnected lead's subagent tools are refused until that tab is restarted; queued messages are dropped at quit.
- Run the full suite (`npm test`) and `cargo clippy --workspace --all-targets` clean before the branch is finished.

## Review Focus

1. **A partial line at the replay/live boundary** (adapter writes while a client connects) — must arrive exactly once, whole. Test in Task 1.
2. **Reconnect while a permission card is open** — the card shows again and answering it works (request id recognised). Test in Task 3.
3. **Reconnect mid-turn, turn finishes after reconnect** — tab ends Ready, Done fires once (live), no duplicate prompt block. Test in Task 3.
4. **Relay session killed outside hmux (tmux kill-server, crash)** — tab becomes Crashed/NotStarted, not stuck Running. Test in Task 3 (EOF without `exited` → Crashed).
5. **Stop / Remove / subagent auto-tidy on a tmux-hosted tab** — the tmux session is gone afterwards. Test in Task 2 (`kill` ends session) and Task 3 (stop calls kill).

---

### Task 1: The relay — `hmux-hook acp-host`

**Files:**
- Create: `crates/hmux-hook/src/acp_host.rs`
- Modify: `crates/hmux-hook/src/main.rs` (dispatch `acp_host::ARG` like `mcp::ARG`)

**Interfaces:**
- Produces:
  - CLI: `hmux-hook acp-host --dir <dir> -- <program> [args…]`; `pub const ARG: &str = "acp-host";`
  - Files in `<dir>`: `log.jsonl`, `stderr.log`, `host.sock`.
  - Log line format: `>` + adapter line, or `<` + client line (no space; line content unchanged).
  - Wire (socket), client → host: first line `{"hello":1}`; then raw JSON lines (forwarded to adapter stdin and logged with `<`).
  - Wire, host → client: `{"hello":1,"pid":<adapter pid>}`, then every log line so far (prefixed as in the log), then `{"live":true}`, then each new adapter stdout line prefixed `>` and each adapter stderr chunk as one line prefixed `!` (JSON-string-escaped, live only, not replayed); on adapter exit `{"exited":<code or -1>}` then close.
  - `pub fn serve(dir: &Path, cmd: std::process::Command) -> std::io::Result<i32>` (testable core; `run()` parses args and calls it, exit code = adapter's).

- [ ] **Step 1: Write failing tests** in `acp_host.rs` `mod tests`, using an echo adapter `sh -c 'while IFS= read -r l; do printf "%s\n" "$l"; done'` and a client helper that connects to `<dir>/host.sock`, sends `{"hello":1}`, and reads lines:
  - `logs_both_directions_and_echoes_live`: client sends `{"a":1}`; reads hello, `{"live":true}`, then `>{"a":1}`; `log.jsonl` == `"<{\"a\":1}\n>{\"a\":1}\n"`.
  - `a_second_client_gets_the_whole_log_then_live`: client 1 sends `{"a":1}`, disconnects; client 2 connects, reads hello, `<{"a":1}`, `>{"a":1}`, `{"live":true}`; sends `{"b":2}`; reads `>{"b":2}`.
  - `adapter_keeps_running_with_no_client`: after client 1 disconnects, the adapter pid (from hello) is still alive (`kill -0`).
  - `stderr_reaches_a_live_client`: adapter `sh -c 'echo oops >&2; read l'` → live client reads `!"oops\n"`.
  - `adapter_exit_is_reported_and_serve_returns`: adapter `sh -c 'read l; exit 3'`; client sends a line; reads `{"exited":3}`; `serve` returns `Ok(3)`.
  - `boundary_line_arrives_once` (Review Focus 1): adapter prints 200 numbered lines with no delay; a client connecting mid-stream sees each number exactly once across replay+live, in order.
- [ ] **Step 2: Run** `cargo test -p hmux-hook acp_host` — expect FAIL (module missing).
- [ ] **Step 3: Implement `serve`.** Adapter spawned with piped stdio and `process_group(0)`. One stdout thread: for each line, under a mutex append `>`+line to the log (flush), then if a client is attached and already live, write it to the client. Accept thread: on connect, read hello, then **under the same mutex** reply hello, copy the log file's current contents, write `{"live":true}`, mark this client attached/live (replacing any old client) — the mutex is what makes the boundary exact. A per-client reader thread writes client lines to the log (`<`, under the mutex) and the adapter stdin. stderr thread appends to `stderr.log` (keeping its last 64 KiB) and, if a live client is attached, sends `!` + the chunk as a JSON string. Install SIGHUP/SIGTERM handlers (libc) that kill the adapter's process group (`kill(-pgid, SIGTERM)`, 2 s grace, `SIGKILL`) and exit. Remove a stale `host.sock` before binding; chmod it 0600.
- [ ] **Step 4: Run** `cargo test -p hmux-hook acp_host` — expect PASS.
- [ ] **Step 5: Commit** `feat(hook): acp-host relay keeps a Claude adapter running and logs both directions`

### Task 2: App-side host launcher (tmux session per tab)

**Files:**
- Create: `src-tauri/src/acp_runtime/host.rs`
- Modify: `src-tauri/src/acp_runtime/mod.rs` (`pub mod host;`; add `pub persistent: bool` to `Spawned`, default false everywhere it's built: `app.rs:131`, `tests.rs:275`)

**Interfaces:**
- Consumes: `hmux_core::tmux::{Tmux, SessionSpec}` (`new_session`, `has_session`, `kill_session_if_exists`); `launch::adapter_spec` / `LaunchSpec` as used by `app::real_launcher`.
- Produces:
  - `pub struct Host { tmux: Tmux, root: PathBuf /* <data dir>/acp */, hook: PathBuf /* hmux-hook */ }`
  - `pub fn session_name(agent_id: &str) -> String` → `"hmc-" + agent_id`
  - `impl Host { pub fn new(tmux: Tmux, root: PathBuf, hook: PathBuf) -> Host; pub fn launch(&self, agent_id: &str, spec: &LaunchSpec, cwd: &Path) -> Result<Spawned, LaunchError>; pub fn attach(&self, agent_id: &str) -> Option<Spawned>; pub fn is_live(&self, agent_id: &str) -> bool; pub fn kill(&self, agent_id: &str); }`
  - `pub fn host_launcher(host: Arc<Host>, flavor: Flavor) -> Launcher` (same spec-building as `real_launcher`, then `host.launch`).
  - `Spawned` from `launch`/`attach`: stdin/stdout = the `UnixStream` (cloned halves), stderr = an empty reader (stderr arrives as `!` lines on the stream), `kill` = `Host::kill`, `persistent: true`. The hello line is consumed inside `launch`/`attach`; the stream handed back starts at the first log line.

- [ ] **Step 1: Write failing tests** in `host.rs` (real tmux on a test socket like `app_state` tests do; skip with a printed note if `target/debug/hmux-hook` isn't built — locate via `env!("CARGO_MANIFEST_DIR")/../target/debug/hmux-hook`; the adapter is the echo `sh` from Task 1 via a hand-built `LaunchSpec`):
  - `launch_starts_a_session_and_talks`: `launch` → `has_session("hmc-a1")`; write `{"x":1}\n`; read `{"live":true}` then `>{"x":1}`.
  - `attach_after_drop_replays_the_log`: launch, write a line, drop the Spawned; `attach("a1")` stream yields `<{"x":1}`, `>{"x":1}`, `{"live":true}`.
  - `kill_ends_the_session` (Review Focus 5): `kill("a1")` → `!is_live("a1")` and `attach` → None.
  - `session_names_are_not_terminal_sessions`: `!hmux_core::ids::is_session_name(&session_name("a1"))`.
  - `socket_path_fits`: for a 40-char agent id under a realistic data dir the `host.sock` path ≤ `MAX_SOCKET_PATH` (fall back to `/tmp/hmux-acp-<hash>/` as `paths` does for `hmux.sock` if not).
- [ ] **Step 2: Run** `cargo build -p hmux-hook && cargo test -p hmux --lib acp_runtime::host` — expect FAIL.
- [ ] **Step 3: Implement.** `launch`: clear and recreate `<root>/<agent>/`, `kill_session_if_exists`, `new_session` with `command = [hook, "acp-host", "--dir", dir, "--", program, args…]`, `cwd`, and `env` = the spec's env, then poll for `host.sock` (50 ms, 5 s timeout → `LaunchError::AdapterMissing`), connect, send hello, read hello. `attach`: `has_session` and socket exists → connect + hello, else None.
- [ ] **Step 4: Run** the same command — expect PASS.
- [ ] **Step 5: Commit** `feat(acp): host launcher runs each Claude tab's adapter in its own tmux session`

### Task 3: Runtime — relay lines, quiet replay, disconnect on quit, reconnect

**Files:**
- Modify: `src-tauri/src/acp_runtime/mod.rs` (reader, `Conn`, `Tab`, `stop_all`, new `detach_all`/`reconnect_all`/`set_attacher`)
- Modify: `src-tauri/src/acp_runtime/subagents.rs` (`finish_turn`, `tidy_due` respect quiet)
- Test: `src-tauri/src/acp_runtime/tests.rs`

**Interfaces:**
- Consumes: `Spawned.persistent`; `Host::attach` (wrapped as an attacher by Task 4); relay wire format from Task 1.
- Produces:
  - `pub type Attacher = Arc<dyn Fn(&str) -> Option<Spawned> + Send + Sync>;` `impl AcpRuntime { pub fn set_attacher(&self, a: Attacher); pub fn reconnect_all(&self) -> usize /* tabs reconnected */; pub fn detach_all(&self); }`
  - `Conn.persistent: bool`; `Tab.quiet: bool` (true from attach until `{"live":true}`).
  - `stop_all` unchanged in meaning (kills); quit switches to `detach_all` in Task 4.

Reader rules (one place, `spawn_readers` stdout loop):
- line starts with `>` → strip, handle as an adapter message (today's `on_message`).
- line starts with `<` → `on_sent(agent_id, gen, &Value)`: request with `method` → insert `Pending` by id (map `initialize`→Initialize, `session/new`→New, `session/load`→Load, `session/set_mode`→SetMode, `session/set_config_option`→ApplyConfig, `session/prompt`→Prompt, and push the prompt's text items joined with `\n` as a prompt block); set `next_id = max(next_id, id)`; result/error with `id` and no method (a permission answer) → drop that card as `answer_permission` does; `session/cancel` → nothing.
- `{"live":true}` → clear `tab.quiet`, then set the agent status from the rebuilt tab state (Running if a `Prompt` is pending, Needs you if a card is open, else Idle) via `core.set_status_direct(.., "reconnected", ..)`.
- line starts with `!` → parse the JSON string, append to `tab.stderr` (same tail cap as the stderr thread), for the Crashed state.
- `{"exited":n}` → treat as EOF (today's `on_exit`).
- anything else (unprefixed `{…}`) → adapter message (fake launcher in tests, non-host launches).

Quiet means: in `on_message`, don't dispatch `hooks` and don't call `deliver_due`/`tidy_due`; in the Prompt-response branch skip `mark_due`, queue send, auto-compact and `reload_after_turn`; `finish_turn` records the turn (seq, final message) but doesn't schedule tidy or `route_to_lead`. Conversation, state, config, commands and sink events (blocks/state) still flow.

- [ ] **Step 1: Write failing tests** with an attacher returning a `Spawned` whose stdout is a canned byte stream (plus a pipe for live lines) and whose stdin records writes:
  - `reconnect_rebuilds_the_conversation_quietly`: stream = `<` session/prompt id 7 "hello", `>` agent_message_chunk "hi", `>` result for id 7, `{"live":true}` → blocks are [Prompt "hello", Text "hi"], state Ready, no banners/toasts in `f.banners` / sink, status Idle.
  - `reconnect_mid_turn_then_the_turn_finishes_live` (Review Focus 3): stream = `<` prompt id 3, `{"live":true}`; status Running; then live `>`-less `{"jsonrpc":"2.0","id":3,"result":{"stopReason":"end_turn"}}` → state Ready, exactly one Done banner/toast recorded, exactly one Prompt block.
  - `reconnect_with_an_open_permission_card` (Review Focus 2): stream = `<` prompt id 2, `>` request_permission id 40, `{"live":true}` → state Permission, status NeedsYou; `answer_permission(id, "40", opt)` writes `{"id":40,"result":…}` to stdin.
  - `answered_card_in_the_log_stays_answered`: as above plus `<` `{"jsonrpc":"2.0","id":40,"result":{…}}` before live → state Running, no card.
  - `eof_without_exited_after_reconnect_is_crashed` (Review Focus 4): stream ends after `{"live":true}` → state Crashed.
  - `detach_all_leaves_persistent_adapters_running`: launcher returns `persistent: true` Spawned; `detach_all()` → kill not called, tab state NotStarted, no Crashed.
  - `a_subagent_turn_that_finished_while_closed_does_not_wake_the_lead`: subagent tab reconnected with a finished lead-origin turn in the log → lead has no pending wake.
  - `reconnected_lead_tools_are_refused_until_restart`: after reconnect, `token_ok(lead, any)` is false (no token issued by reconnect).
- [ ] **Step 2: Run** `cargo test -p hmux --lib acp_runtime::tests::reconnect` (and the other names) — expect FAIL.
- [ ] **Step 3: Implement** the reader rules and quiet gates above; `reconnect_all`: for each ACP agent in the store (top-level and subagents) with no live conn, `attacher(id)` → build `Conn { persistent: true, gen: new, .. }`, `tab.quiet = true`, `adopt_parent`, spawn readers; `detach_all`: for each tab, persistent conns → mark `stopping`, drop the conn (closes the socket) without calling `kill`, state NotStarted; non-persistent → `stop`. `stop` / `stop_tab` / tidy keep calling `conn.kill` (Host::kill for persistent).
- [ ] **Step 4: Run** `cargo test -p hmux --lib acp_runtime` — expect PASS, existing tests unchanged.
- [ ] **Step 5: Commit** `feat(acp): reconnect to tmux-hosted Claude tabs and rebuild them quietly from the relay log`

### Task 4: Wiring, quit, startup, and the "hmux closed" messages

**Files:**
- Modify: `src-tauri/src/lib.rs` (build `Host`, use `host_launcher`, `set_attacher`, `reconnect_all` after `enable_mcp`)
- Modify: `src-tauri/src/lifecycle.rs` (`RunEvent::Exit`: `rt.detach_all()`; log line `exit: panes detached, tmux sessions left running, Claude tabs left running`)
- Modify: `crates/hmux-hook/src/mcp.rs` (`forward`: connect failure text)
- Modify: `src-tauri/src/acp_runtime/mcp.rs` (unauthorized text for a reconnected lead)
- Modify: `docs/qa/QA.md` (rows below)

**Interfaces:**
- Consumes: `Host::new`, `host_launcher`, `Host::attach`, `AcpRuntime::{set_attacher, reconnect_all, detach_all}`.
- Produces: user-facing strings (exact):
  - hmux-hook mcp, socket unreachable: `hmux is closed; try again when it is open`
  - app, token rejected for a lead whose conn was reconnected (track `Tab.reconnected: bool`, cleared on fresh start): `hmux restarted; restart this tab to use subagents again`

- [ ] **Step 1: Write failing tests:**
  - `crates/hmux-hook/src/mcp.rs`: `forward_to_a_missing_socket_says_hmux_is_closed` → `Err("hmux is closed; try again when it is open")`.
  - `acp_runtime/tests.rs`: `reconnected_lead_gets_the_restart_message` → `mcp::handle` with a bad token on a reconnected lead returns that exact message; `restart_clears_it` → after `reload`, a fresh token works.
- [ ] **Step 2: Run** `cargo test -p hmux-hook mcp && cargo test -p hmux --lib acp_runtime` — expect FAIL.
- [ ] **Step 3: Implement** the messages; in `lib.rs` create `Host::new(tmux.clone(), core.paths.data_dir.join("acp"), <hmux-hook next to exe>)`; if hmux-hook is missing, keep `real_launcher` (no tmux hosting) and log `acp host unavailable: hmux-hook missing`. Log `acp reconnected N tab(s)` at startup. Add QA rows: quit mid-turn → reopen shows the turn finished; quit with a permission card → reopen, answer it; Stop a tab → `tmux -L <socket> ls` has no `hmc-` session for it; subagent auto-close ends its `hmc-` session.
- [ ] **Step 4: Run** `npm test` and `cargo clippy --workspace --all-targets` — expect all pass, 0 warnings.
- [ ] **Step 5: Manual check** with the dev build (`npm run build:dev`, open by full path): start a long Claude-tab turn, quit hmux Dev, wait, reopen → the turn's output is there and it continues live; `tmux -L hmux-dev ls` shows `hmc-…` sessions while closed.
- [ ] **Step 6: Commit** `feat(acp): Claude tabs keep running when hmux quits`
