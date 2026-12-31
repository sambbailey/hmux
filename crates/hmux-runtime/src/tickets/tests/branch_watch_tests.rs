use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use serde_json::json;

use crate::acp_runtime::TicketTools;

use crate::tickets::board_tools::Order;
use crate::tickets::db::Db;
use crate::tickets::engine::TicketEngine;
use crate::tickets::fake_host::{FakeHost, HostCall};
use crate::tickets::{
    config, BranchState, BranchWait, CreatedBy, NewTicket, PlanStep, StepStatus, Ticket,
    TicketKind, TicketState, Wait,
};

const P: &str = "p";

fn git(dir: &Path, args: &[&str]) {
    let st = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .status()
        .unwrap();
    assert!(st.success(), "git {args:?}");
}

struct Env {
    repo: tempfile::TempDir,
    data: tempfile::TempDir,
    host: Arc<FakeHost>,
    eng: TicketEngine,
}

impl Env {
    fn repo(&self) -> &Path {
        self.repo.path()
    }

    fn db_path(&self) -> PathBuf {
        self.data.path().join("tickets.db")
    }

    /// As after quitting and opening hmux again.
    fn reopen(&mut self) {
        self.eng.idle();
        self.eng = TicketEngine::new(Db::open(&self.db_path()).unwrap(), self.host.clone());
    }
}

/// A git project on `main`, with tickets kept on disk.
fn env() -> Option<Env> {
    if Command::new("git").arg("--version").output().is_err() {
        println!("git not available; skipping");
        return None;
    }
    let repo = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    git(repo.path(), &["init", "-q", "-b", "main"]);
    for (k, v) in [
        ("user.name", "t"),
        ("user.email", "t@t"),
        ("commit.gpgsign", "false"),
        ("core.hooksPath", "/dev/null"),
    ] {
        git(repo.path(), &["config", k, v]);
    }
    commit(repo.path(), "a.txt");
    let dir = repo.path().canonicalize().unwrap();
    let host = Arc::new(FakeHost::new(Some(dir), data.path().join("wt")));
    let mut db = Db::open(&data.path().join("tickets.db")).unwrap();
    config::save_override(&mut db, Some(P), &json!({"max_concurrent": 3})).unwrap();
    let eng = TicketEngine::new(db, host.clone());
    Some(Env {
        repo,
        data,
        host,
        eng,
    })
}

/// Commit a new file `name` on whatever is checked out.
fn commit(repo: &Path, name: &str) {
    std::fs::write(repo.join(name), name).unwrap();
    git(repo, &["add", "."]);
    git(repo, &["commit", "-q", "-m", name]);
}

/// A commit of `name` on `branch`, created if need be; back on main after.
fn commit_on(repo: &Path, branch: &str, name: &str) {
    let exists = crate::tickets::git::rev(repo, &format!("refs/heads/{branch}")).is_ok();
    let mut args = vec!["checkout", "-q"];
    if !exists {
        args.push("-b");
    }
    args.push(branch);
    git(repo, &args);
    commit(repo, name);
    git(repo, &["checkout", "-q", "main"]);
}

fn merge(repo: &Path, branch: &str) {
    git(repo, &["merge", "-q", "--no-ff", "--no-edit", branch]);
}

fn delete(repo: &Path, branch: &str) {
    git(repo, &["branch", "-q", "-D", branch]);
}

/// A new ticket that starts after `after`, as the board tools make it.
fn add(e: &Env, after: serde_json::Value) -> u32 {
    let order = Order::from_args(&json!({"after": after})).unwrap();
    let order = e.eng.look_up(P, order, None).unwrap();
    let starts_after = e.eng.with_db(|db| order.resolve(db, P, None)).unwrap();
    let t = e
        .eng
        .create(
            P,
            NewTicket {
                title: "waits".into(),
                description: String::new(),
                acceptance: String::new(),
                created_by: CreatedBy::User,
                proposed: false,
                screenshots: Vec::new(),
                starts_after,
                kind: TicketKind::Task,
                parent_id: None,
            },
        )
        .unwrap();
    e.eng.idle();
    t.id
}

fn look(e: &Env) {
    e.eng.check_branches(P);
    e.eng.idle();
}

fn ticket(e: &Env, id: u32) -> Ticket {
    e.eng.with_db(|db| db.ticket(P, id)).unwrap().unwrap()
}

fn state(e: &Env, id: u32) -> TicketState {
    ticket(e, id).state
}

fn branch(e: &Env, id: u32) -> BranchWait {
    ticket(e, id)
        .starts_after
        .into_iter()
        .find_map(|w| match w {
            Wait::Branch(b) => Some(b),
            Wait::Ticket(_) => None,
        })
        .expect("a branch wait")
}

fn events(e: &Env, id: u32, kind: &str) -> usize {
    e.eng
        .with_db(|db| db.events(P, id))
        .unwrap()
        .iter()
        .filter(|ev| ev.kind == kind)
        .count()
}

#[test]
fn starts_only_when_the_ticket_is_done_and_the_branch_merged() {
    let Some(e) = env() else { return };
    commit_on(e.repo(), "side", "side.txt");
    // Held back in the Backlog until the test says it is Done.
    let first = e
        .eng
        .create(
            P,
            NewTicket {
                title: "first".into(),
                description: String::new(),
                acceptance: String::new(),
                created_by: CreatedBy::Chat,
                proposed: true,
                screenshots: Vec::new(),
                starts_after: Vec::new(),
                kind: TicketKind::Task,
                parent_id: None,
            },
        )
        .unwrap()
        .id;
    let id = add(&e, json!([first, "side"]));
    merge(e.repo(), "side");
    look(&e);
    assert_eq!(branch(&e, id).state, BranchState::Merged);
    assert_eq!(state(&e, id), TicketState::Backlog, "the ticket is open");
    assert_eq!(events(&e, id, "wait_merged"), 1);
    e.eng
        .with_db(|db| {
            db.transition(P, first, |t| {
                t.state = TicketState::Done;
                Ok(vec![])
            })
        })
        .unwrap();
    e.eng.after(P);
    e.eng.idle();
    assert_eq!(state(&e, id), TicketState::InProgress);

    // The other way round: the ticket first, then the branch.
    commit_on(e.repo(), "other", "other.txt");
    let id = add(&e, json!([first, "other"]));
    look(&e);
    assert_eq!(state(&e, id), TicketState::Backlog, "the branch is open");
    merge(e.repo(), "other");
    look(&e);
    assert_eq!(state(&e, id), TicketState::InProgress);
}

#[test]
fn a_branch_merged_and_deleted_before_the_look_starts_it() {
    let Some(e) = env() else { return };
    commit_on(e.repo(), "side", "side.txt");
    let id = add(&e, json!("side"));
    look(&e);
    merge(e.repo(), "side");
    delete(e.repo(), "side");
    look(&e);
    assert_eq!(branch(&e, id).state, BranchState::Merged);
    assert_eq!(state(&e, id), TicketState::InProgress);
}

#[test]
fn a_merge_made_while_hmux_was_closed_is_seen() {
    let Some(mut e) = env() else { return };
    commit_on(e.repo(), "side", "one.txt");
    let id = add(&e, json!("side"));
    look(&e);
    commit_on(e.repo(), "side", "two.txt");
    merge(e.repo(), "side");
    delete(e.repo(), "side");
    e.reopen();
    look(&e);
    assert_eq!(branch(&e, id).state, BranchState::Merged);
    assert_eq!(state(&e, id), TicketState::InProgress);
}

#[test]
fn commits_merge_and_delete_all_unseen_are_found_by_the_merge() {
    let Some(e) = env() else { return };
    git(e.repo(), &["branch", "side"]);
    let id = add(&e, json!("side"));
    look(&e);
    commit_on(e.repo(), "side", "side.txt");
    merge(e.repo(), "side");
    delete(e.repo(), "side");
    look(&e);
    assert_eq!(branch(&e, id).state, BranchState::Merged);
    assert_eq!(state(&e, id), TicketState::InProgress);
}

#[test]
fn an_older_merge_of_the_branch_does_not_count_once_it_is_deleted() {
    let Some(e) = env() else { return };
    commit_on(e.repo(), "side", "one.txt");
    merge(e.repo(), "side");
    commit_on(e.repo(), "side", "two.txt");
    let id = add(&e, json!("side"));
    let b = branch(&e, id);
    assert_eq!((b.own, b.state), (true, BranchState::Open));
    delete(e.repo(), "side");
    look(&e);
    assert_eq!(branch(&e, id).state, BranchState::Gone);
    assert_eq!(state(&e, id), TicketState::Backlog);
    assert_eq!(events(&e, id, "wait_gone"), 1);
}

#[test]
fn a_branch_recreated_empty_after_its_delete_does_not_count() {
    for look_between in [true, false] {
        let Some(e) = env() else { return };
        commit_on(e.repo(), "side", "side.txt");
        let id = add(&e, json!("side"));
        delete(e.repo(), "side");
        if look_between {
            look(&e);
            assert_eq!(branch(&e, id).state, BranchState::Gone);
        }
        git(e.repo(), &["branch", "side", "main"]);
        look(&e);
        let b = branch(&e, id);
        assert_eq!(
            (b.own, b.state),
            (false, BranchState::Open),
            "{look_between}"
        );
        assert_eq!(state(&e, id), TicketState::Backlog);
        commit_on(e.repo(), "side", "again.txt");
        look(&e);
        merge(e.repo(), "side");
        look(&e);
        assert_eq!(state(&e, id), TicketState::InProgress, "{look_between}");
    }
}

#[test]
fn a_branch_amended_after_the_look_then_merged_and_deleted_counts() {
    let Some(e) = env() else { return };
    commit_on(e.repo(), "side", "side.txt");
    let id = add(&e, json!("side"));
    look(&e);
    git(e.repo(), &["checkout", "-q", "side"]);
    std::fs::write(e.repo().join("side.txt"), "other content").unwrap();
    git(
        e.repo(),
        &["commit", "-q", "-a", "--amend", "-m", "amended"],
    );
    git(e.repo(), &["checkout", "-q", "main"]);
    merge(e.repo(), "side");
    delete(e.repo(), "side");
    look(&e);
    assert_eq!(branch(&e, id).state, BranchState::Merged);
    assert_eq!(state(&e, id), TicketState::InProgress);
}

#[test]
fn a_squash_merged_and_deleted_branch_counts() {
    let Some(e) = env() else { return };
    commit_on(e.repo(), "side", "side.txt");
    let id = add(&e, json!("side"));
    git(e.repo(), &["merge", "-q", "--squash", "side"]);
    git(e.repo(), &["commit", "-q", "-m", "squashed"]);
    delete(e.repo(), "side");
    look(&e);
    assert_eq!(branch(&e, id).state, BranchState::Merged);
    assert_eq!(state(&e, id), TicketState::InProgress);
}

#[test]
fn a_branch_deleted_unmerged_needs_the_owner_and_does_not_start() {
    let Some(e) = env() else { return };
    commit_on(e.repo(), "side", "side.txt");
    let id = add(&e, json!("side"));
    let tip = branch(&e, id).tip.unwrap();
    delete(e.repo(), "side");
    let told = e.host.calls().len();
    look(&e);
    commit(e.repo(), "main-moves.txt");
    look(&e);
    assert_eq!(state(&e, id), TicketState::Backlog);
    let b = branch(&e, id);
    assert_eq!(b.state, BranchState::Gone);
    assert_eq!(
        b.problem("main").as_deref(),
        Some("side was deleted without being merged into main.")
    );
    assert_eq!(events(&e, id, "wait_gone"), 1);
    assert!(
        !e.host.calls()[told..].iter().any(|c| matches!(
            c,
            HostCall::Alert { .. }
                | HostCall::AlertOwner { .. }
                | HostCall::Notify { .. }
                | HostCall::NotifyPlanning { .. }
        )),
        "no alert"
    );
    // It comes back and is merged.
    git(e.repo(), &["branch", "side", &tip]);
    look(&e);
    assert_eq!(branch(&e, id).state, BranchState::Open);
    merge(e.repo(), "side");
    look(&e);
    assert_eq!(state(&e, id), TicketState::InProgress);
}

#[test]
fn a_branch_with_no_commits_of_its_own_does_not_count() {
    let Some(e) = env() else { return };
    git(e.repo(), &["branch", "side"]);
    let id = add(&e, json!("side"));
    look(&e);
    commit(e.repo(), "main-moves.txt");
    look(&e);
    let b = branch(&e, id);
    assert_eq!((b.own, b.state), (false, BranchState::Open));
    assert_eq!(state(&e, id), TicketState::Backlog);
}

#[test]
fn no_agent_runs_while_it_waits() {
    let Some(e) = env() else { return };
    commit_on(e.repo(), "side", "side.txt");
    add(&e, json!("side"));
    look(&e);
    look(&e);
    assert!(!e
        .host
        .calls()
        .iter()
        .any(|c| matches!(c, HostCall::CreateTab { .. })));
}

#[test]
fn branch_tick_looks_at_most_every_ten_seconds() {
    let Some(e) = env() else { return };
    commit_on(e.repo(), "side", "side.txt");
    let id = add(&e, json!("side"));
    e.host.set_now(100_000);
    e.eng.branch_tick();
    merge(e.repo(), "side");
    e.host.set_now(109_000);
    e.eng.branch_tick();
    e.eng.idle();
    assert_eq!(branch(&e, id).state, BranchState::Open, "too soon");
    e.host.set_now(111_000);
    e.eng.branch_tick();
    e.eng.idle();
    assert_eq!(branch(&e, id).state, BranchState::Merged);
}

#[test]
fn branch_tick_does_nothing_while_everything_is_stopped() {
    let Some(e) = env() else { return };
    commit_on(e.repo(), "side", "side.txt");
    let id = add(&e, json!("side"));
    merge(e.repo(), "side");
    *e.host.quiet.lock().unwrap() = true;
    e.eng.branch_tick();
    e.eng.idle();
    assert_eq!(branch(&e, id).state, BranchState::Open);
    *e.host.quiet.lock().unwrap() = false;
    e.eng.branch_tick();
    e.eng.idle();
    assert_eq!(state(&e, id), TicketState::InProgress);
}

// ---- the progress line ----

/// Epoch ms now: commits are compared with the clock by their author date.
fn real_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

/// A ticket at work, with its worktree.
fn working(e: &Env, plan: &[(&str, bool)]) -> (u32, PathBuf) {
    e.host.set_now(real_now());
    let id = add(e, json!([]));
    assert_eq!(state(e, id), TicketState::InProgress);
    if !plan.is_empty() {
        let plan: Vec<PlanStep> = plan
            .iter()
            .enumerate()
            .map(|(i, (title, done))| PlanStep {
                n: i as u32 + 1,
                title: title.to_string(),
                files: vec![],
                new_files: vec![],
                change: "c".into(),
                check: "c".into(),
                status: if *done {
                    StepStatus::Done
                } else {
                    StepStatus::Todo
                },
                note: String::new(),
                sub: None,
            })
            .collect();
        e.eng.with_db(|db| db.set_plan(P, id, &plan)).unwrap();
        e.eng
            .with_db(|db| {
                db.transition(P, id, |t| {
                    t.plan_approved_ms = Some(1);
                    Ok(vec![])
                })
            })
            .unwrap();
    }
    let run = e.eng.detail(P, id).unwrap().run.unwrap();
    (id, run.worktree_path)
}

fn agent(e: &Env, id: u32) -> String {
    e.eng.detail(P, id).unwrap().run.unwrap().agent_id
}

fn note(e: &Env, id: u32, text: &str) {
    e.eng
        .call(&agent(e, id), "ticket_progress", &json!({"text": text}))
        .unwrap();
}

fn line(e: &Env, id: u32) -> Option<String> {
    ticket(e, id).progress_line()
}

/// A commit in the worktree with the subject `subject`.
fn work(wt: &Path, subject: &str) {
    let n = std::fs::read_dir(wt).unwrap().count();
    std::fs::write(wt.join(format!("f{n}")), subject).unwrap();
    git(wt, &["add", "."]);
    git(wt, &["commit", "-q", "-m", subject]);
}

/// A commit written an hour ago.
fn old_work(wt: &Path, name: &str) {
    std::fs::write(wt.join(name), name).unwrap();
    git(wt, &["add", "."]);
    let date = format!("{} +0000", real_now() / 1000 - 3600);
    git(wt, &["commit", "-q", "--date", &date, "-m", name]);
}

#[test]
fn a_commit_replaces_a_stale_note_until_a_newer_one() {
    let Some(e) = env() else { return };
    let (id, wt) = working(&e, &[]);
    note(&e, id, "Waiting: planning-page not merged yet.");
    look(&e);
    assert_eq!(
        line(&e, id).as_deref(),
        Some("Waiting: planning-page not merged yet.")
    );
    work(&wt, "fix(proof): colours mixed");
    look(&e);
    assert_eq!(line(&e, id).as_deref(), Some("colours mixed"));
    note(&e, id, "writing the tests");
    look(&e);
    assert_eq!(line(&e, id).as_deref(), Some("writing the tests"));
}

#[test]
fn a_plan_leads_the_subject_with_the_finished_steps() {
    let Some(e) = env() else { return };
    let (id, wt) = working(&e, &[("one", true), ("two", false)]);
    note(&e, id, "on two");
    work(&wt, "colours mixed");
    look(&e);
    assert_eq!(line(&e, id).as_deref(), Some("1/2 · colours mixed"));
    e.eng
        .call(
            &agent(&e, id),
            "ticket_step_done",
            &json!({"n": 2, "note": "done"}),
        )
        .unwrap();
    look(&e);
    assert_eq!(line(&e, id).as_deref(), Some("step 2/2: two"));
}

#[test]
fn a_commit_prefix_is_dropped() {
    use super::short_subject;
    for (subject, want) in [
        ("fix(proof): colours", "colours"),
        ("feat: a", "a"),
        ("fix!: b", "b"),
        ("refactor(x)!: c", "c"),
        ("T-42: kept", "T-42: kept"),
        ("Merge: kept", "Merge: kept"),
        ("fix(open: kept", "fix(open: kept"),
        ("fix:kept", "fix:kept"),
        ("fix: docs: once", "docs: once"),
        ("plain words", "plain words"),
    ] {
        assert_eq!(short_subject(subject), want, "{subject}");
    }
}

#[test]
fn merging_the_base_in_keeps_the_note() {
    let Some(e) = env() else { return };
    let (id, wt) = working(&e, &[]);
    note(&e, id, "note");
    commit(e.repo(), "base-moves.txt");
    git(&wt, &["merge", "-q", "--no-ff", "--no-edit", "main"]);
    look(&e);
    assert_eq!(line(&e, id).as_deref(), Some("note"));
    // With a conflict, resolved by hand.
    std::fs::write(wt.join("clash"), "mine").unwrap();
    git(&wt, &["add", "."]);
    git(&wt, &["commit", "-q", "-m", "mine"]);
    note(&e, id, "second note");
    std::fs::write(e.repo().join("clash"), "theirs").unwrap();
    git(e.repo(), &["add", "."]);
    git(e.repo(), &["commit", "-q", "-m", "theirs"]);
    let st = Command::new("git")
        .arg("-C")
        .arg(&wt)
        .args(["merge", "-q", "main"])
        .output()
        .unwrap();
    assert!(!st.status.success(), "a conflict");
    std::fs::write(wt.join("clash"), "both").unwrap();
    git(&wt, &["add", "."]);
    git(&wt, &["commit", "-q", "-m", "resolved"]);
    look(&e);
    assert_eq!(line(&e, id).as_deref(), Some("second note"));
}

#[test]
fn rebasing_older_commits_keeps_the_note_and_older_commits_do_not_count() {
    let Some(e) = env() else { return };
    let (id, wt) = working(&e, &[]);
    old_work(&wt, "older");
    note(&e, id, "note");
    commit(e.repo(), "base-moves.txt");
    git(&wt, &["rebase", "-q", "main"]);
    look(&e);
    assert_eq!(line(&e, id).as_deref(), Some("note"));
    // Written before the note, though the line never saw it.
    old_work(&wt, "older still");
    look(&e);
    assert_eq!(line(&e, id).as_deref(), Some("note"));
}

#[test]
fn with_no_note_the_first_commit_shows() {
    let Some(e) = env() else { return };
    let (id, wt) = working(&e, &[]);
    look(&e);
    assert_eq!(line(&e, id), None);
    work(&wt, "first thing");
    look(&e);
    assert_eq!(line(&e, id).as_deref(), Some("first thing"));
}

#[test]
fn a_reset_empties_the_line() {
    let Some(e) = env() else { return };
    let (id, wt) = working(&e, &[]);
    note(&e, id, "note");
    work(&wt, "a commit");
    look(&e);
    e.eng
        .with_db(|db| crate::tickets::plan::reset_plan(db, P, id))
        .unwrap();
    let t = ticket(&e, id);
    assert_eq!(t.progress_line(), None);
    assert_eq!((t.progress_ms, t.progress_tip), (None, None));
}

#[test]
fn every_surface_shows_the_same_line() {
    let Some(e) = env() else { return };
    let (id, wt) = working(&e, &[("one", true)]);
    note(&e, id, "note");
    work(&wt, "colours mixed");
    look(&e);
    let want = "1/1 · colours mixed";
    let board = crate::tickets::commands::board_state(&e.eng, P).unwrap();
    assert_eq!(board.tickets[0].progress.as_deref(), Some(want));
    let detail = crate::tickets::commands::ticket_detail(&e.eng, P, id).unwrap();
    assert_eq!(detail.ticket.progress.as_deref(), Some(want));
    let open = crate::tickets::open_tickets::open_tickets(&e.eng, P, real_now()).unwrap();
    assert_eq!(open[0].progress.as_deref(), Some(want));
    for (tool, args) in [("board_list", json!({})), ("board_get", json!({"id": id}))] {
        let out = e.eng.board_call("chat", P, tool, &args).unwrap();
        assert!(out.contains(want), "{tool}: {out}");
    }
}
