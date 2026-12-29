# Link and Bring in (linked workspace, stage 1): Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Link a Mac workspace to its twin on a remote, and bring the work merged there into the Mac's master in one click, with pushing to GitHub a choice per workspace.

**Architecture:** The Mac's own server (`hmux-runtime`) does all git work and stores the link on the workspace. It moves commits with `git fetch` and `git push` over SSH to private refs. The remote's runtime gets four small calls. The page is connected to both, so it passes what one side needs from the other. The devbox never contacts the Mac.

**Tech Stack:** Rust (`hmux-core`, `hmux-runtime`), Angular, git over SSH.

**Spec:** `docs/superpowers/specs/2026-12-29-linked-workspace-design.md`, stage 1. Mock for the pill and cards: `docs/design/devbox-work-mock.html` (option A, sections 2 and 4).

## Global Constraints

- "devbox" in copy is always the remote's own name. "master" is always the workspace's base branch: `BoardConfig.base_branch`, else the checked-out branch.
- Nothing but `link_push`, and Bring in with `push_after` on, may push to `origin`. Never forced.
- Private refs: `refs/hmux/from/<remoteId>` (fetched), `refs/hmux/sent/<remoteId>` (last sent), on the remote `refs/hmux/incoming`.
- Bring in and sending fast-forward or make a merge commit, never a squash, whatever `merge_style` says.
- Every merge into a base branch holds `repo_lock`. Checks and SSH run outside it.
- SSH never prompts: `GIT_TERMINAL_PROMPT=0` and `GIT_SSH_COMMAND="ssh -o BatchMode=yes -o IgnoreUnknown=UseKeychain -o UseKeychain=yes -o ConnectTimeout=10"`. No shell. Host and user pass `name_ok`'s rules (see `ssh_tunnel.rs`), the path must be absolute.
- Git runs only in trusted workspaces.
- UI: theme tokens only, `.hmx-pill`, `.hmx-pop`, `.hmx-gbtn`, `hmx-confirm-dialog`, `hmx-select`; no native controls. Read `docs/design/DESIGN.md` first.
- One build or test run at a time, `nice -n 15`. Full suites once, in Task 9. Don't start scripts that launch the app without asking the owner.
- Work in `.worktrees/<name>`.
- Both runtimes stay readable by an older hmux: new store fields have `#[serde(default)]`.

## Review Focus

- The owner commits to master while checks run: Bring in starts over from the new master and never drops the commit (Task 4).
- The Mac's checkout is on another branch, or mid-merge: master still moves correctly, or the card says why not (Task 4).
- The remote drops during a fetch or send: refs and master are as before, and the card says so (Task 2).
- hmux restarts during Bring in: no worktree left behind, master untouched, the pill is Ready again (Task 4).
- Undo with "by itself" on: the same work isn't brought straight back in (Task 8).

## Files

| File | Change |
|---|---|
| `crates/hmux-core/src/store.rs` | `WorkspaceLink` on `Workspace` |
| `crates/hmux-runtime/src/link/mod.rs` (new) | types, in-memory phase, orchestration |
| `crates/hmux-runtime/src/link/git.rs` (new) | fetch, send, counts, try-merge, undo; takes a `url: &str` so tests use folders |
| `crates/hmux-runtime/src/link/remote_side.rs` (new) | what the devbox runs |
| `crates/hmux-runtime/src/link/tests.rs` (new) | two-repo tests |
| `crates/hmux-runtime/src/api/link.rs` (new), `api/mod.rs` | the calls |
| `tickets/{db,merge,reconcile,effects,mod}.rs` | merge commit on a ticket, tickets that hold a merge, asking before start |
| `git_panel.rs` | sent commits count as pushed; `push_branch` |
| `src-tauri/src/api_coverage.rs` | the calls in `EACH_SERVER`, `link.service.ts` in its test |
| `ui/src/app/link/` (new) | `link.service.ts`, `link-pill.component.ts`, `link-settings.component.ts`, `link-changes.component.ts` |
| `board-settings.component.ts`, `workspace-menu.service.ts`, `app.component.html`, `git-view.component.ts` | where they show |

---

### Task 1: The link, and what a remote says about itself

**Files:** `store.rs`, `link/mod.rs`, `link/remote_side.rs`, `api/link.rs`, `api/mod.rs`, `dto.rs`, `api_coverage.rs`. Test: `store.rs`, `link/tests.rs`.

**Produces:**

```rust
// hmux-core store.rs; Workspace gets `#[serde(default)] pub link: Option<WorkspaceLink>`
#[serde(rename_all = "camelCase")]
pub struct WorkspaceLink {
    pub remote_id: String, pub remote_name: String, pub remote_workspace_id: String, pub remote_path: String,
    #[serde(default)] pub auto_bring_in: bool,
    #[serde(default)] pub push_after: bool,
    /// The last Bring in, while it can be undone.
    #[serde(default)] pub undo: Option<LinkUndo>,   // { before, after: String, tickets: u32 }
    /// A tip the owner undid: not brought in by itself again.
    #[serde(default)] pub skip_tip: Option<String>,
}
// link/mod.rs
pub struct RemoteEnd { pub remote_id: String, pub name: String, pub ssh_host: String, pub ssh_user: Option<String>, pub path: String, pub base: String }
impl RemoteEnd { pub fn url(&self) -> Result<String, String> }   // "user@host:/abs/path"
pub struct LinkInfo { pub path: String, pub base: Option<String>, pub is_repo: bool, pub trusted: bool }
pub fn base_of(host: &impl Host, workspace_id: &str) -> Result<(PathBuf, String), String>  // repo root, base branch
```

Calls: `link_info {workspaceId} -> LinkInfo` (remote), `link_remove {workspaceId}` and `link_options {workspaceId, autoBringIn, pushAfter}` (Mac). `WorkspaceDto` carries `link`.

- [ ] **Step 1:** Tests: `a_store_without_links_loads` (old JSON gives `link: None`); `a_link_survives_save_and_load`; `url_refuses_options_and_relative_paths` (host `-oProxyCommand=x`, user `a b` and path `code/x` are `Err`; host `devbox`, user `sam`, path `/home/sam/my app` gives `sam@devbox:/home/sam/my app`); `link_info_reads_base_from_config_then_head`; `link_info_of_a_plain_folder` (`is_repo: false`, no error).
- [ ] **Step 2:** Run `nice -n 15 cargo test -p hmux-core link && nice -n 15 cargo test -p hmux-runtime link`. Expected: FAIL to compile.
- [ ] **Step 3:** Implement the above. `link_options` and `link_remove` go through `AppState` as `set_favorite` does and emit `workspaces-changed`. `link_remove` also deletes the three private refs of that remote. Add every `link_*` name to `EACH_SERVER` as it is created, and `ui/src/app/link/link.service.ts` to the files its test reads (create it with the calls' names, filled in by Task 6).
- [ ] **Step 4:** Run the same, plus `nice -n 15 cargo test -p hmux api_coverage`. Expected: PASS.
- [ ] **Step 5:** Commit `feat(link): a workspace can hold a link to a remote`.

### Task 2: Moving commits

**Files:** `link/git.rs`, `link/mod.rs`, `link/remote_side.rs`, `api/link.rs`, `tickets/merge.rs` (`repo_lock` becomes `pub(crate)`), `git_panel.rs`.

**Consumes:** `RemoteEnd`, `base_of`; `tickets::git::{merge, contains, rev, merge_base}`.

**Produces:**

```rust
// link/git.rs
pub fn fetch(repo: &Path, url: &str, remote_id: &str, remote_base: &str) -> Result<String, String>  // new tip
pub fn send(repo: &Path, url: &str, remote_id: &str, base: &str) -> Result<String, String>          // sent sha
// link/remote_side.rs
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Received { UpToDate, Merged { tip: String }, Clash { paths: Vec<String> }, Dirty { paths: Vec<String> } }
pub fn receive(repo: &Path, base: &str, sha: &str) -> Result<Received, String>
```

Calls: `link_set {workspaceId, end, remoteWorkspaceId}`, `link_fetch {workspaceId, end}`, `link_send {workspaceId, end} -> {sha}` (Mac); `link_receive {workspaceId, sha} -> Received` (remote).

- [ ] **Step 1:** Tests in `link/tests.rs`, with a `mac` and a `box` clone of one origin in temp folders: `fetch_changes_no_branch_and_no_file`; `send_then_receive_fast_forwards`; `receive_merges_when_both_moved` (two parents; base set to squash in the board config makes no difference); `receive_clash_names_files_and_moves_nothing`; `receive_keeps_uncommitted_changes`; `receive_refuses_a_sha_that_was_not_sent`; `unreachable_url_leaves_refs_alone`; `unrelated_history_cannot_be_linked` (message `These two folders are different projects: their histories share no commit.`); `sent_commits_cannot_be_undone_or_amended` (both `undo_commit` and `amend` say `already sent to devbox`).
- [ ] **Step 2:** Run `nice -n 15 cargo test -p hmux-runtime link::`. Expected: FAIL.
- [ ] **Step 3:** Implement. Fetch: `git fetch --no-tags --no-write-fetch-head -- <url> +refs/heads/<base>:refs/hmux/from/<id>`. Send: `git push --no-verify -- <url> +refs/heads/<base>:refs/hmux/incoming`, then set `refs/hmux/sent/<id>`. Both use `git_panel::run`, given an `env` parameter, with a 120 s timeout. `receive` requires `refs/hmux/incoming` to equal `sha`, then calls `tickets::git::merge` with `FfOnly` when base is an ancestor, else `NoFf` and the message `Merge {base} from the Mac`, under `repo_lock`. `last_commit` gets `sent: bool` (HEAD is contained in any `refs/hmux/sent/*`), which makes it not undoable or amendable.
- [ ] **Step 4:** `link_set` runs, in order: both sides trusted and repos, `fetch`, shared history; then stores the link and emits `workspaces-changed`. Errors: `Trust this folder on {name} first.`, `{path} on {name} is not a git repo.`, and for SSH `The Mac can't reach {path} on {name} with git: {git's message}`.
- [ ] **Step 5:** Run Step 2's command and `nice -n 15 cargo test -p hmux-runtime git_panel`. Expected: PASS.
- [ ] **Step 6:** Commit `feat(link): fetch from and send to a linked remote`.

### Task 3: Which tickets are waiting

**Files:** `tickets/db.rs`, `tickets/mod.rs`, `tickets/merge.rs`, `tickets/reconcile.rs`, `link/{git,mod,remote_side}.rs`, `api/link.rs`.

**Produces:**

```rust
// Ticket gets `pub merge_sha: Option<String>`; migration: ALTER TABLE tickets ADD COLUMN merge_sha TEXT
pub struct LinkTicket { pub id: u32, pub label: String, pub title: String, pub merge_sha: String, pub additions: u32, pub deletions: u32 }
pub struct LinkState {
    pub phase: Phase,                 // idle | bringingIn | checking | pushing
    pub tip: Option<String>,          // the fetched tip
    pub tickets: Vec<LinkTicket>,     // on the fetched tip, not on base
    pub other_commits: u32,           // waiting commits made by no ticket (merge commits not counted)
    pub additions: u32, pub deletions: u32,
    pub rewritten: bool,              // the sent commit is no longer on base
    pub outcome: Option<Outcome>, pub undo: Option<LinkUndo>, pub ahead_of_origin: Option<u32>,
}
```

Calls: `link_tickets {workspaceId} -> LinkTicket[]` (remote; Done, top level, newest 200), `link_state {workspaceId, tickets} -> LinkState` (Mac).

- [ ] **Step 1:** Tests: `approve_records_the_merge_commit` (NoFf, Squash and FfOnly; `merge_sha` equals the new base tip); `a_merge_found_after_a_restart_records_the_base_tip`; `a_sub_task_records_none`; `state_lists_only_tickets_not_on_base`; `state_counts_commits_without_a_ticket`; `state_after_a_manual_merge_is_empty`; `rewritten_when_the_sent_commit_is_gone`.
- [ ] **Step 2:** Run `nice -n 15 cargo test -p hmux-runtime -- link:: merge_commit restart_records sub_task_records`. Expected: FAIL.
- [ ] **Step 3:** Implement. In `merge_run`, store the sha `git::merge` returned just before `Input::MergeOk` is applied; in `reconcile`'s already-landed path, store the base's tip. A ticket is waiting when its `merge_sha` is an ancestor of `refs/hmux/from/<id>` and not of base. A ticket's own commits are `merge_sha^1..merge_sha`.
- [ ] **Step 4:** Run Step 2's command. Expected: PASS.
- [ ] **Step 5:** Commit `feat(link): know which remote tickets are not on the Mac`.

### Task 4: Bring in, Undo and push

**Files:** `link/{git,mod}.rs`, `api/link.rs`, `git_panel.rs`.

**Produces:**

```rust
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Outcome {
    Done { tickets: u32, pushed: bool }, Clash { paths: Vec<String> }, Dirty { paths: Vec<String> },
    ChecksFailed { output_tail: String }, PushFailed { message: String }, Failed { message: String },
}
pub fn push_branch(dir: &Path, branch: &str) -> Result<PushResult, String>   // git_panel; works from any checkout
```

Calls: `link_bring_in {workspaceId, acceptRewritten} -> ()`, `link_undo {workspaceId}`, `link_push {workspaceId}`, `link_dismiss {workspaceId}` (clears `outcome` and `undo`). Event `link-changed {workspaceId}` on every phase or outcome change.

`link_bring_in` returns at once and works on a thread; a second call while one runs is refused with `Already bringing work in.` The order:

1. `base` contains the tip: nothing to do.
2. The tip contains `base`: fast-forward with `tickets::git::merge(.., FfOnly, ..)`. No checks.
3. Else, in a detached worktree at `base` under the folder ticket worktrees use, named `bring-in-<workspaceId>`: merge the tip with `--no-ff`, message `Merge {n} tickets from {name}` (`Merge {base} from {name}` when there are none). Run `setup_command`, then `check_command`, with `check_timeout_secs`. Then fast-forward `base` to the result.
4. `base` moved meanwhile: from 1 again, at most 3 times, then `Failed { "{base} kept moving; try again" }`.
5. The worktree is always removed. One left by a crash is removed before the next start and when the server starts.
6. Store `undo`, and push when `push_after` is on.

- [ ] **Step 1:** Tests: `fast_forward_runs_no_checks` (a check command that would fail); `both_moved_merges_after_checks`; `failing_checks_leave_base_alone`; `a_clash_names_files_and_leaves_base_alone`; `overlapping_uncommitted_changes_are_named`; `other_uncommitted_changes_are_kept`; `a_commit_during_checks_is_kept`; `works_while_another_branch_is_checked_out`; `a_second_bring_in_is_refused`; `a_leftover_worktree_is_cleaned_up`; `rewritten_history_needs_acceptance`; `push_off_never_touches_origin` (origin's refs are byte-identical after Bring in, clash, undo and send); `push_on_pushes_base`; `a_refused_push_keeps_base_and_says_why`; `undo_puts_base_back`; `undo_is_refused_after_another_commit`; `undo_is_refused_after_a_push`; `undo_keeps_uncommitted_changes`; `undo_sets_skip_tip`.
- [ ] **Step 2:** Run `nice -n 15 cargo test -p hmux-runtime link::`. Expected: FAIL.
- [ ] **Step 3:** Implement. Undo: only while `base == undo.after` and no `refs/remotes` branch contains it. Checked out: `git reset --keep <before>`, else `update-ref` with the old value. It also sets `refs/hmux/sent/<id>` back to `before` when that ref holds `after`. `push_branch` pushes `refs/heads/<branch>` to its upstream, or `-u origin <branch>`; `push` now calls it.
- [ ] **Step 4:** Run Step 2's command and `nice -n 15 cargo test -p hmux-runtime git_panel`. Expected: PASS.
- [ ] **Step 5:** Commit `feat(link): bring a remote's work into master, undo it, push it`.

### Task 5: Let Claude fix it, and asking the Mac before a ticket starts

**Files:** `tickets/{db,mod,effects,commands}.rs`, `link/{mod,remote_side}.rs`, `api/link.rs`.

**Produces:** `Ticket.merge_in: Option<String>` (same migration step style); calls `link_fix {workspaceId, acceptRewritten} -> {ticketId}` (Mac), `link_here {workspaceId}` and `link_base_ready {workspaceId, nonce}` (remote); event `link-wants-base {workspaceId, nonce}` (remote).

`link_fix` creates and readies a ticket. Title: `Bring in work from {name}`. Description: `Run git merge {sha}. Resolve the conflicts so both sides' changes keep working, commit the merge, and don't squash or rebase it.`, then the clashing files or the end of the failed checks. `merge_in` is the fetched sha.

- [ ] **Step 1:** Tests: `a_fix_ticket_lands_as_a_merge_commit` (board set to squash; afterwards `base` contains `merge_in`); `a_fix_ticket_that_did_not_merge_goes_back_on_submit` (message names the sha); `link_fix_twice_returns_the_open_ticket`; `start_asks_a_mac_that_is_here` (event sent; the worktree is cut only after `link_base_ready`, from the received base); `start_goes_on_after_10_seconds`; `start_does_not_ask_when_no_mac_was_here_for_90_seconds`; `a_sub_task_does_not_ask`.
- [ ] **Step 2:** Run `nice -n 15 cargo test -p hmux-runtime -- link:: fix_ticket start_`. Expected: FAIL.
- [ ] **Step 3:** Implement. `start_run` sets the run's `merge_style` to `NoFf` when `merge_in` is set, and asks before `create_from`. The 10 s and 90 s limits come from the host's clock, so tests don't sleep.
- [ ] **Step 4:** Run Step 2's command. Expected: PASS.
- [ ] **Step 5:** Commit `feat(link): fix tickets, and fresh code before a remote ticket starts`.

### Task 6: The page's link service

**Files:** Create `ui/src/app/link/link.service.ts` and its spec; modify `api.service.ts` (DTOs, `onLinkChanged`, `onLinkWantsBase`), `mock-api.ts`.

**Consumes:** every call above; `RemotesService.remotes()/status()`, `RoutingTransport.call(method, { connectionId, … })`.

**Produces:**

```ts
@Injectable({ providedIn: 'root' })
export class LinkService {
  state(workspaceId: string): Signal<LinkState | null>;          // null: not linked
  online(workspaceId: string): Signal<boolean>;
  lastSeen(workspaceId: string): Signal<{ at: number; running: number } | null>;
  candidates(remoteId: string): Promise<WorkspaceDto[]>;
  link(workspaceId: string, remoteId: string, remoteWorkspaceId: string): Promise<void>;
  unlink(id: string): Promise<void>; bringIn(id: string, acceptRewritten?: boolean): Promise<void>;
  undo(id: string): Promise<void>; push(id: string): Promise<void>; fix(id: string): Promise<number>;
  dismiss(id: string): Promise<void>; collect(id: string): Promise<void>;
}
```

- [ ] **Step 1:** Specs: collects when the remote connects and on its `board-changed` for the linked workspace (several within 1 s make one fetch); sends `link_here` on connect and every 60 s; on `link-wants-base` calls `link_send`, `link_receive`, then `link_base_ready`, and still calls `link_base_ready` when sending fails; after an outcome of `done`, sends to the remote; a remote without `link_info` rejects with `Update hmux on devbox to link it.`; with `autoBringIn` on, brings in once per tip, and not when `rewritten`, after a failed outcome for that tip, or when the tip is `skipTip`; a `Received` clash is shown as the state's outcome.
- [ ] **Step 2:** Run `cd ui && nice -n 15 npx ng test --watch=false --include='**/link/*.spec.ts'`. Expected: FAIL.
- [ ] **Step 3:** Implement. Give the mock API one linked workspace with the five tickets of the mock, so the pill can be seen without a remote.
- [ ] **Step 4:** Run Step 2's command and `nice -n 15 cargo test -p hmux api_coverage`. Expected: PASS.
- [ ] **Step 5:** Commit `feat(ui): link service`.

### Task 7: The pill, its card and See changes

**Files:** Create `link-pill.component.ts`, `link-changes.component.ts` and specs; modify `app.component.html` (left of `hmx-git-pill`, local workspaces only), `git-view.component.ts`, `git-view.service.ts` (`compare = signal<string | null>(null)`, a workspace id), `api/link.rs` (`link_changes {workspaceId} -> FileChangeDto[]`, merge base to fetched tip).

Copy, exact (`devbox`, `master` and numbers filled in; singular for 1):

| State | Pill | Card title, text, buttons (last is primary) |
|---|---|---|
| Ready | `5 from devbox` | `devbox finished 5 tickets` · `Reviewed and merged there. Not on this Mac yet.` · list · `and 2 other commits` · See changes, Bring in |
| Ready, commits only | `2 from devbox` | `devbox has 2 new commits` · as above |
| Rewritten | as Ready | `Commits you sent to devbox are gone from master` · `Bringing work in returns them.` · See changes, Bring in anyway |
| Working | `Bringing in…` | `Bringing in…` or `Running checks…` or `Pushing…` |
| Done | `Brought in` | `5 tickets are in your master` · `Nothing was pushed. Your master is 5 commits ahead of GitHub.` · Undo, Push… |
| Done, pushed | none | none |
| Clash | `2 files clash` | `2 files need sorting out` · `Your master has not changed.` · files · See changes, Let Claude fix it |
| Dirty | `Not brought in` | `Commit or stash these first` · files · Try again |
| Checks failed | `Checks failed` | `Checks failed on the combined code` · `Your master has not changed.` · output in mono · Let Claude fix it |
| Push failed | `Not pushed` | `The work is in your master, but not pushed` · git's message · Try again |
| Failed | `Not brought in` | git's message · Try again |
| Offline | `devbox offline` | `Can't reach devbox` · `It had 3 tickets running when last seen, 12 minutes ago. Its work stays there until it is back.` · Try again |

Offline shows only while work waits or tickets were running. Done stays until dismissed by a click outside, a push, or new work.

- [ ] **Step 1:** Specs: one per row above, asserting pill text, title and buttons; `Push…` asks in `hmx-confirm-dialog` (`Push master?`, `This sends all 7 commits on your master that GitHub doesn't have, your own included.`) before calling `push`; no pill when there is nothing to say, on a remote's workspace, or unlinked; Esc and an outside click close the card; See changes opens the Git view with `compare` set, and closing it clears `compare`.
- [ ] **Step 2:** Run `cd ui && nice -n 15 npx ng test --watch=false --include='**/link/*.spec.ts'`. Expected: FAIL.
- [ ] **Step 3:** Implement. The card is an `.hmx-pop` 360px wide, laid out as the mock; `git-pill.component.ts` is the pattern for opening and closing. `link-changes` takes the commit view's place in the Git view and draws files with `file-diffs.component.ts`.
- [ ] **Step 4:** Run Step 2's command. Expected: PASS. Look at every state in the browser with the mock API, at 1440 and 700px wide, dark and light, next to the mock.
- [ ] **Step 5:** Commit `feat(ui): bring in a remote's work from the title bar`.

### Task 8: Linking in Settings

**Files:** Create `link-settings.component.ts` and spec; modify `board-settings.component.ts` (as its first group, only with a local `workspaceId` that is a repo), `workspace-menu.service.ts` (`Link to a remote…`, opening that page), `settings-panel.component.ts` (open Board on a given workspace).

Group **Machines**. Not linked: `Also runs on`, with an `hmx-select` of connected remotes, one of that remote's workspaces, and **Link**; if its folder isn't a workspace yet, `Pick a folder…` uses `hmx-remote-folder-dialog` and adds it first. Linked:

- `Also runs on` · `~/code/tallycsv on devbox` · Unlink. Confirms with `Unlink devbox?`, `You get two workspaces again. Nothing is deleted.`, and `5 tickets have not been brought in.` when some wait.
- `Bring in finished work by itself` · `When your Mac is connected and nothing clashes. Off: you click Bring in.`
- `Push master after bringing work in` · `Sends everything on your master, your own unpushed commits too. Off: nothing reaches GitHub until you push.`

"New tickets run on" belongs to stage 3 and is not shown.

- [ ] **Step 1:** Specs: both switches off after linking; a failed link shows the server's message under the row and stores nothing; no group for global settings, a remote's workspace or a plain folder; no remotes shows `Add a remote in Settings › Remotes first.`; Unlink confirms with the waiting count; the menu item is there only for local repos; Undo with "by itself" on does not bring the same tip in again.
- [ ] **Step 2:** Run `cd ui && nice -n 15 npx ng test --watch=false --include='**/link/*.spec.ts' --include='**/workspace-menu.service.spec.ts'`. Expected: FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run Step 2's command. Expected: PASS. Look at it in the browser.
- [ ] **Step 5:** Commit `feat(ui): link a workspace to a remote`.

### Task 9: Docs, full suites, the real thing

- [ ] **Step 1:** `docs/design/DESIGN.md`: an entry for the pill and card, naming the mock. `docs/remote-daemon.md`: a "Link a workspace" section: how to link, that the Mac needs SSH and git access to the folder, that the devbox never pushes, how to unlink.
- [ ] **Step 2:** Run, one after the other: `nice -n 15 cargo fmt --check`, `nice -n 15 cargo clippy --workspace --all-targets`, `nice -n 15 cargo test --workspace` (daemon `e2e` separately, see its stub sidecars), `cd ui && nice -n 15 npm test -- --watch=false`. Expected: all pass, no warnings.
- [ ] **Step 3:** Commit `docs: linked workspaces`.
- [ ] **Step 4:** Ask the owner before building or starting the app. Then, against a real remote running this version: link; run two devbox tickets, the second starting after the first, with the Mac asleep; wake it, see 2 in the pill, See changes, Bring in, Undo, Bring in, Push. Then a clash, and Let Claude fix it. Report what was and wasn't checked.

## Notes for whoever builds this

- The spec puts the temporary worktree under `.worktrees/`. This plan uses the folder ticket worktrees already use, so `worktree_root` is respected.
- The link needs the Mac's hmux to be open: the page carries messages between the machines. With it closed, the devbox carries on and nothing is lost.
- Stage 1 leaves the two workspaces separate in the menu, sidebar and Overview.
- Split screen support in Overview is being built separately. Don't change Overview in this stage.
