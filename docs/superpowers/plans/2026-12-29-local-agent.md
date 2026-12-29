# Local Agent Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A "Local" tab, on hmux's normal chat engine, that chats privately with an Ollama model on this Mac.

**Architecture:** `local` becomes a fourth agent id beside `claude`, `codex` and `grok`. hmux starts `opencode acp` with its own config folder, inside a macOS sandbox that only allows this Mac's own network. A small Ollama client supplies the model list and the "what is missing" states.

**Tech Stack:** Rust (`hmux-core`, `hmux-runtime`, `hmux-daemon`, Tauri wrappers), Angular with signals, OpenCode v2 over ACP, Ollama's HTTP API.

**Spec:** `docs/superpowers/specs/2026-12-29-local-agent-design.md`. Read both.

## Global Constraints

- The id is `local`, the label "Local". `AGENT_IDS` order: `claude`, `codex`, `grok`, `local`.
- **Tasks 1 and 2 are gates.** Write no product code before the owner has accepted Task 1's results, and no UI code before the owner has picked a mock in Task 2.
- Ask the owner before downloading a model, installing OpenCode, or running a model. One heavy job at a time.
- Ollama is only ever asked at `http://127.0.0.1:11434`. Cloud models are never listed or used.
- A Local tab never falls back to another model or agent.
- Never read or change the owner's own OpenCode config or logins.
- Local is never added by itself at first start, and isn't offered in a remote project.
- Smallest context without a warning: 65,536 tokens.
- UI: `docs/design/DESIGN.md`, theme tokens only, shared classes first, real SVG logos through `scripts/add-icon.mjs`.
- Work in `.worktrees/local-agent` on `feat/local-agent`. Relevant tests while iterating; `npm test` once at the end.

## Review Focus

1. **A command in a Local tab reaches the internet**, for example `curl https://example.com`. It must fail. (Task 4)
2. **The saved model was deleted in Ollama.** The tab says so and asks for another; it doesn't pick one. (Task 5)
3. **Ollama quits mid-reply.** The turn ends with "Ollama isn't running", not an endless spinner, and the next message works once it is back. (Task 5)
4. **`@Local` in a Claude tab** would copy the private chat to Anthropic. It isn't offered, and the runtime refuses it. (Task 6)
5. **A second message during a reply.** It waits in the queue and goes out after the turn. (Task 5)

## Files

| File | Job |
| --- | --- |
| `docs/qa/local-agent-trial.md` (new) | Task 1's results |
| `crates/hmux-core/src/settings.rs`, `store.rs` | the id, the default model and mode |
| `crates/hmux-runtime/src/ollama.rs` (new) | models, abilities, reachable or not |
| `crates/hmux-runtime/src/acp_runtime/local.rs` (new) | find OpenCode, its config, sandbox, launch |
| `crates/hmux-runtime/src/agent_setup/` | install and the Local states |
| `ui/src/app/harness.ts`, `local-models.ts` (new) | Local in the UI, logo by model |

---

### Task 1: Try it (gate)

**Files:** Create `docs/qa/local-agent-trial.md`. Scripts go in the session's scratch folder, not the repo.

- [ ] **Step 1:** Ask the owner to approve installing OpenCode and downloading `gemma4:26b-a4b-it-qat` (16 GB). Check free disk space first.
- [ ] **Step 2:** Download `https://opencode.ai/v2/install` and read it. Run it with `HOME` set to an empty temporary folder, no input and a bare `PATH`. Record the version, time taken, binary path and everything it changes.
- [ ] **Step 3:** Ask the owner to set Ollama's context slider to 64k. Load the model and record `ollama ps`: size, GPU share, context.
- [ ] **Step 4:** Find the exact OpenCode config for: Ollama provider only, no updates, no sharing, one model for side jobs too, ask before edits and commands, never ask. Record the keys and the version.
- [ ] **Step 5:** Run OpenCode under `sandbox-exec` with outbound network denied except localhost and unix sockets. Record whether a chat works, and that `curl https://example.com` from its shell tool fails. Repeat a chat with Wi-Fi off, which the owner switches.
- [ ] **Step 6:** With a throwaway ACP client, record: `initialize`, model list and choice, a reply, an image, a permission prompt, cancel, resume in a new process, a second prompt mid-turn, and Ollama quitting mid-turn.
- [ ] **Step 7:** Do the spec's three real tasks. Record time to first reply, tokens per second, memory and done or not. If the result is poor, offer the owner `qwen3.8:27b` (18 GB) as a second try.
- [ ] **Step 8:** Save the recorded lines, without private paths, as `crates/hmux-runtime/tests/fixtures/acp/local_{reply,permission,load,image,cancel}.jsonl`.
- [ ] **Step 9:** Commit `docs(qa): try OpenCode with a local model`.
- [ ] **Step 10: Gate.** Show the owner the results. Stop if replies are too slow, tools mostly fail, or the sandbox doesn't hold.

### Task 2: Pick the look (gate)

- [ ] **Step 1:** Read `docs/design/DESIGN.md`. Mock two or three options covering: the + menu row, a tab with logo and "Local" tag, the model picker, Settings › Agents › Local with each state in the spec's table, and a tab that can't start.
- [ ] **Step 2: Gate.** The owner picks. Link the choice in the spec and commit `docs: Local's look`.

### Task 3: The id and its settings

**Files:** Modify `crates/hmux-core/src/settings.rs`, `store.rs`, `crates/hmux-runtime/src/agent_setup/mod.rs`, `app_state.rs`; tests beside each.

**Produces:**
- `AGENT_IDS: [&str; 4]`
- `LOCAL_MODES: [&str; 2] = ["ask", "full"]`, `DEFAULT_LOCAL_MODE = "ask"`
- `Settings.local_model: Option<String>`, `Settings.local_mode: String`
- `spawn_acp_agent` accepts `"local"`; the default tab name is "Local"; `is_claude()` is false

- [ ] **Step 1: Failing tests**
  - `local_settings_check_and_fall_back_alone`: defaults are `(None, "ask")`; mode `"yolo"` is refused on save and loads as `"ask"` with other settings kept.
  - `load_keeps_known_agents_once_in_order`: extend it with `local`, which sorts last.
  - `add_acp_agent_local_is_named_local_and_is_not_claude`.
  - `local_is_never_filled_by_itself`: `agents_to_fill(&["claude", "local"], &[]) == ["claude"]`, and `agents_to_fill(&[], &["local"]) == ["local"]`, because a tab is open.
- [ ] **Step 2:** Run `cargo test -p hmux-core local` and `cargo test -p hmux-runtime agent_setup`. Expect failures.
- [ ] **Step 3:** Implement, following every `grok_model` and `grok_mode` site in `settings.rs`.
- [ ] **Step 4:** Run both again. Expect passes.
- [ ] **Step 5:** Commit `feat(core): a Local agent id and its settings`.

### Task 4: Ollama and the launch

**Files:** Create `crates/hmux-runtime/src/ollama.rs`, `crates/hmux-runtime/src/acp_runtime/local.rs`. Modify `acp_runtime/launch.rs`, `app.rs` (`spec_for`), `types.rs`, `lifecycle.rs`, `reconnect.rs`, `subagents.rs`, `mcp.rs` (every `GrokNotInstalled` site).

**Produces:**
- `ollama::LocalModel { id: String, name: String, vision: bool, thinking: bool }`, serialised in camelCase
- `ollama::OllamaError { NotInstalled, NotRunning, Failed(String) }`
- `ollama::models(base: &str) -> Result<Vec<LocalModel>, OllamaError>`
- `ollama::loaded_context(base: &str, model: &str) -> Option<u64>`, from `/api/ps`
- `local::find(path_env: Option<&OsStr>, home: Option<&Path>) -> Option<PathBuf>`
- `local::config(model: Option<&str>, mode: &str) -> serde_json::Value`
- `local::sandbox_profile() -> &'static str`
- `local::spec(cwd, data_dir, model, mode, base_env, path_env, home) -> Result<LaunchSpec, LaunchError>`
- `LaunchError::OpenCodeNotInstalled` and `AcpTabState::OpenCodeNotInstalled`, sent as `open_code_not_installed`

- [ ] **Step 1: Failing tests**, against a fake Ollama on a `TcpListener`
  - `models_leave_out_cloud_embedding_and_toolless_ones`: from a cloud model, an embedding model, one with only `completion`, and one with `completion, tools, vision`, only the last is returned, with `vision == true`.
  - `a_closed_port_is_not_running`.
  - `spec_runs_opencode_in_the_sandbox`: the program is `/usr/bin/sandbox-exec`, the arguments end with the found binary and `acp`, and no `HMUX_`, `ANTHROPIC` or `OPENCODE` variable comes from the base environment.
  - `config_allows_only_ollama`: matches the config recorded in Task 1, with the chosen model for side jobs too.
  - `spec_uses_hmuxs_own_folders`: config and data are under `<data_dir>/local-agent`, and nothing points at `~/.config/opencode`.
  - `the_sandbox_blocks_the_internet`, macOS only: under the profile, connecting to a local listener works, and to `192.0.2.1:80` fails at once with a permission error rather than a time-out.
- [ ] **Step 2:** Run `cargo test -p hmux-runtime ollama` and `cargo test -p hmux-runtime acp_runtime::local`. Expect failures.
- [ ] **Step 3:** Implement. Requests time out after 3 seconds. The config folder is made with mode `0700`.
- [ ] **Step 4:** Run both again. Expect passes.
- [ ] **Step 5:** Commit `feat(runtime): start OpenCode on a local model, kept off the internet`.

### Task 5: Chatting

**Files:** Modify `acp_runtime/session_config.rs` (`own_defaults`), `messages.rs`, `content.rs`, `queue.rs`, `types.rs`; tests in `acp_runtime/tests.rs`.

**Consumes:** `ollama::models`, `local::spec`, Task 1's fixtures.

**Produces:** `AcpError::LocalModelGone(String)`, `AcpError::NoVision(String)`, `AcpError::OllamaNotRunning`

- [ ] **Step 1: Failing tests**
  - `local_replays_reply_permission_cancel_and_load`, from the fixtures.
  - `local_starts_on_its_saved_model`: the tab's model is set through `session/set_config_option` before the first prompt.
  - `a_deleted_model_asks_for_another`: the prompt returns `LocalModelGone`, and no other model is set.
  - `an_image_needs_a_model_that_sees`: `NoVision` and nothing sent; with a vision model the image goes inline.
  - `a_second_message_waits_for_the_turn`: one `session/prompt` is open at a time.
  - `ollama_gone_mid_turn_ends_the_turn`: the tab isn't `Running` afterwards, and the next prompt goes out once Ollama answers.
- [ ] **Step 2:** Run `cargo test -p hmux-runtime acp_runtime`. Expect the new tests to fail.
- [ ] **Step 3:** Implement. Check the model and vision before each prompt; don't poll Ollama otherwise. Give mode "full" through the config if Task 1 found no ACP mode for it.
- [ ] **Step 4:** Run again. Expect passes.
- [ ] **Step 5:** Commit `feat(runtime): chat in a Local tab`.

### Task 6: Nothing private leaves

**Files:** Modify `acp_runtime/asks.rs` (`grant_asks`), the code that copies an `@`-ed chat, `crates/hmux-daemon/src/run.rs` (where a banner goes to APNs), `agent_limits.rs` and `ask_usage.rs` only if they need to skip `local`.

- [ ] **Step 1: Failing tests**
  - `a_local_tab_cannot_be_asked`: `grant_asks` with a Local target grants nothing, and `ask_agent` refuses it.
  - `a_local_chat_is_never_copied`: `@`-ing a Local tab gives the Claude tab no copy.
  - `a_local_push_hides_the_question`: the APNs title is "Local needs you" and the body is empty; the Mac's own banner keeps its text.
  - `local_has_no_hmux_tools`: `mcp_servers` is `[]`.
- [ ] **Step 2:** Run `cargo test -p hmux-runtime asks` and `cargo test -p hmux-daemon apns`. Expect failures.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Look for any other path that hands chat text to Claude or a server: commit messages, Find rules, tab names, planning. Add a test and a guard for each one found.
- [ ] **Step 5:** Run again. Expect passes. Commit `feat: a Local chat stays on this Mac`.

### Task 7: Setup and the API

**Files:** Modify `agent_setup/mod.rs`, `agent_setup/install.rs`, `crates/hmux-runtime/src/api/{misc,mod,acp}.rs`, `src-tauri/src/{commands,lib,qa_driver}.rs`; tests beside each and in `api/tests.rs`.

**Produces:**
- `AgentState::{NeedsOllama, OllamaStopped, NoModel}` as `needs_ollama`, `ollama_stopped`, `no_model`, and `AgentSetupDto.low_context: Option<u64>`
- command `local_models() -> Vec<LocalModel>`, with errors `not_installed`, `not_running` or `failed`
- command `open_ollama()`

- [ ] **Step 1: Failing tests**
  - `local_states_come_in_order`: OpenCode missing, Ollama missing, stopped, no model, then ready; the first that applies wins.
  - `low_context_warns_but_is_ready`: 32,768 gives `Ready` with `low_context == Some(32768)`; 65,536 gives `None`; nothing loaded gives `None`.
  - `installer("local")` is `https://opencode.ai/v2/install` with `bash`.
  - `acp_login` refuses `local`.
- [ ] **Step 2:** Run `cargo test -p hmux-runtime agent_setup` and `cargo test -p hmux-runtime api`. Expect failures.
- [ ] **Step 3:** Implement. `open_ollama` runs `/usr/bin/open -a Ollama`.
- [ ] **Step 4:** Run again. Expect passes. Commit `feat(runtime): set up Local from Settings`.

### Task 8: The UI

**Files:** Create `ui/src/app/local-models.ts` and its spec. Modify `api.service.ts`, `mock-api.ts`, `harness.ts`, `agent-setup.service.ts`, `agents-settings.component.ts`, `settings-panel.component.ts`, `settings.ts`, `agent-kind-list.component.ts`, `palette-entries.ts`, `agent-icon.component.ts`, `chat-pane.component.ts`, `chat-footer.component.ts`, `brand-icons.ts` (through the script), and their specs.

**Produces:** `modelMark(modelId: string | null): { name: string; icon: string }`, by id prefix, with Ollama's logo as the fallback.

- [ ] **Step 1:** Add the Ollama, Qwen and Gemma marks with `node scripts/add-icon.mjs <set>/<name>`. If one isn't a single 24x24 path, use Ollama's logo for it and tell the owner; never redraw it.
- [ ] **Step 2: Failing specs**
  - `modelMark('qwen3.8:27b')` gives Qwen, `gemma4:26b-a4b-it-qat` gives Gemma, and `null` or `foo:1b` gives Ollama.
  - The + menu and ⌘K show Local only when added, and never in a remote project.
  - Each state in the spec's table shows its line and button; `lowContext` shows the hint and stays usable.
  - The model picker lists `localModels()`, and an image on a model without vision is refused with the reason.
  - The `@` list leaves out Local tabs.
  - The usage meter doesn't show Local.
- [ ] **Step 3:** Run the changed specs. Expect failures.
- [ ] **Step 4:** Build it as in the picked mock. Local has no keyboard shortcut and no sign-in.
- [ ] **Step 5:** Run the specs and the theme lint. Expect passes. Look at it in the running UI in dark and light, on desktop and in a narrow window, against the mock.
- [ ] **Step 6:** Add Local to `DESIGN.md`. Commit `feat(ui): Local tabs`.

### Task 9: Check the real thing

- [ ] **Step 1:** Run `npm test` once. Fix what fails.
- [ ] **Step 2:** Ask the owner before building or opening a QA app. Never run `scripts/e2e-phase1.sh` without asking.
- [ ] **Step 3:** With Wi-Fi off: new chat, image, app restart, resume. With Wi-Fi on: ask Local to run `curl https://example.com` and see it fail.
- [ ] **Step 4:** Quit Ollama mid-reply, delete the chosen model, set the context to 32k. Each says what is wrong.
- [ ] **Step 5:** Check that a Claude, a Codex and a Grok tab still work.
- [ ] **Step 6:** Remove the local-models entry from `docs/ideas.md`, leaving a line for local ticket workers with Opus 5.6 reviewing. Commit `docs: Local is built`.
