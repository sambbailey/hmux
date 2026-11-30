# Claude tab `/` command menu and `⋯` actions menu: Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Typing `/` in a Claude tab opens a filtered command menu, and a `⋯` button opens an actions menu. Both can log in, switch account and log out through `claude auth`.

**Architecture:** Rust stores each tab's adapter-advertised commands and exposes them along with auth commands (`claude auth status/login/logout`) and a per-tab reload. The UI has one shared popover component (`hmx-command-menu`) and one action registry (`claude-actions.ts`), and the chat pane uses both for the `/` menu and the `⋯` menu.

**Tech Stack:** Rust (Tauri 2 commands, `serde_json`), Angular (signals, standalone components), Vitest via `ng test`.

**Spec:** `docs/superpowers/specs/2026-11-30-claude-tab-commands-design.md`

## Global Constraints

- Corrections to the spec found while planning: Claude (`acp`) tabs have no model switching today (`showsModel` is false for them), so **Model ▸ is dropped** from `⋯`. The chat pane has no header bar, so `⋯` is **absolutely positioned at the top right of the chat pane**.
- `claude` is found with `launch::find_claude(login_path, home)`. Auth subprocesses get the same environment as the adapter: `scrub_env(std::env::vars_os())` plus the login `PATH`. They must never inherit `CLAUDE*` / `ANTHROPIC*` from hmux's own environment.
- Copy: menu headings `Account`, `Agent`. Rows: `Log In…` (logged out) / `Switch Account…` (logged in), `Log Out`, `Reload Agent`. Account line: `<email> · <orgName or subscriptionType>`; when logged out, `Not logged in`.
- Slash names owned by hmux: `login`, `logout`. They win over an adapter command with the same name.
- Popover look comes from `.hmx-pop` (styles.css) and `PICKER_STYLES` (`picker-styles.ts`). No new colour values.
- Account changes are global (shared Claude Code login). After a successful login or logout, every live Claude tab reloads; a tab mid-turn reloads when its turn ends.

## Review Focus

1. **Account switch during a running turn:** the turn must finish, not be killed. That tab reloads afterwards (Task 2 test `reload_all_defers_busy_tab_until_turn_ends`).
2. **`claude auth login` needs a TTY or hangs:** the UI must fall back to the existing login Terminal tab, and a stuck login must time out instead of freezing the menu (Task 3 tests `login_falls_back_when_no_tty`, `auth_run_times_out`).
3. **Reload must not duplicate history:** reloading a tab with a stored session replays it once, not appended to the existing blocks (Task 2 test `reload_replays_history_once`).
4. **Esc with the `/` menu open:** it closes the menu. It must not cancel the running turn or collapse the expanded box (Task 7 spec `esc closes menu without cancelling`).
5. **Adapter commands before the adapter has started:** a fresh tab hasn't launched its adapter, so only hmux commands show, with no error (Task 7 spec `shows only hmux commands before adapter commands arrive`).

---

### Task 1: Store adapter-advertised commands per tab

**Files:**
- Modify: `src-tauri/src/acp_runtime/mod.rs` (`Tab`, `AcpSink`, `on_message` `session/update` arm, new pub fn)
- Modify: `src-tauri/src/acp_runtime/app.rs` (`AppAcpSink`, new event struct)
- Modify: `src-tauri/src/commands.rs`, `src-tauri/src/lib.rs` (register `acp_commands`)
- Test: `src-tauri/src/acp_runtime/tests.rs`

**Interfaces:**
- Produces:
  - `#[derive(Debug, Clone, PartialEq, Eq, Serialize)] pub struct AcpCommand { pub name: String, pub description: String, pub hint: Option<String> }` in `acp_runtime/mod.rs`
  - `AcpRuntime::commands(&self, agent_id: &str) -> Vec<AcpCommand>`
  - `AcpSink::commands_changed(&self, agent_id: &str, commands: &[AcpCommand])`
  - Tauri event `acp-commands` with payload `{ agentId: string, commands: AcpCommand[] }` (camelCase, `AcpCommandsEvent`)
  - Tauri command `acp_commands(agent_id: String) -> Vec<AcpCommand>`

- [ ] **Step 1: Extend the fake adapter and write the failing test**

Add `commands: Vec<Value>` to `Script`. When it's non-empty, the fake sends `update(sid, json!({"sessionUpdate": "available_commands_update", "availableCommands": script.commands}))` right after answering `session/new` / `session/load`. Add `commands: Mutex<Vec<(String, Vec<AcpCommand>)>>` to `RecSink`.

```rust
#[test]
fn available_commands_are_stored_and_announced() {
    let f = fx(Script { commands: vec![
        json!({"name": "review", "description": "Review the diff", "input": {"hint": "target"}}),
        json!({"name": "compact", "description": "Compact the conversation", "input": null}),
    ], ..Script::default() });
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("commands", || f.rt.commands(&f.id).len() == 2);
    assert_eq!(f.rt.commands(&f.id)[0], AcpCommand { name: "review".into(), description: "Review the diff".into(), hint: Some("target".into()) });
    assert_eq!(f.rt.commands(&f.id)[1].hint, None);
    assert_eq!(lock(&f.sink.commands).last().unwrap().1.len(), 2);
    assert!(f.rt.blocks(&f.id, 0).iter().all(|b| !format!("{b:?}").contains("review")), "not a chat block");
}
```

- [ ] **Step 2: Run it and confirm it fails**

Run: `cd src-tauri && cargo test acp_runtime::tests::available_commands -- --nocapture`
Expected: compile error, `AcpCommand` / `commands` not defined.

- [ ] **Step 3: Implement**

`Tab` gets `commands: Vec<AcpCommand>`. In the `session/update` arm of `on_message`, check `sessionUpdate == "available_commands_update"` *before* `tab.conv.apply`. Parse `availableCommands[]` (skip entries without a `name`; missing `description` → `""`; `input.hint` → `hint`), store the list and call `sink.commands_changed`. `forget` drops them along with the tab. `stop` keeps them (they're still valid for the next start). Add `commands_changed` to `RecSink` and `AppAcpSink`. `AppAcpSink` emits `acp-commands`. Add `acp_commands` next to `acp_state` in `commands.rs` and register it in `lib.rs`.

- [ ] **Step 4: Run the tests and confirm they pass**

Run: `cd src-tauri && cargo test acp_runtime`
Expected: all pass.

- [ ] **Step 5: Commit**

```bash
git add src-tauri/src/acp_runtime src-tauri/src/commands.rs src-tauri/src/lib.rs
git commit -m "feat(acp): keep the adapter's advertised slash commands per tab"
```

---

### Task 2: Reload a tab, and reload all live tabs after an account change

**Files:**
- Modify: `src-tauri/src/acp_runtime/mod.rs`
- Modify: `src-tauri/src/commands.rs`, `src-tauri/src/lib.rs` (register `acp_reload`)
- Test: `src-tauri/src/acp_runtime/tests.rs`

**Interfaces:**
- Consumes: existing `stop`, `resume`, `Tab`.
- Produces:
  - `AcpRuntime::reload(&self, agent_id: &str)`: kills the adapter, clears the conversation (`tab.conv = Conversation::default()`, `sink.blocks_changed(id, 0)`), sets `NotStarted`, then calls `resume`. A tab with no stored session just ends at `NotStarted`.
  - `AcpRuntime::reload_all(&self)`: every tab with a connection, or in `NotLoggedIn`. Tabs in `Starting | Running | Permission` get `tab.reload_after_turn = true` instead, and are reloaded in `on_response` when their `Pending::Prompt` response arrives.
  - Tauri command `acp_reload(agent_id: String)`.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn reload_replays_history_once() {
    let f = fx(Script { load: true, ..Script::default() });
    f.rt.prompt(&f.id, "first").unwrap();
    wait_for("ready", || f.rt.state(&f.id) == AcpTabState::Ready && f.rt.blocks(&f.id, 0).len() == 2);
    f.rt.reload(&f.id);
    wait_for("reloaded", || f.rt.state(&f.id) == AcpTabState::Ready && f.fake.launches.load(Ordering::SeqCst) == 2);
    assert_eq!(f.rt.blocks(&f.id, 0).len(), 2, "history once, not twice");
    assert_eq!(lock(&f.fake.seen).methods.iter().filter(|m| *m == "session/prompt").count(), 1, "no prompt resent");
}

#[test]
fn reload_all_defers_busy_tab_until_turn_ends() {
    let f = fx(Script { load: true, permission: true, ..Script::default() });
    f.rt.prompt(&f.id, "go").unwrap();
    wait_for("permission", || matches!(f.rt.state(&f.id), AcpTabState::Permission { .. }));
    f.rt.reload_all();
    assert_eq!(f.fake.launches.load(Ordering::SeqCst), 1, "busy tab not killed");
    // answer the permission so the turn ends (as in permission_request_sets_needs_you_and_answer_resumes)
    // …
    wait_for("reloaded after turn", || f.fake.launches.load(Ordering::SeqCst) == 2 && f.rt.state(&f.id) == AcpTabState::Ready);
}

#[test]
fn reload_all_clears_not_logged_in() {
    let f = fx(Script { logged_out: true, ..Script::default() });
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("not logged in", || f.rt.state(&f.id) == AcpTabState::NotLoggedIn);
    f.rt.reload_all();
    wait_for("cleared", || f.rt.state(&f.id) != AcpTabState::NotLoggedIn);
}
```

(`Fx` may need to expose its `Fake`. Add the field if it doesn't.)

- [ ] **Step 2: Run them and confirm they fail**

Run: `cd src-tauri && cargo test acp_runtime::tests::reload`
Expected: compile error, `reload` / `reload_all` not defined.

- [ ] **Step 3: Implement `reload`, `reload_all`, the `reload_after_turn` flag and `acp_reload`**

`reload` must drop the tabs lock before calling `resume`, which takes the lock itself. In `on_response` for `Pending::Prompt`, if `reload_after_turn` is set, clear it and reload after the turn-end state and hooks have been emitted. Don't hold the lock across the reload.

- [ ] **Step 4: Run the tests and confirm they pass**

Run: `cd src-tauri && cargo test acp_runtime`
Expected: all pass.

- [ ] **Step 5: Commit**

```bash
git add src-tauri/src/acp_runtime src-tauri/src/commands.rs src-tauri/src/lib.rs
git commit -m "feat(acp): reload a Claude tab; reload all after an account change"
```

---

### Task 3: `claude auth` status, login and logout

**Files:**
- Create: `src-tauri/src/acp_runtime/auth.rs`
- Modify: `src-tauri/src/acp_runtime/mod.rs` (`pub mod auth;`)
- Modify: `src-tauri/src/commands.rs`, `src-tauri/src/lib.rs` (register 3 commands)

**Interfaces:**
- Consumes: `launch::find_claude`, `launch::scrub_env`, `hmux_core::paths::login_path`, `AcpRuntime::reload_all` (Task 2).
- Produces (in `auth.rs`):
  - `#[derive(Debug, Clone, PartialEq, Eq, Serialize)] #[serde(rename_all = "camelCase")] pub struct AuthStatus { pub logged_in: bool, pub email: Option<String>, pub org_name: Option<String>, pub plan: Option<String> }`, where `plan` = `subscriptionType`
  - `pub fn parse_status(json: &str) -> Result<AuthStatus, String>`
  - `#[derive(Debug, Clone, PartialEq, Eq, Serialize)] #[serde(tag = "type", rename_all = "snake_case")] pub enum LoginOutcome { Done, NeedsTerminal }`
  - `pub fn run_auth(claude: &Path, args: &[&str], timeout: Duration) -> Result<std::process::Output, String>`: stdin null, scrubbed env plus login `PATH`, killed on timeout with error `"timed out"`
  - `pub fn login_outcome(out: &std::process::Output) -> Result<LoginOutcome, String>`: exit 0 → `Done`. Non-zero with stderr mentioning a TTY / raw mode / interactive (case-insensitive `tty`, `raw mode`, `interactive`) → `NeedsTerminal`. Any other failure → `Err(stderr tail)`.
  - Tauri commands (`async`, work on `tauri::async_runtime::spawn_blocking`): `acp_auth_status() -> AuthStatus` (timeout 10 s), `acp_auth_login() -> LoginOutcome` (timeout 300 s; calls `reload_all` on `Done`), `acp_auth_logout()` (timeout 10 s; then `reload_all`).
  - Login runs `claude auth login` with no flags. Logout runs `claude auth logout`.

- [ ] **Step 1: Write the failing tests (in `auth.rs`'s `mod tests`)**

```rust
#[test]
fn parse_status_reads_account() {
    let s = parse_status(r#"{"loggedIn":true,"email":"a@b.c","orgName":"Acme","subscriptionType":"team","authMethod":"claude.ai"}"#).unwrap();
    assert_eq!(s, AuthStatus { logged_in: true, email: Some("a@b.c".into()), org_name: Some("Acme".into()), plan: Some("team".into()) });
}
#[test]
fn parse_status_logged_out_has_no_account() {
    assert_eq!(parse_status(r#"{"loggedIn":false}"#).unwrap(), AuthStatus { logged_in: false, email: None, org_name: None, plan: None });
}
#[test]
fn parse_status_rejects_garbage() { assert!(parse_status("nope").is_err()); }

#[test]
fn login_falls_back_when_no_tty() {
    let out = fake_output(1, "", "Error: Raw mode is not supported on the current process.stdin");
    assert_eq!(login_outcome(&out).unwrap(), LoginOutcome::NeedsTerminal);
}
#[test]
fn login_success_is_done() { assert_eq!(login_outcome(&fake_output(0, "Logged in", "")).unwrap(), LoginOutcome::Done); }
#[test]
fn login_other_failure_is_error() { assert!(login_outcome(&fake_output(1, "", "network down")).unwrap_err().contains("network down")); }

#[test]
fn auth_run_times_out() {
    let d = tempfile::tempdir().unwrap();
    let slow = script(d.path(), "#!/bin/sh\nsleep 5\n");
    let e = run_auth(&slow, &["auth", "login"], Duration::from_millis(200)).unwrap_err();
    assert_eq!(e, "timed out");
}
#[test]
fn auth_run_does_not_leak_claude_env() {
    let d = tempfile::tempdir().unwrap();
    let env_dump = script(d.path(), "#!/bin/sh\nenv\n");
    std::env::set_var("CLAUDE_CODE_SESSION_ID", "leak");
    let out = run_auth(&env_dump, &[], Duration::from_secs(5)).unwrap();
    assert!(!String::from_utf8_lossy(&out.stdout).contains("CLAUDE_CODE_SESSION_ID"));
}
```

(`fake_output` builds a `std::process::Output` through `ExitStatusExt::from_raw(code << 8)`. `script` writes an executable file, same as `exe` in `launch.rs` tests.)

- [ ] **Step 2: Run them and confirm they fail**

Run: `cd src-tauri && cargo test acp_runtime::auth`
Expected: compile error, module missing.

- [ ] **Step 3: Implement `auth.rs` and the three commands**

`run_auth` spawns, then polls `try_wait` every 50 ms until the timeout, and on timeout calls `kill` + `wait`. The commands map `find_claude` → `None` to the error `"Claude Code isn't installed"`.

- [ ] **Step 4: Run the tests and confirm they pass**

Run: `cd src-tauri && cargo test acp_runtime::auth && cargo clippy --all-targets -- -D warnings`
Expected: pass, no warnings.

- [ ] **Step 5: Commit**

```bash
git add src-tauri/src/acp_runtime src-tauri/src/commands.rs src-tauri/src/lib.rs
git commit -m "feat(acp): claude auth status, login and logout from hmux"
```

---

### Task 4: UI API surface and mock

**Files:**
- Modify: `ui/src/app/api.service.ts`, `ui/src/app/mock-api.ts`
- Test: `ui/src/app/api.provider.spec.ts` (only if it enumerates methods; otherwise no new test)

**Interfaces:**
- Produces (in `api.service.ts`):
  - `export interface AcpCommand { name: string; description: string; hint: string | null }`
  - `export interface AcpCommandsEvent { agentId: string; commands: AcpCommand[] }`
  - `export interface AuthStatus { loggedIn: boolean; email: string | null; orgName: string | null; plan: string | null }`
  - `export type LoginOutcome = { type: 'done' } | { type: 'needs_terminal' }`
  - `acpCommands(agentId): Promise<AcpCommand[]>`, `onAcpCommands(cb): Promise<Unlisten>`, `acpReload(agentId): Promise<void>`, `authStatus(): Promise<AuthStatus>`, `authLogin(): Promise<LoginOutcome>`, `authLogout(): Promise<void>`
- Mock: `acpCommands` returns `[{ name: 'review', description: 'Review the current diff', hint: 'target' }, { name: 'compact', description: 'Compact the conversation', hint: null }]`. Auth state is a toggle starting at `{ loggedIn: true, email: 'you@example.com', orgName: 'Example Team', plan: 'team' }`. Logout flips it to logged out, login flips it back and returns `done`. `acpReload` resolves.

- [ ] **Step 1: Add the types and methods (`invoke` names: `acp_commands`, `acp_reload`, `acp_auth_status`, `acp_auth_login`, `acp_auth_logout`; event `acp-commands`) and the mock.**
- [ ] **Step 2: Run** `cd ui && npx ng build`. **Expected:** builds with no type errors.
- [ ] **Step 3: Commit:** `git commit -am "feat(ui): API for Claude tab commands, reload and auth"`

---

### Task 5: Shared popover `hmx-command-menu`

**Files:**
- Create: `ui/src/app/command-menu.component.ts`
- Test: `ui/src/app/command-menu.component.spec.ts`

**Interfaces:**
- Produces:
  - `export interface MenuRow { id: string; label: string; description?: string; hint?: string; enabled: boolean; mono?: boolean }`
  - `export interface MenuSection { heading?: string; rows: MenuRow[]; note?: string }`. `note` is a plain non-clickable line under the heading (used for the account line).
  - `@Component({ selector: 'hmx-command-menu' })`, inputs `sections = input.required<MenuSection[]>()`, `ariaLabel = input<string>('Commands')`. Output `picked = output<string>()` (row id). Public methods `move(delta: 1 | -1)`, `pickActive(): boolean` (false when nothing is enabled), `reset()`. The active row starts at the first enabled row and skips disabled ones. The parent forwards keys, so the textarea keeps focus. The menu also handles its own keydown when it has focus (the `⋯` case): ↑/↓/Enter/Esc, with Esc emitting `closed = output<void>()`.
  - `role="listbox"`, rows `role="option"` + `aria-selected`; the active row scrolls into view. Styles: `.hmx-pop` host class plus `PICKER_STYLES` rows; section headings are `var(--text-3)` 11px; `hint` is right-aligned in `var(--text-3)`.

- [ ] **Step 1: Write the failing specs:** `starts on first enabled row`, `move skips disabled rows and stops at ends` (no wrap), `pickActive emits the active id`, `pickActive is false when no row is enabled`, `renders headings and note`, `Esc emits closed when focused`, `resets active row when sections change`.
- [ ] **Step 2: Run** `cd ui && npx ng test --include src/app/command-menu.component.spec.ts`. **Expected:** FAIL (component missing).
- [ ] **Step 3: Implement the component.**
- [ ] **Step 4: Run it again. Expected:** PASS.
- [ ] **Step 5: Commit:** `git add ui/src/app/command-menu.* && git commit -m "feat(ui): shared command menu popover"`

---

### Task 6: Action registry and slash filtering

**Files:**
- Create: `ui/src/app/claude-actions.ts`
- Test: `ui/src/app/claude-actions.spec.ts`

**Interfaces:**
- Consumes: `AcpCommand`, `AuthStatus` (Task 4), `MenuSection` (Task 5).
- Produces:
  - `export type ClaudeActionId = 'login' | 'logout' | 'reload'`
  - `export interface ClaudeAction { id: ClaudeActionId; label: (auth: AuthStatus | null) => string; section: 'Account' | 'Agent'; slash?: string; description: string; enabled: (auth: AuthStatus | null) => boolean }`
  - `export const CLAUDE_ACTIONS: ClaudeAction[]`:
    - `login`: label `Log In…` / `Switch Account…` by `auth?.loggedIn`, slash `login`, description `Log in or switch Claude account`, always enabled
    - `logout`: `Log Out`, slash `logout`, description `Log out of Claude`, enabled when `auth?.loggedIn`
    - `reload`: `Reload Agent`, no slash, description `Restart Claude and reload this conversation`, always enabled
  - `export function accountLine(auth: AuthStatus | null): string`: `'<email> · <orgName ?? plan>'`, `'<email>'` when both are missing, `'Not logged in'`, and `'Checking account…'` for null
  - `export function actionsMenu(auth: AuthStatus | null): MenuSection[]`: `Account` section (note = `accountLine`, rows login + logout), then `Agent` (reload). Row ids are `action:<id>`.
  - `export function slashMenu(query: string, auth: AuthStatus | null, adapter: AcpCommand[]): MenuSection[]`: `query` is the text after `/` up to the caret. Rows: hmux actions with a `slash`, then adapter commands minus names hmux owns. Within each group, case-insensitive prefix matches first, then substring matches, in the source order. Row label `/name`, `mono: true`, `description`, `hint` from the adapter command. Ids `action:<id>` / `cmd:<name>`. Sections with no rows are dropped. Headings: `hmux`, `Claude Code`.

- [ ] **Step 1: Write the failing specs:** `accountLine variants` (all 4), `actionsMenu labels follow login state`, `logout disabled when logged out`, `slashMenu prefix before substring` (query `re` over `review`, `compact`, `prereq` → `/review`, `/prereq`), `hmux owns login over adapter login`, `empty query lists all`, `no matches gives no sections`.
- [ ] **Step 2: Run** `cd ui && npx ng test --include src/app/claude-actions.spec.ts`. **Expected:** FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run it again. Expected:** PASS.
- [ ] **Step 5: Commit:** `git add ui/src/app/claude-actions.* && git commit -m "feat(ui): Claude tab action registry and slash filtering"`

---

### Task 7: `/` menu in the chat pane, plus running actions

**Files:**
- Modify: `ui/src/app/chat-pane.component.ts`
- Modify: `ui/src/app/app.component.ts` (the existing `(login)` output keeps working; `claudeLogin()` stays as the Terminal-tab fallback)
- Test: `ui/src/app/chat-pane.component.spec.ts`

**Interfaces:**
- Consumes: Tasks 4–6.
- Produces in `ChatPaneComponent`:
  - signals `adapterCommands`, `auth`, `slashDismissed`; computed `slashQuery(): string | null`, which is non-null when `draft()` starts with `/` and the caret is inside the first whitespace-free word
  - `protected runAction(id: ClaudeActionId): Promise<void>`:
    - `login` → `authLogin()`; on `needs_terminal`, emit the existing `login` output (opens the Terminal tab)
    - `logout` → `authLogout()`
    - `reload` → `acpReload(agent.id)`
    - after login/logout, refresh `auth`
    - errors go to a notice line (`Couldn't log in: <error>`)
    - while login is pending, the notice says `Finish logging in in your browser…`
  - Loading: `acpCommands` on init, plus `onAcpCommands` filtered by agent id. `authStatus()` on init and whenever a menu opens.

Behaviour:
- Menu shows when `slashQuery() !== null && !slashDismissed()`, above the message box. `slashDismissed` resets when `slashQuery()` becomes null.
- Keys while it's shown: ↑/↓ → `menu.move`; Enter (no modifiers) or Tab → `menu.pickActive()` with `preventDefault`. If nothing was picked, Enter falls through to send. Esc → `slashDismissed.set(true)`, `preventDefault`, and stops the `onKeydown` chain (no cancel, no collapse).
- Picking `action:*` clears the draft (and its stored draft) and runs the action. Picking `cmd:<name>` sets the draft to `/<name> ` and puts the caret at the end.

- [ ] **Step 1: Write the failing specs:**
  - `typing / opens menu with hmux and adapter commands`
  - `shows only hmux commands before adapter commands arrive` (mock `acpCommands` → `[]`)
  - `enter on /login runs authLogin and clears draft`
  - `needs_terminal emits login`
  - `picking adapter command fills /name and space`
  - `esc closes menu without cancelling` (state `running`: assert `acpCancel` not called)
  - `menu closes once a space follows the command`
  - `acp-commands event for another agent is ignored`
- [ ] **Step 2: Run** `cd ui && npx ng test --include src/app/chat-pane.component.spec.ts`. **Expected:** the new specs FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cd ui && npx ng test`. **Expected:** the whole UI suite passes.
- [ ] **Step 5: Commit:** `git commit -am "feat(ui): / command menu in the Claude tab"`

---

### Task 8: `⋯` actions menu, plus QA cases

**Files:**
- Modify: `ui/src/app/chat-pane.component.ts`
- Modify: `docs/qa/QA.md` (Claude tab cases)
- Test: `ui/src/app/chat-pane.component.spec.ts`

**Interfaces:**
- Consumes: `actionsMenu`, `runAction`, `hmx-command-menu`.
- Produces: a `⋯` button (`aria-label="More actions"`, `aria-haspopup="menu"`, `aria-expanded`) absolutely positioned at the top right of the chat pane, above the transcript scroll. Clicking it refreshes `auth` and opens `hmx-command-menu` anchored under the button with focus inside it. Picking a row runs the action and closes the menu. Esc, a click outside, or a second click on the button closes it.

- [ ] **Step 1: Write the failing specs:** `⋯ opens Account and Agent sections`, `account line shows email and org`, `Switch Account… when logged in, Log In… when not`, `Log Out disabled when logged out`, `Reload Agent calls acpReload`, `outside click closes`.
- [ ] **Step 2: Run** `cd ui && npx ng test --include src/app/chat-pane.component.spec.ts`. **Expected:** the new specs FAIL.
- [ ] **Step 3: Implement.** Then add QA.md cases:
  - `/` menu filtering and keys
  - `/login` switch Team → personal (the account line updates; other open Claude tabs reload)
  - logout → tabs show "not logged in"
  - switching account mid-turn (the turn finishes, then the tab reloads)
  - `⋯ → Reload Agent` keeps the history
- [ ] **Step 4: Run** `cd ui && npx ng test && cd ../src-tauri && cargo test`. **Expected:** all pass.
- [ ] **Step 5: Commit:** `git add -A ui docs/qa && git commit -m "feat(ui): ⋯ actions menu on the Claude tab"`

---

### Task 9: Real-app check

- [ ] **Step 1:** Ask the owner before launching anything, because app-launching scripts can quit the running prod hmux. Once they agree, run the QA build. Check that:
  - `/` filtering works
  - the `⋯` account line matches `claude auth status --text`
  - Switch Account opens the browser, or falls back to the Terminal tab
  - after switching, a second open Claude tab reloads on the new account
- [ ] **Step 2:** Report the results, with screenshots, to the owner.
