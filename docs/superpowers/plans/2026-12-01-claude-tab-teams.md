# Claude tab: agent teams + agent folders Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** In the SDK ("Claude") tab, a lead can run long-lived teammates that message each other and share a task list, each in its own tab, and subagents/teammates can optionally work in their own git worktrees, all behind settings that default off.

**Architecture:** Teammates are hmux ACP agents like subagents (`parent_id = lead`) with `teammate = true`: no auto-tidy, their own hmux MCP server (role `teammate`), peer messages delivered through `prompt_from` with a new `Origin::Peer`, a per-team task list stored on the lead's `AcpAgentInfo`. Worktrees are created with the `git` CLI under hmux's data dir and recorded on the agent; the agent's adapter starts there.

**Tech Stack:** Rust (hmux-core, src-tauri `acp_runtime`, hmux-hook MCP bridge), Tauri 2 commands/events, Angular + vitest.

**Spec:** `docs/superpowers/specs/2026-12-01-claude-tab-teams-design.md` (builds on `2026-12-01-claude-tab-subagent-tabs-design.md`).

## Global Constraints

- Both settings default off: `agent_teams = false` (existing field), `agent_folders = "same"`. Nothing changes for an owner who never touches them.
- Settings apply to new and restarted Claude tabs (tools and cwd are fixed at session start). Existing teammates keep working when teams is switched off.
- `TeamCreate`, `SendMessage`, `TeamDelete`, `Agent`, `Task` stay disallowed on leads and on all hmux-run agents (`DISALLOWED_TOOLS`).
- Teammates cannot call `spawn_agent`, `wait_agent`, `close_agent`, `stop_agent`; ordinary subagents get no MCP server at all (unchanged).
- Conversation text (prompts, notes, messages, task titles) is never logged; eventlog lines carry ids and counts only.
- Lock order: tabs → store / roll / subs.*. Never call git with any lock held.
- Note copy (exact): to a peer target `[Teammate "<from>" says: <text>]`; to the lead for a peer message `[Teammate "<from>" told "<to>": <text clipped to 200 chars>]`; storm pause `[Teammates "<a>" and "<b>" are messaging in a loop; paused waking them.]`; kept worktree `[Subagent "<name>" left changes on branch <branch> (<path>)]`; peer to stopped member error `"<name>" is stopped; ask the lead`.
- Storm guard N = 6 wakes per unordered member pair, reset for the whole team by any Owner- or Lead-origin prompt to any team member.
- Worktree path `<data_dir>/worktrees/<workspace id>/<slug>`, branch `hmux/<slug>`, from the project's `HEAD`; slug = agent name lowercased, runs of non-alphanumerics → one `-`, trimmed of `-`, plus `-2`, `-3`… on collision with an existing dir or branch.
- Test, build and run in hmux Dev/QA only; never quit or touch prod hmux.

## Review Focus

1. **Teams switched off while teammates exist** → the existing teammates still show, accept owner typing and peer messages; only `spawn_agent(teammate: true)` is refused ("Agent teams are off in Settings"). Test in Task 7.
2. **Project not a git repo, or `git` missing** with `agent_folders = always` → agent starts in the project folder, spawn succeeds, one eventlog line. Test in Task 4.
3. **Lead or workspace removed while a member's worktree has uncommitted changes** → worktree and branch kept, nothing panics, no note (lead is gone). Test in Task 4.
4. **Peer message to a member that is NotStarted after an app restart** → the member starts and gets the message as its first prompt. Test in Task 6.
5. **Teammate tab after app restart** → still a tab (not a chip) unless the lead had stopped it (`ended`). Test in Task 8.

---

### Task 1: Core data — agent fields, notes, team tasks, setting

**Files:**
- Modify: `crates/hmux-core/src/store.rs` (`AcpAgentInfo`, `add_acp_subagent`)
- Modify: `crates/hmux-core/src/notes_model.rs`
- Create: `crates/hmux-core/src/team_tasks.rs` (+ `pub mod team_tasks;` in `lib.rs`)
- Modify: `crates/hmux-core/src/settings.rs`

**Interfaces:**
- Produces:
  - `AcpAgentInfo` new fields, all `#[serde(default, skip_serializing_if = …)]`: `teammate: bool`, `ended: bool`, `worktree: Option<AgentWorktree>`, `team_tasks: Vec<TeamTask>`.
  - `pub struct AgentWorktree { pub path: PathBuf, pub branch: String, pub base: String /* commit sha */ }` in `store.rs` (Serialize/Deserialize/Clone/PartialEq/Debug).
  - `NoteKind::PeerMessage { from: String, text: String }`, `NoteKind::PeerCopy { from: String, to: String, text: String }`, `NoteKind::LoopPaused { a: String, b: String }`, `NoteKind::KeptWorktree { sub: String, branch: String, path: String }`, `NoteKind::OwnerRemoved { sub: String }`.
  - `team_tasks.rs`: `pub enum TaskStatus { Open, Claimed, Done }` (serde snake_case); `pub struct TeamTask { pub id: u32, pub title: String, pub detail: Option<String>, pub status: TaskStatus, pub owner: Option<String>, pub note: Option<String> }`; `pub enum TaskError { Unknown(u32), Taken { id: u32, owner: String }, EmptyTitle }` (impl Display); `pub fn add(tasks: &mut Vec<TeamTask>, title: &str, detail: Option<&str>) -> Result<TeamTask, TaskError>` (id = max+1, from 1); `pub fn claim(tasks: &mut [TeamTask], id: u32, who: &str) -> Result<TeamTask, TaskError>` (Open → Claimed by who; already Claimed by who → Ok; claimed by other or Done → `Taken`); `pub fn done(tasks: &mut [TeamTask], id: u32, who: &str, note: Option<&str>) -> Result<TeamTask, TaskError>` (any status → Done, owner = who if none).
  - `Settings.agent_folders: String` default `"same"`; `pub const AGENT_FOLDERS: [&str; 3] = ["same", "lead", "always"];` invalid stored value → `"same"` (same normalisation pattern as `claude_mode`). `agent_teams` doc comment updated: also gates teams in Claude tabs.

- [ ] **Step 1: Write failing tests**
  - `team_tasks::tests`: `add_numbers_from_one_and_rejects_empty_title` (`add(&mut v,"a",None).unwrap().id == 1`, second `== 2`, `add(&mut v,"  ",None)` is `Err(EmptyTitle)`); `claim_by_other_is_taken` (alpha claims 1, beta claim 1 → `Err(Taken{id:1, owner:"alpha"})`, alpha again → Ok); `done_sets_owner_when_unclaimed` (done 1 by "beta" note "ok" → status Done, owner Some("beta"), note Some("ok")); `unknown_id` (`claim(&mut v, 9, "a")` → `Err(Unknown(9))`).
  - `store::tests::acp_info_new_fields_default_and_roundtrip`: JSON of an old `AcpAgentInfo` without the fields deserialises with `teammate == false`, `ended == false`, `worktree == None`, `team_tasks` empty; a default info serialises without any of the four keys.
  - `settings::tests::agent_folders_defaults_and_normalises`: default `"same"`; a stored `"bogus"` loads as `"same"`; `"always"` round-trips.
- [ ] **Step 2:** `cargo test -p hmux-core team_tasks acp_info_new_fields agent_folders` → FAIL (missing items).
- [ ] **Step 3:** Implement the items above.
- [ ] **Step 4:** Same command → PASS; `cargo test -p hmux-core` → all pass.
- [ ] **Step 5: Commit** `feat(core): teammate/worktree fields, team tasks, agent_folders setting`

---

### Task 2: Notes — peer kinds, `Origin::Peer`

**Files:**
- Modify: `src-tauri/src/acp_runtime/notes.rs`

**Interfaces:**
- Consumes: Task 1 `NoteKind` variants.
- Produces: `Origin::Peer`; `route_finish(Origin::Peer, _) == Delivery::QueueNote`; `plain_note` renders the new kinds with the exact copy from Global Constraints (`PeerCopy` text clipped to 200 chars with `…`; `KeptWorktree` → `[Subagent "<sub>" left changes on branch <branch> (<path>)]`; `OwnerRemoved` → `[The user removed subagent "<sub>".]`); `pub const PEER_COPY_CLIP: usize = 200`.

- [ ] **Step 1: Failing tests** in `notes::tests`: `peer_message_renders` (`split_notes(&render_note(&PeerMessage{from:"alpha",text:"hi"})).1 == [r#"[Teammate "alpha" says: hi]"#]`); `peer_copy_is_clipped_to_200` (text of 500 `x` → body contains 200 `x` then `…`, not 201); `loop_paused_renders` (exact copy); `kept_worktree_renders`; extend `route_finish_table` with `(Origin::Peer, true|false) → QueueNote`.
- [ ] **Step 2:** `cargo test -p hmux notes::` → FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** → PASS.
- [ ] **Step 5: Commit** `feat(acp): peer note kinds and Origin::Peer`

---

### Task 3: Git worktree helper

**Files:**
- Create: `src-tauri/src/acp_runtime/worktree.rs` (`mod worktree;` in `acp_runtime/mod.rs`)

**Interfaces:**
- Produces (all run `git -C <dir> …` via `std::process::Command`, no lock held, never panic):
  - `pub fn repo_root(dir: &Path) -> Option<PathBuf>` — `rev-parse --show-toplevel`; `None` if not a repo or git missing.
  - `pub fn slug(name: &str) -> String` — rule from Global Constraints (without the collision suffix); empty → `"agent"`.
  - `pub fn create(repo: &Path, root: &Path, name: &str) -> anyhow::Result<AgentWorktree>` — picks a free slug (dir under `root` and branch `hmux/<slug>` both unused), `worktree add -b hmux/<slug> <root>/<slug> HEAD`, `base` = `rev-parse HEAD`.
  - `pub fn has_changes(wt: &AgentWorktree) -> bool` — `status --porcelain` non-empty OR `rev-list --count <base>..HEAD` > 0; an unreadable worktree counts as changed (keep it).
  - `pub fn remove(repo: &Path, wt: &AgentWorktree)` — `worktree remove --force <path>` then `branch -D <branch>`; errors only logged.
  - `pub fn release(repo: &Path, wt: &AgentWorktree) -> bool` — `remove` when `!has_changes`, returns whether it was kept.

- [ ] **Step 1: Failing tests** (`#[cfg(test)]`, temp dir with `git init`, one commit; skip with a printed note when `git` is absent): `slug_rules` (`slug("Code Review!") == "code-review"` — runs of `-` collapse, leading/trailing `-` trimmed; `slug("") == "agent"`); `not_a_repo_is_none`; `create_makes_branch_and_dir` (dir exists, `git branch --list hmux/tests` non-empty); `second_create_same_name_gets_suffix` (`…/tests-2`, branch `hmux/tests-2`); `release_removes_clean_worktree` (returns false, dir and branch gone); `release_keeps_uncommitted_change` (write a file → true, dir still there); `release_keeps_committed_change` (commit in worktree → true).
- [ ] **Step 2:** `cargo test -p hmux worktree::` → FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** → PASS.
- [ ] **Step 5: Commit** `feat(acp): git worktree helper for agents`

---

### Task 4: Agents start in their worktree; cleanup on delete

**Files:**
- Modify: `src-tauri/src/acp_runtime/mod.rs` (cwd lookups at the three `w.path` sites, ~lines 479, 588, 1236), `src-tauri/src/acp_runtime/subagents.rs` (`spawn_subagent` → `spawn_member`, `remove_subagent`), `src-tauri/src/app_state.rs` (`remove_agent`, workspace removal ~line 700–740), `src-tauri/src/lib.rs` (set worktree root)
- Test: `src-tauri/src/acp_runtime/tests.rs`

**Interfaces:**
- Consumes: Task 1 `AgentWorktree`, `Settings.agent_folders`; Task 3 helpers; Task 2 `NoteKind::KeptWorktree`.
- Produces:
  - `AcpRuntime::set_worktree_root(&self, root: PathBuf)` (stored in `Shared`; lib.rs passes `<data_dir>/worktrees`; unset → worktrees never made).
  - `fn agent_cwd(&self, agent_id: &str) -> Option<PathBuf>` (private): the agent's `worktree.path` when set and the dir exists, else its workspace path. Used at all three sites.
  - `pub struct SpawnOpts<'a> { pub name: Option<&'a str>, pub model: Option<&'a str>, pub teammate: bool, pub worktree: Option<bool> }` and `pub fn spawn_member(&self, lead: &str, prompt: &str, opts: SpawnOpts) -> Result<SpawnedSub, AcpError>`; `spawn_subagent(lead, name, prompt, model)` stays as a wrapper (`teammate: false, worktree: None`) so existing tests compile. Worktree decision: `agent_folders == "always"` → yes; `"lead"` → `opts.worktree == Some(true)`; `"same"` → no. When yes and `repo_root(workspace)` is `Some` and a root is set: `create` (outside all locks, before the prompt) and store it on the new agent; failure → eventlog line, agent uses the project folder.
  - `pub fn worktrees_for(&self, agent_ids: &[String]) -> Vec<(PathBuf /*repo*/, AgentWorktree)>` — reads the store (agents + their subagents); `pub fn release_worktrees(list: Vec<(PathBuf, AgentWorktree)>)` (assoc fn, calls `worktree::release`, no locks).
  - `remove_subagent`: collect the sub's worktree before removing it; after removal release it; if kept, push `NoteKind::KeptWorktree` to the lead's `pending_notes`.
  - `app_state.rs`: `remove_agent` and workspace removal call `worktrees_for` **before** the store mutation and `release_worktrees` after `acp_forget`, with no lock held, no note.
  - `SpawnedSub` gains `pub worktree_branch: Option<String>`.

- [ ] **Step 1: Failing tests** in `tests.rs` (helper `git_ws(f: &Fx) -> PathBuf` that `git init`s the fixture workspace dir with one commit; tests skip when git is absent; the fake launcher records the `cwd` it is given — add `cwds: Vec<PathBuf>` to `Seen` if not present):
  - `same_folder_setting_starts_in_project` (default settings → spawned sub's launch cwd == workspace path, `worktree` None).
  - `always_setting_starts_in_own_worktree` (`agent_folders = "always"`, root set to a temp dir → launch cwd under root, branch `hmux/<slug>` exists, `SpawnedSub.worktree_branch` Some).
  - `lead_setting_uses_spawn_option` (`"lead"`: `worktree: None` → project folder; `Some(true)` → worktree).
  - `always_in_non_git_project_falls_back` (Review Focus 2: no `git init` → cwd == workspace, spawn Ok).
  - `deleting_clean_sub_removes_worktree` (remove_subagent → dir gone, lead `pending_notes` empty).
  - `deleting_changed_sub_keeps_branch_and_tells_lead` (write a file in the worktree, remove → dir kept, lead `pending_notes` == `[KeptWorktree{…}]`).
  - `removing_lead_keeps_changed_member_worktree` (Review Focus 3: via `AppState::remove_agent` if the fixture allows, else `worktrees_for` + `forget` + `release_worktrees` sequence → dir kept, no panic).
  - `restarted_sub_resumes_in_its_worktree` (stop the sub, prompt it again → second launch cwd is the same worktree).
- [ ] **Step 2:** `perl -e 'alarm 300; exec @ARGV' cargo test -p hmux acp_runtime::tests:: -- worktree same_folder always_ lead_setting deleting_ removing_lead restarted_sub` → FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Same → PASS; whole `acp_runtime` suite → PASS.
- [ ] **Step 5: Commit** `feat(acp): subagents can work in their own git worktree`

---

### Task 5: Teammates — spawn, tools server, no tidy, stop/restart

**Files:**
- Modify: `src-tauri/src/acp_runtime/subagents.rs`, `src-tauri/src/acp_runtime/mod.rs` (`Tab` gets `teammate: bool`, adopted from the store like `parent`; `send_prompt` flushes notes for teammates too)
- Test: `src-tauri/src/acp_runtime/tests.rs`

**Interfaces:**
- Consumes: Task 4 `spawn_member`/`SpawnOpts`; Task 1 `teammate`, `ended`.
- Produces:
  - `spawn_member` with `teammate: true`: refused with `AcpError::TeamsOff` unless `settings.agent_teams`; sets `info.teammate = true`; first prompt = `teammate_preamble(name, lead_name, roster)` + `"\n\n"` + prompt.
  - `pub fn teammate_preamble(name: &str, lead: &str, roster: &[String]) -> String` — says: you are teammate "<name>" in a team led by "<lead>"; teammates: <roster or "none yet">; use `team_message` to talk to the lead or a teammate, `team_tasks`/`task_add`/`task_claim`/`task_done` for the shared list; keep the list current; end each turn with a short summary; never ask the user about closing anyone.
  - `mcp_servers(agent_id)`: lead → as today plus env `HMUX_MCP_ROLE=lead` and `HMUX_MCP_FEATURES` = comma list of `teams` (when `agent_teams`) and `worktree` (when `agent_folders == "lead"`); teammate → server with its own token, `HMUX_MCP_ROLE=teammate`, `HMUX_MCP_FEATURES=teams`; plain subagent → `[]` (unchanged).
  - `session_meta`: a teammate gets `subagent_meta()` plus `allowedTools: ALLOWED_TOOLS`.
  - `finish_turn`: never pushes a teammate to `tidy`.
  - `pub fn stop_member(&self, lead: &str, who: &str) -> Result<(), AcpError>` — `stop_tab` (cancel a running turn quietly first), set `info.ended = true`, `subagents_changed(lead)`.
  - `prompt_from` with origin `Lead` or `Owner` on a member clears `info.ended` (and emits `subagents_changed`); `Peer` does not (see Task 6).
  - `SubagentInfo` gains `teammate: bool`, `ended: bool`, `worktree_branch: Option<String>`.
  - `send_prompt`: notes are flushed for leads **and** teammates (`tab.parent.is_none() || tab.teammate`).
  - `pub fn remove_by_owner(&self, lead: &str, who: &str) -> Result<(), AcpError>` — `remove_subagent` plus a queued `NoteKind::OwnerRemoved{sub}` on the lead (spec: owner Remove tells the lead). The lead's own `close_agent` keeps using `remove_subagent` (no note).
  - `AcpError::TeamsOff`, `AcpError::MemberStopped(String)` with Display texts `Agent teams are off in Settings` and `"<name>" is stopped; ask the lead`.

- [ ] **Step 1: Failing tests:**
  - `teammate_spawn_refused_when_teams_off` (`Err(TeamsOff)`).
  - `teammate_first_prompt_has_preamble` (seen prompt starts with `You are teammate "alpha"`).
  - `teammate_is_not_tidied` (auto-tidy on, lead-started turn finishes → tab still has a connection after `tidy_due`; plain sub in the same test is stopped).
  - `teammate_gets_tools_server_with_role` (`mcp_servers(teammate)` has env `HMUX_MCP_ROLE=teammate` and a token that `token_ok` accepts for the teammate's id; plain sub → `[]`).
  - `lead_features_follow_settings` (teams on + folders `lead` → `HMUX_MCP_FEATURES` == `teams,worktree`; both off → empty string).
  - `stop_member_ends_and_message_restarts` (stop → `ended`, not connected; `message_subagent` → starts, `ended` false).
  - `owner_remove_tells_the_lead` (`remove_by_owner` → lead `pending_notes` == `[OwnerRemoved{sub:"alpha"}]`; `remove_subagent` leaves none).
  - `owner_typing_restarts_ended_teammate` (owner `prompt` → `ended` false).
  - `teammate_turn_carries_its_pending_notes` (push a `PeerMessage` note onto the teammate, owner prompts it → seen prompt contains `<hmux-note>[Teammate`).
- [ ] **Step 2:** Run those tests (perl alarm wrapper) → FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** → PASS; full `acp_runtime` suite → PASS.
- [ ] **Step 5: Commit** `feat(acp): long-lived teammates with their own hmux tools`

---

### Task 6: Team messaging, roster, tasks, storm guard

**Files:**
- Create: `src-tauri/src/acp_runtime/teams.rs` (`mod teams;`)
- Modify: `src-tauri/src/acp_runtime/subagents.rs` (`Shared` gains `peer_wakes: Mutex<HashMap<(String, String, String), u32>>` keyed (lead, min name, max name), `paused_pairs` reported once), `mod.rs` (`prompt_from` resets the team's counters on `Owner`/`Lead` origin)
- Test: `src-tauri/src/acp_runtime/tests.rs`

**Interfaces:**
- Consumes: Task 2 `Origin::Peer` + note kinds; Task 5 teammate flags, `MemberStopped`; Task 1 `team_tasks` fns.
- Produces:
  - `pub fn team_lead_of(&self, member: &str) -> Option<String>` — itself if it is a lead with `acp`, its parent if it is a teammate, else `None` (plain subagents are not team members).
  - `fn resolve_member(&self, lead: &str, who: &str) -> Result<String, AcpError>` — `"lead"` (case-insensitive) or the lead's name → lead; else teammates only, exact id/name then one case-insensitive name (same rules as `resolve_sub`).
  - `pub fn team_message(&self, from: &str, to: &str, text: &str) -> Result<(), AcpError>`: target `ended` → `Err(MemberStopped(name))`; to self → `Err(AcpError::Io("can't message yourself"))`; pair counter < 6 → `prompt_from(target, render_note(PeerMessage{from,text}), &[], Origin::Peer)` and counter += 1; counter ≥ 6 → push `PeerMessage` to target's `pending_notes` (no wake) and, first time for the pair, `LoopPaused` to the lead's `pending_notes`. In both cases, when neither end is the lead, push `PeerCopy{from,to,text}` to the lead's `pending_notes`.
  - `pub struct RosterEntry { pub name: String, pub role: &'static str /* "lead" | "teammate" */, pub state: String /* "working" | "waiting for permission" | "idle" | "stopped" */ }`; `pub fn team_roster(&self, member: &str) -> Result<Vec<RosterEntry>, AcpError>` (lead first).
  - `pub fn team_tasks(&self, member: &str) -> Result<Vec<TeamTask>, AcpError>`, `pub fn task_add(&self, member: &str, title: &str, detail: Option<&str>) -> Result<TeamTask, AcpError>`, `pub fn task_claim(&self, member: &str, id: u32) -> Result<TeamTask, AcpError>`, `pub fn task_done(&self, member: &str, id: u32, note: Option<&str>) -> Result<TeamTask, AcpError>` — operate on the lead's `team_tasks` via `with_info`, `who` = member's name; `TaskError` → `AcpError::Task(String)`; each change emits `subagents_changed(lead)`.
  - Finish of a Peer-origin teammate turn reaches the lead as a queued note (via `route_finish`, already Task 2).

- [ ] **Step 1: Failing tests:**
  - `peer_message_to_idle_teammate_starts_a_turn` (alpha → beta; beta's seen prompt contains `[Teammate "alpha" says: hi]`; lead `pending_notes` has one `PeerCopy`).
  - `peer_message_to_busy_teammate_is_queued_then_sent` (Script `sub_hang` holds beta's first turn; message → beta's queue length 1; finish → prompt sent).
  - `peer_message_to_not_started_teammate_starts_it` (Review Focus 4: teammate with stored session, no tab → message → adapter launched, first prompt carries the note).
  - `teammate_to_lead_message_has_no_copy` (alpha → "lead": lead gets the prompt, no `PeerCopy`).
  - `peer_finish_goes_to_lead_as_note_not_wake` (beta's Peer-origin turn ends → lead `pending_notes` has `SubReplied`, `pending_wakes` empty).
  - `storm_guard_pauses_after_six` (7 alternating messages alpha↔beta with no lead/owner prompt → 6 turns started, 7th sits in `pending_notes`, lead has exactly one `LoopPaused`); `owner_prompt_resets_storm_guard` (then owner prompts alpha → next peer message wakes again).
  - `peer_message_to_ended_teammate_fails` (`Err(MemberStopped("beta"))`).
  - `plain_subagent_is_not_a_team_member` (`team_lead_of(sub) == None`; `team_message(alpha, "<sub name>")` → `Err(UnknownAgent)`).
  - `tasks_flow_through_the_lead` (alpha `task_add` → lead's `team_tasks` has it; beta claim; alpha claim → `Err(Task(..))` containing `beta`; beta done → Done).
  - `roster_lists_lead_first_with_states` (lead, alpha idle, beta stopped after `stop_member`).
- [ ] **Step 2:** Run (perl alarm) → FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** → PASS; full `acp_runtime` suite → PASS.
- [ ] **Step 5: Commit** `feat(acp): team messages, roster, shared tasks, loop guard`

---

### Task 7: MCP tools — role-aware server and bridge

**Files:**
- Modify: `src-tauri/src/acp_runtime/mcp.rs`, `crates/hmux-hook/src/mcp.rs`

**Interfaces:**
- Consumes: Tasks 4–6 runtime functions.
- Produces:
  - Server (`handle`): caller role = lead if `parent_of(agent)` is `None`, teammate if its info has `teammate`, else reject (`unauthorized`). Lead ops: existing five + `stop_agent {agent}` + `team_message`, `team_tasks`, `task_add`, `task_claim`, `task_done`, `team_roster`. Teammate ops: only the six team ops; anything else → `Response::err(0, "unsupported", "not available to teammates")`. `spawn_agent` reads `teammate` (bool, default false) and `worktree` (bool, optional) into `SpawnOpts`; result text for a teammate: `Started teammate "<name>" (id <id>). It stays available; message it with message_agent or team_message, and shut it down with stop_agent when the team's work is done.`; with a worktree append ` It works on branch <branch>.`. Error codes: `TeamsOff` → `teams_off`, `MemberStopped` → `stopped`, `Task` → `task`. `stop_agent` result: `Stopped "<name>". Its tab stays as a chip; message_agent starts it again.` `list_agents` lines add ` [teammate]` and `stopped` for `ended`. Task/roster results are plain text lines: `#<id> [<open|claimed by X|done>] <title>`; `- <name> (<role>): <state>`.
  - Bridge (`hmux-hook mcp`): reads `HMUX_MCP_ROLE` (default `lead`) and `HMUX_MCP_FEATURES`. `tools/list`: role `teammate` → only the six team tools; role `lead` → the five subagent tools + `stop_agent`, plus the six team tools and the `teammate` property on `spawn_agent` only when features has `teams`, plus the `worktree` property only when features has `worktree`. Tool descriptions (exact intent, wording free): `spawn_agent` mentions teammates are for long, parallel, coordinating work and subagents for one-off jobs; `stop_agent` = "shut down a teammate or subagent when its work is done; its tab stays"; `team_message` = "message the lead (\"lead\") or a teammate by name; returns at once"; none of them may suggest asking the user about closing.
  - Each new tool maps to op `acp.<tool>` with the same arg names.

- [ ] **Step 1: Failing tests:**
  - `hmux-hook`: `teammate_role_lists_only_team_tools` (names == `[team_message, team_roster, team_tasks, task_add, task_claim, task_done]` in a fixed order); `lead_without_features_has_no_team_tools_or_options` (no `team_message`; `spawn_agent` schema has no `teammate`/`worktree`; has `stop_agent`); `lead_with_teams_and_worktree_features` (both properties present, team tools present); `team_tool_call_forwards_op` (calling `task_claim {id: 2}` sends op `acp.task_claim` with `id` 2).
  - `src-tauri` `mcp::tests` (or `tests.rs` using `handle` with a real `Request`): `teammate_cannot_spawn` (`unsupported`); `plain_subagent_token_never_works` (`unauthorized`); `spawn_teammate_when_teams_off_is_teams_off` (Review Focus 1, part a); `existing_teammate_works_after_teams_switched_off` (Review Focus 1, part b: spawn with teams on, switch setting off, owner prompt and `team_message` to it still Ok); `stop_agent_keeps_the_agent` (agent still in store, `ended`); `list_agents_marks_teammates`.
- [ ] **Step 2:** `cargo test -p hmux-hook mcp` and the src-tauri tests → FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** → PASS.
- [ ] **Step 5: Commit** `feat(mcp): team tools, stop_agent, worktree option, per-role tool lists`

---

### Task 8: Commands and UI

**Files:**
- Modify: `src-tauri/src/commands.rs` (`AcpSubagentDto`, new `acp_team_tasks`, register in `lib.rs` invoke handler; `#[tauri::command(async)]`)
- Modify: `ui/src/app/api.service.ts`, `ui/src/app/acp-subagents.ts`, `ui/src/app/app.component.ts`, `ui/src/app/chat-pane.component.ts`, `ui/src/app/settings.ts`, `ui/src/app/settings-panel.component.ts`
- Create: `ui/src/app/team-tasks.component.ts` (+ spec)
- Tests: matching `*.spec.ts`

**Interfaces:**
- Consumes: Task 5 `SubagentInfo` fields; Task 6 `team_tasks`.
- Produces:
  - `acp_remove_subagent` command calls `remove_by_owner` (Task 5) instead of `remove_subagent`.
  - `AcpSubagentDto` + TS type gain `teammate: boolean`, `ended: boolean`, `worktreeBranch: string | null`.
  - `acp_team_tasks(agent_id) -> Vec<TeamTaskDto { id, title, detail, status: "open"|"claimed"|"done", owner, note }>`; `ApiService.acpTeamTasks(agentId)`; refetched on the existing `acp-subagents` event.
  - `acp-subagents.ts`: `memberColor(index: number): string` from a fixed 6-colour list (reuse terminal-teams colours if exported there); `isTeammateTab(s: AcpSubagentDto): boolean` = `s.teammate && !s.ended`.
  - `app.component.ts`: teammates are excluded from the tidy rule; a teammate shows as a tab when `isTeammateTab`, as a chip when `ended`; an ended teammate that starts again (`ended` false) returns as a tab. Subagent behaviour unchanged.
  - Tab: a teammate tab shows a dot in `memberColor` and, when it has one, the branch in its tooltip (`title`).
  - `chat-pane.component.ts`: on a lead with at least one teammate, a `Tasks` button in the head opens `<hmx-team-tasks [agentId]>`: a read-only list `#id title — status (owner)`, empty state `No team tasks yet.`
  - Settings: `agentTeams` label becomes `Agent teams`, note: `Claude Code tabs show each teammate as its own tab. In Claude tabs the lead can start teammates that stay around, message each other and share a task list. Applies to new and restarted agents.`; new select `Agent folders` in the Settings → Agents → Claude Code section with options `Same folder` (`same`), `Lead decides` (`lead`), `Own worktree` (`always`), note: `Where subagents and teammates work. A worktree is a separate git checkout on its own branch; projects that aren't git repos always use the project folder.`; `settings.ts` field `agentFolders: 'same' | 'lead' | 'always'`.

- [ ] **Step 1: Failing tests:**
  - `commands.rs`: DTO serialises `teammate`, `ended`, `worktreeBranch` (camelCase).
  - `app.component.spec.ts`: `finished teammate stays a tab` (teammate goes running → idle untouched → still a tab); `ended teammate becomes a chip and returns when restarted`; `teammate restored after restart opens as a tab` (Review Focus 5: first sight with state idle, `ended` false → tab).
  - `team-tasks.component.spec.ts`: renders rows; empty state text.
  - `chat-pane.component.spec.ts`: Tasks button only when the lead has a teammate.
  - `settings-panel.component.spec.ts`: Agent folders select patches `agentFolders`; new label text.
- [ ] **Step 2:** `npm --prefix ui run test -- --watch=false` → FAIL on the new specs.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** UI suite → PASS; `cargo test -p hmux commands` → PASS.
- [ ] **Step 5: Commit** `feat(ui): teammate tabs, team tasks, agent folders setting`

---

### Task 9: Docs, QA rows, full suite, dev build (run after Task 10)

**Files:**
- Modify: `docs/qa/QA.md` (rows 12.x UNTESTED: teams off by default; spawn teammate; type to teammate, lead hears; peer message wakes idle teammate; storm pause note; stop_agent → chip, message restarts; Tasks popover; agent folders same/lead/always; non-git fallback; delete with changes keeps branch)
- Modify: `docs/acp-subagent-spike.md` (one paragraph: adapter keeps no record of in-process teammates — why teams are hmux-run)

- [ ] **Step 1:** Add the rows and paragraph.
- [ ] **Step 2:** Full suites: `perl -e 'alarm 900; exec @ARGV' cargo test --workspace` and `npm --prefix ui run test -- --watch=false` → all pass (report counts).
- [ ] **Step 3:** `scripts/build-dev.sh` (Dev only) → exit 0.
- [ ] **Step 4: Commit** `docs: teams + agent folders QA rows`

---

### Task 10: "Use default settings" setting

**Spec:** `docs/superpowers/specs/2026-12-01-claude-tab-use-claude-setup-design.md`

**Files:**
- Modify: `crates/hmux-core/src/settings.rs` (`use_default_settings: bool`, default **true** — a missing field loads as true; camelCase `useDefaultSettings`)
- Modify: `src-tauri/src/acp_runtime/mod.rs` (`isolation_meta` → `session_options_meta(setup: bool)`; `set_mode`; `next_saved_set`; `save_pick`), `src-tauri/src/acp_runtime/subagents.rs` (`subagent_meta`, `session_meta`)
- Modify: `ui/src/app/settings.ts`, `ui/src/app/settings-panel.component.ts` (+ spec)
- Test: `src-tauri/src/acp_runtime/tests.rs`, `crates/hmux-core/src/settings.rs` tests

**Interfaces:**
- `Settings.use_default_settings: bool` (default true). Existing tests that assert `settingSources == []` (tests.rs ~405, ~1321) must set `use_default_settings = false` in their fixture rather than be deleted.
- Meta: setup off → `settingSources: []` (unchanged); on → `settingSources: ["user","project","local"]`, for every Claude-tab agent; existing `disallowedTools`/`allowedTools` merged as today.
- Setup on: `set_mode` skips `session/set_mode` unless the tab has `start_picks.mode` (subagent/teammate copying its lead); `next_saved_set` uses only `start_picks` values and `default_model` (when `Some`), never `claude_effort`/`claude_mode`; `save_pick` does nothing.
- UI: switch "Use default settings" in Settings → Agents → Claude Code (the only subsection, `<h3 class="sub">Claude Code</h3>`), note: `Claude tabs load your Claude Code settings, plugins, skills, hooks and CLAUDE.md, and start with your default model, effort and permission mode. Applies to new and restarted tabs.`

- [ ] **Step 1: Failing tests:** `settings::use_default_settings_defaults_true` (default and a settings JSON without the field both give true); `tests.rs`: `setup_off_keeps_isolation` (session/new `_meta…settingSources == []`); `setup_on_loads_user_project_local` (lead and spawned subagent both `["user","project","local"]`, subagent still has `disallowedTools`); `setup_on_sends_no_remembered_mode_or_effort` (settings `claude_mode = "acceptEdits"`, `claude_effort = Some("high")`, setup on → no `session/set_mode`, no `set_config_option` for effort); `setup_on_still_applies_explicit_default_model` (`default_model = Some("sonnet")` → `set_config_option` model sent); `setup_on_footer_pick_is_not_saved` (`set_config` effort → settings `claude_effort` unchanged); subagent of a setup-on lead still gets the lead's mode via `start_picks`. UI: settings panel switch patches `useDefaultSettings`.
- [ ] **Step 2:** Run → FAIL. **Step 3:** Implement. **Step 4:** → PASS, full `acp_runtime` + UI suites green.
- [ ] **Step 5: Commit** `feat(acp): option to use the owner's Claude Code setup in Claude tabs`
