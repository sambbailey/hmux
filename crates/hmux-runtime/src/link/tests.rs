//! Two clones of one project, a "Mac" and a "devbox", in temp folders.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use hmux_core::paths::Paths;
use hmux_core::store::Store;
use hmux_core::tmux::Tmux;
use serde_json::{json, Value};

use super::remote_side::Received;
use super::state::{LinkState, LinkTicket, Outcome, Phase};
use super::*;
use crate::api;
use crate::app_state::{AppState, CoreState};
use crate::notify::{Banner, Notifier};
use crate::tickets::db::Db;
use crate::tickets::engine::TicketEngine;
use crate::tickets::fake_host::FakeHost;

struct NoNotify;
impl Notifier for NoNotify {
    fn request_permission(&self) {}
    fn notify(&self, _b: Banner) {}
}

#[derive(Clone)]
pub(super) struct TestHost {
    state: Arc<AppState>,
    engine: TicketEngine,
    pub events: Arc<Mutex<Vec<(String, Value)>>>,
    poller: Arc<crate::usage_poller::Poller>,
    pub ws: String,
    _dir: Arc<IdleDir>,
}

impl Host for TestHost {
    fn emit(&self, event: &str, payload: Value) {
        self.events.lock().unwrap().push((event.into(), payload));
    }
    fn state(&self) -> &AppState {
        &self.state
    }
    fn ticket_engine(&self) -> Option<&TicketEngine> {
        Some(&self.engine)
    }
    fn poller(&self) -> &Arc<crate::usage_poller::Poller> {
        &self.poller
    }
    fn window_active(&self) -> Option<bool> {
        None
    }
}

/// A server whose one workspace is `project`, trusted or not.
pub(super) fn host_for(project: &Path, trusted: bool) -> TestHost {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::at(dir.path());
    paths.ensure().unwrap();
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let socket = format!(
        "hmux-test-link-{}-{}",
        std::process::id(),
        N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    );
    let tmux = Tmux::for_tests(&socket, paths.tmux_conf.clone()).unwrap();
    let mut store = Store::load(&paths.store).unwrap();
    let (id, _) = store.add_workspace("tallycsv", project).unwrap();
    if trusted {
        store.trust_workspace(&id).unwrap();
    }
    let core = Arc::new(CoreState::new(store, paths, Box::new(NoNotify)));
    let fake = Arc::new(FakeHost::new(
        Some(project.to_path_buf()),
        dir.path().join("worktrees"),
    ));
    let engine = TicketEngine::new(Db::open_in_memory().unwrap(), fake);
    TestHost {
        engine: engine.clone(),
        poller: Arc::new(crate::usage_poller::Poller::new(core.clone())),
        state: Arc::new(AppState::new(core, tmux)),
        events: Arc::default(),
        ws: id.0,
        _dir: Arc::new(IdleDir {
            engine,
            _dir: hmux_test_util::GoneDir(dir),
        }),
    }
}

/// The test's folder, removed once the board's workers are done: one still
/// starting a ticket would make its worktree folder, and the test's, again.
pub(super) struct IdleDir {
    engine: TicketEngine,
    _dir: hmux_test_util::GoneDir,
}

impl Drop for IdleDir {
    fn drop(&mut self) {
        self.engine.idle();
    }
}

pub(super) fn git(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "git {args:?} in {}: {}",
        dir.display(),
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

pub(super) fn commit(dir: &Path, file: &str, text: &str) -> String {
    std::fs::write(dir.join(file), text).unwrap();
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", &format!("{file}: {text}")]);
    git(dir, &["rev-parse", "HEAD"])
}

/// An `origin` and two clones of it, all on `master`.
pub(super) struct Twin {
    pub root: tempfile::TempDir,
    pub origin: PathBuf,
    pub mac: PathBuf,
    pub boxed: PathBuf,
}

pub(super) fn twin() -> Twin {
    let root = tempfile::tempdir().unwrap();
    let base = root.path().canonicalize().unwrap();
    let origin = base.join("origin.git");
    let seed = base.join("seed");
    std::fs::create_dir_all(&seed).unwrap();
    git(
        &base,
        &["init", "-q", "--bare", "-b", "master", "origin.git"],
    );
    git(&seed, &["init", "-q", "-b", "master"]);
    commit(&seed, "shared.txt", "one\n");
    git(&seed, &["push", "-q", origin.to_str().unwrap(), "master"]);
    for name in ["mac", "box"] {
        git(&base, &["clone", "-q", "origin.git", name]);
        let c = base.join(name);
        git(&c, &["config", "user.name", "t"]);
        git(&c, &["config", "user.email", "t@t"]);
    }
    Twin {
        mac: base.join("mac"),
        boxed: base.join("box"),
        origin,
        root,
    }
}

fn end(host: &str, user: Option<&str>, path: &str) -> RemoteEnd {
    RemoteEnd {
        remote_id: "devbox".into(),
        name: "devbox".into(),
        ssh_host: host.into(),
        ssh_user: user.map(Into::into),
        path: path.into(),
        base: "master".into(),
        is_repo: true,
        trusted: true,
    }
}

#[test]
fn url_refuses_options_and_relative_paths() {
    assert!(end("-oProxyCommand=x", None, "/a").url().is_err());
    assert!(end("devbox", Some("a b"), "/a").url().is_err());
    assert!(end("devbox", None, "code/x").url().is_err());
    assert_eq!(
        end("devbox", Some("sam"), "/home/sam/my app")
            .url()
            .unwrap(),
        "sam@devbox:/home/sam/my app"
    );
}

#[test]
fn link_info_reads_base_from_config_then_head() {
    let t = twin();
    let h = host_for(&t.boxed, true);
    let info = |h: &TestHost| remote_side::info(h, &h.ws).unwrap();
    assert_eq!(info(&h).base.as_deref(), Some("master"));
    h.engine
        .with_db(|db| config::save_override(db, Some(&h.ws), &json!({"base_branch": "release"})))
        .unwrap();
    assert_eq!(info(&h).base.as_deref(), Some("release"));
    assert!(info(&h).is_repo && info(&h).trusted);
}

#[test]
fn link_info_of_a_plain_folder() {
    let dir = tempfile::tempdir().unwrap();
    let h = host_for(dir.path(), true);
    let info = remote_side::info(&h, &h.ws).unwrap();
    assert!(!info.is_repo);
    assert_eq!(info.base, None);
}

/// The Mac's host, linked to the devbox clone by folder path.
pub(super) fn linked(t: &Twin) -> (TestHost, RemoteEnd) {
    let mac = host_for(&t.mac, true);
    let e = end("devbox", None, t.boxed.to_str().unwrap());
    set_at(&mac, &mac.ws, &e, "w-box", t.boxed.to_str().unwrap()).unwrap();
    (mac, e)
}

fn url(t: &Twin) -> &str {
    t.boxed.to_str().unwrap()
}

fn refs(dir: &Path) -> String {
    git(dir, &["for-each-ref", "--format=%(refname) %(objectname)"])
}

fn send(t: &Twin) -> String {
    git::send(&t.mac, url(t), "devbox", "master").unwrap()
}

/// A worktree as `git worktree add` leaves it for a moment: its `HEAD` holds
/// an all-zero id. The returned thread finishes it 300 ms later.
fn half_made_worktree(repo: &Path, at: &Path) -> std::thread::JoinHandle<()> {
    git(
        repo,
        &["worktree", "add", "-q", "--detach", at.to_str().unwrap()],
    );
    let head = repo
        .join(".git/worktrees")
        .join(at.file_name().unwrap())
        .join("HEAD");
    let whole = std::fs::read_to_string(&head).unwrap();
    std::fs::write(&head, format!("{}\n", "0".repeat(40))).unwrap();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(300));
        std::fs::write(head, whole).unwrap();
    })
}

#[test]
fn a_fetch_waits_out_a_half_made_worktree() {
    let t = twin();
    commit(&t.boxed, "more.txt", "more\n");
    let made = half_made_worktree(&t.mac, &t.root.path().join("half"));
    let got = git::fetch(&t.mac, url(&t), "devbox", "master");
    made.join().unwrap();
    assert_eq!(got, Ok(head(&t.boxed)));
}

#[test]
fn a_send_waits_out_a_half_made_worktree() {
    let t = twin();
    commit(&t.mac, "mine.txt", "mine\n");
    let made = half_made_worktree(&t.boxed, &t.root.path().join("half"));
    let got = git::send(&t.mac, url(&t), "devbox", "master");
    made.join().unwrap();
    assert_eq!(got, Ok(head(&t.mac)));
}

#[test]
fn fetch_changes_no_branch_and_no_file() {
    let t = twin();
    let theirs = commit(&t.boxed, "box.txt", "b\n");
    let head = self::git(&t.mac, &["rev-parse", "HEAD"]);
    let tip = git::fetch(&t.mac, url(&t), "devbox", "master").unwrap();
    assert_eq!(tip, theirs);
    assert_eq!(self::git(&t.mac, &["rev-parse", "master"]), head);
    assert!(!t.mac.join("box.txt").exists());
    assert!(!t.mac.join(".git/FETCH_HEAD").exists());
}

#[test]
fn send_then_receive_fast_forwards() {
    let t = twin();
    let mine = commit(&t.mac, "mac.txt", "m\n");
    assert_eq!(send(&t), mine);
    let got = remote_side::receive(&t.boxed, "master", &mine).unwrap();
    assert_eq!(got, Received::Merged { tip: mine.clone() });
    assert_eq!(
        self::git(&t.mac, &["rev-parse", "refs/hmux/sent/devbox"]),
        mine
    );
    assert_eq!(
        remote_side::receive(&t.boxed, "master", &mine).unwrap(),
        Received::UpToDate
    );
}

#[test]
fn receive_merges_when_both_moved() {
    let t = twin();
    let h = host_for(&t.boxed, true);
    h.engine
        .with_db(|db| config::save_override(db, Some(&h.ws), &json!({"merge_style": "squash"})))
        .unwrap();
    commit(&t.boxed, "box.txt", "b\n");
    let mine = commit(&t.mac, "mac.txt", "m\n");
    send(&t);
    let got = api::link_receive(
        &h,
        api::LinkReceiveArgs {
            workspace_id: h.ws.clone(),
            sha: mine,
        },
    )
    .unwrap();
    assert!(matches!(got, Received::Merged { .. }));
    let parents = self::git(&t.boxed, &["show", "-s", "--format=%P", "master"]);
    assert_eq!(parents.split_whitespace().count(), 2);
}

#[test]
fn receive_clash_names_files_and_moves_nothing() {
    let t = twin();
    let theirs = commit(&t.boxed, "shared.txt", "box\n");
    let mine = commit(&t.mac, "shared.txt", "mac\n");
    send(&t);
    let got = remote_side::receive(&t.boxed, "master", &mine).unwrap();
    assert_eq!(
        got,
        Received::Clash {
            paths: vec!["shared.txt".into()]
        }
    );
    assert_eq!(self::git(&t.boxed, &["rev-parse", "master"]), theirs);
    assert_eq!(self::git(&t.boxed, &["status", "--porcelain"]), "");
}

#[test]
fn receive_keeps_uncommitted_changes() {
    let t = twin();
    let mine = commit(&t.mac, "shared.txt", "mac\n");
    send(&t);
    std::fs::write(t.boxed.join("shared.txt"), "unsaved\n").unwrap();
    let got = remote_side::receive(&t.boxed, "master", &mine).unwrap();
    assert_eq!(
        got,
        Received::Dirty {
            paths: vec!["shared.txt".into()]
        }
    );
    let text = std::fs::read_to_string(t.boxed.join("shared.txt")).unwrap();
    assert_eq!(text, "unsaved\n");
}

#[test]
fn receive_refuses_a_sha_that_was_not_sent() {
    let t = twin();
    let first = commit(&t.mac, "a.txt", "a\n");
    commit(&t.mac, "b.txt", "b\n");
    send(&t);
    let err = remote_side::receive(&t.boxed, "master", &first).unwrap_err();
    assert!(err.contains("not sent"), "{err}");
}

#[test]
fn unreachable_url_leaves_refs_alone() {
    let t = twin();
    let before = refs(&t.mac);
    let nowhere = t.root.path().join("nowhere");
    let nowhere = nowhere.to_str().unwrap();
    assert!(git::fetch(&t.mac, nowhere, "devbox", "master").is_err());
    assert!(git::send(&t.mac, nowhere, "devbox", "master").is_err());
    assert_eq!(refs(&t.mac), before);
}

#[test]
fn a_branch_name_cannot_rewrite_the_refspec() {
    let t = twin();
    let err = git::fetch(&t.mac, url(&t), "devbox", "master:refs/heads/x").unwrap_err();
    assert!(err.contains("branch name"), "{err}");
}

#[test]
fn unrelated_history_cannot_be_linked() {
    let t = twin();
    let other = t.root.path().join("other");
    std::fs::create_dir_all(&other).unwrap();
    self::git(&other, &["init", "-q", "-b", "master"]);
    commit(&other, "x.txt", "x\n");
    let mac = host_for(&t.mac, true);
    let path = other.to_str().unwrap();
    let err = set_at(&mac, &mac.ws, &end("devbox", None, path), "w", path).unwrap_err();
    assert_eq!(
        err,
        "These two folders are different projects: their histories share no commit."
    );
    assert_eq!(link_of(&mac, &mac.ws), None);
    assert!(!refs(&t.mac).contains("refs/hmux"));
}

#[test]
fn linking_says_what_is_wrong_with_the_remote() {
    let t = twin();
    let mac = host_for(&t.mac, true);
    let mut e = end("devbox", None, url(&t));
    e.trusted = false;
    let err = set_at(&mac, &mac.ws, &e, "w", url(&t)).unwrap_err();
    assert_eq!(err, "Trust this folder on devbox first.");
    e.trusted = true;
    e.is_repo = false;
    let err = set_at(&mac, &mac.ws, &e, "w", url(&t)).unwrap_err();
    assert_eq!(err, format!("{} on devbox is not a git repo.", url(&t)));
}

#[test]
fn unlinking_drops_only_the_private_refs() {
    let t = twin();
    let (mac, _) = linked(&t);
    send(&t);
    remove(&mac, &mac.ws).unwrap();
    assert_eq!(link_of(&mac, &mac.ws), None);
    assert!(!refs(&t.mac).contains("refs/hmux"));
    assert!(t.mac.join("shared.txt").exists());
}

#[test]
fn unlinking_remembers_the_remote_until_its_moves_are_finished() {
    let t = twin();
    let (mac, _) = linked(&t);
    remove(&mac, &mac.ws).unwrap();
    let unlinked = || {
        lock(&mac.state().store)
            .workspace(&WorkspaceId(mac.ws.clone()))
            .unwrap()
            .unlinked
            .clone()
    };
    assert_eq!(link_of(&mac, &mac.ws), None);
    let left = unlinked();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].remote_id, "devbox");
    assert_eq!(left[0].remote_workspace_id, "w-box");
    forget(&mac, &mac.ws, "devbox", "w-box").unwrap();
    assert!(unlinked().is_empty());
    forget(&mac, &mac.ws, "devbox", "w-box").unwrap();
}

#[test]
fn sent_commits_cannot_be_undone_or_amended() {
    let t = twin();
    let (mac, _) = linked(&t);
    let mine = commit(&t.mac, "mac.txt", "m\n");
    send(&t);
    let last = crate::git_panel::last_commit(&t.mac).unwrap().unwrap();
    assert!(last.sent && !last.undoable && !last.pushed);
    let ws = mac.ws.clone();
    let undo = api::git_undo_commit(
        &mac,
        api::GitUndoCommitArgs {
            workspace_id: ws.clone(),
            hash: mine,
        },
    )
    .unwrap_err();
    assert!(undo.contains("already sent to devbox"), "{undo}");
    let amend = api::git_amend(
        &mac,
        api::GitAmendArgs {
            workspace_id: ws,
            paths: vec![],
            message: "new".into(),
        },
    )
    .unwrap_err();
    assert!(amend.contains("already sent to devbox"), "{amend}");
}

/// Merge a ticket's one-commit branch into the devbox's master, as Approve does.
pub(super) fn box_ticket(t: &Twin, id: u32, file: &str, text: &str) -> LinkTicket {
    let branch = format!("t-{id}");
    self::git(&t.boxed, &["checkout", "-q", "-b", &branch]);
    commit(&t.boxed, file, text);
    self::git(&t.boxed, &["checkout", "-q", "master"]);
    let msg = format!("T-{id}");
    self::git(&t.boxed, &["merge", "-q", "--no-ff", "-m", &msg, &branch]);
    LinkTicket {
        id,
        label: format!("T-{id}"),
        title: format!("Ticket {id}"),
        merge_sha: self::git(&t.boxed, &["rev-parse", "HEAD"]),
        additions: 1,
        deletions: 0,
    }
}

fn fetched(t: &Twin) {
    git::fetch(&t.mac, url(t), "devbox", "master").unwrap();
}

fn state_of(h: &TestHost, tickets: Vec<LinkTicket>) -> LinkState {
    state::of(h, &h.ws, tickets).unwrap().unwrap()
}

#[test]
fn state_lists_only_tickets_not_on_base() {
    let t = twin();
    let first = box_ticket(&t, 1, "one.txt", "1\n");
    let (mac, _) = linked(&t);
    self::git(
        &t.mac,
        &["merge", "-q", "--ff-only", "refs/hmux/from/devbox"],
    );
    let second = box_ticket(&t, 2, "two.txt", "2\n");
    let unmerged = LinkTicket {
        merge_sha: "0".repeat(40),
        ..second.clone()
    };
    fetched(&t);
    let s = state_of(&mac, vec![unmerged, second.clone(), first]);
    assert_eq!(s.tickets, vec![second]);
    assert_eq!((s.other_commits, s.additions, s.deletions), (0, 1, 0));
    assert!(!s.rewritten);
}

#[test]
fn state_counts_commits_without_a_ticket() {
    let t = twin();
    let (mac, _) = linked(&t);
    let one = box_ticket(&t, 1, "one.txt", "1\n");
    commit(&t.boxed, "by-hand.txt", "x\n");
    commit(&t.boxed, "by-hand-2.txt", "y\n");
    fetched(&t);
    let s = state_of(&mac, vec![one]);
    assert_eq!((s.tickets.len(), s.other_commits), (1, 2));
    assert_eq!(s.ahead_of_origin, Some(0));
    assert_eq!(s.base, "master");
    let files = state::changes(&mac, &mac.ws).unwrap();
    let paths: Vec<_> = files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, ["by-hand-2.txt", "by-hand.txt", "one.txt"]);
}

#[test]
fn state_after_a_manual_merge_is_empty() {
    let t = twin();
    let (mac, _) = linked(&t);
    let one = box_ticket(&t, 1, "one.txt", "1\n");
    fetched(&t);
    self::git(
        &t.mac,
        &["merge", "-q", "--ff-only", "refs/hmux/from/devbox"],
    );
    let s = state_of(&mac, vec![one]);
    assert!(s.tickets.is_empty());
    assert_eq!(s.other_commits, 0);
    assert!(s.tip.is_some());
}

#[test]
fn rewritten_when_the_sent_commit_is_gone() {
    let t = twin();
    let (mac, _) = linked(&t);
    commit(&t.mac, "mac.txt", "m\n");
    send(&t);
    assert!(!state_of(&mac, vec![]).rewritten);
    self::git(&t.mac, &["commit", "-q", "--amend", "-m", "reworded"]);
    assert!(state_of(&mac, vec![]).rewritten);
}

#[test]
fn the_remote_lists_its_merged_tickets() {
    let t = twin();
    let h = host_for(&t.boxed, true);
    let one = box_ticket(&t, 1, "one.txt", "1\n");
    h.engine.with_db(|db| {
        let new = crate::tickets::NewTicket {
            title: "Ticket 1".into(),
            description: String::new(),
            acceptance: String::new(),
            created_by: crate::tickets::CreatedBy::User,
            proposed: false,
            screenshots: vec![],
            starts_after: Vec::new(),
            kind: crate::tickets::TicketKind::Task,
            parent_id: None,
        };
        db.create_ticket(&h.ws, new, 1).unwrap();
        db.set_merge_sha(&h.ws, 1, &one.merge_sha).unwrap();
        db.exec("UPDATE tickets SET state = 'done'");
    });
    assert_eq!(remote_side::tickets(&h, &h.ws).unwrap(), vec![one]);
}

fn set_config(h: &TestHost, partial: Value) {
    h.engine
        .with_db(|db| config::save_override(db, Some(&h.ws), &partial))
        .unwrap();
}

fn wait_idle(h: &TestHost) -> Option<Outcome> {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        let r = lock(&h.state.links).get(&h.ws).cloned().unwrap_or_default();
        if r.phase == Phase::Idle {
            return r.outcome;
        }
        assert!(std::time::Instant::now() < end, "still working");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

fn bring(h: &TestHost) -> Option<Outcome> {
    bring::bring_in(h, &h.ws, false).unwrap();
    wait_idle(h)
}

fn head(dir: &Path) -> String {
    self::git(dir, &["rev-parse", "master"])
}

fn done(tickets: u32) -> Option<Outcome> {
    Some(Outcome::Done {
        tickets,
        pushed: false,
    })
}

/// Linked, with one ticket merged on the devbox and fetched.
fn ready(t: &Twin) -> TestHost {
    let (mac, _) = linked(t);
    let one = box_ticket(t, 1, "one.txt", "1\n");
    fetched(t);
    state_of(&mac, vec![one]);
    mac
}

fn no_check_dir(t: &Twin) {
    let list = self::git(&t.mac, &["worktree", "list"]);
    // Not the fix ticket's own worktree, `t-1-bring-in-…`.
    assert!(!list.contains("/bring-in-"), "{list}");
}

#[test]
fn fast_forward_runs_no_checks() {
    let t = twin();
    let mac = ready(&t);
    set_config(&mac, json!({"check_command": "false"}));
    assert_eq!(bring(&mac), done(1));
    assert_eq!(head(&t.mac), head(&t.boxed));
    assert!(t.mac.join("one.txt").exists());
    assert_eq!(state_of(&mac, vec![]).undo.unwrap().after, head(&t.mac));
}

#[test]
fn both_moved_merges_after_checks() {
    let t = twin();
    let mac = ready(&t);
    set_config(
        &mac,
        json!({"check_command": "test -e one.txt && test -e mine.txt"}),
    );
    let mine = commit(&t.mac, "mine.txt", "m\n");
    assert_eq!(bring(&mac), done(1));
    let show = self::git(&t.mac, &["show", "-s", "--format=%P %s", "master"]);
    assert!(show.starts_with(&mine), "{show}");
    assert!(show.ends_with("Merge 1 ticket from devbox"), "{show}");
    no_check_dir(&t);
}

#[test]
fn failing_checks_leave_base_alone() {
    let t = twin();
    let mac = ready(&t);
    set_config(&mac, json!({"check_command": "echo broken; false"}));
    let mine = commit(&t.mac, "mine.txt", "m\n");
    let Some(Outcome::ChecksFailed { output_tail }) = bring(&mac) else {
        panic!("checks should fail");
    };
    assert!(output_tail.contains("broken"), "{output_tail}");
    assert_eq!(head(&t.mac), mine);
    no_check_dir(&t);
}

#[test]
fn a_clash_names_files_and_leaves_base_alone() {
    let t = twin();
    let (mac, _) = linked(&t);
    commit(&t.boxed, "shared.txt", "box\n");
    fetched(&t);
    let mine = commit(&t.mac, "shared.txt", "mac\n");
    assert_eq!(
        bring(&mac),
        Some(Outcome::Clash {
            paths: vec!["shared.txt".into()]
        })
    );
    assert_eq!(head(&t.mac), mine);
    assert_eq!(self::git(&t.mac, &["status", "--porcelain"]), "");
    no_check_dir(&t);
}

#[test]
fn overlapping_uncommitted_changes_are_named() {
    let t = twin();
    let (mac, _) = linked(&t);
    commit(&t.boxed, "shared.txt", "box\n");
    fetched(&t);
    let before = head(&t.mac);
    std::fs::write(t.mac.join("shared.txt"), "unsaved\n").unwrap();
    assert_eq!(
        bring(&mac),
        Some(Outcome::Dirty {
            paths: vec!["shared.txt".into()]
        })
    );
    assert_eq!(head(&t.mac), before);
    let text = std::fs::read_to_string(t.mac.join("shared.txt")).unwrap();
    assert_eq!(text, "unsaved\n");
}

#[test]
fn other_uncommitted_changes_are_kept() {
    let t = twin();
    let mac = ready(&t);
    std::fs::write(t.mac.join("shared.txt"), "unsaved\n").unwrap();
    std::fs::write(t.mac.join("new.txt"), "new\n").unwrap();
    assert_eq!(bring(&mac), done(1));
    let text = std::fs::read_to_string(t.mac.join("shared.txt")).unwrap();
    assert_eq!(text, "unsaved\n");
    assert!(t.mac.join("new.txt").exists() && t.mac.join("one.txt").exists());
}

#[test]
fn a_commit_during_checks_is_kept() {
    let t = twin();
    let mac = ready(&t);
    let flag = t.root.path().join("committed");
    set_config(
        &mac,
        json!({"check_command": format!(
            "test -e '{flag}' || (git -C '{repo}' commit -q --allow-empty -m during && touch '{flag}')",
            flag = flag.display(),
            repo = t.mac.display(),
        )}),
    );
    commit(&t.mac, "mine.txt", "m\n");
    assert_eq!(bring(&mac), done(1));
    let log = self::git(&t.mac, &["log", "--format=%s", "master"]);
    assert!(log.contains("during"), "{log}");
    assert!(t.mac.join("one.txt").exists());
}

#[test]
fn works_while_another_branch_is_checked_out() {
    let t = twin();
    let mac = ready(&t);
    self::git(&t.mac, &["checkout", "-q", "-b", "side"]);
    let side = self::git(&t.mac, &["rev-parse", "HEAD"]);
    assert_eq!(bring(&mac), done(1));
    assert_eq!(head(&t.mac), head(&t.boxed));
    assert_eq!(self::git(&t.mac, &["rev-parse", "HEAD"]), side);
    bring::undo(&mac, &mac.ws).unwrap();
    assert_eq!(head(&t.mac), side);
}

#[test]
fn a_merge_under_way_is_left_alone() {
    let t = twin();
    let mac = ready(&t);
    self::git(&t.mac, &["checkout", "-q", "-b", "other"]);
    commit(&t.mac, "other.txt", "o\n");
    self::git(&t.mac, &["checkout", "-q", "master"]);
    self::git(&t.mac, &["merge", "-q", "--no-ff", "--no-commit", "other"]);
    let before = head(&t.mac);
    let Some(Outcome::Failed { message }) = bring(&mac) else {
        panic!("should say why");
    };
    assert!(message.contains("merge is under way"), "{message}");
    assert_eq!(head(&t.mac), before);
    assert!(t.mac.join(".git/MERGE_HEAD").exists());
}

#[test]
fn a_second_bring_in_is_refused() {
    let t = twin();
    let mac = ready(&t);
    set_config(&mac, json!({"check_command": "sleep 1"}));
    commit(&t.mac, "mine.txt", "m\n");
    bring::bring_in(&mac, &mac.ws, false).unwrap();
    let err = bring::bring_in(&mac, &mac.ws, false).unwrap_err();
    assert_eq!(err, "Already bringing work in.");
    assert_eq!(wait_idle(&mac), done(1));
}

#[test]
fn a_leftover_worktree_is_cleaned_up() {
    let t = twin();
    let mac = ready(&t);
    let root = mac.engine.worktree_root_for(&mac.ws, &Default::default());
    let left = root.join(format!("bring-in-{}", mac.ws));
    let add = |dir: &Path| {
        std::fs::create_dir_all(&root).unwrap();
        self::git(
            &t.mac,
            &["worktree", "add", "-q", "--detach", dir.to_str().unwrap()],
        );
    };
    add(&left);
    bring::clean_up(&mac);
    assert!(!left.exists());
    no_check_dir(&t);
    add(&left);
    commit(&t.mac, "mine.txt", "m\n");
    assert_eq!(bring(&mac), done(1));
    no_check_dir(&t);
}

#[test]
fn rewritten_history_needs_acceptance() {
    let t = twin();
    let mac = ready(&t);
    commit(&t.mac, "mac.txt", "m\n");
    send(&t);
    self::git(&t.mac, &["commit", "-q", "--amend", "-m", "reworded"]);
    let err = bring::bring_in(&mac, &mac.ws, false).unwrap_err();
    assert!(err.contains("gone from master"), "{err}");
    bring::bring_in(&mac, &mac.ws, true).unwrap();
    assert_eq!(wait_idle(&mac), done(1));
}

#[test]
fn push_off_never_touches_origin() {
    let t = twin();
    let mac = ready(&t);
    let before = refs(&t.origin);
    send(&t);
    commit(&t.mac, "mine.txt", "m\n");
    assert_eq!(bring(&mac), done(1));
    bring::undo(&mac, &mac.ws).unwrap();
    commit(&t.boxed, "shared.txt", "box\n");
    commit(&t.mac, "shared.txt", "mac\n");
    fetched(&t);
    assert!(matches!(bring(&mac), Some(Outcome::Clash { .. })));
    send(&t);
    assert_eq!(refs(&t.origin), before);
}

fn push_on(h: &TestHost) {
    let o = LinkOptions {
        push_after: Some(true),
        ..Default::default()
    };
    set_options(h, &h.ws, &o).unwrap();
}

#[test]
fn push_on_pushes_base() {
    let t = twin();
    let mac = ready(&t);
    push_on(&mac);
    assert_eq!(
        bring(&mac),
        Some(Outcome::Done {
            tickets: 1,
            pushed: true
        })
    );
    assert_eq!(head(&t.origin), head(&t.mac));
    assert_eq!(state_of(&mac, vec![]).undo, None);
}

/// Someone else pushes to origin, so the Mac's push is refused.
fn move_origin(t: &Twin) {
    let other = t.root.path().join("other-clone");
    self::git(
        t.root.path(),
        &["clone", "-q", t.origin.to_str().unwrap(), "other-clone"],
    );
    commit(&other, "theirs.txt", "t\n");
    self::git(&other, &["push", "-q", "origin", "master"]);
}

#[test]
fn a_refused_push_keeps_base_and_says_why() {
    let t = twin();
    let mac = ready(&t);
    move_origin(&t);
    let origin = head(&t.origin);
    push_on(&mac);
    let Some(Outcome::PushFailed { message }) = bring(&mac) else {
        panic!("push should be refused");
    };
    assert!(message.contains("rejected"), "{message}");
    assert_eq!(head(&t.origin), origin, "never forced");
    assert!(t.mac.join("one.txt").exists());
    bring::push(&mac, &mac.ws).unwrap();
    assert!(matches!(wait_idle(&mac), Some(Outcome::PushFailed { .. })));
    assert_eq!(head(&t.origin), origin);
}

#[test]
fn undo_puts_base_back() {
    let t = twin();
    let mac = ready(&t);
    let before = head(&t.mac);
    bring(&mac);
    bring::undo(&mac, &mac.ws).unwrap();
    assert_eq!(head(&t.mac), before);
    assert!(!t.mac.join("one.txt").exists());
    let s = state_of(&mac, vec![]);
    assert_eq!((s.undo, s.outcome), (None, None));
}

#[test]
fn undo_is_refused_after_another_commit() {
    let t = twin();
    let mac = ready(&t);
    bring(&mac);
    let mine = commit(&t.mac, "mine.txt", "m\n");
    let err = bring::undo(&mac, &mac.ws).unwrap_err();
    assert!(err.contains("moved on"), "{err}");
    assert_eq!(head(&t.mac), mine);
}

#[test]
fn undo_is_refused_after_a_push() {
    let t = twin();
    let mac = ready(&t);
    bring(&mac);
    self::git(&t.mac, &["push", "-q", "origin", "master"]);
    let after = head(&t.mac);
    let err = bring::undo(&mac, &mac.ws).unwrap_err();
    assert!(err.contains("already pushed"), "{err}");
    assert_eq!(head(&t.mac), after);
}

#[test]
fn undo_keeps_uncommitted_changes() {
    let t = twin();
    let mac = ready(&t);
    bring(&mac);
    std::fs::write(t.mac.join("shared.txt"), "unsaved\n").unwrap();
    bring::undo(&mac, &mac.ws).unwrap();
    let text = std::fs::read_to_string(t.mac.join("shared.txt")).unwrap();
    assert_eq!(text, "unsaved\n");
}

#[test]
fn undo_sets_skip_tip() {
    let t = twin();
    let mac = ready(&t);
    bring(&mac);
    bring::undo(&mac, &mac.ws).unwrap();
    assert!(state_of(&mac, vec![]).skipped);
}

fn merge_ins(h: &TestHost) -> Vec<crate::tickets::Ticket> {
    let all = h.engine.with_db(|db| db.tickets(&h.ws)).unwrap();
    all.into_iter().filter(|t| t.merge_in.is_some()).collect()
}

#[test]
fn failed_checks_get_one_fix_ticket_by_themselves() {
    let t = twin();
    let mac = ready(&t);
    set_config(&mac, json!({"check_command": "echo broken; false"}));
    commit(&t.mac, "mine.txt", "m\n");
    assert!(matches!(bring(&mac), Some(Outcome::ChecksFailed { .. })));
    let made = merge_ins(&mac);
    assert_eq!(made.len(), 1);
    assert_eq!(made[0].merge_in, Some(head(&t.boxed)));
    assert!(!made[0].proposed, "it must be free to start");
    assert!(made[0].description.contains("broken"));
    let fixing = state_of(&mac, vec![]).fixing.unwrap();
    assert_eq!((fixing.id, fixing.label), (made[0].id, made[0].label()));
    // The same work again, then newer work: still that one ticket.
    bring(&mac);
    commit(&t.boxed, "more.txt", "more\n");
    fetched(&t);
    bring(&mac);
    assert_eq!(merge_ins(&mac).len(), 1);
}

#[test]
fn a_clash_gets_a_fix_ticket_by_itself() {
    let t = twin();
    let mac = clashed(&t);
    let made = merge_ins(&mac);
    assert_eq!(made.len(), 1);
    assert!(made[0].description.contains("- shared.txt"));
}

#[test]
fn only_a_clash_or_failed_checks_get_a_ticket() {
    let t = twin();
    let mac = ready(&t);
    std::fs::write(t.mac.join("one.txt"), "unsaved\n").unwrap();
    assert!(!matches!(bring(&mac), Some(Outcome::Done { .. }) | None));
    std::fs::remove_file(t.mac.join("one.txt")).unwrap();
    assert_eq!(bring(&mac), done(1));
    assert!(merge_ins(&mac).is_empty());
    assert_eq!(state_of(&mac, vec![]).fixing, None);
}

#[test]
fn accepted_rewritten_history_still_gets_its_fix_ticket() {
    let t = twin();
    let mac = ready(&t);
    set_config(&mac, json!({"check_command": "false"}));
    commit(&t.mac, "mac.txt", "m\n");
    send(&t);
    self::git(&t.mac, &["commit", "-q", "--amend", "-m", "reworded"]);
    bring::bring_in(&mac, &mac.ws, false).unwrap_err();
    assert!(merge_ins(&mac).is_empty());
    bring::bring_in(&mac, &mac.ws, true).unwrap();
    assert!(matches!(
        wait_idle(&mac),
        Some(Outcome::ChecksFailed { .. })
    ));
    assert_eq!(merge_ins(&mac).len(), 1);
}

#[test]
fn link_fix_twice_returns_the_open_ticket() {
    let t = twin();
    let (mac, _) = linked(&t);
    commit(&t.boxed, "shared.txt", "box\n");
    fetched(&t);
    commit(&t.mac, "shared.txt", "mac\n");
    assert!(matches!(bring(&mac), Some(Outcome::Clash { .. })));
    let first = fix::fix(&mac, &mac.ws, false).unwrap();
    assert_eq!(fix::fix(&mac, &mac.ws, false).unwrap(), first);
    let ticket = mac
        .engine
        .with_db(|db| db.ticket(&mac.ws, first))
        .unwrap()
        .unwrap();
    assert_eq!(ticket.title, "Bring in work from devbox");
    assert_eq!(ticket.merge_in, Some(head(&t.boxed)));
    let text = ticket.description;
    assert!(
        text.contains(&format!("git merge {}", head(&t.boxed))),
        "{text}"
    );
    assert!(text.contains("- shared.txt"), "{text}");
}

/// A clock the test moves.
fn clock(
    at: u64,
) -> (
    Arc<std::sync::atomic::AtomicU64>,
    impl Fn() -> u64 + Send + 'static,
) {
    let c = Arc::new(std::sync::atomic::AtomicU64::new(at));
    let read = c.clone();
    (c, move || read.load(std::sync::atomic::Ordering::SeqCst))
}

fn wants_base(h: &TestHost) -> Option<u64> {
    let events = h.events.lock().unwrap();
    let e = events.iter().find(|(e, _)| e == "link-wants-base")?;
    e.1["nonce"].as_u64()
}

/// Start asking on a thread and wait for the event.
fn asking(h: &TestHost, now: impl Fn() -> u64 + Send + 'static) -> std::thread::JoinHandle<()> {
    let asker = h.clone();
    let thread = std::thread::spawn(move || remote_side::ask_mac(&asker, &asker.ws, &now));
    while wants_base(h).is_none() {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    thread
}

#[test]
fn start_asks_a_mac_that_is_here() {
    let t = twin();
    let h = host_for(&t.boxed, true);
    remote_side::here(&h, &h.ws, 1_000);
    let (_, now) = clock(2_000);
    let thread = asking(&h, now);
    assert!(!thread.is_finished(), "waits for the answer");
    remote_side::base_ready(&h, wants_base(&h).unwrap());
    thread.join().unwrap();
}

#[test]
fn start_goes_on_after_10_seconds() {
    let t = twin();
    let h = host_for(&t.boxed, true);
    remote_side::here(&h, &h.ws, 1_000);
    let (at, now) = clock(2_000);
    let thread = asking(&h, now);
    at.store(12_000, std::sync::atomic::Ordering::SeqCst);
    thread.join().unwrap();
}

#[test]
fn start_does_not_ask_when_no_mac_was_here_for_90_seconds() {
    let t = twin();
    let h = host_for(&t.boxed, true);
    remote_side::ask_mac(&h, &h.ws, &|| 5_000);
    remote_side::here(&h, &h.ws, 1_000);
    remote_side::ask_mac(&h, &h.ws, &|| 91_001);
    assert_eq!(wants_base(&h), None);
}

/// Both sides change `shared.txt`, and Bring in stops on the clash.
fn clashed(t: &Twin) -> TestHost {
    let (mac, _) = linked(t);
    commit(&t.boxed, "shared.txt", "box\n");
    fetched(t);
    commit(&t.mac, "shared.txt", "mac\n");
    assert!(matches!(bring(&mac), Some(Outcome::Clash { .. })));
    mac
}

#[test]
fn a_clash_goes_once_the_work_has_landed() {
    let t = twin();
    let mac = clashed(&t);
    assert!(state_of(&mac, vec![]).outcome.is_some());
    let tip = head(&t.boxed);
    git(&t.mac, &["merge", "-q", "-X", "ours", &tip]);
    assert_eq!(state_of(&mac, vec![]).outcome, None);
}

#[test]
fn a_clash_goes_when_the_remote_has_newer_work() {
    let t = twin();
    let mac = clashed(&t);
    commit(&t.boxed, "more.txt", "more\n");
    fetched(&t);
    assert_eq!(state_of(&mac, vec![]).outcome, None);
}

#[test]
fn unlinking_forgets_the_last_outcome() {
    let t = twin();
    let mac = clashed(&t);
    remove(&mac, &mac.ws).unwrap();
    assert!(!lock(&mac.state().links).contains_key(&mac.ws));
}

#[test]
fn undone_work_the_remote_took_back_is_skipped() {
    let t = twin();
    let mac = ready(&t);
    commit(&t.mac, "mine.txt", "mine\n");
    bring(&mac);
    git(
        &t.boxed,
        &["pull", "-q", "--ff-only", t.mac.to_str().unwrap(), "master"],
    );
    bring::undo(&mac, &mac.ws).unwrap();
    fetched(&t);
    assert!(state_of(&mac, vec![]).skipped);
    commit(&t.boxed, "next.txt", "next\n");
    fetched(&t);
    assert!(!state_of(&mac, vec![]).skipped);
}

#[test]
fn sending_is_refused_while_a_sent_commit_is_gone() {
    let t = twin();
    commit(&t.mac, "a.txt", "one\n");
    let sent = send(&t);
    git(&t.mac, &["commit", "-q", "--amend", "-m", "rewritten"]);
    let again = git::send(&t.mac, url(&t), "devbox", "master");
    assert!(again.unwrap_err().contains("are gone from master"));
    let kept = git(&t.mac, &["rev-parse", &git::sent_ref("devbox")]);
    assert_eq!(kept, sent);
}

#[test]
fn sending_takes_no_tags_along() {
    let t = twin();
    git(&t.mac, &["config", "push.followTags", "true"]);
    commit(&t.mac, "a.txt", "one\n");
    git(&t.mac, &["tag", "-a", "v9", "-m", "v9"]);
    send(&t);
    assert_eq!(git(&t.boxed, &["tag"]), "");
}

#[test]
fn undo_is_not_offered_after_another_commit() {
    let t = twin();
    let mac = ready(&t);
    bring(&mac);
    assert!(state_of(&mac, vec![]).undo.is_some());
    commit(&t.mac, "later.txt", "later\n");
    assert_eq!(state_of(&mac, vec![]).undo, None);
}

#[test]
fn a_push_made_elsewhere_ends_undo_and_shows_as_pushed() {
    let t = twin();
    let mac = ready(&t);
    bring(&mac);
    git(&t.mac, &["push", "-q", "origin", "master"]);
    let s = state_of(&mac, vec![]);
    assert_eq!(s.undo, None);
    assert!(matches!(
        s.outcome,
        Some(Outcome::Done { pushed: true, .. })
    ));
}

#[test]
fn a_link_from_before_shared_settings_loads_with_them_off() {
    let old = json!({ "remoteId": "d", "remoteName": "devbox", "remoteWorkspaceId": "r", "remotePath": "/p" });
    let l: WorkspaceLink = serde_json::from_value(old).unwrap();
    assert!(!l.new_on_remote && !l.share_settings && !l.numbered);
}

#[test]
fn a_new_link_shares_settings_and_options_change_one_at_a_time() {
    let t = twin();
    let (mac, _) = linked(&t);
    let of = |h: &TestHost| link_of(h, &h.ws).unwrap();
    let l = of(&mac);
    assert!(l.share_settings && !l.new_on_remote && !l.numbered);
    push_on(&mac);
    let o = LinkOptions {
        new_on_remote: Some(true),
        ..Default::default()
    };
    set_options(&mac, &mac.ws, &o).unwrap();
    let after = of(&mac);
    assert_eq!(
        after,
        WorkspaceLink {
            new_on_remote: true,
            push_after: true,
            ..l
        }
    );
}

#[test]
fn unlinking_releases_a_ticket_on_its_way() {
    let t = twin();
    let (mac, _) = linked(&t);
    let engine = mac.ticket_engine().unwrap();
    let id = engine
        .create(
            &mac.ws,
            crate::tickets::NewTicket {
                title: "one".into(),
                description: String::new(),
                acceptance: String::new(),
                created_by: crate::tickets::CreatedBy::User,
                proposed: true,
                screenshots: vec![],
                starts_after: Vec::new(),
                kind: crate::tickets::TicketKind::Task,
                parent_id: None,
            },
        )
        .unwrap()
        .id;
    crate::tickets::moves::move_out(engine, &mac.ws, id, "devbox").unwrap();
    remove(&mac, &mac.ws).unwrap();
    let rows = crate::tickets::moves::moves(engine, &mac.ws).unwrap();
    assert_eq!(rows[0].status, "kept");
}

/// A check that waits for `gate` to exist, on `h`'s board, submitted for a
/// fresh ticket that is idle.
fn submit_gated_check(h: &TestHost, gate: &Path) -> u32 {
    let cmd = format!("while [ ! -e '{}' ]; do sleep 0.05; done", gate.display());
    set_config(
        h,
        json!({"check_command": cmd, "check_timeout_secs": 30, "reviewer_enabled": false}),
    );
    let new = crate::tickets::NewTicket {
        title: "check".into(),
        description: String::new(),
        acceptance: String::new(),
        created_by: crate::tickets::CreatedBy::User,
        proposed: false,
        screenshots: Vec::new(),
        starts_after: Vec::new(),
        kind: crate::tickets::TicketKind::Task,
        parent_id: None,
    };
    let id = h.engine.create(&h.ws, new).unwrap().id;
    h.engine.idle();
    id
}

fn submit_checks(h: &TestHost, id: u32) {
    h.engine
        .input(
            &h.ws,
            id,
            crate::tickets::machine::Input::Submit {
                summary: "done".into(),
                has_commits: true,
                dirty: false,
            },
        )
        .unwrap();
}

#[test]
fn board_checks_keep_only_their_own_machine_awake() {
    use crate::keep_awake::{wanted, Gate};
    let t = twin();
    let (mac, _) = linked(&t);
    let devbox = host_for(&t.boxed, true);
    let mac_gate = t.root.path().join("mac-gate");
    let box_gate = t.root.path().join("box-gate");
    let now: u64 = 1_800_000_000_000;

    let id = submit_gated_check(&mac, &mac_gate);
    assert!(!wanted(&mac, &mut Gate::default(), now), "started and idle");

    submit_checks(&mac, id);
    let mut gate = Gate::default();
    assert!(wanted(&mac, &mut gate, now), "a check is submitted");

    lock(&mac.state.settings).keep_awake = false;
    assert!(!wanted(&mac, &mut gate, now), "setting off");
    lock(&mac.state.settings).keep_awake = true;
    assert!(wanted(&mac, &mut gate, now), "setting back on");

    std::fs::write(&mac_gate, "").unwrap();
    mac.engine.idle();
    assert!(wanted(&mac, &mut gate, now + 59_999), "the release minute");
    assert!(!wanted(&mac, &mut gate, now + 60_000), "let go");

    let other = submit_gated_check(&devbox, &box_gate);
    submit_checks(&devbox, other);
    assert!(
        wanted(&devbox, &mut Gate::default(), now),
        "the devbox's own"
    );
    assert!(
        !wanted(&mac, &mut Gate::default(), now),
        "a remote's board does not count"
    );
    std::fs::write(&box_gate, "").unwrap();
    devbox.engine.idle();
}
