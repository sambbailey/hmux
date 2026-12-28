# Auto Tab Names Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Name Claude tabs after the work in them, using the titles Claude already writes.

**Architecture:** The store remembers each tab's default name while hmux may still name it; an owner rename drops it. Chat tabs feed it from the adapter's `session_info_update`, terminal tabs from the session file at turn end. Both announce through the existing `agent-updated` event, so the UI needs no change.

**Tech Stack:** Rust (`hmux-core`, `hmux-runtime`), serde_json.

**Spec:** `docs/superpowers/specs/2026-12-28-auto-tab-names-design.md`

## Global Constraints

- Names: at most `MAX_AGENT_NAME` (40) characters including the "…", no control characters.
- Never auto-name: renamed tabs, tabs created with a name, Cursor tabs, Shell tabs, and tabs with `parent_id`, `review_of` or `plan_of`.
- Never log a title's text: it can quote the owner's message. Log the agent id only.
- No UI, CSS or dependency changes.
- Work in `.worktrees/auto-tab-names`. The main checkout has unrelated uncommitted work: leave it alone.
- Run `cargo fmt` before each commit. End commit messages with `Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>`.

## Review Focus

1. Owner renames a tab, then a title arrives: the owner's name stays, also after a relaunch (Task 1).
2. A store saved before this change, with tabs called "Claude" / "agent 2" and one called "builder": the first two can be named, "builder" can't (Task 1).
3. A title with newlines, emoji, or one 60-character word: a valid name of at most 40 characters, no panic (Task 1).
4. A session file of many MB, or one whose last line is half written: only its end is read, the bad line is skipped (Task 3).
5. A teammate or subagent stopping in a lead's terminal tab: the lead isn't renamed by it (Task 3).

---

### Task 1: Store knows which names it may replace

**Files:**
- Modify: `crates/hmux-core/src/store.rs` (`Agent`, `Store::load`, `add_agent`, `add_acp_agent`, `rename_agent`, tests)

**Interfaces — produces:**
- `Agent.default_name: Option<String>` (`#[serde(default, skip_serializing_if = "Option::is_none")]`): the name to go back to; `None` = never auto-name.
- `pub fn title_to_name(title: &str) -> Option<String>`
- `Store::auto_name_agent(&mut self, id: &AgentId, title: &str) -> Option<String>`: the new name if it changed.
- `Store::reset_auto_name(&mut self, id: &AgentId) -> Option<String>`: the default name if it changed.

- [ ] **Step 1: Write failing tests**

```rust
#[test]
fn title_to_name_fits_a_tab() {
    assert_eq!(title_to_name("  Agent session\nnaming "), Some("Agent session naming".into()));
    assert_eq!(title_to_name(" \n\t"), None);
    assert_eq!(
        title_to_name("Function icon with refresh button in the sidebar").as_deref(),
        Some("Function icon with refresh button in…")
    );
    let long = title_to_name(&"é".repeat(60)).unwrap();
    assert_eq!(long.chars().count(), MAX_AGENT_NAME);
    assert!(long.ends_with('…'));
    assert!(validate_agent_name(&title_to_name("a\u{1b}[31mb").unwrap()).is_ok());
}
```

  Using the module's existing store helpers, also add:
  - `auto_name_follows_titles_until_renamed`: an unnamed "claude" ACP tab takes "Fix login", then "Fix logout"; the same title again returns `None`; after `rename_agent(.., "mine")`, `auto_name_agent` and `reset_auto_name` return `None` and the name is "mine", also after save and `Store::load`.
  - `reset_auto_name_restores_the_default`: "Claude" for the ACP tab, "agent 1" for a Claude-kind tab.
  - `named_and_other_tabs_are_never_auto_named`: `Some("mine")`, a cursor tab, a Shell tab and an `add_acp_subagent` tab all have `default_name == None`.
  - `old_stores_get_default_names_on_load`: a store JSON without `default_name`, holding ACP claude "Claude", Claude-kind "agent 2", Claude-kind "builder", ACP cursor "Cursor", and ACP claude "Claude" with `review_of` set: only the first two get `default_name == Some(name)`.

- [ ] **Step 2:** `cargo test -p hmux-core store::` → fails to compile (missing items).
- [ ] **Step 3: Implement.**
  - `title_to_name`: turn control characters into spaces and collapse whitespace. If over 40 characters, keep the first 39, cut back to the last space if there is one, trim, and add "…".
  - `add_agent` sets `default_name` only for `AgentKind::Claude` with `name: None`; `add_acp_agent` only for agent `"claude"` with `name: None`. `rename_agent` sets it to `None`.
  - `Store::load` fills it for old stores: Claude-kind tabs named `agent <digits>`, and ACP claude tabs named "Claude" with no `parent_id`, `review_of` or `plan_of`.
  - Fix any other `Agent { .. }` literals the compiler reports with `default_name: None`.
- [ ] **Step 4:** `cargo test -p hmux-core store::` → PASS.
- [ ] **Step 5:** Commit `feat(core): remember which tab names hmux may replace`.

### Task 2: Chat tabs take the adapter's title

**Files:**
- Modify: `crates/hmux-runtime/src/app_state.rs` (beside `rename_agent`)
- Modify: `crates/hmux-runtime/src/acp_runtime/{types.rs,app.rs,messages.rs,queue.rs}`
- Test: `crates/hmux-runtime/src/acp_runtime/tests.rs`

**Interfaces:**
- Consumes: `Store::auto_name_agent`, `Store::reset_auto_name`.
- Produces: `CoreState::auto_name_agent(&self, agent_id: &str, title: &str) -> Option<String>` and `CoreState::reset_auto_name(&self, agent_id: &str) -> Option<String>`. Both save the store on change, log a failed save, and leave the event to the caller.
- Produces: `AcpSink::agent_renamed(&self, _agent_id: &str, _name: &str) {}` (default no-op).

- [ ] **Step 1: Write failing tests.** Add `titles: Vec<String>` to `Script`, sent as `{"sessionUpdate": "session_info_update", "title": …}` where `usage` is sent, and `renames: Mutex<Vec<(String, String)>>` to `RecSink`. The fixture's tab may have been created with a name: make sure these tests use an unnamed one.
  - `adapter_title_names_the_tab`: title "Fix login" → `renames` ends with `(id, "Fix login")`, the store has that name, and no chat block is added for it.
  - `adapter_title_leaves_a_renamed_tab_alone`: `rename_agent(.., "mine")` first → `renames` is empty, name "mine".
  - `clear_puts_the_default_name_back`: once named, prompt `/clear` → `renames` ends with `(id, "Claude")`.
  - `an_update_without_a_title_changes_nothing`: `session_info_update` with only `_meta` → `renames` is empty.
- [ ] **Step 2:** `cargo test -p hmux-runtime acp_runtime::tests::` → the new tests fail.
- [ ] **Step 3: Implement.**
  - `messages.rs`: a `session_info_update` branch before the final `else`. With a string `title`, call `auto_name_agent` and pass a change to `sink.agent_renamed`.
  - `queue.rs`: where `session/prompt` is written (the turn start and `send_ahead`), if the owner's original text trimmed is `/clear`, call `reset_auto_name` and announce a change.
  - `app.rs`: `AppAcpSink` emits `agent-updated` with `AgentUpdatedEvent`, the way its other events are emitted.
- [ ] **Step 4:** Same command → PASS.
- [ ] **Step 5:** Commit `feat: name Claude tabs from the session title`.

### Task 3: Terminal tabs take the title from the session file

**Files:**
- Create: `crates/hmux-runtime/src/session_title.rs` (declare it beside `subagent_transcript`)
- Modify: `crates/hmux-runtime/src/hooks_runtime.rs` (`start`'s message closure)

**Interfaces:**
- Consumes: the two `CoreState` methods from Task 2; `EventSink::agent_renamed`.
- Produces:
  - `pub fn read_title(projects: &Path, session: &str) -> Option<String>`
  - `pub fn on_hook(core: &CoreState, projects: &Path, msg: &HookMessage, sink: &mut impl EventSink)`

- [ ] **Step 1: Write failing tests** in `session_title.rs`, on temp dirs. Records look like `{"type":"ai-title","aiTitle":"Fix login","sessionId":"s"}` and `{"type":"custom-title","customTitle":"mine","sessionId":"s"}`.
  - `reads_the_last_title`: two `ai-title` records → the later one.
  - `a_rename_beats_a_generated_title`: `custom-title` followed by `ai-title` → the custom one.
  - `skips_a_half_written_last_line`, and `no_file_or_no_title_is_none`.
  - `reads_only_the_end_of_a_big_file`: 3 MB of filler and then a title → found; a title followed by 3 MB of filler → `None`.
  - `refuses_a_session_id_with_a_path`: `"../x"` → `None`.
  - `stop_names_the_tab`: a Claude-kind tab with `claude_session_id` "s"; `Stopped` → `agent_renamed(id, "Fix login")`.
  - `others_in_the_tab_do_not_name_it`: `Stopped` with `sub` set, or with a `pane` other than `lead_pane` → no rename.
  - `clear_restores_the_default`: `SessionEnded { reason: "clear" }` → "agent 1"; the same event from a teammate's pane → no change.
- [ ] **Step 2:** `cargo test -p hmux-runtime session_title` → fails to compile.
- [ ] **Step 3: Implement.**
  - `read_title`: find `<projects>/*/<session>.jsonl` with the same checks as `subagent_transcript::transcript_path` (make `safe_name` `pub(crate)` if needed). Read at most the last 1 MB, decode lossily, drop the first partial line, and parse only lines containing `-title"`.
  - `on_hook`: ignore tabs that aren't `AgentKind::Claude` or have no `default_name`, and messages from a subagent or another pane. Copy what it needs from the store and release the lock before reading the file.
  - `start`: call `on_hook` after `handle_msg_with`, with `real_claude_dir().join("projects")`. `handle_msg_with` takes `msg` by value, so clone it first, only for `Stopped` and `SessionEnded`.
- [ ] **Step 4:** Same command → PASS.
- [ ] **Step 5:** Commit `feat: name Claude Code tabs from the session title`.

### Task 4: Whole-feature check

- [ ] **Step 1:** Run in parallel: `cargo test --workspace`, `cargo clippy --workspace --all-targets`, and the UI's `npm test`. Expected: no failures, no new warnings.
- [ ] **Step 2:** With the owner's go-ahead to launch the QA build (it must not quit the running hmux), check: a new Claude tab is named after its first reply; a new Claude Code tab too; `/clear` restores each default; a renamed tab keeps its name.
