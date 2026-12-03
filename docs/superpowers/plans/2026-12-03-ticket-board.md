# Ticket Board Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A per-project Kanban board in hmux where each ticket is worked by its own Claude (ACP) agent in its own worktree, gated by checks, reviewed by the owner, and merged locally into the base branch.

**Architecture:** New Rust module `src-tauri/src/tickets/` holds a SQLite store, a pure state machine, git operations, and an engine that turns state-machine effects into side effects through a `TicketHost` trait (real impl wraps `AppState` + `AcpRuntime`; tests use a fake). Agents talk to the engine through new `ticket_*` MCP tools carried by the existing `hmux-hook mcp` bridge. The Angular UI adds a Board pane, drawers, and settings over new Tauri commands plus a `board-changed` event.

**Tech Stack:** Rust (Tauri 2), `rusqlite` (bundled), git CLI ≥ 2.38 (`merge-tree --write-tree`), Angular standalone components, vitest.

**Spec:** `docs/superpowers/specs/2026-12-03-ticket-board-design.md`

## Global Constraints

- Tickets always run in Claude (ACP) tabs (`AgentKind::Acp`), never Claude Code terminal tabs.
- States: `backlog`, `in_progress`, `blocked`, `review`, `done`. Column names are configurable; states are fixed.
- Every state move is one SQLite transaction that also writes a `ticket_events` row. Side effects run after commit.
- Nothing touches the user's main checkout except Approve's merge, and only when base is checked out there and clean.
- Ticket data never goes into the repo (DB file lives in `Paths.data_dir`, named `hmux.db`).
- Everything is configurable: no behaviour constant, prompt text, or limit is hard-coded outside `BoardConfig::default()`. Two levels: global defaults, per-project overrides; effective = defaults ⊕ global ⊕ project.
- Config defaults (verbatim from spec): `auto_start` on; `max_concurrent` 2; `base_branch` = repo's current branch at board creation; `check_command` empty; `check_timeout_secs` 900; `max_check_retries` 3; `permission_mode` `bypassPermissions`; `blocked_after_secs` 120; `allow_subagents` on; `allow_teams` off; `agent_ticket_mode` `auto`; `max_created_per_run` 5; `setup_command` empty; `max_nudges` 1; `ask_timeout_secs` 600; `branch_template` `hmux/t-{{id}}-{{slug}}`; `worktree_root` = existing agent-folder root; `merge_style` `no-ff`; `merge_message_template` `T-{{id}}: {{title}}`; `rerun_checks_before_merge` `when_base_moved`; `auto_rebase_on_behind` on; `delete_branch_on_merge` on; `archive_tab_on_done` on; `on_restart` `block`; `require_commits_to_submit` on; `notify_on` `[blocked, review]`; `columns` `["Backlog","In Progress","Review","Done"]`.
- Running tickets keep the config they started with (snapshot in `ticket_runs.config_json`).
- `ticket_*` tools are available only to a ticket's lead tab, never subagents/teammates.
- Ticket ids are per-project integers shown as `T-<n>`.
- **UI style: minimal, neat, native to hmux** (owner's requirement). Use only existing tokens from `ui/src/styles.css` (`--surface`, `--pane-bg`, `--border`, `--hairline`, `--divider`, `--text`/`--text-2`/`--text-3`, `--accent`, `--danger`, `--st-running`/`--st-needs-you`/`--st-done`/`--st-idle`, `--font-sans`/`--font-mono`, `--text-scale`, `--ease`, `--shadow-pop`) and shared classes (`.hmx-pill`, `.hmx-pop`, `.hmx-tag`, `PICKER_STYLES` rows). No new colours, gradients, heavy shadows, or icon sets. Cards: flat `--surface`, 1px `--hairline` border, 6px radius, 12.5px text scaled by `--text-scale`; status shown by the existing status dot, not coloured card fills. Badges use `.hmx-tag`. Drawers/settings follow `settings-panel.component.ts` layout and spacing. Density matches the tab bar and chat footer; no empty decorative space. Before writing UI, read `settings-panel`, `team-tasks`, `question-card` components and `docs/design/*.html` mocks and copy their spacing and type. Each UI task ends with a screenshot check against an existing pane for consistency (ask the owner before launching the app: it can quit a running prod hmux).
- Logs carry ids and paths only, never ticket text or conversation text (existing `eventlog` rule).

## Review Focus

- **Approve while base is checked out and dirty** in the main checkout → refuse with `commit or stash in <path> first`; base sha unchanged, ticket stays in Review. (Task 5 test `merge_refuses_dirty_checkout`.)
- **App quits mid-run / mid-check / mid-merge** → on start every non-terminal ticket is reconciled; nothing shows In Progress without a live tab. (Task 10 test `reconcile_marks_dead_runs_blocked`.)
- **Two Review tickets touching the same lines, approved back to back** → second merge fails cleanly, base untouched, ticket goes back to its agent with `rebase_prompt` (or Blocked if `auto_rebase_on_behind` off). (Task 9 test `second_conflicting_approve_leaves_base_untouched`.)
- **Project folder not in a git repo, or a subfolder of one** → board shows "needs a git repo" and Start is disabled; subfolder projects work with the worktree's `subdir`. (Task 5 test `subdir_project_runs_in_subdir`, Task 11 test `board_for_non_repo_reports_not_git`.)
- **Agent-created tickets flood** → the 6th `ticket_create` in one run returns an error; `hold` mode tickets never auto-start. (Task 8 tests `create_limit_per_run`, `held_tickets_never_autostart`.)

---

## File Structure

Rust (`src-tauri/src/tickets/`):
- `mod.rs` — public types (`Ticket`, `TicketState`, `TicketEvent`, `Run`), re-exports.
- `db.rs` — SQLite open, migrations, CRUD, transactional `transition`.
- `config.rs` — `BoardConfig`, defaults, layered merge, validation.
- `machine.rs` — pure state machine: `(Ticket, Input, &BoardConfig) -> Result<Step>`.
- `prompt.rs` — template rendering.
- `git.rs` — base-branch worktree, commit checks, behind-base, file diff, merge, branch delete.
- `checks.rs` — run a shell command with timeout, capture tail.
- `engine.rs` — `TicketEngine`: scheduler, effect executor, waits for `ticket_ask`.
- `host.rs` — `TicketHost` trait + `AppTicketHost` real impl.
- `tools.rs` — `ticket_*` request handler.
- `tests/` — fixtures (`fake_host.rs`, temp repo helpers).

Rust (modified):
- `src-tauri/Cargo.toml`, `Cargo.toml` — `rusqlite`.
- `src-tauri/src/lib.rs` — `pub mod tickets;`, build engine at startup, register commands.
- `src-tauri/src/acp_runtime/worktree.rs` — `create_from(repo, root, name, start_point, branch)`.
- `src-tauri/src/acp_runtime/mod.rs` — new `AcpSink` hooks fired on turn end / permission open+close / tab exit.
- `src-tauri/src/acp_runtime/subagents.rs` — `mcp_servers` adds `tickets` feature for ticket leads.
- `src-tauri/src/acp_runtime/mcp.rs` — delegate `ticket_*` tools to the engine.
- `crates/hmux-hook/src/mcp.rs` — `ticket_*` tool schemas when `tickets` feature is set.
- `src-tauri/src/commands.rs` — board commands.
- `src-tauri/src/hooks_runtime.rs` — `AppSink` forwards new sink hooks to the engine.

UI (`ui/src/app/board/`):
- `board.service.ts` — state + api calls + `board-changed` subscription.
- `board.component.ts` — columns, cards, new-ticket form, drag rules.
- `ticket-card.component.ts`, `ticket-drawer.component.ts`, `review-drawer.component.ts`, `board-settings.component.ts`.
- Modified: `api.service.ts`, `mock-api.ts`, `app.component.ts` (Board entry + shortcut), `shortcuts.ts`.

---

### Task 1: SQLite store and ticket types

**Files:**
- Modify: `Cargo.toml` (workspace dep `rusqlite = { version = "0.32", features = ["bundled"] }`), `src-tauri/Cargo.toml`, `src-tauri/src/lib.rs` (`pub mod tickets;`)
- Create: `src-tauri/src/tickets/mod.rs`, `src-tauri/src/tickets/db.rs`
- Test: `src-tauri/src/tickets/db.rs` (`#[cfg(test)] mod tests`)

**Interfaces:**
- Produces (in `mod.rs`):
  - `enum TicketState { Backlog, InProgress, Blocked, Review, Done }` (serde `snake_case`)
  - `enum CreatedBy { User, Ticket(u32) }`
  - `struct Ticket { id: u32, project_id: String, title: String, description: String, acceptance: String, state: TicketState, sub_status: Option<String>, position: i64, blocked_reason: Option<String>, created_by: CreatedBy, proposed: bool, progress: Option<String>, behind_base: bool, created_ms: u64, updated_ms: u64 }`
  - `struct Run { id: i64, ticket_id: u32, project_id: String, agent_id: String, branch: String, worktree_path: PathBuf, base_sha: String, config_json: String, started_ms: u64, ended_ms: Option<u64>, outcome: Option<String>, nudges: u32, check_failures: u32, created_count: u32, reviewed_sha: Option<String> }`
  - `struct CheckRecord { run_id: i64, command: String, exit_code: Option<i32>, timed_out: bool, output_tail: String, started_ms: u64, ended_ms: u64 }`
  - `struct EventRow { id: i64, ticket_id: u32, run_id: Option<i64>, ms: u64, kind: String, payload: serde_json::Value }`
  - `struct NewTicket { title: String, description: String, acceptance: String, created_by: CreatedBy, proposed: bool }`
- Produces (in `db.rs`), `pub struct Db` wrapping `rusqlite::Connection` (WAL on):
  - `Db::open(path: &Path) -> anyhow::Result<Db>`; `Db::open_in_memory() -> anyhow::Result<Db>`
  - `create_ticket(&mut self, project: &str, t: NewTicket, now_ms: u64) -> Result<Ticket>` — next per-project id, appended at bottom of Backlog, event `created`.
  - `ticket(&self, project: &str, id: u32) -> Result<Option<Ticket>>`; `tickets(&self, project: &str) -> Result<Vec<Ticket>>` (ordered by state then position)
  - `transition(&mut self, project: &str, id: u32, f: impl FnOnce(&mut Ticket) -> Result<Vec<(String, Value)>>) -> Result<Ticket>` — one transaction: load, mutate, save, write each returned `(kind, payload)` as an event.
  - `reorder_backlog(&mut self, project: &str, ids: &[u32]) -> Result<()>`
  - `delete_ticket(&mut self, project: &str, id: u32) -> Result<()>` — errors unless state is `backlog` or `done`.
  - `insert_run(&mut self, run: &Run) -> Result<i64>`; `active_run(&self, project: &str, ticket: u32) -> Result<Option<Run>>`; `update_run(&mut self, run: &Run) -> Result<()>`; `run_by_agent(&self, agent_id: &str) -> Result<Option<Run>>`
  - `add_check(&mut self, c: &CheckRecord) -> Result<()>`; `checks(&self, run_id: i64) -> Result<Vec<CheckRecord>>`
  - `events(&self, project: &str, id: u32) -> Result<Vec<EventRow>>`
  - `config_raw(&self, project: Option<&str>) -> Result<Option<Value>>`; `set_config_raw(&mut self, project: Option<&str>, v: &Value) -> Result<()>`
  - Tables per spec, plus `schema_version`; migrations are an ordered `&[&str]` applied forward-only.

- [ ] **Step 1: Write failing tests** in `db.rs`:

```rust
#[test] fn ids_are_per_project_and_sequential() {
    let mut db = Db::open_in_memory().unwrap();
    let a1 = db.create_ticket("A", nt("one"), 1).unwrap();
    let b1 = db.create_ticket("B", nt("x"), 1).unwrap();
    let a2 = db.create_ticket("A", nt("two"), 2).unwrap();
    assert_eq!((a1.id, b1.id, a2.id), (1, 1, 2));
    assert_eq!(a2.state, TicketState::Backlog);
    assert!(a2.position > a1.position);
}
#[test] fn transition_writes_event_atomically() {
    let mut db = Db::open_in_memory().unwrap();
    db.create_ticket("A", nt("one"), 1).unwrap();
    let r = db.transition("A", 1, |_| anyhow::bail!("nope"));
    assert!(r.is_err());
    assert_eq!(db.ticket("A", 1).unwrap().unwrap().state, TicketState::Backlog);
    assert_eq!(db.events("A", 1).unwrap().len(), 1); // only `created`
    db.transition("A", 1, |t| { t.state = TicketState::InProgress; Ok(vec![("state".into(), json!({"to":"in_progress"}))]) }).unwrap();
    assert_eq!(db.events("A", 1).unwrap().last().unwrap().kind, "state");
}
#[test] fn delete_refused_while_running() { /* create, transition to in_progress, delete → Err; back to backlog → Ok */ }
#[test] fn reopen_keeps_data_and_schema_version() { /* open tempfile path, create ticket, drop, reopen, ticket present */ }
```

- [ ] **Step 2:** `cargo test -p hmux --lib tickets::db` → FAIL (module missing).
- [ ] **Step 3:** Implement `mod.rs` types and `db.rs` as above.
- [ ] **Step 4:** `cargo test -p hmux --lib tickets::db` → PASS.
- [ ] **Step 5:** Commit `feat(tickets): sqlite store and ticket types`.

---

### Task 2: Board config (layered, validated)

**Files:**
- Create: `src-tauri/src/tickets/config.rs`
- Test: same file

**Interfaces:**
- Consumes: `Db::config_raw`, `Db::set_config_raw` (Task 1)
- Produces:
  - `struct BoardConfig` with every key in Global Constraints (serde `snake_case`, `#[serde(default)]`), plus prompt-template keys `prompt_template`, `nudge_prompt`, `checks_failed_prompt`, `rebase_prompt`, `send_back_prompt` (defaults are `const` strings in `prompt.rs`, Task 3). Enums: `PermissionMode { Default, AcceptEdits, BypassPermissions }`, `AgentTicketMode { Auto, Hold }`, `MergeStyle { NoFf, Squash, FfOnly }`, `RerunChecks { Always, WhenBaseMoved, Never }`, `OnRestart { Block, AutoResume }`. `base_branch: Option<String>`, `worktree_root: Option<PathBuf>` (None = resolve at use).
  - `fn effective(global: Option<&Value>, project: Option<&Value>) -> Result<BoardConfig>` — JSON object merge, key by key, over `BoardConfig::default()`.
  - `fn validate(c: &BoardConfig) -> Result<(), Vec<(String, String)>>` — `max_concurrent >= 1`, timeouts `>= 1`, `columns.len() == 4`, non-empty `branch_template` containing `{{id}}`.
  - `fn load(db: &Db, project: &str) -> Result<BoardConfig>`; `fn save_override(db: &mut Db, project: Option<&str>, partial: &Value) -> Result<()>` (validates the effective result before writing; `null` value for a key removes the override = "reset to default / inherit").
  - `fn overridden_keys(raw: Option<&Value>) -> Vec<String>` (for UI "inherited" labels).

- [ ] **Step 1: Failing tests:**

```rust
#[test] fn defaults_match_spec() {
    let c = BoardConfig::default();
    assert!(c.auto_start); assert_eq!(c.max_concurrent, 2);
    assert_eq!(c.permission_mode, PermissionMode::BypassPermissions);
    assert_eq!(c.max_created_per_run, 5); assert_eq!(c.max_nudges, 1);
    assert_eq!(c.branch_template, "hmux/t-{{id}}-{{slug}}");
    assert_eq!(c.merge_message_template, "T-{{id}}: {{title}}");
    assert_eq!(c.blocked_after_secs, 120); assert_eq!(c.check_timeout_secs, 900);
    assert!(!c.allow_teams && c.allow_subagents);
}
#[test] fn project_overrides_global_overrides_default() {
    let g = json!({"max_concurrent": 4, "model": "opus"});
    let p = json!({"max_concurrent": 1});
    let c = effective(Some(&g), Some(&p)).unwrap();
    assert_eq!(c.max_concurrent, 1); assert_eq!(c.model.as_deref(), Some("opus"));
}
#[test] fn null_resets_override() { /* save {"max_concurrent":3}, then {"max_concurrent":null} → load gives default 2, overridden_keys empty */ }
#[test] fn invalid_config_rejected_and_not_saved() { /* save {"max_concurrent":0} → Err listing "max_concurrent"; load unchanged */ }
#[test] fn unknown_keys_ignored() { /* raw {"bogus":1} loads fine */ }
```

- [ ] **Step 2:** `cargo test -p hmux --lib tickets::config` → FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Tests PASS.
- [ ] **Step 5:** Commit `feat(tickets): layered board config`.

---

### Task 3: Prompt templates

**Files:**
- Create: `src-tauri/src/tickets/prompt.rs`

**Interfaces:**
- Produces:
  - `pub const DEFAULT_PROMPT, DEFAULT_NUDGE, DEFAULT_CHECKS_FAILED, DEFAULT_REBASE, DEFAULT_SEND_BACK: &str` — default prompt content per spec "Ticket prompt" (single goal; this worktree only; commit as you go; tests; run `{{check_command}}` before submitting; `ticket_ask` on real ambiguity; subagents/teams per `{{allow_subagents}}`/`{{allow_teams}}`; finish with `ticket_submit_for_review`; may `ticket_create` follow-ups).
  - `struct PromptVars { id: u32, title, description, acceptance, notes, base_branch, check_command, branch, output, allow_subagents: bool, allow_teams: bool }`
  - `fn render(template: &str, v: &PromptVars) -> String` — replaces `{{name}}`; unknown `{{x}}` left as-is; bools render `yes`/`no`.
  - `fn slug(title: &str) -> String` — reuse `acp_runtime::worktree::slug`, max 40 chars.
  - `fn branch_name(template: &str, id: u32, title: &str) -> String`.

- [ ] **Step 1: Failing tests:** `render_replaces_known_and_keeps_unknown` (`"T-{{id}} {{title}} {{zzz}}"` → `"T-7 Fix it {{zzz}}"`), `branch_name_uses_slug` (`branch_name("hmux/t-{{id}}-{{slug}}", 3, "Add Dark Mode!")` == `"hmux/t-3-add-dark-mode"`), `default_prompt_mentions_tools` (contains `ticket_submit_for_review`, `ticket_ask`, `ticket_create`).
- [ ] **Step 2:** FAIL. **Step 3:** Implement. **Step 4:** PASS.
- [ ] **Step 5:** Commit `feat(tickets): prompt templates`.

---

### Task 4: Pure state machine

**Files:**
- Create: `src-tauri/src/tickets/machine.rs`

**Interfaces:**
- Consumes: `Ticket`, `TicketState`, `Run` (Task 1), `BoardConfig` (Task 2)
- Produces:
  - `enum Input { Start, TurnEnded, PermissionOpened, PermissionClosed, PermissionStale, TabExited { error: Option<String> }, Ask { question: String }, Answered { answer: String }, Submit { summary: String, has_commits: bool, dirty: bool }, ChecksPassed, ChecksFailed { output_tail: String }, Approve, MergeOk, MergeFailed { error: String, conflict: bool }, SendBack { notes: String }, BaseMoved, ResetToBacklog, ManualMove { to: TicketState } }`
  - `enum Effect { CreateWorktreeAndTab, Prompt(String /*template key*/, Option<String> /*extra: notes/output*/), RunChecks, Merge, ArchiveTab, RemoveWorktree { delete_branch: bool }, StopAgent, Notify(TicketState), FlagBehindBaseOthers, QueuePrompt(String, Option<String>) }`
  - `struct Step { to: TicketState, sub_status: Option<String>, blocked_reason: Option<String>, effects: Vec<Effect>, events: Vec<(String, Value)>, run_delta: RunDelta }` where `RunDelta { nudges: Option<u32>, check_failures: Option<u32>, ended: Option<String> }`
  - `fn step(t: &Ticket, run: Option<&Run>, cfg: &BoardConfig, input: Input) -> Result<Step, MachineError>` — `MachineError::NotAllowed { from, input }`.
- Rules (from spec): Start only from Backlog; TurnEnded in InProgress → `Prompt("nudge_prompt")` while `nudges < max_nudges`, else Blocked `"agent stopped without finishing"`; PermissionStale (fired after `blocked_after_secs`) → Blocked with reason; PermissionClosed in Blocked-by-permission → InProgress; Ask → Blocked with question; Answered → InProgress; Submit with `dirty` → stays InProgress, `Prompt` "commit your changes first" (template `nudge_prompt` with notes); Submit with `!has_commits && cfg.require_commits_to_submit` → stays, prompt; else sub_status `running checks` + `RunChecks` (empty `check_command` → straight to ChecksPassed path with event `checks_skipped`); ChecksFailed → `Prompt("checks_failed_prompt", output)` while `check_failures+1 < max_check_retries`, else Blocked `"checks failed N times"`; ChecksPassed → Review + `Notify(Review)` if in `notify_on`; Approve from Review → sub_status `merging` + `Merge` (RunChecks first when `rerun_checks_before_merge` says so — engine decides "base moved"); MergeOk → Done + `ArchiveTab` (if `archive_tab_on_done`) + `RemoveWorktree{delete_branch_on_merge}` + `FlagBehindBaseOthers`; MergeFailed{conflict} → InProgress + `Prompt("rebase_prompt")` when `auto_rebase_on_behind`, else Blocked; MergeFailed non-conflict → stays Review, `blocked_reason` none, event `merge_error`; SendBack → InProgress + `Prompt("send_back_prompt", notes)`; BaseMoved in Review → `behind_base` flag + (auto_rebase → InProgress + `Prompt("rebase_prompt")`); BaseMoved in InProgress → `QueuePrompt("rebase_prompt")`; ResetToBacklog from any non-Done → Backlog + `StopAgent` + `RemoveWorktree{delete_branch: true}`; ManualMove allowed only Review→Done (= Approve) and Blocked/InProgress/Review→Backlog (= Reset); others NotAllowed. Every Step emits a `state` event `{from,to,reason}`.

- [ ] **Step 1: Failing tests** (table-driven, one `#[test]` each):
  - `start_only_from_backlog`
  - `turn_end_nudges_then_blocks` (max_nudges 1: first → Prompt nudge, `nudges=1`; second → Blocked)
  - `submit_dirty_asks_to_commit`, `submit_without_commits_refused`
  - `empty_check_command_skips_to_review`
  - `checks_fail_retries_then_blocks` (max 3: failures 1,2 → prompt; 3rd → Blocked "checks failed 3 times")
  - `merge_ok_cleans_up_per_config` (archive off → no `ArchiveTab`)
  - `merge_conflict_rebases_or_blocks`
  - `review_to_done_drag_is_approve`, `illegal_drag_rejected` (Backlog→Review → NotAllowed)
  - `reset_from_blocked_stops_and_removes`
  - `notify_respects_config` (`notify_on: []` → no Notify)
- [ ] **Step 2:** FAIL. **Step 3:** Implement `step`. **Step 4:** PASS.
- [ ] **Step 5:** Commit `feat(tickets): ticket state machine`.

---

### Task 5: Git operations

**Files:**
- Modify: `src-tauri/src/acp_runtime/worktree.rs` — add `pub fn create_from(repo: &Path, root: &Path, branch: &str, start_point: &str) -> Result<AgentWorktree>` (existing `create` calls it with `HEAD` and `hmux/<slug>`; keeps suffixing rule for branch/dir clashes).
- Create: `src-tauri/src/tickets/git.rs`
- Test: `git.rs` using temp repos (copy `init`/`run` helpers pattern from `worktree.rs` tests; skip when git missing).

**Interfaces:**
- Produces:
  - `fn current_branch(repo: &Path) -> Option<String>`
  - `fn rev(repo: &Path, r: &str) -> Result<String>`
  - `fn is_dirty(dir: &Path) -> bool` (`status --porcelain` non-empty)
  - `fn commits_past(dir: &Path, base: &str) -> Result<u32>` (`rev-list --count base..HEAD`)
  - `fn contains(repo: &Path, branch: &str, commit: &str) -> bool` (`merge-base --is-ancestor`)
  - `struct FileChange { path: String, status: char /*A M D R*/, old: Option<String>, new: Option<String> }`; `fn changes(repo: &Path, from: &str, to: &str) -> Result<Vec<FileChange>>` (`diff --name-status -M` + `show <rev>:<path>`; binary or >1 MB → `old/new = None` with status kept)
  - `fn diff_stat(repo: &Path, from: &str, to: &str) -> Result<(u32, u32, u32)>` (files, +, −)
  - `fn checked_out_at(repo: &Path, branch: &str) -> Option<PathBuf>` (`worktree list --porcelain`)
  - `enum MergeError { Dirty(PathBuf), Conflict(Vec<String>), Other(String) }`
  - `fn merge(repo: &Path, base: &str, branch: &str, style: MergeStyle, message: &str) -> Result<String /*new base sha*/, MergeError>`:
    - base not checked out: `merge-tree --write-tree <base> <branch>` (non-zero → `Conflict(paths)`); `commit-tree <tree> -p <base> [-p <branch>]` (squash = single parent; ff-only = require `contains(branch, base)` and `update-ref` to branch tip); `update-ref refs/heads/<base> <new> <old>`.
    - base checked out at P and clean: `git -C P merge --no-ff|--squash+commit|--ff-only -m message branch`; on conflict `merge --abort` → `Conflict`.
    - checked out and dirty → `Dirty(P)` without running anything.
  - `fn delete_branch(repo: &Path, branch: &str) -> Result<()>` (`branch -D`)

- [ ] **Step 1: Failing tests:**
  - `create_from_starts_at_base_not_head` (repo on `feature`, create_from base `main` → worktree HEAD == main sha)
  - `merge_without_checkout_no_ff` (base not checked out → base gets merge commit with 2 parents, message `T-1: X`; main checkout files untouched)
  - `merge_in_clean_checkout` (base checked out → merge commit present, working tree updated)
  - `merge_refuses_dirty_checkout` (dirty file in main checkout → `Err(Dirty(path))`, base sha unchanged)
  - `merge_conflict_reports_paths_and_leaves_base` (both sides edit `a.txt` → `Conflict(["a.txt"])`, base sha unchanged, checkout has no `MERGE_HEAD`)
  - `squash_has_one_parent`
  - `changes_lists_old_and_new`
  - `subdir_project_runs_in_subdir` (repo root R, project R/app; worktree created; `AgentWorktree.subdir == "app"`)
- [ ] **Step 2:** FAIL. **Step 3:** Implement. **Step 4:** PASS (`cargo test -p hmux --lib tickets::git acp_runtime::worktree`).
- [ ] **Step 5:** Commit `feat(tickets): git operations for worktrees and local merge`.

---

### Task 6: Check runner

**Files:**
- Create: `src-tauri/src/tickets/checks.rs`

**Interfaces:**
- Produces: `struct CheckOutcome { exit_code: Option<i32>, timed_out: bool, output_tail: String, duration_ms: u64 }`; `fn run(cmd: &str, cwd: &Path, timeout: Duration, tail_bytes: usize) -> CheckOutcome` — `/bin/zsh -lc <cmd>` with login PATH (`hmux_core::paths::login_path()`), stdout+stderr merged, kills the process group on timeout, keeps the last `tail_bytes` (use 16 KiB at call sites).
- [ ] **Step 1: Failing tests:** `passing_command` (`true` → exit 0), `failing_command_keeps_tail` (`printf 'a%.0s' {1..20000}; echo END; exit 3` → exit 3, tail ends with `END`, len ≤ 16384), `timeout_kills_children` (`sleep 30 & sleep 30`, timeout 1 s → `timed_out`, returns < 5 s).
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat(tickets): check runner with timeout`.

---

### Task 7: Engine core with a fake host

**Files:**
- Create: `src-tauri/src/tickets/host.rs` (trait only here), `src-tauri/src/tickets/engine.rs`, `src-tauri/src/tickets/tests/fake_host.rs`

**Interfaces:**
- Consumes: Tasks 1–6.
- Produces:
  - `trait TicketHost: Send + Sync`:
    - `fn project_dir(&self, project: &str) -> Option<PathBuf>`
    - `fn worktree_root(&self, project: &str) -> PathBuf`
    - `fn create_ticket_tab(&self, project: &str, name: &str, cwd: &Path, cfg: &BoardConfig) -> anyhow::Result<String /*agent_id*/>` — creates ACP tab, applies model/effort/mode.
    - `fn prompt(&self, agent_id: &str, text: &str) -> anyhow::Result<()>`
    - `fn queue_prompt(&self, agent_id: &str, text: &str) -> anyhow::Result<()>` — delivered at end of turn.
    - `fn stop_agent(&self, agent_id: &str)`; `fn archive_tab(&self, agent_id: &str)`
    - `fn tab_alive(&self, agent_id: &str) -> bool`; `fn resume(&self, agent_id: &str) -> bool`
    - `fn notify(&self, project: &str, ticket: &Ticket, state: TicketState)`
    - `fn board_changed(&self, project: &str)`
    - `fn now_ms(&self) -> u64`
  - `struct TicketEngine` (`Arc` inside; `Clone`):
    - `fn new(db: Db, host: Arc<dyn TicketHost>) -> TicketEngine`
    - `fn create(&self, project: &str, t: NewTicket) -> Result<Ticket>` then `schedule(project)`
    - `fn input(&self, project: &str, id: u32, input: Input) -> Result<Ticket>` — runs `machine::step` inside `db.transition`, then executes effects in order; effect failure → `input(TabExited{error})`-equivalent Blocked with the error text.
    - `fn schedule(&self, project: &str)` — if `auto_start`, start Backlog tickets (top first, skip `proposed`) while running (`InProgress` only) < `max_concurrent`.
    - `fn on_agent_event(&self, agent_id: &str, ev: AgentEvent)` where `enum AgentEvent { TurnEnded, PermissionOpened, PermissionClosed, Exited { error: Option<String> } }` — maps agent → run → ticket; non-ticket agents ignored. PermissionOpened arms a timer of `blocked_after_secs` (skipped entirely when mode is `BypassPermissions`); firing sends `PermissionStale` if still open.
    - `fn tickets(&self, project: &str) -> Result<Vec<Ticket>>`, `fn detail(&self, project: &str, id: u32) -> Result<TicketDetail>` (`TicketDetail { ticket, run: Option<Run>, checks: Vec<CheckRecord>, events: Vec<EventRow> }`)
    - Effect `CreateWorktreeAndTab`: resolve repo from `project_dir` (`None` → Blocked "needs a git repo"); `base_branch` default = current branch, saved into the project override on first start; `git::create_from` with `branch_name(cfg.branch_template…)`; run `setup_command` via `checks::run` (failure → Blocked "setup failed" + tail); `create_ticket_tab`; insert `Run` with config snapshot; `prompt(render(prompt_template))`.
    - Effect `RunChecks`: on a worker thread; records `CheckRecord`; feeds `ChecksPassed`/`ChecksFailed` back via `input`.
  - Effects that need git or checks call `git.rs` / `checks.rs` directly (temp repos in tests); only tab/UI work goes through `TicketHost`.
  - `FakeHost` records calls (`Vec<HostCall>`), lets tests mark tabs dead, and returns `agent-<n>` ids.

- [ ] **Step 1: Failing tests** (`engine.rs` tests with `FakeHost` + temp repo):
  - `autostart_respects_max_concurrent` (3 tickets, max 2 → 2 InProgress, 1 Backlog; one goes to Review → third starts)
  - `proposed_ticket_not_autostarted`
  - `start_creates_worktree_from_base_and_prompts` (host saw `create_ticket_tab` with cwd under worktree root and a `prompt` containing the title)
  - `setup_failure_blocks_with_tail`
  - `non_repo_project_blocks`
  - `bypass_mode_never_blocks_on_permission`, `stale_permission_blocks_in_default_mode` (blocked_after_secs 1)
  - `checks_run_in_worktree_and_record` (check_command `test -f done.txt`; agent commits `done.txt` → Review, one `CheckRecord` exit 0)
  - `running_run_keeps_its_config_snapshot` (change config mid-run; nudge text comes from snapshot)
- [ ] **Step 2–4:** FAIL → implement → PASS (`cargo test -p hmux --lib tickets::engine`).
- [ ] **Step 5:** Commit `feat(tickets): ticket engine and scheduler`.

---

### Task 8: `ticket_*` tools (bridge + handler)

**Files:**
- Modify: `crates/hmux-hook/src/mcp.rs` — `tools_for(role, features)` adds ticket tools when `features` contains `tickets`.
- Create: `src-tauri/src/tickets/tools.rs`
- Modify: `src-tauri/src/acp_runtime/mcp.rs` — before `team_op`, if `tool.starts_with("ticket_")` and caller role is lead, call `rt.ticket_tools()` handler; teammates/subagents get `unsupported`.
- Modify: `src-tauri/src/acp_runtime/mod.rs` / `subagents.rs` — `AcpRuntime::set_ticket_tools(Arc<dyn TicketTools>)`; `mcp_servers` pushes feature `tickets` when `ticket_tools().is_ticket_agent(agent_id)`.

**Interfaces:**
- Produces:
  - `trait TicketTools: Send + Sync { fn is_ticket_agent(&self, agent_id: &str) -> bool; fn call(&self, agent_id: &str, tool: &str, args: &Value) -> Result<String, String>; }` (in `acp_runtime/mod.rs`, implemented by `TicketEngine` in `tools.rs`)
  - Tool names and args (schemas in hook): `ticket_get {}`, `ticket_progress {text}`, `ticket_ask {question}`, `ticket_submit_for_review {summary}`, `ticket_create {title, description?, acceptance?}`.
  - `ticket_ask` blocks on a per-ticket `Condvar` until `TicketEngine::answer(project, id, text)` or `ask_timeout_secs`; on timeout returns `"No answer yet. End your turn; the answer will arrive as a message."` and a later answer is sent with `prompt`.
  - `ticket_submit_for_review` returns after checks finish: `"Checks passed; ticket is in Review."` or the failure text with output tail.
  - `ticket_create` → `NewTicket { created_by: Ticket(id), proposed: cfg.agent_ticket_mode == Hold }`; increments `run.created_count`; over `max_created_per_run` → `Err("Ticket limit for this run reached (5). Mention the rest in your summary.")` with the configured number.

- [ ] **Step 1: Failing tests:**
  - hook: `ticket_tools_only_with_feature` (`tools_for("lead","tickets")` has `ticket_submit_for_review`; `tools_for("lead","")` doesn't; teammate never)
  - runtime (`acp_runtime/tests.rs`): `ticket_tools_refused_for_subagent`, `ticket_feature_only_for_ticket_leads`
  - engine: `create_limit_per_run`, `held_tickets_never_autostart`, `created_ticket_records_parent`, `ask_blocks_until_answer` (answer from another thread → tool returns it, ticket back to InProgress), `ask_times_out_then_answer_prompts`
- [ ] **Step 2–4:** FAIL → implement → PASS (`cargo test --workspace tickets mcp`).
- [ ] **Step 5:** Commit `feat(tickets): ticket tools for agents`.

---

### Task 9: ACP wiring, merge, behind-base

**Files:**
- Modify: `src-tauri/src/acp_runtime/mod.rs` — `AcpSink` gains default-no-op `fn turn_ended(&self, agent_id: &str, cancelled: bool)`, `fn permission_opened(&self, agent_id: &str)`, `fn permission_closed(&self, agent_id: &str)`, `fn tab_exited(&self, agent_id: &str, error: Option<&str>)`; fire them at the `Pending::Prompt` result (≈ line 2246, after `finish_turn`), on `session/request_permission` (≈ 2029), when a permission is answered/cleared, and on adapter exit.
- Modify: `src-tauri/src/hooks_runtime.rs` (`AppSink`) — forward to `TicketEngine::on_agent_event`.
- Create: real `AppTicketHost` in `src-tauri/src/tickets/host.rs` (uses `AppState::spawn_agent_full(ws, Some(name), AgentKind::Acp, None, Some(cwd), Some("board".into()))`, `AcpRuntime::set_config` for model/effort/mode, `prompt`, queue via existing ACP queue, `stop`, `forget` + store remove for archive, `connected`/`resume`, notifier + agent toast for `notify`, Tauri event `board-changed {project}`).
- Modify: `src-tauri/src/tickets/engine.rs` — `Merge` and `FlagBehindBaseOthers` effects.

**Interfaces:**
- Consumes: `git::merge`, `git::contains`, `Input::{Approve, MergeOk, MergeFailed, BaseMoved}`.
- Produces: `TicketEngine::approve(project, id)`, in order: (1) branch lacks current base tip (`!contains(branch, base_tip)`) → `Input::BaseMoved` (rebase flow), stop; (2) `rerun_checks_before_merge` = Always, or WhenBaseMoved and base tip ≠ `run.base_sha` at last check → run checks, failure → `ChecksFailed`, stop; (3) `git::merge(... cfg.merge_style, render(merge_message_template))`; map `Dirty(p)` → `MergeFailed{error:"commit or stash in <p> first", conflict:false}`, `Conflict` → `MergeFailed{conflict:true}`. `FlagBehindBaseOthers`: for each other InProgress/Review ticket in the project whose branch lacks new base → `Input::BaseMoved`.
- Review baseline: on entering Review store `run.reviewed_sha = branch tip`; `detail` exposes it for "since last review".

- [ ] **Step 1: Failing tests:**
  - `acp_runtime/tests.rs`: `sink_sees_turn_end_and_permission` (fixture adapter run fires `turn_ended` once, `permission_opened` then `permission_closed`)
  - engine (temp repo + FakeHost): `approve_merges_and_cleans_up` (base has merge commit `T-1: …`; worktree dir gone; branch deleted; host got `archive_tab`), `second_conflicting_approve_leaves_base_untouched` (two tickets edit same line; approve 1 ok; ticket 2 flagged behind_base and sent `rebase_prompt`; approving 2 before rebase → base sha unchanged), `dirty_checkout_keeps_review_with_error`, `non_conflicting_others_flagged_behind_base`
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat(tickets): wire agents, merge and rebase flow`.

---

### Task 10: Startup, reconcile, notifications

**Files:**
- Modify: `src-tauri/src/lib.rs` — open `Db` at `paths.data_dir.join("hmux.db")`, build `TicketEngine` with `AppTicketHost`, `manage` it, `acp.set_ticket_tools(engine)`, then `engine.reconcile_all()` after ACP `reconnect_all`.
- Modify: `src-tauri/src/tickets/engine.rs`

**Interfaces:**
- Produces: `TicketEngine::reconcile_all(&self)` — for every ticket in InProgress/Blocked/Review: worktree dir missing → Blocked "worktree missing"; InProgress with `!tab_alive` → `on_restart` Block → Blocked "hmux restarted; resume or reset", AutoResume → `resume()` (false → Blocked); then `schedule` each project. Review tickets with dead tabs stay Review (tab only needed on send-back; send-back resumes first).
- `notify` called for states listed in `notify_on`; Blocked also raises the existing "needs you" status on the tab (`agent_status(..., Status::NeedsYou)` via host).

- [ ] **Step 1: Failing tests:** `reconcile_marks_dead_runs_blocked`, `reconcile_auto_resume`, `reconcile_missing_worktree`, `review_survives_restart`, `blocked_raises_needs_you`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat(tickets): restart reconcile and notifications`.

---

### Task 11: Tauri commands and DTOs

**Files:**
- Modify: `src-tauri/src/commands.rs`, `src-tauri/src/lib.rs` (`generate_handler!`)
- Test: `src-tauri/src/tickets/commands_tests.rs` (call the plain fns behind the commands)

**Interfaces:**
- Produces (Tauri commands, camelCase args per existing pattern):
  - `board_state(workspaceId) -> BoardDto { isGit: bool, columns: [String;4], tickets: Vec<TicketDto>, running: u32, maxConcurrent: u32 }`
  - `ticket_create(workspaceId, title, description, acceptance) -> TicketDto`
  - `ticket_update(workspaceId, id, title?, description?, acceptance?)` (Backlog only)
  - `ticket_reorder(workspaceId, ids)`
  - `ticket_start(workspaceId, id)` (manual; also clears `proposed`)
  - `ticket_move(workspaceId, id, to)` → `Input::ManualMove`
  - `ticket_answer(workspaceId, id, text)`
  - `ticket_send_back(workspaceId, id, notes)`
  - `ticket_approve(workspaceId, id)`
  - `ticket_reset(workspaceId, id)`; `ticket_delete(workspaceId, id)`
  - `ticket_detail(workspaceId, id) -> TicketDetailDto`
  - `ticket_changes(workspaceId, id, sinceReview: bool) -> Vec<FileChangeDto>` (`base..tip` or `reviewed_sha..tip`)
  - `board_config_get(workspaceId?: Option) -> BoardConfigDto { effective: Value, overridden: Vec<String> }`
  - `board_config_set(workspaceId?: Option, partial: Value) -> Result<BoardConfigDto, ValidationErrors>`
  - `TicketDto` = `Ticket` camelCase + `agentId?`, `branch?`, `diffStat?: [files, add, del]`, `checksFailing: bool`, `retries: u32`, `createdByLabel?: "T-n"`.
  - Event `board-changed` payload `{ workspaceId }`.

- [ ] **Step 1: Failing tests:** `board_for_non_repo_reports_not_git`, `config_set_returns_validation_errors`, `changes_since_review_uses_reviewed_sha`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat(tickets): board commands`.

---

### Task 12: UI — board pane, cards, new ticket

**Files:**
- Modify: `ui/src/app/api.service.ts`, `ui/src/app/mock-api.ts` (in-memory board), `ui/src/app/app.component.ts` (Board button in title bar, replaces the tab area while open), `ui/src/app/shortcuts.ts` (`⌘B` toggles Board — check it's free first; else `⌘⇧B`).
- Create: `ui/src/app/board/board.service.ts`, `board.component.ts`, `ticket-card.component.ts`, specs alongside.

**Interfaces:**
- Consumes: Task 11 commands/event.
- Produces: `BoardService` signals `board(): BoardDto | null`, methods mirroring commands; refetch on `board-changed` for the open workspace.
- Behaviour: 4 columns titled from `columns`; Blocked cards render in In Progress column with red "needs you" state; card shows `T-n`, title, status dot (reuse `status.ts`), progress line, elapsed (`elapsed.ts`), diff stat, badges (`behind base`, `checks failing`, `retries n/max`, `proposed`, `from T-n`); New ticket form (title required; description markdown with image paste via existing `drop.ts`/`clipboard.ts`; acceptance); drag reorder in Backlog → `ticket_reorder`; drag between columns → `ticket_move`, refused drops snap back with a toast from the error; non-git project shows empty state "This project needs a git repo for the board".

- [ ] **Step 1: Failing specs:** `renders columns from config names`, `blocked card shows needs-you in progress column`, `create form requires title`, `illegal drop snaps back and toasts`, `non-git shows empty state`, `refetches on board-changed`.
- [ ] **Step 2:** `npm --prefix ui test -- --watch=false board` → FAIL.
- [ ] **Step 3:** Implement following the Global Constraints UI style rule (existing tokens/classes only).
- [ ] **Step 4:** PASS.
- [ ] **Step 5:** Commit `feat(ui): ticket board pane`.

---

### Task 13: UI — ticket drawer and review drawer

**Files:**
- Create: `ui/src/app/board/ticket-drawer.component.ts`, `review-drawer.component.ts`, specs.

**Interfaces:**
- Consumes: `ticket_detail`, `ticket_answer`, `ticket_reset`, `ticket_delete`, `ticket_changes`, `ticket_approve`, `ticket_send_back`; `lineDiff` from `diff.ts`; `select_workspace`/`set_focused_agent` to Open tab.
- Ticket drawer: description (markdown via `markdown.ts`), history timeline from events (state moves, progress, asks/answers, checks, merges, errors), latest check output (monospace, collapsible), Blocked question + answer box (only when blocked by `ask` or permission card — permission shows the command and Allow/Deny that call `answer_permission` on the agent), Open tab, Reset (confirm), Delete (Backlog/Done only).
- Review drawer: toggle "All changes" / "Since last review" (`sinceReview`), file list with status, per-file `lineDiff(old, new)` (binary/large → "not shown"), check result, agent summary (from `submit` event), buttons Approve & merge (disabled + reason when `behindBase`: label "Rebase first" → `ticket_send_back` with `rebase_prompt` text empty notes), Send back (notes textarea, required). Approve errors (dirty checkout) shown inline.

- [ ] **Step 1: Failing specs:** `timeline lists events in order`, `answer box only when blocked by ask`, `since-last-review toggles request`, `approve disabled when behind base`, `send back requires notes`, `approve error shown inline`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat(ui): ticket and review drawers`.

---

### Task 14: UI — board settings (global + per project)

**Files:**
- Create: `ui/src/app/board/board-settings.component.ts` + spec
- Modify: `ui/src/app/settings-panel.component.ts` (new "Board" section hosting the component in global mode); board pane header gets a settings button (project mode).

**Interfaces:**
- Consumes: `board_config_get`, `board_config_set`.
- Behaviour: one control per `BoardConfig` key, grouped: Running (auto_start, max_concurrent, on_restart, notify_on), Agent (model, effort, permission_mode, allow_subagents, allow_teams, agent_ticket_mode, max_created_per_run, max_nudges, ask_timeout_secs, blocked_after_secs), Checks (check_command, check_timeout_secs, max_check_retries, require_commits_to_submit, setup_command), Git (base_branch, branch_template, worktree_root, merge_style, merge_message_template, rerun_checks_before_merge, auto_rebase_on_behind, delete_branch_on_merge, archive_tab_on_done), Prompts (5 template textareas with variable list), Columns (4 names). Project mode shows "inherited" on non-overridden keys and a per-key "reset" (sends `null`). Validation errors render under the field. Selecting `bypassPermissions` shows the warning: "Agents can run any command as you, including outside their worktree."
- [ ] **Step 1: Failing specs:** `inherited label for non-overridden keys`, `reset sends null`, `validation error under field`, `bypass shows warning`, `every config key has a control` (compare control keys to keys of `effective`).
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat(ui): board settings`.

---

### Task 15: Docs, QA brief, full suite

**Files:**
- Modify: `README.md` (Board section), `docs/qa/QA.md` (board scenarios: autostart, checks fail/retry, ask/answer, approve clean/dirty/conflict, restart mid-run, agent-created tickets, hold mode).
- [ ] **Step 1:** Write docs.
- [ ] **Step 2:** Run full suite once: `npm test` → all PASS (workspace cargo tests, dev + qa features, UI).
- [ ] **Step 3:** `cargo clippy --workspace --all-targets -- -D warnings` → clean.
- [ ] **Step 4:** Commit `docs: ticket board`.
