# Agents in Settings Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** One Settings › Agents category where you add, install, sign in to and remove Claude, Codex and Grok Build, and only added agents are offered elsewhere.

**Architecture:** `Settings.agents` holds the added ids. A new `agent_setup` module in `hmux-runtime` finds each agent, reports its state and runs the vendor installers; it alone changes the list. The UI reads the list from settings, and the states from an `AgentSetupService`.

**Tech stack:** Rust (`hmux-core`, `hmux-runtime`, Tauri wrappers), Angular 22 with signals.

**Spec:** `docs/superpowers/specs/2026-12-29-agents-settings-design.md`. **Mock:** [layout A, robot icon](https://claude.ai/artifact/LQmGKbfk3ZTyHaMmdYxNgb).

## Global constraints

- Ids are `claude`, `codex`, `grok`, always in that order. `claude` covers the Claude and Claude Code tabs. Cursor is never listed.
- Install commands are constants in Rust. No URL or command comes from the UI, settings or a remote.
- Codex's oldest version is `codex::MIN_VERSION` (0.166.0).
- Nothing polls. States are read when Agents opens, on window focus while Agents is open or a sign-in is pending, when the + menu opens with a sign-in pending, and after an install.
- UI: theme tokens only, shared classes first, component styles under about 7 kB, `hmx-confirm-dialog` for the question.
- Work in `.worktrees/agents-settings` on `feat/agents-settings`. Relevant tests while iterating; the full suites once, at the end; one build or test run at a time.

## Review focus

1. **The installer puts the binary where hmux doesn't look.** `login_path()` is cached for the life of the process, so a new `PATH` entry isn't seen. Expect a failure that says so, not "Ready". (Task 4)
2. **The settings panel saves a stale copy** while an install finishes. The added agent must survive. (Task 2)
3. **Install clicked twice, or in the app and a second client.** One installer runs. (Task 4)
4. **Sign-in finishes after Settings closed.** The agent still turns up in the + menu. (Tasks 5 and 6)
5. **`agents` is missing from the settings the UI gets** (first start not finished, older daemon). All three agents are offered, as today. (Task 6)

## Files

| File | Job |
| --- | --- |
| `crates/hmux-core/src/settings.rs` | the `agents` field |
| `crates/hmux-runtime/src/agent_setup/mod.rs` (new) | ids, states, first-start fill |
| `crates/hmux-runtime/src/agent_setup/install.rs` (new) | download, run, cancel |
| `crates/hmux-runtime/src/api/agent_setup.rs` (new) | the commands |
| `ui/src/app/agent-setup.service.ts` (new) | states and actions for the UI |
| `ui/src/app/agents-settings.component.ts` (new) | the list |
| `ui/src/app/needs-claude.component.ts` (new) | "Needs Claude" and Add Claude |

---

### Task 1: Try the installers

This decides whether background installs work. Do it before any code.

- [ ] **Step 1:** Download the three scripts from the spec's table to the scratchpad and read them: where the binary goes, whether they ask questions, what they change besides the binary.
- [ ] **Step 2:** Run each with `HOME` set to its own empty temporary folder, stdin from `/dev/null` and `PATH=/usr/bin:/bin:/usr/sbin:/sbin`, so the owner's own installs and shell files stay untouched. Skip a script that writes outside `HOME`, and ask the owner.
- [ ] **Step 3:** Run each new binary with `--version`. For Grok, also check it accepts `grok agent stdio` and `grok whoami`.
- [ ] **Step 4:** Add a "What the installers do" table to the spec: exit code, time taken, binary path, needed input. If one can't run without questions, stop and tell the owner that agent will install in a Terminal tab.
- [ ] **Step 5:** Commit: `docs: what the agent installers do`.

### Task 2: The setting

**Files:** `crates/hmux-core/src/settings.rs`, `crates/hmux-runtime/src/app_state.rs`; tests beside each.

**Produces:**
- `pub const AGENT_IDS: [&str; 3] = ["claude", "codex", "grok"];`
- `Settings.agents: Option<Vec<String>>`, left out of the file when `None`
- `CoreState::set_agent_added(&self, id: &str, added: bool) -> anyhow::Result<Settings>`
- `CoreState::fill_agents(&self, found: &[&str]) -> anyhow::Result<Option<Settings>>`, `None` when already chosen

- [ ] **Step 1: Failing tests in `settings.rs`**
  - `agents_default_to_not_chosen`: `Settings::default().agents == None`, and the saved JSON has no `agents` key.
  - `load_keeps_known_agents_once_in_order`: `{"agents":["grok","nope","claude","grok"]}` loads as `Some(["claude","grok"])`, and `{"agents":[]}` as `Some([])`.
  - `a_wrongly_typed_agents_list_resets_alone`: `{"agents":"x","sound":false}` loads with `agents == None` and `sound == false`.
- [ ] **Step 2: Failing tests in `app_state.rs`**
  - `saving_settings_keeps_the_added_agents`: with `codex` added, `update_settings(Settings::default())` returns and saves `agents == Some(["codex"])`.
  - `adding_and_removing_agents`: add `grok`, then `claude`, giving `["claude","grok"]`; adding twice changes nothing; removing both gives `Some([])`; `set_agent_added("cursor", true)` is an error.
  - `agents_are_filled_once`: from `None`, `fill_agents(&["codex"])` saves `["codex"]`; a second call with `["claude"]` returns `None` and changes nothing.
- [ ] **Step 3:** Run `cargo test -p hmux-core settings` and `cargo test -p hmux-runtime app_state`. Expect these to fail.
- [ ] **Step 4:** Implement. `load` parses the whole struct in one go, so give `agents` a lenient `deserialize_with`. `update_settings_with` overwrites the incoming `agents` with the current value while it holds the settings lock; the two new methods take the same lock.
- [ ] **Step 5:** Run both again. Expect PASS. Commit: `feat(settings): which agents are added`.

### Task 3: Find each agent and its state

**Files:** create `crates/hmux-runtime/src/agent_setup/mod.rs`; modify `acp_runtime/codex.rs`, `crates/hmux-runtime/src/lib.rs`, and startup in `src-tauri/src/lib.rs` and `crates/hmux-daemon/src/run.rs`.

**Consumes:** Task 2; `launch::find_claude`, `codex::find`, `grok::find`; `auth::run_auth` with `["auth", "status", "--json"]` and `auth::parse_status`; `codex::auth_status`, `grok::auth_status`.

**Produces:**
```rust
#[serde(tag = "state", rename_all = "snake_case")]
pub enum AgentState {
    NotFound,
    Found,                        // on this Mac, not added
    TooOld { path: String },      // Codex only
    SignedOut,
    Ready,
    Installing,
    Failed { message: String, output: String },
}
#[serde(rename_all = "camelCase")]
pub struct AgentSetupDto { pub id: String, pub added: bool, #[serde(flatten)] pub state: AgentState }

pub enum Presence { Missing, TooOld(PathBuf), At(PathBuf) }
pub fn state_of(present: Presence, signed_in: Result<bool, String>, added: bool, pending: bool) -> AgentState;
pub fn agents_to_fill(found: &[&str], open_tabs: &[&str]) -> Vec<&'static str>;
pub fn fill_at_start<H: Host>(host: &H);   // returns at once
```
and `codex::presence(path_env, home) -> Presence`.

- [ ] **Step 1: Failing tests**
  - `state_of`: missing → `NotFound`; too old → `TooOld`; present but neither added nor pending → `Found`; added or pending with `Ok(false)` → `SignedOut`, with `Ok(true)` → `Ready`. `Err` → `Ready`: the check broke, and the tab reports login trouble itself.
  - `agents_to_fill(&["codex"], &["claude"]) == ["claude", "codex"]`.
  - In `codex.rs`, reuse the fake executables of `find_skips_a_too_old_codex…`: only 0.131.0 gives `TooOld` with its path; with 0.180.0 in an app as well, `At` that one.
- [ ] **Step 2:** Run `cargo test -p hmux-runtime agent_setup codex`; expect failure.
- [ ] **Step 3:** Implement. `fill_at_start` works on its own thread, since `codex --version` may take 5 s and must not hold up the window. It does nothing when `agents` is `Some`, else calls `fill_agents` and emits `settings-changed`. A terminal tab running `claude` counts as an open `claude` tab. Call it where `boot::start_about_you` is called in the app, and only for `o.local` in the daemon.
- [ ] **Step 4:** Run again; expect PASS. Commit: `feat(agents): find each agent and its state`.

### Task 4: Install

**Files:** create `crates/hmux-runtime/src/agent_setup/install.rs`.

**Produces:**
```rust
pub struct Installer { pub url: &'static str, pub shell: &'static str }
pub fn installer(id: &str) -> Option<Installer>;
pub enum Outcome { Done, Cancelled, Failed { message: String, output: String } }
pub fn run(fetch: impl FnOnce(&Path) -> Result<(), String>, shell: &str, timeout: Duration,
           cancel: &AtomicBool, found: impl FnOnce() -> bool) -> Outcome;
pub struct Installs;  // begin(id) -> Option<Arc<AtomicBool>>, cancel(id), finish(id, Outcome), pending(id), clear(id)
```

- [ ] **Step 1: Failing tests** (fake `fetch` writes a script; no network)
  - `runs_the_script_and_finds_the_agent` → `Done`.
  - `a_failed_download_runs_nothing`: `fetch` writes half a script, then returns `Err`; the script's marker file doesn't exist; `Failed` with "Couldn't download the installer. Check your connection."
  - `a_failing_script_shows_its_last_lines`: exit 3 after 100 lines gives `Failed`, with `output` the last 20.
  - `installed_where_hmux_does_not_look`: exit 0 and `found` false gives `Failed` with "It installed, but hmux can't find it. Restart hmux and try again."
  - `cancel_ends_the_whole_group`: the script starts a background child; after cancel neither is alive; `Cancelled` within 2 s.
  - `a_script_that_hangs_times_out` and `a_script_that_reads_input_gets_none`.
  - `a_second_install_of_the_same_agent_is_refused`: the second `begin("codex")` is `None`; `begin("grok")` still works.
- [ ] **Step 2:** Run `cargo test -p hmux-runtime agent_setup::install`; expect failure.
- [ ] **Step 3:** Implement with the process-group, pipe-draining and kill pattern of `auth::run_auth`, plus the cancel flag. `fetch` in production is `curl -fsSL --proto =https --max-time 60 -o <file> <url>` into a fresh private temporary folder that is removed afterwards. The script gets `scrub_env` and the login `PATH`. The time limit is 10 minutes.
- [ ] **Step 4:** If Task 1 found a binary folder hmux doesn't search, add it to that agent's `find`, with a test.
- [ ] **Step 5:** Run again; expect PASS. Commit: `feat(agents): run the vendors' installers`.

### Task 5: Commands

**Files:** create `crates/hmux-runtime/src/api/agent_setup.rs`; modify `api/mod.rs`, `src-tauri/src/commands.rs`, `src-tauri/src/lib.rs`; tests in `api/tests.rs`.

**Produces**, each taking `{ id }` except the first:

| Command | Returns | Does |
| --- | --- | --- |
| `agents_setup` | `Vec<AgentSetupDto>` | checks the three at the same time |
| `agent_add` | the same | marks it pending, then checks |
| `agent_install` | `()` | starts the installer, returns at once |
| `agent_install_cancel` | `()` | |
| `agent_remove` | the same | removes it and clears pending |

Event `agents-setup-changed` carries the full `Vec<AgentSetupDto>` when an install starts, ends or is cancelled.

The rule: **a pending agent found `Ready` by any check is added there and then**, through `set_agent_added` and `settings-changed`. Pending lives in memory only, and a finished install counts as pending.

- [ ] **Step 1: Failing tests:** a pending agent that is ready gets added and `settings-changed` is emitted once; one that is signed out stays pending, and is added by a later `agents_setup` once signed in; removing an agent keeps its model and mode settings; an unknown id is an error for every command.
- [ ] **Step 2:** Run `cargo test -p hmux-runtime api`; expect failure.
- [ ] **Step 3:** Implement. The Tauri wrappers use `spawn_blocking`, as `codex_auth_status` does.
- [ ] **Step 4:** Run it again, then the `src-tauri` tests (`api_coverage`, `command_guard`); expect PASS. Commit: `feat(agents): add, install and remove commands`.

### Task 6: The UI's side of it

**Files:** create `ui/src/app/agent-setup.service.ts` and its spec; modify `api.service.ts`, `mock-api.ts`, `settings.ts`.

**Produces:**
```ts
export type AgentId = 'claude' | 'codex' | 'grok';
export const AGENT_IDS: AgentId[];
export function addedAgents(s: SettingsDto | null): AgentId[];   // all three when s.agents is undefined
export function agentOfKind(k: NewAgentKind): AgentId | null;    // 'acp' and 'claude' → 'claude'; 'shell' → null
class AgentSetupService {
  readonly agents: Signal<AgentSetupDto[]>;
  watch(): () => void;                    // Agents is on screen, until the returned function runs
  refresh(): Promise<void>;
  refreshIfPending(): void;
  add(id: AgentId): Promise<void>; install(id: AgentId): Promise<void>;
  cancel(id: AgentId): Promise<void>; remove(id: AgentId): Promise<void>;
}
```

- [ ] **Step 1: Failing tests:** `addedAgents` with undefined, `[]` and `['codex']`; `agentOfKind` for all five kinds; `watch` refreshes at once and on window focus, and stops when released; with an agent signed out after Add, focus still refreshes once released; `agents-setup-changed` replaces the signal; overlapping refreshes keep the newest answer.
- [ ] **Step 2:** Run `npx ng test --include='**/agent-setup.service.spec.ts'`; expect failure.
- [ ] **Step 3:** Implement. The mock API starts with Claude added, Codex found and Grok missing. Its install takes 2 s and ends signed out, and signing in makes it ready. A mock option makes an install fail and Codex too old.
- [ ] **Step 4:** Run again; expect PASS. Commit: `feat(agents): agent setup service`.

### Task 7: Settings › Agents

**Files:** create `ui/src/app/agents-settings.component.ts` and its spec; modify `settings-panel.component.ts` and its spec, `app.component.html`, `app.component.ts`.

**Consumes:** Task 6. **Produces:** the section id `agents` in place of `claude`, `codex` and `grok`; `SettingsPanelComponent.initialAgent = input<AgentId | undefined>()`, with output `signIn: AgentId`; `openSettingsAt(section, agent?)` in the app.

- [ ] **Step 1: Failing tests for the list:** each row of the spec's state table has its exact line and button, and each button calls its service method; added agents come first, whatever their state; none added shows "No agents yet. Add one below. Terminals work without any."; a failed row's "Show details" reveals the output; Install's tooltip is "Runs the installer from claude.ai", "chatgpt.com" or "x.ai"; an added agent's row is a button that opens its page.
- [ ] **Step 2: Failing tests for the panel:** the sections are General, Agents, Board, Simulators, Remotes, Notifications, Appearance, About; every existing Claude, Codex and Grok settings test passes from the agent's page; "‹ Agents" goes back and focuses that agent's row; clicking Agents in the nav goes back to the list; a pending flags edit is saved on leaving the page; Remove asks first, and Cancel changes nothing.
- [ ] **Step 3:** Run both specs; expect failure.
- [ ] **Step 4:** Implement. The Claude, Codex and Grok templates stay in the panel, which knows how to save; only what surrounds them changes. The robot icon, in the nav's 16px box at 1.4 stroke:
  ```html
  <rect x="2.5" y="5" width="11" height="8.25" rx="2.5"/><path d="M8 5V2.5M6 8.4v1.4M10 8.4v1.4M1 8.5v1.5M15 8.5v1.5"/>
  ```
  Remove dialog: title "Remove Codex from hmux?", body "It leaves the new-tab menu. Codex, its login and your settings stay on this Mac, so you can add it back. Open tabs keep running." For Claude, add "Scheduled tickets keep running until you turn them off."
- [ ] **Step 5:** `signIn` closes Settings and calls `acpLogin` in the current workspace if it is on this Mac, else the first one that is. Share that choice of workspace with `findRules`. Test it with a remote workspace open.
- [ ] **Step 6:** Run both specs; expect PASS. Commit: `feat(settings): one Agents category`.

### Task 8: Offer only what's added

**Files:** `agent-kind-list.component.ts`, `new-agent-menu.component.ts`, `palette-entries.ts`, `usage-meter.component.ts`, `overview/overview.component.ts`, `app.component.ts`, `app.component.html`, and their specs.

**Produces:** input `agents: AgentId[]` (default all three) and output `addAgent` on the kind list, the + menu and Overview; `PaletteState.agents`, `PaletteActions.addAgent()`; input `added: AgentId[]` on the usage meter.

- [ ] **Step 1: Failing tests**
  - Kind list with `['codex']`: Codex, Terminal, "Add agent…"; with all three, no "Add agent…"; with none, Terminal and "Add agent…". Arrows and Enter cover every row in each case, with and without the simulator row. The first row is the one preselected.
  - ⌘K has only the added agents' New rows, plus "Add agent…" while one is missing.
  - ⌥⌘G without Grok opens Settings › Agents and creates no tab; with Grok it opens a tab. ⌘T without Claude does the same as ⌥⌘G without Grok. ⇧⌘T always opens a terminal.
  - The meter's "Other agents" leaves out an agent that isn't added, but an open tab of that agent still shows its own usage.
- [ ] **Step 2:** Run those specs; expect failure.
- [ ] **Step 3:** Implement. Gate shortcuts in the shortcut handler, not in `newAgent`, which Overview and login also use. Opening the + menu calls `refreshIfPending()`. Pass `agents` at all four places the template uses these components, and through Overview.
- [ ] **Step 4:** Run again; expect PASS. Commit: `feat(agents): menus offer only added agents`.

### Task 9: Needs Claude

**Files:** create `ui/src/app/needs-claude.component.ts` and its spec; modify `board/board.component.ts`, `git/git-changes.component.ts`, `palette-entries.ts`, `app.component.ts` (`paletteTicketRows`), and their specs.

**Produces:** `<hmx-needs-claude what="Tickets run on Claude." (add)>`, one `text-2` line and an "Add Claude" `.hmx-gbtn` that opens Settings › Agents.

- [ ] **Step 1: Failing tests, without Claude added:** the board shows it in place of both New ticket buttons, while its tickets still open and can be answered; Git's ✻ button is disabled with the title "Needs Claude. Add it in Settings › Agents"; ⌘K has no New ticket rows. With Claude added, all three are as today.
- [ ] **Step 2:** Run the specs; expect failure. Implement. Find rules needs no gate of its own: it sits on Claude's page, which only an added Claude has. Assert that in the panel spec.
- [ ] **Step 3:** Run again; expect PASS. Commit: `feat(agents): say when something needs Claude`.

### Task 10: Look, document, finish

- [ ] **Step 1:** In the `ui-mock` server, walk every state of the list, an agent's page, Remove, the + menu and the board without Claude. Compare with the mock in Dark and Light, and in a narrow window.
- [ ] **Step 2:** In the isolated QA build, never the running hmux: first start with no `agents` in the settings file fills the right ones; add, remove, and add again; Sign in opens a tab, and the agent appears afterwards with Settings closed.
- [ ] **Step 3:** Ask the owner before a real install in the QA build, since it writes to their home folder.
- [ ] **Step 4:** Add "Agents settings" to `docs/design/DESIGN.md` with the mock's link. Correct "Settings: Claude" to "Settings: Agents, Claude" in the About you entry.
- [ ] **Step 5:** Run the full Rust and UI suites once; expect PASS. Run the daemon e2e separately with `--test e2e`.
- [ ] **Step 6:** Commit: `docs: Agents settings in the design system`. Then use superpowers:finishing-a-development-branch.
