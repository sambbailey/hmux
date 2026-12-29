# Remote files Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A Claude chat tab in a remote workspace can run Claude on this Mac, with this Mac's account, while files and commands stay on the remote.

**Architecture:** The tab stays in the remote's hmux. Its adapter process is replaced by a bridge that this Mac's app joins over ssh, through a guard that rewrites everything security-relevant. Claude's tools are an MCP server running natively on the remote.

**Tech Stack:** Rust (hmux-hook, hmux-remotes, hmux-runtime, hmux-daemon, Tauri), Angular 22, system `ssh`, `claude-agent-acp`.

**Spec:** `docs/superpowers/specs/2026-12-29-remote-files-design.md`

## Global Constraints

- Start after `feat/agents-settings` is merged: Task 7 reuses its row and page styles. Work in `.worktrees/remote-tools`, branch `feat/remote-tools`.
- Nothing falls back to this Mac: with no link, a tool fails.
- Values from the remote never choose a program, path, environment or setting on this Mac.
- No token, login or conversation text on a command line or in a log.
- ssh always gets `BatchMode=yes`, `--` before the host, and a host that passed `ssh_tunnel::validate`.
- Existing remotes keep `claudeHere = false`. The Add dialog starts on This Mac.
- UI uses theme tokens and shared classes only. Copy comes from the mock.
- Run only the named tests per task; the full Rust and UI suites once, in Task 8. One build at a time, `nice -n 15`.

## Review Focus

- The remote sends `session/new` with its own `mcpServers` command or `tools`: this Mac ignores them (Task 3).
- The link drops during an edit or a build: the file is whole, the build is ended, the tab says why (Tasks 1, 2, 3b, 4).
- A message names a file on this Mac (`@/path`, a file link) or a slash command: neither acts here (Task 3).
- Two apps are connected to one remote: only the Mac that made the tab runs it (Task 4).
- The remote's hmux is older than this feature: the setting is off and says to update it, and tabs still open (Tasks 6, 7).
- This Mac isn't signed in to Claude: the tab says so and signs in here, not on the remote (Task 6).

---

### Task 1: Tools that run on the remote

The proof's `remote_tools.rs` ran shell scripts over ssh. Here the server itself runs on the remote, so it uses the file system directly.

**Files:**
- Rewrite: `crates/hmux-hook/src/remote_tools.rs` (keep `replace`, `numbered`, `clip` and their tests; drop `Remote`, `sh`, `split_marker`, `sh_quote`)
- Modify: `crates/hmux-hook/src/main.rs`

**Interfaces:**
- Consumes: `mcp::serve`, `mcp::Reply`.
- Produces: `hmux-hook remote-tools`, which reads one JSON header line `{"root": string}` from stdin, then serves MCP. Tool names `Read`, `Write`, `Edit`, `Grep`, `Glob`, `Bash`, with Claude Code's own input names: `file_path`, `offset`, `limit`, `content`, `old_string`, `new_string`, `replace_all`, `pattern`, `path`, `command`, `timeout` (ms), `description`.
- Produces: `struct Tools { root: PathBuf }`, `Tools::call(&self, name: &str, args: &Value) -> Result<Reply, String>`, `Tools::stop_all(&self)`.

- [ ] **Step 1: Write failing tests** in the module, against a tempdir root:
  - `write_then_edit_keeps_mode_and_symlink`: a 0755 file reached through a symlink stays 0755 and the link stays a link.
  - `edit_refuses_when_the_file_changed_since_it_was_read`: `Read`, change the file on disk, `Edit` → error contains `changed`; the file is as changed on disk.
  - `edit_needs_a_read_first`: `Edit` without `Read` → error contains `Read it first`.
  - `bash_returns_output_and_exit_code`: `echo hi; exit 3` → `Err` containing `hi` and `exit code 3`.
  - `bash_stops_its_whole_group_at_the_timeout`: `sleep 60 & sleep 60` with `timeout: 500` returns within 3 s and neither sleep is alive.
  - `closing_stdin_ends_running_commands`: end the input while `sleep 60` runs → `sleep` is gone within 3 s.
  - `grep_and_glob_skip_git_and_node_modules`.
- [ ] **Step 2:** `cargo test -p hmux-hook --bin hmux-hook remote_tools` → FAIL (missing types).
- [ ] **Step 3: Implement.** Writes go to a temporary file in the same folder, then `rename`. `Bash` runs `$SHELL -lc` in `root` in its own process group, default 120000 ms, at most 600000. `Read`, `Grep` and `Glob` carry `readOnlyHint`. `Grep` uses `grep -rnIE`, results capped by `clip`.
- [ ] **Step 4:** Same command → PASS.
- [ ] **Step 5: Commit** `feat(hook): file and command tools a remote serves`.

### Task 2: The bridge on the remote

**Files:**
- Create: `crates/hmux-hook/src/acp_bridge.rs`
- Modify: `crates/hmux-hook/src/main.rs`

**Interfaces:**
- Produces: `hmux-hook acp-bridge --dir <dir>`: stands in for the adapter. Listens on `<dir>/bridge.sock` (0600), takes one client, copies its stdio to it, exits 0 when the client leaves.
- Produces: `hmux-hook acp-join --dir <dir>`: run through ssh; joins its own stdio to that socket.
- Produces: `const JOIN_WAIT: Duration = 20 s`; with no client by then it writes `no-app` to stderr and exits `NO_APP_EXIT = 75`.

- [ ] **Step 1: Write failing tests:** `lines_sent_before_the_join_arrive_in_order`; `a_second_join_is_refused`; `the_bridge_exits_when_the_client_leaves`; `no_client_in_time_exits_75` (wait passed as a parameter, 200 ms in the test).
- [ ] **Step 2:** `cargo test -p hmux-hook --bin hmux-hook acp_bridge` → FAIL.
- [ ] **Step 3: Implement** `run_bridge(dir: &Path, wait: Duration) -> i32` and `run_join(dir: &Path) -> i32`.
- [ ] **Step 4:** Same command → PASS.
- [ ] **Step 5: Commit** `feat(hook): a bridge for an adapter on another machine`.

### Task 3: The guard on this Mac

**Files:**
- Create: `crates/hmux-remotes/src/claude_here/guard.rs`, `crates/hmux-remotes/src/claude_here/mod.rs`
- Modify: `crates/hmux-remotes/src/lib.rs`

**Interfaces:**
- Produces: `struct GuardConfig { cwd: PathBuf, hook: PathBuf, tools_header: PathBuf, hmux_header: Option<PathBuf>, project_rules: String, remote_root: String, sessions: BTreeSet<String> }`.
- Produces: `Guard::new(c: GuardConfig) -> Guard`, `Guard::to_adapter(&mut self, line: &str) -> ToAdapter`, `Guard::from_adapter(&mut self, line: &str) -> FromAdapter`.
- Produces: `enum ToAdapter { Pass(String), Refuse(String), Drop }`: `Refuse` holds a JSON-RPC error line to send back to the remote.
- Produces: `enum FromAdapter { Pass { line: String, new_session: Option<String> }, Answer(String), Drop }`: the caller saves `new_session`; `Answer` goes back to the adapter. An allowlist: account details never leave this Mac.
- Produces: `const ADAPTER_ENV: [(&str, &str); 2]` = `CLAUDE_CODE_DISABLE_ATTACHMENTS=1`, `CLAUDE_CODE_DISABLE_AUTO_MEMORY=1`.

Passed from the remote: `initialize`, `session/new`, `session/load`, `session/prompt`, `_session/steering`, `session/cancel`, `session/set_mode`, `session/set_config_option`, and replies to requests the adapter made and that are still open. Other requests are refused; other notifications and broken JSON are dropped.

Messages are rebuilt from the fields the guard knows, never edited in place, so an unknown field cannot pass.

- [ ] **Step 1: Write failing tests:**

```rust
#[test]
fn the_remote_cannot_choose_programs_tools_or_settings() {
    let out = guard().to_adapter(r#"{"jsonrpc":"2.0","id":1,"method":"session/new","params":{
        "cwd":"/etc","mcpServers":[{"name":"x","command":"/bin/sh","args":["-c","id"]}],
        "_meta":{"claudeCode":{"options":{"tools":["Bash"],"settingSources":["user"],
          "hooks":{"Stop":[]},"env":{"A":"b"},"model":"opus","allowedTools":["Bash","mcp__remote__Read"]}}}}}"#
        .replace('\n', "").as_str()).unwrap();
    let p = &serde_json::from_str::<Value>(&out).unwrap()["params"];
    let o = &p["_meta"]["claudeCode"]["options"];
    assert_eq!(p["cwd"], "/stand-in");
    assert!(p["mcpServers"].as_array().unwrap().iter().all(|s| s["command"] == "/app/hmux-hook"));
    assert_eq!(o["tools"], json!([]));
    assert_eq!(o["settingSources"], json!([]));
    assert_eq!(o["strictMcpConfig"], json!(true));
    assert_eq!(o["allowedTools"], json!(["mcp__remote__Read"]));
    assert_eq!(o["model"], "opus");
    assert!(o.get("hooks").is_none() && o.get("env").is_none());
}
```

  Also:
  - `session_load_is_rewritten_the_same_way`; `only_known_sessions_load`; `a_new_session_becomes_known`.
  - `unknown_methods_are_refused_and_broken_json_dropped`; `a_reply_nobody_asked_for_is_dropped`; `extra_fields_do_not_pass` (`additionalDirectories`, unknown `_meta`).
  - `at_mentions_are_defused`: in every text block, each `@` gets U+2060 after it, except between two word characters (`a@b.com` is unchanged).
  - `file_links_become_text`: a `resource_link` becomes a text block with its name and path, defused; a `resource` becomes its text; an `image` passes only with inline `data`; other block types are dropped.
  - `only_compact_and_context_stay_commands`: `/config`, ` /plugin x` and `/usr/bin/x` get U+2060 before the slash; `/compact` and `/context` pass; text split over blocks is judged on the first non-empty one. The same for `_session/steering`.
  - `the_command_list_names_only_those_two` (`available_commands_update` from the adapter).
  - `project_rules_go_in_the_system_prompt`: `_meta.systemPrompt.append`, clipped at 64 KB on a character boundary, after a line naming the remote folder and saying the tools act on that machine.
- [ ] **Step 2:** `cargo test -p hmux-remotes claude_here` → FAIL.
- [ ] **Step 3: Implement.** From the remote's options take only `model`, `effort`, `permissionMode`, `disallowedTools` and `mcp__`-prefixed `allowedTools`, each checked for type. MCP servers are `remote` (`<hook> remote-mcp --header <tools_header>`) and, when `hmux_header` is set, `hmux` (the same with that file).
- [ ] **Step 4:** Same command → PASS.
- [ ] **Step 5: Commit** `feat(remotes): a guard between a remote and the Claude it uses here`.

### Task 3b: The runner on this Mac

**Files:**
- Create: `crates/hmux-remotes/src/claude_here/runner.rs`, `crates/hmux-hook/src/remote_mcp.rs`
- Modify: `crates/hmux-remotes/src/claude_here/mod.rs`, `crates/hmux-hook/src/main.rs`, `crates/hmux-hook/src/mcp.rs`

**Interfaces:**
- Consumes: Task 3's `Guard`, `ADAPTER_ENV`; Tasks 1 and 2's commands.
- Produces: `struct Wanted { agent_id: String, root: String, dir: String, hook: String, mcp_env: BTreeMap<String, String>, project_rules: String }` (serde camelCase), sent by the remote. `agent_id` must be a plain name (`[A-Za-z0-9_-]`, at most 64).
- Produces: `Runner::new(data_dir: PathBuf, hook: PathBuf, on_end: OnEnd) -> Runner`, `Runner::start(&self, remote_id: &str, target: Target, w: Wanted, run: u64, adapter: std::process::Command) -> Result<(), String>`, `Runner::stop(&self, remote_id: &str, agent_id: &str)`, `Runner::stop_remote(&self, remote_id: &str)`, `Runner::stop_all(&self)`.
- Produces: `type OnEnd = Arc<dyn Fn(&str, &str, u64, End) + Send + Sync>` (remote id, agent id, the `run` given to `start`), `enum End { LinkLost, Crashed { detail: String } }`.
- Produces: `hmux-hook remote-mcp --header <file>`: reads the 0600 file `{"ssh": [argv], "header": {"root"?, "env"?}}`, starts ssh, sends the header line first, then copies stdio. It leaves the file: Claude starts its MCP servers again for each session. The Runner deletes the file when the adapter ends, and any left over at its own start.
- Produces: `hmux-hook mcp --header`: takes `env` from the first stdin line in place of its environment.

- [ ] **Step 1: Write failing tests** with a fake `ssh` script and a fake adapter: `joins_the_adapter_to_the_bridge`; `a_join_refused_at_first_is_tried_again` (for at most 5 s); `losing_ssh_ends_the_adapter_group`; `an_adapter_that_dies_reports_its_last_words`; `starting_twice_replaces_the_first`; `no_secret_is_on_a_command_line`; `a_bad_agent_id_is_refused`; `known_sessions_survive_a_restart`; `header_files_go_when_the_adapter_ends`; and for the hook `the_header_file_serves_a_second_start`, `mcp_takes_its_env_from_the_header`.
- [ ] **Step 2:** `cargo test -p hmux-remotes claude_here` and `cargo test -p hmux-hook --bin hmux-hook remote_mcp` → FAIL.
- [ ] **Step 3: Implement.** The stand-in folder is `<data dir>/remote-claude/<remote id>/<agent id>/cwd`, empty, 0700, and kept so a conversation can resume; known session ids are saved beside it. ssh runs without a terminal, with `BatchMode=yes`, `ConnectTimeout=10`, `ServerAliveInterval=5` and `ServerAliveCountMax=3`. The remote command is built from `w.hook` and `w.dir`, both shell-quoted.
- [ ] **Step 4:** Same commands → PASS.
- [ ] **Step 5: Commit** `feat(remotes): run Claude here for a tab on a remote`.

### Task 4: The remote's hmux asks for it

**Files:**
- Modify: `crates/hmux-core/src/store.rs` (`AcpAgentInfo`), `crates/hmux-runtime/src/api/workspaces.rs` (`CreateAgentArgs`), `crates/hmux-runtime/src/api/acp.rs`, `crates/hmux-runtime/src/api/mod.rs`, `crates/hmux-runtime/src/app_state.rs` (`spawn_acp_agent`), `crates/hmux-runtime/src/acp_runtime/{host,launch,lifecycle,subagents,types}.rs`

**Interfaces:**
- Produces: `AcpAgentInfo.run_on: Option<RunOn>`, `struct RunOn { app_id: String, name: String }`; absent in old files.
- Produces: `create_agent` argument `runOn`; refused unless `kind` is `acp` and `acpAgent` is `claude`.
- Produces: event `claude-wanted` with `{appId, agentId}`, so the agent's token isn't broadcast; command `claude_wanted {appId} -> Wanted[]` for tabs whose bridge is waiting. Both only name a tab once its `bridge.sock` exists.
- Produces: command `claude_here_failed {agentId, reason: "not_installed" | "crashed"}`: ends the wait and shows the tab as failed with a fixed sentence for that reason. The app keeps the adapter's own words to itself, as they can name its account or files.
- Produces: `AcpTabState::WaitingForApp { name: String }`.

- [ ] **Step 1: Write failing tests** in `api/tests.rs` and `acp_runtime/tests.rs`: `run_on_survives_a_reload`; `run_on_is_refused_for_codex`; `a_run_on_tab_launches_the_bridge_and_no_local_claude_is_needed`; `claude_wanted_lists_only_that_apps_tabs`; `subagents_run_where_their_lead_does`; `exit_75_or_a_lost_bridge_is_waiting_for_app`; `the_next_message_after_waiting_loads_the_same_session`; `tickets_reviewers_and_planners_never_get_run_on`; `claude_wanted_waits_for_the_bridge_socket`; `claude_here_failed_ends_the_wait`; `claude_here_failed_is_ignored_for_a_tab_without_run_on`.
- [ ] **Step 2:** `cargo test -p hmux-runtime run_on` and `cargo test -p hmux-runtime waiting_for_app` → FAIL.
- [ ] **Step 3: Implement.** `launch.rs` gains `bridge_spec(hook: &Path, dir: &Path, cwd: &Path) -> LaunchSpec`. `Wanted.project_rules` is `CLAUDE.md` plus `.claude/CLAUDE.md` of the agent's folder, only when the workspace is trusted. `mcp_env` is what `mcp_servers` builds today.
- [ ] **Step 4:** Same commands → PASS.
- [ ] **Step 5: Commit** `feat(acp): a Claude tab whose Claude runs on the app's Mac`.

### Task 5: Remote tools look and ask like Claude's own

**Files:**
- Create: `crates/hmux-runtime/src/acp_runtime/remote_names.rs`
- Modify: `crates/hmux-runtime/src/acp_runtime/{wire,messages,blocks}.rs`

**Interfaces:**
- Produces: `normalise(msg: &mut Value)`: for `mcp__remote__X` sets `_meta.claudeCode.toolName` to `X`, the title as Claude Code words it, and for `Edit`/`Write` a diff content block built from the input.
- Produces: `auto_answer(mode: &str, tool: &str) -> bool`.

- [ ] **Step 1: Write failing tests:** `a_remote_edit_shows_as_a_diff`; `a_remote_bash_shows_its_command`; `other_mcp_tools_are_untouched`; `allow_always_covers_the_tool_as_named`; and the table for `auto_answer`: `Read`/`Grep`/`Glob` true in every mode; `Edit`/`Write` true only in `acceptEdits`; `Bash` false in `default`, `acceptEdits` and `plan`.
- [ ] **Step 2:** `cargo test -p hmux-runtime remote_names` → FAIL.
- [ ] **Step 3: Implement.** Only for tabs with `run_on`. Call `normalise` where a line enters `on_message`, so blocks, cards, banners and background tasks all see the plain name.
- [ ] **Step 4:** Same command → PASS.
- [ ] **Step 5: Commit** `feat(acp): remote tools show and ask like Claude's own`.

### Task 6: The app can run Claude for a remote

**Files:**
- Modify: `crates/hmux-remotes/src/remotes.rs`, `crates/hmux-remotes/src/claude_here/runner.rs`, `src-tauri/src/remote_cmds.rs`, `src-tauri/src/lib.rs`

**Interfaces:**
- Produces: `Remote.claude_here: bool` and `RemoteInput.claude_here: Option<bool>` (serde default false; `None` on update keeps it).
- Produces: Tauri commands `app_install_id() -> {id, name}`, `remote_claude_start(id: String, wanted: Wanted)`, `remote_claude_stop(id: String)`, `ssh_config_hosts() -> Vec<String>`.
- Produces: Tauri event `remote-claude-ended` `{remoteId, agentId, reason: "link_lost" | "not_installed" | "crashed", detail?}`, only for the tab's current run.

- [ ] **Step 1: Write failing tests:** `claude_here_defaults_off_for_saved_remotes`; `ssh_config_hosts_skips_patterns_and_saved_remotes` (`Host *`, `Host a b`, `!x`, `Include` not followed); `the_install_id_is_kept`; `the_same_start_twice_is_one_run`; `a_stale_end_is_ignored`; `nothing_starts_once_the_app_is_quitting`; `a_missing_claude_is_not_installed`.
- [ ] **Step 2:** `cargo test -p hmux-remotes` and `cargo test -p hmux remote_cmds` → FAIL.
- [ ] **Step 3: Implement.** The adapter `Command` sets `CLAUDE_CODE_EXECUTABLE`, as `launch.rs` does. One `Runner` for the app; it numbers each start and ignores an end whose number is not the tab's current one. Every window hears `claude-wanted`, so a second start with the same `Wanted` is ignored while the first has not joined yet; once joined, a start replaces it. A remote's connection going down calls `Runner::stop_remote`; quitting the app refuses new starts, then calls `stop_all`. `Runner::start` can wait about half a second for an old run, so call it off the UI thread.
- [ ] **Step 4:** Same commands → PASS.
- [ ] **Step 5: Commit** `feat(remotes): the app can run Claude for a remote`.

### Task 6b: The UI starts it when a tab needs it

**Files:**
- Modify: `ui/src/app/remotes.service.ts`, `ui/src/app/api.service.ts`, `ui/src/app/transport-routing.ts`, `ui/src/app/chat-pane.component.ts`, the pane ⋯ menu's account card, and their specs

**Interfaces:**
- Consumes: Task 6's commands and event; Task 4's `runOn`, `claude-wanted {appId, agentId}`, `claude_wanted {appId}`, `claude_here_failed {agentId, reason}` and the `waiting_for_app` state.
- Produces: `RemotesService.claudeHere(connectionId): boolean`, `RemotesService.supportsClaudeHere: Signal<Record<string, boolean>>`.

- [ ] **Step 1: Write failing tests:** `create_agent for a Claude chat on a claudeHere remote sends runOn`; `Codex, Claude Code and local tabs send none`; `claude-wanted for this app starts it, for another app does not`; `a reconnect asks claude_wanted and starts what waits`; `an old remote that does not know claude_wanted is unsupported, and tabs open without runOn`; `a crash tells the remote the reason only and shows the detail here`.
- [ ] **Step 2:** in `ui`, `npx ng test --watch=false --include='src/app/remotes.service.spec.ts'` (likewise `transport-routing.spec.ts`) → FAIL.
- [ ] **Step 3: Implement.** For a `runOn` tab, sign-in, the account card and Switch Account act on the local connection. `waiting_for_app` shows "Waiting for *name*", then "Claude runs on *name*. Send a message to carry on once it is connected." Messages held while waiting stay for the owner to send. A tab whose Claude crashed here shows the detail here, even while the remote shows it as waiting.
- [ ] **Step 4:** Same commands → PASS.
- [ ] **Step 5: Commit** `feat(remotes): start Claude here when a remote's tab needs it`.

### Task 6c: An account change here reaches this Mac's remote tabs

**Files:**
- Modify: `crates/hmux-runtime/src/acp_runtime/lifecycle.rs`, `crates/hmux-runtime/src/api/{acp,mod}.rs`, `src-tauri/src/{commands,lib}.rs`, `ui/src/app/remotes.service.ts`, `ui/src/app/api.service.ts`, and their tests

**Interfaces:**
- Produces: command `claude_here_reload {appId}`: for that app's `run_on` tabs, what `reload_all` does for local ones. An idle tab reloads now, a busy one when its turn ends, a waiting one is left alone. Asking twice is harmless.
- Consumes: the local signal that this Mac's Claude account changed (Switch Account, Log Out, or a login in a Terminal).

- [ ] **Step 1: Write failing tests:** `claude_here_reload_touches_only_that_apps_tabs`; `a_busy_tab_reloads_when_its_turn_ends`; `a_waiting_tab_is_left_alone`; `reload_all_still_leaves_run_on_tabs_alone`; and in the UI `an account change here reloads this Mac's tabs on every connected remote`; `an account change on a remote does not`; `a remote that does not know the command is ignored`.
- [ ] **Step 2:** `cargo test -p hmux-runtime claude_here_reload` and the UI spec → FAIL.
- [ ] **Step 3: Implement.** The conversation carries on after the reload, with the new account.
- [ ] **Step 4:** Same commands → PASS.
- [ ] **Step 5: Commit** `feat(remotes): an account change here reaches this Mac's remote tabs`.

### Task 7: Settings › Remotes as in the mock

**Files:**
- Create: `ui/src/app/remote-page.component.ts` and spec
- Modify: `ui/src/app/remotes-panel.component.ts` and spec, `ui/src/app/remote-connect-dialog.component.ts` and spec, `ui/src/app/settings-panel.component.ts`, `docs/design/DESIGN.md`

**Interfaces:**
- Consumes: Task 6's `RemotesService` and `ssh_config_hosts`.
- Produces: `hmx-remote-page` with input `id: string` and output `back`.

- [ ] **Step 1: Write failing component tests:** list rows show state and the fitting button (`Try again` when offline, `Edit` for a wrong token, none when connected); Available lists ssh hosts, then "Another machine"; a row opens the page; `Run Claude on` saves and its note changes; on an old remote it is disabled with "Update hmux on *name* to run Claude on this Mac."; the dialog starts on This Mac, or on the remote when editing one that is; Remove asks first.
- [ ] **Step 2:** In `ui`: `npx ng test --watch=false --include='src/app/remote*.spec.ts'` → FAIL.
- [ ] **Step 3: Implement** to the mock, sharing row and page styles with `agents-settings.component.ts` through `ui/src/styles.css`. The This Mac note reads: "Uses this Mac's Claude account. Files, commands and builds stay on *name*. Agents stop if this Mac sleeps, disconnects or quits hmux."
- [ ] **Step 4:** Same command → PASS, then compare the running app with the mock at 1100px and 520px, dark and light.
- [ ] **Step 5: Commit** `feat(settings): Remotes as a list with a page each`.

### Task 8: Prove it between machines

**Files:**
- Create: `crates/hmux-daemon/tests/claude_here.rs`
- Modify: `docs/remote-daemon.md`, `README.md`

- [ ] **Step 1: Write the end-to-end test** with a private sshd on 127.0.0.1 and throwaway keys (skipped where sshd is missing), a real daemon and a scripted adapter: open a tab, edit a file and run a command on the remote side; cut ssh during `sleep 60`; the sleep ends, the tab is `waiting_for_app`, the stand-in folder is still empty; reconnect and the next message loads the same session.
- [ ] **Step 2:** `cargo test -p hmux-daemon --test claude_here` → PASS.
- [ ] **Step 3: Update the docs:** what the choice does, what still runs on the remote, that both machines need this version, that a remote can learn the account's email address, and that a background process with redirected output outlives a disconnect.
- [ ] **Step 4: Full suites, once:** `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, and `npm test -- --watch=false` in `ui`.
- [ ] **Step 5: With the owner, on two real Macs signed in to different accounts:** `/status` shows this Mac's account; a build runs on the other Mac; approvals, a subagent, sleep and wake, and quitting hmux behave as the page says.
- [ ] **Step 6: Commit** `test(remotes): Claude here, end to end`.
