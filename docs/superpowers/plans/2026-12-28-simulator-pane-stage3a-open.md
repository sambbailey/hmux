# iOS Simulator Pane, Stage 3a (agents can open it) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** An agent asked to "open the app on the side" can open a simulator beside its own tab, within limits the server enforces.

**Architecture:** One new tool, `sim_open`, in hmux's MCP bridge. Its request (`acp.sim_open` from a Claude chat, `tab.sim_open` from a Claude Code tab) is answered by a new `sim_tools` module, which checks the caller, the settings and the workspace's list, then calls the existing `open_simulator`. A new setting, "Agents can use simulators", turns it off.

**Tech Stack:** Rust (hmux-core, hmux-runtime, hmux-hook, hmux-daemon), Angular 22 with signals.

**Spec:** `docs/superpowers/specs/2026-12-28-simulator-pane-design.md`, sections "Settings and workspaces" and "Agents". Mock for the switch: `docs/design/simulator-settings-mock.html`, A.

**Not in this plan:** `sim_look`, `sim_tap`, `sim_swipe`, `sim_type`, `sim_press`, the ✻ marks, one holder per device, Take over and Hand back. `sim_open` sends the device no input, so it needs no holder. Installing and launching apps stays with `simctl` in the agent's shell, as the spec says.

## Global Constraints

- Branch `feat/agent-sim-open` from `master`, in `.worktrees/agent-sim-open`.
- The tool is named `sim_open`; the bridge feature is named `sims`.
- Who gets it: Claude chats, Claude Code tabs and ticket agents that lead a tab. Never planners, reviewers, teammates, subagents, or Codex, Cursor and Grok chats.
- None of it without Xcode, or on a server that is not the owner's own Mac (`local_server` false).
- The server decides on every call. What the bridge was offered is never trusted.
- `sim_open` never changes the selected tab or takes keyboard focus.
- It runs without a permission prompt, in Claude Code tabs too.
- An older hmux must still open the settings: the new field has a default and is not written while it is on.
- UI: theme tokens only, existing `.row` and `.switch` styles, no new CSS. Read `docs/design/DESIGN.md` first.
- Run the app only as hmux QA. Never touch hmux, hmux Dev, their servers, or the simulators `w-i17` and `hmux Proof iPhone`. Use `hmux-sim-test`. Ask the owner before replacing the QA build.
- Relevant tests while iterating; the full suite (`npm test`) once, in Task 4.

## Review Focus

1. **The switch is turned off while an agent already has the tool:** the next call is refused, without a tab restart. Task 1.
2. **Two installed simulators share a name on different iOS versions:** the agent gets both labels back, never a random one. Task 1.
3. **The device is already open elsewhere in the workspace:** no second tab, and the answer doesn't claim it is beside the agent. Task 1.
4. **The agent's split already has four panes:** the simulator gets a tab of its own, and the answer says so. Task 1.
5. **The owner is typing in another tab when an agent opens one:** selection and focus stay where they are. Task 3.

## Files

| File | Responsibility |
|---|---|
| `crates/hmux-core/src/settings.rs` | `agent_simulators` |
| `crates/hmux-runtime/src/sim_tools.rs` (new) | Who may call `sim_open`, which device it means, what it answers |
| `crates/hmux-runtime/src/app_state.rs` | Whether agents get simulators at all; launch flags of Claude Code tabs |
| `crates/hmux-runtime/src/{hooks_runtime,tab_mcp}.rs`, `acp_runtime/subagents.rs` | Routing the request; offering the feature |
| `crates/hmux-hook/src/mcp.rs` | The tool's description |
| `crates/hmux-daemon/src/run.rs` | Turns it on for a local server |
| `ui/src/app/sim/sim-settings.component.ts`, `settings-panel.component.ts`, `api.service.ts` | The switch |

---

### Task 1: `sim_open` on the server

**Files:**
- Create: `crates/hmux-runtime/src/sim_tools.rs`
- Modify: `crates/hmux-core/src/settings.rs`, `crates/hmux-runtime/src/lib.rs`, `app_state.rs`, `hooks_runtime.rs` (request closure in `start`), `acp_runtime/subagents.rs`
- Test: `settings.rs` tests; `crates/hmux-runtime/src/api/tests.rs`, beside the simulator tests, which own `sim_host`

**Interfaces:**
- Consumes: `api::simulators::open_simulator(host, OpenSimulatorArgs) -> Result<SimTab, String>`, `simulators::refresh(host) -> SimListDto`, `Store::first_sim`, `tab_mcp::{config_dir, token_ok}`.
- Produces:
  - `Settings::agent_simulators: bool`, default true, JSON name in the same style as `show_simulators`
  - `CoreState::sim_probe: OnceLock<Box<dyn Fn() -> bool + Send + Sync>>`; unset means no simulators for agents, as `about_you` works
  - `CoreState::agents_get_simulators(&self) -> bool`: the probe is set and answers true, and both `show_simulators` and `agent_simulators` are on
  - `sim_tools::handle<H: Host>(host: &H, req: &Request) -> Option<Response>`; `None` unless the op is `acp.sim_open` or `tab.sim_open`
  - `AcpRuntime::may_use_simulators(&self, agent_id: &str) -> bool`, `pub(crate)`: `is_claude`, `caller_role` is `Lead`, and neither planner nor reviewer. Make `token_ok` `pub(crate)` too.

- [ ] **Step 1: Write the failing settings test**

`agents_use_simulators_unless_switched_off`: `{}` loads with `agent_simulators == true`; the default serialises without the field; `false` survives a round trip.

- [ ] **Step 2: Write the failing server tests**

A helper `sim_open(h, op, agent, token, args) -> Response` builds the `Request` and calls `sim_tools::handle`. Use a Claude Code agent with a token from `tab_mcp::write_config`, and set `sim_probe` to `|| true`.

| Test | Asserts |
|---|---|
| `an_agent_opens_the_first_simulator_beside_its_tab` | ok; `groups[0].tree.b.agentId` is the simulator tab's ID; the text contains the name, `SIM` and "beside your tab"; the device boots |
| `an_agent_names_a_simulator_by_name_label_or_id` | `"iphone 17"`, `"iPhone 17 (iOS 26.5)"` and the ID each open the same device (take the names from the fixture) |
| `two_with_one_name_are_told_apart` | the fixture's list with a second device of that name on another iOS version: error contains both labels; `sims` is still empty |
| `an_agent_only_gets_its_workspaces_simulators` | `allowed` holds only `SIM`: asking for `SIM_ON` fails, the text names `SIM`'s label and not `SIM_ON`'s, and the `simctl` log has no `boot` |
| `switched_off_means_the_next_call_is_refused` | one ok call; then `agent_simulators: false`, and separately `show_simulators: false`: code `off` |
| `no_probe_or_no_xcode_no_simulators` | probe unset: code `unsupported`; probe answers false: code `unsupported` |
| `one_that_is_open_already_is_found_not_doubled` | opened alone first: `sims.len() == 1`, and the text says "already open in this workspace", not "beside" |
| `a_full_split_gives_it_a_tab_of_its_own` | the agent in a split of four: the text says "in a tab of its own", and the split is unchanged |
| `only_leads_of_claude_tabs_may_call_it` | a wrong token gives `unauthorized`; a Shell tab gives `unsupported` |

In `acp_runtime/tests.rs`, add `claude_leads_and_ticket_agents_may_use_simulators`: true for a lead and a ticket agent; false for a planner, reviewer, teammate, plain subagent and a Codex chat. Set the tabs up as `planner_reviewer_and_teammate_do_not_list_rules` does.

- [ ] **Step 3: Run them and see them fail**

Run: `cargo test -p hmux-core agents_use_simulators; cargo test -p hmux-runtime simulator`
Expected: compile errors for `agent_simulators` and `sim_tools`.

- [ ] **Step 4: Implement the setting, the probe and `sim_tools::handle`**

The order of checks: token (`unauthorized`), role (`unsupported`), probe (`unsupported`), the two switches (`off`), device (`simulator`). The workspace is the caller's own, from the store, never from the arguments. `beside_id` is the caller's own ID.

The argument is `name`, optional. Match it against the allowed installed devices only: ID, then label `"{name} ({os})"`, then name, ignoring case. More than one match is an error. An empty or missing name uses `first_sim`.

Read whether the tab existed before calling `open_simulator`, and after it whether the caller's split holds the new tab. Exact texts, where `{label}` is as above:

- New, in the split: `{label} is open beside your tab.`
- New, not in the split: `{label} is open in a tab of its own.`
- There already: `{label} is already open in this workspace.`
- Then always: ` Its ID is {udid}; use that with simctl to install and launch an app.`
- If it was not running: ` It is still starting: run "xcrun simctl bootstatus {udid}" before you use it.`
- Not allowed or unknown: `No simulator "{name}" for this workspace. You can use: {labels, comma-separated}. The user picks them in Settings › Simulators.`
- Several match: `More than one simulator is called "{name}". Pick one: {labels}.`
- Off: `The user has turned simulators off for agents. Don't retry; ask them.`

- [ ] **Step 5: Route it**

In `hooks_runtime::start`, call `sim_tools::handle(&request_app, &req)` before `tab_mcp::handle`, which would otherwise refuse the op as a board tool.

- [ ] **Step 6: Run the tests**

Run: `cargo test -p hmux-core settings; cargo test -p hmux-runtime simulator; cargo test -p hmux-runtime mcp`
Expected: PASS.

- [ ] **Step 7: Commit**

`feat(sim): the server lets an agent open a simulator beside its tab`

---

### Task 2: Offer the tool to agents

**Files:**
- Modify: `crates/hmux-hook/src/mcp.rs` (`tools_for`), `crates/hmux-runtime/src/acp_runtime/subagents.rs` (`mcp_servers`), `tab_mcp.rs`, `app_state.rs` (`with_board_mcp`), `crates/hmux-daemon/src/run.rs`
- Test: the tests beside each; `tab_mcp_tests.rs`

**Interfaces:**
- Consumes: `CoreState::{sim_probe, agents_get_simulators}`, `AcpRuntime::may_use_simulators` from Task 1.
- Produces: `tab_mcp::config_json` and `write_config` take `features: &str` in place of `rules: bool`; `tab_mcp::allow_flag(rules: bool, sims: bool) -> Option<String>` replaces `ALLOW_RULES_FLAG`.

- [ ] **Step 1: Write the failing tests**

- `mcp.rs`, `sims_feature_adds_sim_open_to_leads_and_terminal_tabs`: listed for `("lead", "sims")`, `("lead", "tickets,sims")` and `("tab", "board,sims")`; not for `("lead", "plan,sims")`, `("lead", "review,sims")`, `("teammate", "teams,sims")` or `("lead", "board")`. Its schema has one property, `name`, a string, and nothing required.
- `acp_runtime/tests.rs`, `a_lead_lists_sims_only_while_agents_may_use_them`: `features` is `"sims"` with the probe true, and `""` with the probe unset, the probe false, or `agent_simulators` off.
- `app_state.rs`, `terminal_claude_launch_allows_sim_open`: with the probe true and no rules, the flags hold `--allowedTools=mcp__hmux__sim_open` and the features are `board,sims`. With rules too, one flag: `--allowedTools=mcp__hmux__suggest_rule,mcp__hmux__sim_open`, and `board,rules,sims`.

- [ ] **Step 2: Run them and see them fail**

Run: `cargo test -p hmux-hook sims_feature; cargo test -p hmux-runtime sims; cargo test -p hmux-runtime terminal_claude_launch`
Expected: FAIL.

- [ ] **Step 3: Implement**

`sims` is the last feature and `sim_open` the last tool, so the existing `suggest_rule` order tests hold. Description, exactly:

> Open an iOS simulator in a pane beside your tab, so the user can see it, and start it if it is off. Use it when the user asks to see an iPhone or iPad app or a simulator beside this chat, or after you change an iOS app and want them to see the result. It shows the device; it does not build, install or launch an app: do that in your shell with xcodebuild and simctl. It returns before the device has finished starting.

`name`: `The simulator's name, such as "iPhone 17" (optional; default is the one that opens first in this workspace).`

In `run.rs`, inside `if o.local`, set `core.sim_probe` to `|| Simctl::find().is_ok()`. It runs `xcode-select` once per tab start or call, so Xcode installed later is noticed.

- [ ] **Step 4: Run the tests**

Run: `cargo test -p hmux-hook; cargo test -p hmux-runtime mcp; cargo test -p hmux-runtime terminal_claude_launch; cargo test -p hmux-daemon --lib`
Expected: PASS, with the older feature tests unchanged, since the probe is unset there.

- [ ] **Step 5: Commit**

`feat(sim): agents get the sim_open tool`

---

### Task 3: The switch, and focus that stays put

**Files:**
- Modify: `ui/src/app/api.service.ts` (`agentSimulators?: boolean`), `ui/src/app/sim/sim-settings.component.ts`, `ui/src/app/settings-panel.component.ts:437`
- Test: `sim-settings.component.spec.ts`, `settings-panel.component.spec.ts`, `app.component.spec.ts`

**Interfaces:**
- Consumes: the `agentSimulators` setting from Task 1.
- Produces: `SimSettingsComponent` input `agents: boolean` (required) and output `agentsChange: boolean`.

- [ ] **Step 1: Write the failing tests**

- `agents_have_a_switch_of_their_own`: with Show simulators on, `[aria-label="Agents can use simulators"]` is there and a click emits `false`. With Show simulators off, it is gone.
- Settings panel, `Simulators: the second switch saves agentSimulators`: as the `showSimulators` test at line 129, with `agentSimulators` false in the saved settings.
- `app.component.spec.ts`, `one_an_agent_opens_does_not_take_the_selection`: two agents, `a2` selected; a state arrives in which `a1` is split with a new `sim-1`. `selectedId()` is still `a2`, and `document.activeElement` is unchanged. Repeat with `a1` selected: `a1` stays selected and focused, and the split shows.

- [ ] **Step 2: Run them and see them fail**

Run: `npm --prefix ui test -- --watch=false --include='**/sim-settings.component.spec.ts' --include='**/settings-panel.component.spec.ts' --include='**/app.component.spec.ts'`
Expected: the switch tests FAIL. The selection test may pass already; if so it stays as the guard.

- [ ] **Step 3: Add the second row, as in the mock**

It sits in the same group under Show simulators, and only while that is on.

- Show simulators, note: `Off: no simulator tabs, and agents don't get the simulator tools. Simulators that are running keep running.`
- Agents can use simulators, note: `Claude can open one beside its tab. Tabs that are open now get this after a restart.`
- Opens first, note: `The simulator a new pane or an agent starts with.`
- Under the ticked list: `Panes in this workspace offer these first, and agents can only use these.` With none ticked: `None ticked: this workspace and its agents use any of them.`

The mock's "look, tap and type" comes with those tools.

- [ ] **Step 4: Run the tests**

Same command. Expected: PASS.

- [ ] **Step 5: Commit**

`feat(sim): a switch for agents using simulators`

---

### Task 4: Check it in the real app

**Files:**
- Modify: `docs/qa/QA.md` (a 23.x row after 22.x), the spec (status: stage 3a done, stage 3 still open)
- Create: `docs/qa/2026-12-28-agent-sim-open.md`

- [ ] **Step 1: Ask the owner before replacing the QA build, then build and open it** (`npm run qa:app`)

- [ ] **Step 2: Tick only `hmux-sim-test` for the test workspace, in Settings › Simulators, and check each**

| # | Check |
|---|---|
| 23.1 | Claude chat, "open the simulator on the side of this": the pane appears beside the chat with a live picture, with no permission prompt |
| 23.2 | The same in a Claude Code tab |
| 23.3 | "Open hmux Proof iPhone": refused, and Claude names `hmux-sim-test`; the other device is untouched |
| 23.4 | Typing in another tab while the agent opens one: no letter lost, same tab selected |
| 23.5 | Switch off, ask again in the same chat: refused, and Claude says why |
| 23.6 | The settings section at full width and in a narrow window, in a light and a dark theme, against the mock |

- [ ] **Step 3: Run the full suite once**

Run: `npm test`, then `cargo test -p hmux-daemon --test e2e` alone. In a worktree with placeholder sidecars the e2e tests fail inside the full run; only the separate run counts for them.
Expected: PASS.

- [ ] **Step 4: Write down the results, including what was not checked, and commit**

`docs: agents opening the simulator, checked in the real app`

## After the merge

The owner installs the new hmux, ticks `hmux-sim-test` for the hmux workspace in Settings › Simulators, and restarts open Claude tabs. The tick is what keeps agents off `hmux Proof iPhone`.
