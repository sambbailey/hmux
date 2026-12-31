use std::path::Path;
use std::process::Command;
use std::sync::Arc;

use serde_json::json;

use super::*;
use crate::tickets::db::Db;
use crate::tickets::fake_host::FakeHost;
use crate::tickets::trigger::{Schedule, TriggerInput};
use crate::tickets::{config, CreatedBy, NewTicket, Run};

const P: &str = "p";

fn run_git(dir: &Path, args: &[&str]) {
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

fn engine(dir: Option<&Path>) -> (TicketEngine, tempfile::TempDir) {
    let wt = tempfile::tempdir().unwrap();
    let host = Arc::new(FakeHost::new(
        dir.map(|d| d.to_path_buf()),
        wt.path().to_path_buf(),
    ));
    let mut db = Db::open_in_memory().unwrap();
    config::save_override(&mut db, Some(P), &json!({"auto_start": false})).unwrap();
    (TicketEngine::new(db, host), wt)
}

fn new_ticket(title: &str) -> NewTicket {
    NewTicket {
        title: title.into(),
        description: String::new(),
        acceptance: String::new(),
        created_by: CreatedBy::User,
        proposed: false,
        screenshots: Vec::new(),
        starts_after: Vec::new(),
        kind: crate::tickets::TicketKind::Task,
        parent_id: None,
    }
}

#[test]
fn board_for_non_repo_reports_not_git() {
    let dir = tempfile::tempdir().unwrap();
    let (eng, _wt) = engine(Some(dir.path()));
    let b = board_state(&eng, P).unwrap();
    assert!(!b.is_git);
    assert_eq!(b.columns.len(), 4);
    assert!(b.tickets.is_empty());
    assert_eq!(b.max_concurrent, 2);
}

#[test]
fn create_with_screenshots_copies_them_and_delete_removes_them() {
    let (eng, wt) = engine(None);
    let src = tempfile::tempdir().unwrap();
    let shot = src.path().join("Screen Shot.png");
    std::fs::write(&shot, b"png").unwrap();
    let shot = shot.to_string_lossy().into_owned();
    let dto = ticket_create(
        &eng,
        P,
        "t",
        "",
        "",
        std::slice::from_ref(&shot),
        false,
        "task",
        None,
    )
    .unwrap();
    assert_eq!(dto.screenshots.len(), 1);
    let stored = Path::new(&dto.screenshots[0]);
    assert!(stored.starts_with(wt.path().join(".screenshots")));
    assert_eq!(std::fs::read(stored).unwrap(), b"png");
    let d = ticket_detail(&eng, P, dto.id).unwrap();
    assert_eq!(d.ticket.screenshots, dto.screenshots);
    ticket_delete(&eng, P, dto.id).unwrap();
    assert!(!stored.exists());
    assert!(Path::new(&shot).exists(), "the original is untouched");
}

/// An image outside hmux's folder, as the owner picks it.
fn image(dir: &Path, name: &str) -> String {
    let p = dir.join(name);
    std::fs::write(&p, name.as_bytes()).unwrap();
    p.to_string_lossy().into_owned()
}

fn ticket_with_shots(eng: &TicketEngine, shots: &[String]) -> TicketDto {
    ticket_create(eng, P, "t", "", "", shots, true, "task", None).unwrap()
}

fn shots_of(eng: &TicketEngine, id: u32) -> Vec<String> {
    eng.with_db(|db| db.ticket(P, id))
        .unwrap()
        .unwrap()
        .screenshots
}

#[test]
fn set_screenshots_keeps_stored_and_copies_new() {
    let (eng, wt) = engine(None);
    let src = tempfile::tempdir().unwrap();
    let t = ticket_with_shots(&eng, &[image(src.path(), "a.png")]);
    let kept = t.screenshots[0].clone();
    let new = image(src.path(), "b.png");
    ticket_set_screenshots(&eng, P, t.id, &[kept.clone(), new]).unwrap();
    let got = shots_of(&eng, t.id);
    assert_eq!(got.len(), 2);
    assert_eq!(got[0], kept);
    let root = wt.path().join(".screenshots");
    assert!(got.iter().all(|p| Path::new(p).starts_with(&root)));
    assert_eq!(std::fs::read(&got[0]).unwrap(), b"a.png");
    assert_eq!(std::fs::read(&got[1]).unwrap(), b"b.png");
}

#[test]
fn set_screenshots_removes_dropped_files() {
    let (eng, _wt) = engine(None);
    let src = tempfile::tempdir().unwrap();
    let t = ticket_with_shots(
        &eng,
        &[image(src.path(), "a.png"), image(src.path(), "b.png")],
    );
    let (a, b) = (t.screenshots[0].clone(), t.screenshots[1].clone());
    ticket_set_screenshots(&eng, P, t.id, std::slice::from_ref(&b)).unwrap();
    assert_eq!(shots_of(&eng, t.id), vec![b.clone()]);
    assert!(!Path::new(&a).exists());
    assert!(Path::new(&b).is_file(), "its neighbour stays");
    ticket_set_screenshots(&eng, P, t.id, &[]).unwrap();
    assert!(shots_of(&eng, t.id).is_empty());
    assert!(!Path::new(&b).exists());
}

#[test]
fn set_screenshots_refuses_six_and_changes_nothing() {
    let (eng, _wt) = engine(None);
    let src = tempfile::tempdir().unwrap();
    let t = ticket_with_shots(&eng, &[image(src.path(), "a.png")]);
    let mut six = t.screenshots.clone();
    six.extend((0..5).map(|i| image(src.path(), &format!("{i}.png"))));
    let err = ticket_set_screenshots(&eng, P, t.id, &six).unwrap_err();
    assert!(err.to_string().contains("at most 5"), "{err}");
    assert_eq!(shots_of(&eng, t.id), t.screenshots);
    assert!(Path::new(&t.screenshots[0]).is_file());
}

#[test]
fn set_screenshots_refused_outside_backlog() {
    let (eng, wt) = engine(None);
    let src = tempfile::tempdir().unwrap();
    let t = ticket_with_shots(&eng, &[image(src.path(), "a.png")]);
    eng.with_db(|db| {
        db.transition(P, t.id, |t| {
            t.state = TicketState::InProgress;
            Ok(vec![])
        })
    })
    .unwrap();
    let new = image(src.path(), "b.png");
    assert!(ticket_set_screenshots(&eng, P, t.id, &[new]).is_err());
    assert_eq!(shots_of(&eng, t.id), t.screenshots);
    let folders = std::fs::read_dir(wt.path().join(".screenshots").join(P)).unwrap();
    assert_eq!(folders.count(), 1, "the refused copy is cleaned up");
}

#[test]
fn create_rejects_six_screenshots_and_creates_nothing() {
    let (eng, _wt) = engine(None);
    let src = tempfile::tempdir().unwrap();
    let six: Vec<String> = (0..6)
        .map(|i| {
            let p = src.path().join(format!("{i}.png"));
            std::fs::write(&p, b"x").unwrap();
            p.to_string_lossy().into_owned()
        })
        .collect();
    let e = ticket_create(&eng, P, "t", "", "", &six, false, "task", None).unwrap_err();
    assert!(e.to_string().contains("at most 5"), "{e}");
    assert!(board_state(&eng, P).unwrap().tickets.is_empty());
    assert_eq!(
        ticket_create(&eng, P, "t", "", "", &six[..5], false, "task", None)
            .unwrap()
            .screenshots
            .len(),
        5
    );
}

#[test]
fn config_set_returns_validation_errors() {
    let (eng, _wt) = engine(None);
    let err = board_config_set(&eng, Some(P), &json!({"max_concurrent": 0})).unwrap_err();
    assert_eq!(err.errors.len(), 1);
    assert_eq!(err.errors[0].key, "max_concurrent");
    let v = serde_json::to_value(&err).unwrap();
    assert_eq!(v["errors"][0]["key"], "max_concurrent");
    // Nothing stored.
    let raw = eng.with_db(|db| db.config_raw(Some(P))).unwrap().unwrap();
    assert!(raw.get("max_concurrent").is_none());
}

#[test]
fn changes_since_review_uses_reviewed_sha() {
    let repo = tempfile::tempdir().unwrap();
    let r = repo.path();
    run_git(r, &["init", "-q", "-b", "main"]);
    std::fs::write(r.join("a.txt"), "a\n").unwrap();
    run_git(r, &["add", "."]);
    run_git(r, &["commit", "-q", "-m", "init"]);
    let base = crate::tickets::git::rev(r, "HEAD").unwrap();
    run_git(r, &["checkout", "-q", "-b", "feat"]);
    std::fs::write(r.join("b.txt"), "b\n").unwrap();
    run_git(r, &["add", "."]);
    run_git(r, &["commit", "-q", "-m", "b"]);
    let first = crate::tickets::git::rev(r, "HEAD").unwrap();
    std::fs::write(r.join("c.txt"), "c\n").unwrap();
    run_git(r, &["add", "."]);
    run_git(r, &["commit", "-q", "-m", "c"]);
    run_git(r, &["checkout", "-q", "main"]);

    let (eng, _wt) = engine(Some(r));
    let t = eng.create(P, new_ticket("x")).unwrap();
    let mut run = Run {
        id: 0,
        ticket_id: t.id,
        project_id: P.into(),
        agent_id: "a1".into(),
        branch: "feat".into(),
        worktree_path: r.join("gone"),
        base_sha: base,
        config_json: "{}".into(),
        started_ms: 1,
        ended_ms: None,
        outcome: None,
        nudges: 0,
        check_failures: 0,
        created_count: 0,
        reviewed_sha: None,
        review_rounds: 0,
        review_agent_id: None,
        review_raised: 0,
        conflict_attempts: 0,
        submitted_sha: None,
        recoveries: Default::default(),
        level_scale: hmux_core::must_ask::LEVEL_SCALE,
        proof_agent_id: None,
        proof_rounds: 0,
        proved_sha: None,
    };
    let rid = eng.with_db(|db| db.insert_run(&run)).unwrap();
    run.id = rid;

    let paths = |v: Vec<FileChangeDto>| {
        let mut p: Vec<String> = v.into_iter().map(|f| f.path).collect();
        p.sort();
        p
    };
    assert_eq!(
        paths(ticket_changes(&eng, P, t.id, false).unwrap()),
        ["b.txt", "c.txt"]
    );
    // since review with no baseline: nothing.
    assert!(ticket_changes(&eng, P, t.id, true).unwrap().is_empty());
    run.reviewed_sha = Some(first);
    eng.with_db(|db| db.update_run(&run)).unwrap();
    assert_eq!(
        paths(ticket_changes(&eng, P, t.id, true).unwrap()),
        ["c.txt"]
    );
}

#[test]
fn commits_list_and_commit_changes() {
    let repo = tempfile::tempdir().unwrap();
    let r = repo.path();
    run_git(r, &["init", "-q", "-b", "main"]);
    std::fs::write(r.join("a.txt"), "a\n").unwrap();
    run_git(r, &["add", "."]);
    run_git(r, &["commit", "-q", "-m", "init"]);
    let base = crate::tickets::git::rev(r, "HEAD").unwrap();
    run_git(r, &["checkout", "-q", "-b", "feat"]);
    std::fs::write(r.join("b.txt"), "b1\nb2\n").unwrap();
    run_git(r, &["add", "."]);
    run_git(r, &["commit", "-q", "-m", "first"]);
    let first = crate::tickets::git::rev(r, "HEAD").unwrap();
    std::fs::write(r.join("c.txt"), "c\n").unwrap();
    std::fs::write(r.join("a.txt"), "a\nmore\n").unwrap();
    run_git(r, &["add", "."]);
    run_git(r, &["commit", "-q", "-m", "second"]);
    let second = crate::tickets::git::rev(r, "HEAD").unwrap();

    let (eng, _wt) = engine(Some(r));
    let t = eng.create(P, new_ticket("x")).unwrap();
    // Before any run: empty.
    let none = ticket_commits(&eng, P, t.id).unwrap();
    assert!(none.base_short.is_none() && none.commits.is_empty() && none.uncommitted.is_none());

    let run = Run {
        id: 0,
        ticket_id: t.id,
        project_id: P.into(),
        agent_id: "a1".into(),
        branch: "feat".into(),
        worktree_path: r.to_path_buf(),
        base_sha: base.clone(),
        config_json: "{}".into(),
        started_ms: 1,
        ended_ms: None,
        outcome: None,
        nudges: 0,
        check_failures: 0,
        created_count: 0,
        reviewed_sha: None,
        review_rounds: 0,
        review_agent_id: None,
        review_raised: 0,
        conflict_attempts: 0,
        submitted_sha: None,
        recoveries: Default::default(),
        level_scale: hmux_core::must_ask::LEVEL_SCALE,
        proof_agent_id: None,
        proof_rounds: 0,
        proved_sha: None,
    };
    eng.with_db(|db| db.insert_run(&run)).unwrap();

    let c = ticket_commits(&eng, P, t.id).unwrap();
    assert_eq!(c.base_short.as_deref(), Some(&base[..7]));
    assert_eq!(c.commits.len(), 2);
    assert_eq!(c.commits[0].hash, second);
    assert_eq!(c.commits[0].subject, "second");
    assert_eq!(
        (
            c.commits[0].files,
            c.commits[0].additions,
            c.commits[0].deletions
        ),
        (2, 2, 0)
    );
    assert_eq!(c.commits[1].hash, first);
    assert_eq!(
        (
            c.commits[1].files,
            c.commits[1].additions,
            c.commits[1].deletions
        ),
        (1, 2, 0)
    );
    assert!(c.commits[0].time_secs > 0);
    assert_eq!(c.uncommitted, None);

    // Uncommitted tracked change shows up, then clears after commit.
    std::fs::write(r.join("a.txt"), "changed\n").unwrap();
    let c = ticket_commits(&eng, P, t.id).unwrap();
    assert_eq!(c.uncommitted, Some([1, 1, 2]));
    run_git(r, &["commit", "-q", "-am", "third"]);
    let c = ticket_commits(&eng, P, t.id).unwrap();
    assert_eq!(c.commits.len(), 3);
    assert_eq!(c.uncommitted, None);

    let mut paths: Vec<String> = ticket_commit_changes(&eng, P, t.id, &first)
        .unwrap()
        .into_iter()
        .map(|f| f.path)
        .collect();
    paths.sort();
    assert_eq!(paths, ["b.txt"]);
    // Short hash works too.
    assert!(ticket_commit_changes(&eng, P, t.id, &second[..8]).is_ok());

    // The base commit is outside base..branch; junk is not hex.
    assert!(ticket_commit_changes(&eng, P, t.id, &base).is_err());
    assert!(ticket_commit_changes(&eng, P, t.id, "--output=/tmp/x").is_err());
    assert!(ticket_commit_changes(&eng, P, t.id, "feat").is_err());
    assert!(ticket_commit_changes(&eng, P, t.id, "abc").is_err());
}

#[test]
fn update_only_in_backlog_and_send_back_needs_notes() {
    let (eng, _wt) = engine(None);
    let t = eng.create(P, new_ticket("x")).unwrap();
    ticket_update(&eng, P, t.id, Some("y".into()), None, Some("ok".into())).unwrap();
    let d = ticket_detail(&eng, P, t.id).unwrap();
    assert_eq!(d.ticket.title, "y");
    assert_eq!(d.ticket.acceptance, "ok");
    eng.with_db(|db| {
        db.transition(P, t.id, |t| {
            t.state = TicketState::InProgress;
            Ok(vec![])
        })
    })
    .unwrap();
    let err = ticket_update(&eng, P, t.id, Some("z".into()), None, None).unwrap_err();
    assert!(err.to_string().contains("only backlog"), "{err}");
    assert!(ticket_send_back(&eng, P, t.id, "  ").is_err());
}

#[test]
fn dto_maps_blocked_kind_and_creator() {
    let mut t = Ticket {
        id: 4,
        project_id: P.into(),
        title: "t".into(),
        description: String::new(),
        acceptance: String::new(),
        state: TicketState::Blocked,
        sub_status: None,
        position: 1,
        blocked_reason: Some("ask: which db?".into()),
        created_by: CreatedBy::Ticket(2),
        proposed: true,
        progress: None,
        progress_ms: None,
        progress_tip: None,
        progress_commit: None,
        behind_base: false,
        created_ms: 1,
        updated_ms: 2,
        screenshots: Vec::new(),
        starts_after: Vec::new(),
        base_conflicts: Vec::new(),
        rebase_status: None,
        rebase_at: None,
        kind: crate::tickets::TicketKind::Task,
        parent_id: None,
        sub_no: None,
        design: String::new(),
        plan: Vec::new(),
        plan_approved_ms: None,
        plan_change: None,
        merge_sha: None,
        merge_in: None,
        model_pick: None,
    };
    let d = ticket_dto(&t, None, false, Some((2, 10, 3)));
    assert_eq!(d.state, "blocked");
    assert_eq!(d.blocked_kind.as_deref(), Some("ask"));
    assert_eq!(d.blocked_detail.as_deref(), Some("which db?"));
    assert_eq!(d.created_by_label.as_deref(), Some("T-2"));
    assert_eq!(d.diff_stat, Some([2, 10, 3]));
    t.created_by = CreatedBy::User;
    assert_eq!(ticket_dto(&t, None, false, None).created_by_label, None);
    t.created_by = CreatedBy::Chat;
    assert_eq!(
        ticket_dto(&t, None, false, None)
            .created_by_label
            .as_deref(),
        Some("chat")
    );
    t.created_by = CreatedBy::Trigger(1);
    assert_eq!(
        ticket_dto(&t, None, false, None)
            .created_by_label
            .as_deref(),
        Some("schedule")
    );
    let v = serde_json::to_value(&d).unwrap();
    assert_eq!(v["createdByLabel"], "T-2");
    assert_eq!(v["blockedKind"], "ask");
}

#[test]
fn start_clears_proposed_and_move_rejects_unknown_state() {
    let (eng, _wt) = engine(None);
    let t = eng
        .create(
            P,
            NewTicket {
                proposed: true,
                screenshots: Vec::new(),
                starts_after: Vec::new(),
                ..new_ticket("p")
            },
        )
        .unwrap();
    // No project dir: start fails, but the flag is cleared first.
    let _ = ticket_start(&eng, P, t.id);
    assert!(
        !eng.with_db(|db| db.ticket(P, t.id))
            .unwrap()
            .unwrap()
            .proposed
    );
    assert!(ticket_move(&eng, P, t.id, "nowhere").is_err());
}

#[test]
fn failed_start_keeps_proposed() {
    let (eng, _wt) = engine(None);
    let t = eng
        .create(
            P,
            NewTicket {
                proposed: true,
                screenshots: Vec::new(),
                starts_after: Vec::new(),
                ..new_ticket("p")
            },
        )
        .unwrap();
    // The machine refuses Start outside Backlog.
    eng.with_db(|db| {
        db.transition(P, t.id, |t| {
            t.state = TicketState::Review;
            Ok(vec![])
        })
    })
    .unwrap();
    assert!(ticket_start(&eng, P, t.id).is_err());
    let now = eng.with_db(|db| db.ticket(P, t.id)).unwrap().unwrap();
    assert!(now.proposed, "failed start must not clear proposed");
}

#[test]
fn global_config_change_schedules_all_projects() {
    let repo = tempfile::tempdir().unwrap();
    let r = repo.path();
    run_git(r, &["init", "-q", "-b", "main"]);
    std::fs::write(r.join("a.txt"), "a\n").unwrap();
    run_git(r, &["add", "."]);
    run_git(r, &["commit", "-q", "-m", "init"]);
    let wt = tempfile::tempdir().unwrap();
    let host = Arc::new(FakeHost::new(
        Some(r.to_path_buf()),
        wt.path().to_path_buf(),
    ));
    let eng = TicketEngine::new(Db::open_in_memory().unwrap(), host);
    board_config_set(&eng, None, &json!({"auto_start": false})).unwrap();
    let a = eng.create("a", new_ticket("x")).unwrap();
    let b = eng.create("b", new_ticket("y")).unwrap();
    board_config_set(&eng, None, &json!({"auto_start": true})).unwrap();
    eng.idle();
    for (p, id) in [("a", a.id), ("b", b.id)] {
        let t = eng.with_db(|db| db.ticket(p, id)).unwrap().unwrap();
        assert_ne!(t.state, TicketState::Backlog, "project {p} not scheduled");
    }
}

#[test]
fn resume_only_from_blocked() {
    let (eng, _wt) = engine(None);
    let t = eng.create(P, new_ticket("x")).unwrap();
    let err = ticket_resume(&eng, P, t.id, None).unwrap_err();
    assert!(err.to_string().contains("not allowed"), "{err}");
}

fn review_with_events(eng: &TicketEngine, id: u32, events: Vec<(&str, serde_json::Value)>) {
    eng.with_db(|db| {
        db.transition(P, id, |t| {
            t.state = TicketState::Review;
            Ok(events
                .into_iter()
                .map(|(k, v)| (k.to_string(), v))
                .collect())
        })
    })
    .unwrap();
}

#[test]
fn review_ticket_reports_merge_error_until_next_approve() {
    let (eng, _wt) = engine(None);
    let t = eng.create(P, new_ticket("x")).unwrap();
    review_with_events(
        &eng,
        t.id,
        vec![
            ("approve", json!({})),
            (
                "merge_error",
                json!({"error": "commit or stash in /r first"}),
            ),
        ],
    );
    let b = board_state(&eng, P).unwrap();
    assert_eq!(
        b.tickets[0].last_error.as_deref(),
        Some("commit or stash in /r first")
    );
    let d = ticket_detail(&eng, P, t.id).unwrap();
    assert_eq!(
        d.ticket.last_error.as_deref(),
        Some("commit or stash in /r first")
    );
    // A new approve is in flight: the old error is stale.
    eng.with_db(|db| db.transition(P, t.id, |_| Ok(vec![("approve".into(), json!({}))])))
        .unwrap();
    let b = board_state(&eng, P).unwrap();
    assert_eq!(b.tickets[0].last_error, None);
    let v = serde_json::to_value(&b.tickets[0]).unwrap();
    assert!(v.get("lastError").is_some());
}

#[test]
fn only_review_tickets_carry_last_error() {
    let (eng, _wt) = engine(None);
    let t = eng.create(P, new_ticket("x")).unwrap();
    eng.with_db(|db| {
        db.transition(P, t.id, |t| {
            t.state = TicketState::InProgress;
            Ok(vec![("merge_error".into(), json!({"error": "old"}))])
        })
    })
    .unwrap();
    assert_eq!(board_state(&eng, P).unwrap().tickets[0].last_error, None);
}

#[test]
fn confirm_dto_fields() {
    use crate::tickets::confirm::{ConfirmAction, ConfirmRequest};
    let mut r = ConfirmRequest {
        id: 7,
        agent_id: "a1".into(),
        project: "w1".into(),
        ticket_id: 4,
        ticket_label: "T-2.1".into(),
        ticket_title: "Fix it".into(),
        action: ConfirmAction::SendBack {
            notes: "more tests".into(),
        },
        expires_ms: 99,
    };
    let d = confirm_dto(&r);
    assert_eq!(d.ticket_label, "T-2.1");
    assert_eq!(
        (d.action.as_str(), d.notes.as_deref(), d.to.as_deref()),
        ("send_back", Some("more tests"), None)
    );
    r.action = ConfirmAction::Move {
        to: TicketState::Review,
    };
    let v = serde_json::to_value(confirm_dto(&r)).unwrap();
    assert_eq!(v["action"], "move");
    assert_eq!(v["to"], "review");
    assert_eq!(v["workspaceId"], "w1");
    assert_eq!(v["ticketId"], 4);
    assert_eq!(v["expiresMs"], 99);
}

#[test]
fn respond_unknown_confirm_errors() {
    let (eng, _d) = engine(None);
    let e = board_confirm_respond(&eng, 42, true).unwrap_err();
    assert_eq!(e.to_string(), "That request is no longer open.");
    assert!(board_confirms(&eng).is_empty());
}

fn state_ev(ms: u64, to: &str) -> EventRow {
    EventRow {
        id: ms as i64,
        ticket_id: 1,
        run_id: None,
        ms,
        kind: "state".into(),
        payload: json!({"to": to}),
    }
}

#[test]
fn active_ms_sums_in_progress_across_send_back_loop() {
    let ev = [
        state_ev(1_000, "in_progress"),
        state_ev(5_000, "review"),
        state_ev(50_000, "in_progress"), // sent back after idle review
        state_ev(53_000, "review"),
        state_ev(60_000, "done"),
    ];
    assert_eq!(active_ms(&ev), Some(4_000 + 3_000));
}

#[test]
fn active_ms_excludes_blocked_and_review() {
    let ev = [
        state_ev(0, "in_progress"),
        state_ev(2_000, "blocked"),
        state_ev(100_000, "in_progress"),
        state_ev(101_000, "review"),
        state_ev(900_000, "done"),
    ];
    assert_eq!(active_ms(&ev), Some(3_000));
}

#[test]
fn active_ms_none_without_working_time() {
    assert_eq!(active_ms(&[]), None);
    assert_eq!(active_ms(&[state_ev(5, "done")]), None);
    let other = EventRow {
        kind: "approve".into(),
        ..state_ev(9, "in_progress")
    };
    assert_eq!(active_ms(&[other]), None);
}

#[test]
fn ticket_dto_marks_waiting() {
    let (eng, _wt) = engine(None);
    let parent = eng.create(P, new_ticket("parent")).unwrap();
    let mut c = new_ticket("child");
    c.starts_after = vec![crate::tickets::Wait::Ticket(parent.id)];
    let child = eng.create(P, c).unwrap();
    let find = |b: &BoardDto, id| b.tickets.iter().find(|t| t.id == id).cloned().unwrap();
    let b = board_state(&eng, P).unwrap();
    let d = find(&b, child.id);
    assert_eq!(d.starts_after, Some(parent.id));
    assert!(d.waiting);
    assert!(!find(&b, parent.id).waiting);
    assert!(ticket_detail(&eng, P, child.id).unwrap().ticket.waiting);
    let v = serde_json::to_value(&d).unwrap();
    assert_eq!(v["startsAfter"], parent.id);
    assert_eq!(v["waiting"], true);
}

/// T-48: the base moves (a big commit lands) and the branch catches up with
/// it. Stats, file list and commit list must cover only the ticket's own
/// commits, and agree with each other.
#[test]
fn moved_base_does_not_inflate_diff_or_stats() {
    let repo = tempfile::tempdir().unwrap();
    let r = repo.path();
    run_git(r, &["init", "-q", "-b", "main"]);
    std::fs::write(r.join("a.txt"), "a\n").unwrap();
    run_git(r, &["add", "."]);
    run_git(r, &["commit", "-q", "-m", "init"]);
    let base = crate::tickets::git::rev(r, "HEAD").unwrap();
    run_git(r, &["checkout", "-q", "-b", "feat"]);
    std::fs::write(r.join("own.txt"), "1\n2\n3\n").unwrap();
    run_git(r, &["add", "."]);
    run_git(r, &["commit", "-q", "-m", "own"]);
    let own = crate::tickets::git::rev(r, "HEAD").unwrap();
    // Base gains a large unrelated commit.
    run_git(r, &["checkout", "-q", "main"]);
    for i in 0..20 {
        std::fs::write(r.join(format!("big{i}.txt")), "x\n".repeat(100)).unwrap();
    }
    run_git(r, &["add", "."]);
    run_git(r, &["commit", "-q", "-m", "big"]);
    // Branch catches up by merging base in, then adds a commit.
    run_git(r, &["checkout", "-q", "feat"]);
    run_git(r, &["merge", "-q", "--no-edit", "main"]);
    std::fs::write(r.join("own2.txt"), "z\n").unwrap();
    run_git(r, &["add", "."]);
    run_git(r, &["commit", "-q", "-m", "own2"]);
    run_git(r, &["checkout", "-q", "main"]);

    let (eng, _wt) = engine(Some(r));
    let t = eng.create(P, new_ticket("x")).unwrap();
    let run = Run {
        id: 0,
        ticket_id: t.id,
        project_id: P.into(),
        agent_id: "a1".into(),
        branch: "feat".into(),
        worktree_path: r.join("gone"),
        base_sha: base,
        config_json: r#"{"base_branch":"main"}"#.into(),
        started_ms: 1,
        ended_ms: None,
        outcome: None,
        nudges: 0,
        check_failures: 0,
        created_count: 0,
        reviewed_sha: Some(own.clone()),
        review_rounds: 0,
        review_agent_id: None,
        review_raised: 0,
        conflict_attempts: 0,
        submitted_sha: None,
        recoveries: Default::default(),
        level_scale: hmux_core::must_ask::LEVEL_SCALE,
        proof_agent_id: None,
        proof_rounds: 0,
        proved_sha: None,
    };
    eng.with_db(|db| db.insert_run(&run)).unwrap();
    eng.with_db(|db| {
        db.transition(P, t.id, |t| {
            t.state = TicketState::Review;
            Ok(vec![])
        })
    })
    .unwrap();

    let d = ticket_detail(&eng, P, t.id).unwrap();
    assert_eq!(d.ticket.diff_stat, Some([2, 4, 0]));
    let on_board = || {
        let board = board_state(&eng, P).unwrap();
        board.tickets.into_iter().find(|x| x.id == t.id).unwrap()
    };
    assert_eq!(on_board().diff_stat, None, "the board never waits for git");
    eng.idle();
    assert_eq!(on_board().diff_stat, Some([2, 4, 0]));

    let mut paths: Vec<String> = ticket_changes(&eng, P, t.id, false)
        .unwrap()
        .into_iter()
        .map(|f| f.path)
        .collect();
    paths.sort();
    assert_eq!(paths, ["own.txt", "own2.txt"]);
    // Since last review still works: reviewed_sha..tip includes the merge's
    // base changes, but is untouched by this fix (explicit baseline).
    assert!(!ticket_changes(&eng, P, t.id, true).unwrap().is_empty());

    let subjects: Vec<String> = ticket_commits(&eng, P, t.id)
        .unwrap()
        .commits
        .into_iter()
        .map(|c| c.subject)
        .collect();
    assert!(!subjects.iter().any(|s| s == "big"), "{subjects:?}");
    assert!(subjects.contains(&"own".to_string()) && subjects.contains(&"own2".to_string()));
}

fn run_for(ticket_id: u32, branch: &str, base_sha: &str, config: &str, wt: &Path) -> Run {
    Run {
        id: 0,
        ticket_id,
        project_id: P.into(),
        agent_id: "a1".into(),
        branch: branch.into(),
        worktree_path: wt.to_path_buf(),
        base_sha: base_sha.into(),
        config_json: config.into(),
        started_ms: 1,
        ended_ms: None,
        outcome: None,
        nudges: 0,
        check_failures: 0,
        created_count: 0,
        reviewed_sha: None,
        review_rounds: 0,
        review_agent_id: None,
        review_raised: 0,
        conflict_attempts: 0,
        submitted_sha: None,
        recoveries: Default::default(),
        level_scale: hmux_core::must_ask::LEVEL_SCALE,
        proof_agent_id: None,
        proof_rounds: 0,
        proved_sha: None,
    }
}

/// Repo on `main` with one commit, then a `feat` branch with one commit; leaves
/// `main` checked out. Returns (init sha, feat tip).
fn repo_with_feat(r: &Path) -> (String, String) {
    run_git(r, &["init", "-q", "-b", "main"]);
    std::fs::write(r.join("a.txt"), "a\n").unwrap();
    run_git(r, &["add", "."]);
    run_git(r, &["commit", "-q", "-m", "init"]);
    let base = crate::tickets::git::rev(r, "HEAD").unwrap();
    run_git(r, &["checkout", "-q", "-b", "feat"]);
    std::fs::write(r.join("own.txt"), "1\n2\n").unwrap();
    run_git(r, &["add", "."]);
    run_git(r, &["commit", "-q", "-m", "own"]);
    let tip = crate::tickets::git::rev(r, "HEAD").unwrap();
    run_git(r, &["checkout", "-q", "main"]);
    (base, tip)
}

/// T-50: base branch deleted/unknown -> recorded base_sha.
#[test]
fn effective_base_falls_back_when_base_branch_missing() {
    let repo = tempfile::tempdir().unwrap();
    let r = repo.path();
    let (base, _) = repo_with_feat(r);
    let gone = run_for(
        1,
        "feat",
        &base,
        r#"{"base_branch":"deleted"}"#,
        &r.join("x"),
    );
    assert_eq!(effective_base(r, &gone), base);
    let unset = run_for(1, "feat", &base, "{}", &r.join("x"));
    assert_eq!(effective_base(r, &unset), base);
}

/// T-50: branch already merged into base (merge-base == tip) -> base_sha.
#[test]
fn effective_base_falls_back_when_branch_merged_into_base() {
    let repo = tempfile::tempdir().unwrap();
    let r = repo.path();
    let (base, _) = repo_with_feat(r);
    run_git(r, &["merge", "-q", "--ff-only", "feat"]);
    let run = run_for(1, "feat", &base, r#"{"base_branch":"main"}"#, &r.join("x"));
    assert_eq!(effective_base(r, &run), base);
}

/// T-50: base merged into the branch (CaughtUp) -> merge-base is the base tip,
/// and stats cover only the ticket's own changes.
#[test]
fn effective_base_when_base_merged_into_branch_counts_own_changes_only() {
    let repo = tempfile::tempdir().unwrap();
    let r = repo.path();
    let (base, _) = repo_with_feat(r);
    for i in 0..10 {
        std::fs::write(r.join(format!("big{i}.txt")), "x\n".repeat(50)).unwrap();
    }
    run_git(r, &["add", "."]);
    run_git(r, &["commit", "-q", "-m", "big"]);
    let main_tip = crate::tickets::git::rev(r, "HEAD").unwrap();
    run_git(r, &["checkout", "-q", "feat"]);
    run_git(r, &["merge", "-q", "--no-edit", "main"]);
    run_git(r, &["checkout", "-q", "main"]);
    let run = run_for(1, "feat", &base, r#"{"base_branch":"main"}"#, &r.join("x"));
    let eb = effective_base(r, &run);
    assert_eq!(eb, main_tip);
    assert_eq!(
        crate::tickets::git::diff_stat(r, &eb, "feat").ok(),
        Some((1, 2, 0))
    );
}

/// T-50: no reviewed_sha -> empty list even if worktree and repo are missing.
#[test]
fn changes_since_review_without_reviewed_sha_is_empty_with_no_dir() {
    let (eng, _wt) = engine(None);
    let t = eng.create(P, new_ticket("x")).unwrap();
    let run = run_for(t.id, "feat", "abc", "{}", Path::new("/nonexistent/wt"));
    eng.with_db(|db| db.insert_run(&run)).unwrap();
    assert!(ticket_changes(&eng, P, t.id, true).unwrap().is_empty());
    // Non-since_review still needs a dir and errors.
    assert!(ticket_changes(&eng, P, t.id, false).is_err());
}

fn ev(id: i64, kind: &str) -> EventRow {
    EventRow {
        id,
        ticket_id: 1,
        run_id: None,
        ms: id as u64,
        kind: kind.into(),
        payload: json!({}),
    }
}

#[test]
fn review_verdict_is_the_newest_unsuperseded_one() {
    let v = |kinds: &[&str]| {
        let evs: Vec<EventRow> = kinds
            .iter()
            .enumerate()
            .map(|(i, k)| ev(i as i64, k))
            .collect();
        last_review_verdict(&evs)
    };
    assert_eq!(v(&["submit", "review_pass"]).as_deref(), Some("pass"));
    assert_eq!(v(&["submit", "review_gave_up"]).as_deref(), Some("gave_up"));
    assert_eq!(v(&["submit", "reviewer_failed"]).as_deref(), Some("failed"));
    assert_eq!(v(&["submit", "checks_passed"]), None);
    // A later submit, send-back or approve starts a new review.
    assert_eq!(v(&["review_pass", "submit"]), None);
    assert_eq!(v(&["review_pass", "send_back"]), None);
    assert_eq!(v(&["review_pass", "approve", "merge_error"]), None);
    assert_eq!(v(&[]), None);
}

#[test]
fn ticket_dto_carries_review_round_and_cap() {
    let t = Ticket {
        id: 1,
        project_id: P.into(),
        title: "t".into(),
        description: String::new(),
        acceptance: String::new(),
        state: TicketState::Review,
        sub_status: Some("reviewing".into()),
        position: 0,
        blocked_reason: None,
        created_by: CreatedBy::Reviewer(4),
        proposed: false,
        progress: None,
        progress_ms: None,
        progress_tip: None,
        progress_commit: None,
        behind_base: false,
        created_ms: 0,
        updated_ms: 0,
        screenshots: Vec::new(),
        starts_after: Vec::new(),
        base_conflicts: Vec::new(),
        rebase_status: None,
        rebase_at: None,
        kind: crate::tickets::TicketKind::Task,
        parent_id: None,
        sub_no: None,
        design: String::new(),
        plan: Vec::new(),
        plan_approved_ms: None,
        plan_change: None,
        merge_sha: None,
        merge_in: None,
        model_pick: None,
    };
    let none = ticket_dto(&t, None, false, None);
    assert_eq!((none.review_round, none.review_max_rounds), (0, 0));
    assert_eq!(none.created_by_label.as_deref(), Some("review of T-4"));
    let run = Run {
        id: 1,
        ticket_id: 1,
        project_id: P.into(),
        agent_id: "a".into(),
        branch: "b".into(),
        worktree_path: "/w".into(),
        base_sha: "s".into(),
        config_json: serde_json::to_string(&config::BoardConfig::default()).unwrap(),
        started_ms: 0,
        ended_ms: None,
        outcome: None,
        nudges: 0,
        check_failures: 0,
        created_count: 0,
        reviewed_sha: None,
        review_rounds: 2,
        review_agent_id: None,
        review_raised: 0,
        conflict_attempts: 0,
        submitted_sha: None,
        recoveries: Default::default(),
        level_scale: hmux_core::must_ask::LEVEL_SCALE,
        proof_agent_id: None,
        proof_rounds: 0,
        proved_sha: None,
    };
    let d = ticket_dto(&t, Some(&run), false, None);
    assert_eq!((d.review_round, d.review_max_rounds), (2, 3));
}

#[test]
fn review_queue_position_counts_only_runs_without_a_reviewer() {
    let run = |ticket_id: u32, agent: Option<&str>| Run {
        id: ticket_id as i64,
        ticket_id,
        project_id: P.into(),
        agent_id: "a".into(),
        branch: "b".into(),
        worktree_path: "/w".into(),
        base_sha: "s".into(),
        config_json: String::new(),
        started_ms: 0,
        ended_ms: None,
        outcome: None,
        nudges: 0,
        check_failures: 0,
        created_count: 0,
        reviewed_sha: None,
        review_rounds: 0,
        review_agent_id: agent.map(String::from),
        review_raised: 0,
        conflict_attempts: 0,
        submitted_sha: None,
        recoveries: Default::default(),
        level_scale: hmux_core::must_ask::LEVEL_SCALE,
        proof_agent_id: None,
        proof_rounds: 0,
        proved_sha: None,
    };
    let runs = vec![run(1, Some("r")), run(2, None), run(3, None)];
    assert_eq!(review_queue_position(&runs, 1), None);
    assert_eq!(review_queue_position(&runs, 2), Some(1));
    assert_eq!(review_queue_position(&runs, 3), Some(2));
    assert_eq!(review_queue_position(&runs, 9), None);
}

#[test]
fn draft_is_parked_until_marked_ready() {
    let (eng, _wt) = engine(None);
    let d = ticket_create(&eng, P, "idea", "", "", &[], true, "task", None).unwrap();
    assert!(d.proposed);
    assert_eq!(d.state, "backlog");
    // Drafts stay editable.
    ticket_update(&eng, P, d.id, Some("better idea".into()), None, None).unwrap();
    ticket_ready(&eng, P, d.id).unwrap();
    let t = eng.with_db(|db| db.ticket(P, d.id)).unwrap().unwrap();
    assert!(!t.proposed);
    assert_eq!(t.state, TicketState::Backlog);
    assert_eq!(t.title, "better idea");
    // Not a draft any more, and non-drafts are refused.
    assert!(ticket_ready(&eng, P, d.id).is_err());
    let plain = ticket_create(&eng, P, "plain", "", "", &[], false, "task", None).unwrap();
    assert!(!plain.proposed);
    assert!(ticket_ready(&eng, P, plain.id).is_err());
}

fn epic_dto_engine() -> (TicketEngine, tempfile::TempDir) {
    let (eng, wt) = engine(None);
    ticket_create(&eng, P, "Big", "", "", &[], false, "epic", None).unwrap();
    ticket_create(&eng, P, "A", "", "", &[], false, "task", Some(1)).unwrap();
    ticket_create(&eng, P, "B", "", "", &[], false, "task", Some(1)).unwrap();
    ticket_create(&eng, P, "Flat", "", "", &[], false, "task", None).unwrap();
    (eng, wt)
}

#[test]
fn dto_epic_counts_and_indexes() {
    let (eng, _wt) = epic_dto_engine();
    eng.with_db(|db| {
        db.transition(P, 3, |t| {
            t.state = TicketState::Done;
            Ok(vec![])
        })
    })
    .unwrap();
    let b = board_state(&eng, P).unwrap();
    let by = |id: u32| b.tickets.iter().find(|t| t.id == id).unwrap();
    let epic = by(1);
    assert_eq!(epic.kind, "epic");
    assert_eq!(epic.parent_id, None);
    assert_eq!(epic.subtask_ids, vec![2, 3]);
    assert_eq!(epic.subtasks_merged, 1);
    assert_eq!(epic.subtask_index, None);
    assert_eq!((by(2).parent_id, by(2).subtask_index), (Some(1), Some(1)));
    assert_eq!((by(3).parent_id, by(3).subtask_index), (Some(1), Some(2)));
    assert_eq!(by(2).kind, "task");
    assert!(by(2).subtask_ids.is_empty());
    let flat = by(4);
    assert_eq!((flat.parent_id, flat.subtask_index), (None, None));
    assert!(flat.subtask_ids.is_empty());
    let v = serde_json::to_value(epic).unwrap();
    assert_eq!(v["subtaskIds"], json!([2, 3]));
    assert_eq!(v["subtasksMerged"], 1);
    assert!(v["parentId"].is_null());
}

#[test]
fn create_command_with_parent() {
    let (eng, _wt) = engine(None);
    let epic = ticket_create(&eng, P, "Big", "", "", &[], false, "epic", None).unwrap();
    assert_eq!(epic.kind, "epic");
    let sub = ticket_create(&eng, P, "A", "", "", &[], false, "task", Some(epic.id)).unwrap();
    assert_eq!(sub.parent_id, Some(epic.id));
    assert_eq!(sub.subtask_index, Some(1));
    // Task 1 validation surfaces verbatim.
    let e = ticket_create(&eng, P, "B", "", "", &[], false, "task", Some(sub.id)).unwrap_err();
    assert_eq!(e.to_string(), "sub-tasks need an open epic as parent");
    let e = ticket_create(&eng, P, "C", "", "", &[], false, "bogus", None).unwrap_err();
    assert!(e.to_string().contains("bogus"), "{e}");
}

#[test]
fn drag_epic_to_backlog_resets_children() {
    if Command::new("git").arg("--version").output().is_err() {
        return;
    }
    let repo = tempfile::tempdir().unwrap();
    let r = repo.path().canonicalize().unwrap();
    run_git(&r, &["init", "-q", "-b", "main"]);
    std::fs::write(r.join("a.txt"), "a\n").unwrap();
    run_git(&r, &["add", "."]);
    run_git(&r, &["commit", "-q", "-m", "init"]);
    let (eng, _wt) = engine(Some(&r));
    eng.with_db(|db| {
        config::save_override(
            db,
            Some(P),
            &json!({"max_concurrent": 3, "auto_start": true}),
        )
    })
    .unwrap();
    ticket_create(&eng, P, "Big", "", "", &[], false, "epic", None).unwrap();
    ticket_create(&eng, P, "A", "", "", &[], false, "task", Some(1)).unwrap();
    ticket_create(&eng, P, "B", "", "", &[], false, "task", Some(1)).unwrap();
    eng.idle();
    let st = |id| eng.with_db(|db| db.ticket(P, id)).unwrap().unwrap();
    assert_eq!(st(1).state, TicketState::InProgress);
    assert_eq!(st(2).state, TicketState::InProgress);
    // Nothing may restart on its own once the cascade has run.
    eng.with_db(|db| config::save_override(db, Some(P), &json!({"auto_start": false})))
        .unwrap();
    ticket_move(&eng, P, 1, "backlog").unwrap();
    eng.idle();
    for id in [1, 2, 3] {
        assert_eq!(st(id).state, TicketState::Backlog, "T-{id}");
        assert!(eng.detail(P, id).unwrap().run.is_none(), "T-{id}");
    }
}

mod plan_edits {
    use super::*;
    use crate::tickets::plan::{plan_add_subtask, plan_ticket_update, ticket_plan_undo};
    use crate::tickets::{TicketKind, TicketState};

    fn backlog(eng: &TicketEngine, title: &str) -> u32 {
        eng.create(P, new_ticket(title)).unwrap().id
    }

    fn get(eng: &TicketEngine, id: u32) -> crate::tickets::Ticket {
        eng.with_db(|db| db.ticket(P, id)).unwrap().unwrap()
    }

    fn event(eng: &TicketEngine, id: u32, ev: i64) -> crate::tickets::EventRow {
        eng.with_db(|db| db.events(P, id))
            .unwrap()
            .into_iter()
            .find(|e| e.id == ev)
            .unwrap()
    }

    fn naming_flags(eng: &TicketEngine, id: u32) -> (bool, bool) {
        let b = board_state(eng, P)
            .unwrap()
            .tickets
            .into_iter()
            .find(|t| t.id == id)
            .unwrap()
            .naming;
        (b, ticket_detail(eng, P, id).unwrap().ticket.naming)
    }

    #[test]
    fn naming_until_renamed() {
        let (eng, _wt) = engine(None);
        let id = backlog(&eng, "First line");
        assert_eq!(naming_flags(&eng, id), (false, false));
        mark_naming(&eng, P, id).unwrap();
        assert_eq!(naming_flags(&eng, id), (true, true));
        plan_ticket_update(&eng, P, id, Some("Real name".into()), None, None).unwrap();
        assert_eq!(naming_flags(&eng, id), (false, false));
    }

    #[test]
    fn naming_clears_on_owner_rename() {
        let (eng, _wt) = engine(None);
        let id = backlog(&eng, "First line");
        mark_naming(&eng, P, id).unwrap();
        assert_eq!(naming_flags(&eng, id), (true, true));
        ticket_update(&eng, P, id, Some("Owner name".into()), None, None).unwrap();
        assert_eq!(naming_flags(&eng, id), (false, false));
    }

    #[test]
    fn plan_update_records_before_after() {
        let (eng, _wt) = engine(None);
        let id = backlog(&eng, "Old");
        let ev =
            plan_ticket_update(&eng, P, id, Some("New".into()), None, Some("- a".into())).unwrap();
        let t = get(&eng, id);
        assert_eq!((t.title.as_str(), t.acceptance.as_str()), ("New", "- a"));
        let e = event(&eng, id, ev);
        assert_eq!(e.kind, "plan_edit");
        assert_eq!(e.payload["before"]["title"], "Old");
        assert_eq!(e.payload["after"]["title"], "New");
        assert_eq!(e.payload["after"]["acceptance"], "- a");
        assert_eq!(e.payload["before"]["description"], "");
    }

    #[test]
    fn plan_update_refused_outside_backlog() {
        let (eng, _wt) = engine(None);
        let id = backlog(&eng, "Old");
        eng.with_db(|db| {
            db.transition(P, id, |t| {
                t.state = TicketState::InProgress;
                Ok(vec![])
            })
        })
        .unwrap();
        let err = plan_ticket_update(&eng, P, id, Some("New".into()), None, None).unwrap_err();
        assert_eq!(
            err.to_string(),
            format!("T-{id} is in_progress; planning edits stop once a ticket leaves Backlog")
        );
    }

    #[test]
    fn plan_subtask_turns_task_into_epic() {
        let (eng, _wt) = engine(None);
        let id = backlog(&eng, "Parent");
        let (sub, ev) = plan_add_subtask(
            &eng,
            P,
            id,
            "Child".into(),
            "d".into(),
            "- x".into(),
            &Default::default(),
        )
        .unwrap();
        assert_eq!(get(&eng, id).kind, TicketKind::Epic);
        let s = get(&eng, sub);
        assert_eq!((s.parent_id, s.title.as_str()), (Some(id), "Child"));
        let e = event(&eng, id, ev);
        assert_eq!(e.kind, "plan_subtask");
        assert_eq!(e.payload["id"], sub);
    }

    #[test]
    fn planned_sub_tasks_chain_and_a_bad_after_changes_nothing() {
        let (eng, _wt) = engine(None);
        let id = backlog(&eng, "Parent");
        let order = |v| crate::tickets::board_tools::Order::from_args(&v).unwrap();
        let add = |o| plan_add_subtask(&eng, P, id, "c".into(), "".into(), "".into(), &o);
        let err = add(order(serde_json::json!({"after": "T-9"}))).unwrap_err();
        assert_eq!(err.to_string(), "There is no T-9 on this board.");
        assert_eq!(get(&eng, id).kind, TicketKind::Task);
        let (a, _) = add(Default::default()).unwrap();
        let (b, _) = add(Default::default()).unwrap();
        let (c, _) = add(order(serde_json::json!({"parallel": true}))).unwrap();
        let (d, _) = add(order(serde_json::json!({"after": a}))).unwrap();
        let after: Vec<_> = [a, b, c, d].map(|n| get(&eng, n).starts_after).into();
        let a = vec![crate::tickets::Wait::Ticket(a)];
        assert_eq!(after, [vec![], a.clone(), vec![], a]);
    }

    #[test]
    fn undo_edit_restores() {
        let (eng, _wt) = engine(None);
        let id = backlog(&eng, "Old");
        let ev =
            plan_ticket_update(&eng, P, id, Some("New".into()), Some("desc".into()), None).unwrap();
        ticket_plan_undo(&eng, P, id, ev).unwrap();
        let t = get(&eng, id);
        assert_eq!((t.title.as_str(), t.description.as_str()), ("Old", ""));
        let evs = eng.with_db(|db| db.events(P, id)).unwrap();
        let last = evs.last().unwrap();
        assert_eq!(
            (last.kind.as_str(), &last.payload["event"]),
            ("plan_undone", &json!(ev))
        );
    }

    #[test]
    fn undo_edit_refuses_after_hand_edit() {
        let (eng, _wt) = engine(None);
        let id = backlog(&eng, "Old");
        let ev = plan_ticket_update(&eng, P, id, Some("New".into()), None, None).unwrap();
        ticket_update(&eng, P, id, Some("Mine".into()), None, None).unwrap();
        let err = ticket_plan_undo(&eng, P, id, ev).unwrap_err();
        assert_eq!(
            err.to_string(),
            format!("T-{id} changed since; undo it by hand")
        );
        assert_eq!(get(&eng, id).title, "Mine");
    }

    #[test]
    fn undo_keeps_hand_edits_to_other_fields() {
        let (eng, _wt) = engine(None);
        let id = backlog(&eng, "Old");
        let ev = plan_ticket_update(&eng, P, id, Some("New".into()), None, None).unwrap();
        ticket_update(&eng, P, id, None, Some("mine".into()), None).unwrap();
        ticket_plan_undo(&eng, P, id, ev).unwrap();
        let t = get(&eng, id);
        assert_eq!((t.title.as_str(), t.description.as_str()), ("Old", "mine"));
    }

    #[test]
    fn undo_subtask_deletes_it() {
        let (eng, _wt) = engine(None);
        let id = backlog(&eng, "Parent");
        let (sub, ev) = plan_add_subtask(
            &eng,
            P,
            id,
            "Child".into(),
            String::new(),
            String::new(),
            &Default::default(),
        )
        .unwrap();
        ticket_plan_undo(&eng, P, id, ev).unwrap();
        assert!(eng.with_db(|db| db.ticket(P, sub)).unwrap().is_none());
    }

    #[test]
    fn undo_of_the_only_subtask_turns_the_epic_back_into_a_task() {
        let (eng, _wt) = engine(None);
        let id = backlog(&eng, "Parent");
        let (_, ev) = plan_add_subtask(
            &eng,
            P,
            id,
            "Child".into(),
            String::new(),
            String::new(),
            &Default::default(),
        )
        .unwrap();
        ticket_plan_undo(&eng, P, id, ev).unwrap();
        assert_eq!(get(&eng, id).kind, TicketKind::Task);
    }

    #[test]
    fn undo_subtask_refuses_after_hand_edit() {
        let (eng, _wt) = engine(None);
        let id = backlog(&eng, "Parent");
        let (sub, ev) = plan_add_subtask(
            &eng,
            P,
            id,
            "Child".into(),
            String::new(),
            String::new(),
            &Default::default(),
        )
        .unwrap();
        ticket_update(&eng, P, sub, None, Some("mine".into()), None).unwrap();
        let err = ticket_plan_undo(&eng, P, id, ev).unwrap_err();
        assert_eq!(
            err.to_string(),
            format!("{} changed since; undo it by hand", get(&eng, sub).label())
        );
        assert!(eng.with_db(|db| db.ticket(P, sub)).unwrap().is_some());
    }

    #[test]
    fn undo_twice_refused() {
        let (eng, _wt) = engine(None);
        let id = backlog(&eng, "Old");
        let ev = plan_ticket_update(&eng, P, id, Some("New".into()), None, None).unwrap();
        ticket_plan_undo(&eng, P, id, ev).unwrap();
        assert_eq!(
            ticket_plan_undo(&eng, P, id, ev).unwrap_err().to_string(),
            "already undone"
        );
    }

    #[test]
    fn plan_call_ignores_other_ticket_ids() {
        use crate::acp_runtime::TicketTools;
        let (eng, _wt) = engine(None);
        let mine = backlog(&eng, "Mine");
        let other = backlog(&eng, "Other");
        eng.with_db(|db| db.set_plan_agent(P, mine, "planner"))
            .unwrap();
        eng.plan_call("planner", "plan_ticket_get", &json!({}))
            .unwrap();
        let out = eng
            .plan_call(
                "planner",
                "plan_ticket_update",
                &json!({"id": other, "title": "Hijack"}),
            )
            .unwrap();
        assert!(out.contains("(undo: event "), "{out}");
        assert_eq!(get(&eng, mine).title, "Hijack");
        assert_eq!(get(&eng, other).title, "Other");
        let got = eng
            .plan_call("planner", "plan_ticket_get", &json!({}))
            .unwrap();
        assert!(got.contains("Hijack"), "{got}");
        assert!(eng.is_planner_agent("planner"));
    }

    /// A Backlog ticket with a planner that calls plan tools as "planner".
    fn planned(eng: &TicketEngine, title: &str) -> u32 {
        let id = backlog(eng, title);
        eng.with_db(|db| db.set_plan_agent(P, id, "planner"))
            .unwrap();
        id
    }

    fn call(eng: &TicketEngine, tool: &str, args: serde_json::Value) -> Result<String, String> {
        use crate::acp_runtime::TicketTools;
        eng.plan_call("planner", tool, &args)
    }

    #[test]
    fn planner_edit_refused_after_owner_edit() {
        let (eng, _wt) = engine(None);
        let id = planned(&eng, "Snooze");
        call(&eng, "plan_ticket_get", json!({})).unwrap();
        ticket_update(&eng, P, id, None, Some("mine".into()), None).unwrap();
        let args = json!({"description": "theirs"});
        let err = call(&eng, "plan_ticket_update", args.clone()).unwrap_err();
        assert!(err.contains("The owner changed the description"), "{err}");
        assert!(err.contains("mine"), "{err}");
        assert_eq!(get(&eng, id).description, "mine");
        // It has seen the owner's words now.
        call(&eng, "plan_ticket_update", args).unwrap();
        assert_eq!(get(&eng, id).description, "theirs");
    }

    #[test]
    fn planner_sets_the_order_and_undo_restores_it() {
        let (eng, _wt) = engine(None);
        let first = backlog(&eng, "First");
        let id = planned(&eng, "Second");
        call(&eng, "plan_ticket_get", json!({})).unwrap();
        let after = json!({"after": format!("T-{first}")});
        let out = call(&eng, "plan_ticket_update", after).unwrap();
        assert!(out.contains(&format!("starts after T-{first}.")), "{out}");
        assert_eq!(
            get(&eng, id).starts_after,
            [crate::tickets::Wait::Ticket(first)]
        );
        let got = call(&eng, "plan_ticket_get", json!({})).unwrap();
        assert!(got.contains(&format!("starts after T-{first}.")), "{got}");
        let ev = eng
            .with_db(|db| db.events(P, id))
            .unwrap()
            .into_iter()
            .rfind(|e| e.kind == "plan_edit")
            .unwrap()
            .id;
        ticket_plan_undo(&eng, P, id, ev).unwrap();
        assert_eq!(get(&eng, id).starts_after, []);
    }

    #[test]
    fn planner_edit_of_other_field_allowed() {
        let (eng, _wt) = engine(None);
        let id = planned(&eng, "Snooze");
        call(&eng, "plan_ticket_get", json!({})).unwrap();
        ticket_update(&eng, P, id, None, Some("mine".into()), None).unwrap();
        call(&eng, "plan_ticket_update", json!({"acceptance": "- a"})).unwrap();
        let t = get(&eng, id);
        assert_eq!(
            (t.description.as_str(), t.acceptance.as_str()),
            ("mine", "- a")
        );
        // That edit did not show it the owner's description.
        let err = call(&eng, "plan_ticket_update", json!({"description": "x"})).unwrap_err();
        assert!(err.contains("mine"), "{err}");
    }

    #[test]
    fn planner_edit_without_a_read_is_refused_once() {
        let (eng, _wt) = engine(None);
        let id = planned(&eng, "Snooze a toast");
        let args = json!({"title": "New"});
        let err = call(&eng, "plan_ticket_update", args.clone()).unwrap_err();
        assert!(err.contains("Snooze a toast"), "{err}");
        call(&eng, "plan_ticket_update", args).unwrap();
        assert_eq!(get(&eng, id).title, "New");
    }

    #[test]
    fn planner_may_edit_its_own_text_twice() {
        let (eng, _wt) = engine(None);
        let id = planned(&eng, "Snooze");
        call(&eng, "plan_ticket_get", json!({})).unwrap();
        for text in ["one", "two"] {
            call(&eng, "plan_ticket_update", json!({"description": text})).unwrap();
        }
        assert_eq!(get(&eng, id).description, "two");
    }

    #[test]
    fn ticket_get_says_who_titled_it() {
        let (eng, _wt) = engine(None);
        let id = planned(&eng, "First line");
        mark_naming(&eng, P, id).unwrap();
        let got = call(&eng, "plan_ticket_get", json!({})).unwrap();
        assert!(got.contains("Title: stopgap, replace it"), "{got}");
        ticket_update(&eng, P, id, Some("Owner name".into()), None, None).unwrap();
        let got = call(&eng, "plan_ticket_get", json!({})).unwrap();
        assert!(
            got.contains("Title: the owner's, keep it unless they ask"),
            "{got}"
        );
    }

    #[test]
    fn plan_call_from_non_planner_errors() {
        use crate::acp_runtime::TicketTools;
        let (eng, _wt) = engine(None);
        backlog(&eng, "Mine");
        assert!(eng
            .plan_call("stranger", "plan_ticket_get", &json!({}))
            .is_err());
        assert!(!eng.is_planner_agent("stranger"));
    }

    #[test]
    fn detail_names_the_planning_chat() {
        let (eng, _wt) = engine(None);
        let id = backlog(&eng, "Mine");
        let none = serde_json::to_value(ticket_detail(&eng, P, id).unwrap()).unwrap();
        assert_eq!(none["planAgent"], json!(null));
        eng.with_db(|db| db.set_plan_agent(P, id, "planner"))
            .unwrap();
        let d = serde_json::to_value(ticket_detail(&eng, P, id).unwrap()).unwrap();
        assert_eq!(d["planAgent"], "planner");
    }
}

mod plan_steps {
    use super::*;
    use crate::tickets::plan::{
        plan_add_step, plan_add_subtask, plan_remove_step, plan_save_design, plan_save_steps,
        plan_update_step, reset_plan, ticket_pick_model, ticket_plan_undo, StepInput, StepPatch,
    };
    use crate::tickets::{ModelPick, ModelTier, PickedBy, StepStatus, TicketKind, TicketState};

    /// A project folder that is a git repo holding `src/a.rs`. A repo, so the
    /// worker a start spawns succeeds: in a plain folder it blocks the ticket at
    /// some point during the test.
    fn project_repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::write(dir.path().join("src/a.rs"), "").unwrap();
        run_git(dir.path(), &["init", "-q", "-b", "main"]);
        run_git(dir.path(), &["add", "."]);
        run_git(dir.path(), &["commit", "-q", "-m", "init"]);
        dir
    }

    /// An engine whose project folder is a `project_repo`.
    fn setup() -> (TicketEngine, tempfile::TempDir, tempfile::TempDir, u32) {
        let dir = project_repo();
        let (eng, wt) = engine(Some(dir.path()));
        let id = eng.create(P, new_ticket("T")).unwrap().id;
        (eng, wt, dir, id)
    }

    fn step(title: &str, files: &[&str], new_files: &[&str]) -> StepInput {
        StepInput {
            title: title.into(),
            files: files.iter().map(|s| s.to_string()).collect(),
            new_files: new_files.iter().map(|s| s.to_string()).collect(),
            change: "c".into(),
            check: "k".into(),
            sub: None,
        }
    }

    fn get(eng: &TicketEngine, id: u32) -> crate::tickets::Ticket {
        eng.with_db(|db| db.ticket(P, id)).unwrap().unwrap()
    }

    fn event(eng: &TicketEngine, id: u32, ev: i64) -> crate::tickets::EventRow {
        eng.with_db(|db| db.events(P, id))
            .unwrap()
            .into_iter()
            .find(|e| e.id == ev)
            .unwrap()
    }

    fn planner(eng: &TicketEngine, id: u32) {
        eng.with_db(|db| db.set_plan_agent(P, id, "planner"))
            .unwrap();
    }

    fn pick_call(eng: &TicketEngine, args: serde_json::Value) -> Result<String, String> {
        use crate::acp_runtime::TicketTools;
        eng.plan_call("planner", "plan_pick_model", &args)
    }

    fn pick_events(eng: &TicketEngine, id: u32) -> usize {
        eng.with_db(|db| db.events(P, id))
            .unwrap()
            .iter()
            .filter(|e| e.kind == "model_picked")
            .count()
    }

    fn set_state(eng: &TicketEngine, id: u32, state: TicketState, approved: Option<u64>) {
        eng.with_db(|db| {
            db.transition(P, id, |t| {
                t.state = state;
                t.plan_approved_ms = approved;
                Ok(vec![])
            })
        })
        .unwrap();
    }

    fn pick(tier: ModelTier, reason: &str, by: PickedBy) -> Option<ModelPick> {
        Some(ModelPick {
            tier,
            reason: reason.into(),
            by,
        })
    }

    #[test]
    fn planner_pick_is_saved() {
        let (eng, _wt, _d, id) = setup();
        planner(&eng, id);
        let out = pick_call(
            &eng,
            json!({"tier": "stronger", "reason": "Changes merging."}),
        )
        .unwrap();
        assert!(out.contains("starts on the stronger model"), "{out}");
        assert_eq!(
            get(&eng, id).model_pick,
            pick(ModelTier::Stronger, "Changes merging.", PickedBy::Planner)
        );
        assert_eq!(pick_events(&eng, id), 1);
        use crate::acp_runtime::TicketTools;
        let got = eng
            .plan_call("planner", "plan_ticket_get", &json!({}))
            .unwrap();
        assert!(got.contains("Model pick: stronger"), "{got}");
        let err = pick_call(&eng, json!({"tier": "opus", "reason": "r"})).unwrap_err();
        assert!(err.contains("base") && err.contains("stronger"), "{err}");
    }

    #[test]
    fn owner_pick_beats_a_later_plan() {
        use crate::acp_runtime::TicketTools;
        let (eng, _wt, _d, id) = setup();
        planner(&eng, id);
        ticket_pick_model(&eng, P, id, ModelTier::Stronger).unwrap();
        let out = pick_call(&eng, json!({"tier": "base", "reason": "Small."})).unwrap();
        assert!(out.contains("The owner picked"), "{out}");
        let steps = json!([{"title": "a", "files": ["src/a.rs"], "change": "c", "check": "k"}]);
        eng.plan_call("planner", "plan_save_steps", &json!({"steps": steps}))
            .unwrap();
        assert_eq!(
            get(&eng, id).model_pick,
            pick(ModelTier::Stronger, "", PickedBy::Owner)
        );
        assert_eq!(pick_events(&eng, id), 1);
    }

    #[test]
    fn owner_pick_survives_a_reset() {
        let (eng, _wt, _d, id) = setup();
        ticket_pick_model(&eng, P, id, ModelTier::Stronger).unwrap();
        eng.with_db(|db| reset_plan(db, P, id)).unwrap();
        assert_eq!(
            get(&eng, id).model_pick,
            pick(ModelTier::Stronger, "", PickedBy::Owner)
        );
    }

    #[test]
    fn owner_pick_is_refused_after_the_start() {
        let (eng, _wt, _d, id) = setup();
        set_state(&eng, id, TicketState::InProgress, None);
        assert!(ticket_pick_model(&eng, P, id, ModelTier::Stronger).is_err());
        assert_eq!(get(&eng, id).model_pick, None);
    }

    #[test]
    fn owner_pick_works_on_an_approved_waiting_ticket() {
        let (eng, _wt, _d, id) = setup();
        planner(&eng, id);
        set_state(&eng, id, TicketState::Backlog, Some(1));
        ticket_pick_model(&eng, P, id, ModelTier::Base).unwrap();
        assert_eq!(
            get(&eng, id).model_pick,
            pick(ModelTier::Base, "", PickedBy::Owner)
        );
        // The planner's edits have stopped there.
        assert!(pick_call(&eng, json!({"tier": "base", "reason": "r"})).is_err());
    }

    #[test]
    fn pick_for_a_sub_task() {
        let (eng, _wt, _d, id) = setup();
        planner(&eng, id);
        let other = eng.create(P, new_ticket("Other")).unwrap().id;
        let (sub, _) = plan_add_subtask(
            &eng,
            P,
            id,
            "Part".into(),
            String::new(),
            String::new(),
            &Default::default(),
        )
        .unwrap();
        pick_call(
            &eng,
            json!({"tier": "stronger", "reason": "Restarts.", "sub": sub}),
        )
        .unwrap();
        assert_eq!(
            get(&eng, sub).model_pick,
            pick(ModelTier::Stronger, "Restarts.", PickedBy::Planner)
        );
        assert_eq!(get(&eng, id).model_pick, None);
        let not_a_child = json!({"tier": "base", "reason": "r", "sub": other});
        assert!(pick_call(&eng, not_a_child).is_err());
        assert!(pick_call(&eng, json!({"tier": "base", "reason": "r"})).is_err());
        assert!(ticket_pick_model(&eng, P, id, ModelTier::Base).is_err());
        assert_eq!(get(&eng, id).model_pick, None);
    }

    #[test]
    fn pick_needs_a_one_line_reason() {
        let (eng, _wt, _d, id) = setup();
        planner(&eng, id);
        assert!(pick_call(&eng, json!({"tier": "base", "reason": " \n "})).is_err());
        assert!(pick_call(&eng, json!({"tier": "base"})).is_err());
        assert_eq!(get(&eng, id).model_pick, None);
        pick_call(&eng, json!({"tier": "base", "reason": "One\r\ntwo\n"})).unwrap();
        assert_eq!(get(&eng, id).model_pick.unwrap().reason, "One two");
    }

    #[test]
    fn save_steps_reminds_when_a_pick_is_missing() {
        use crate::acp_runtime::TicketTools;
        let (eng, _wt, _d, id) = setup();
        planner(&eng, id);
        let save = |sub: Option<u32>| {
            let steps = json!([{
                "title": "a", "files": ["src/a.rs"], "change": "c", "check": "k", "sub": sub
            }]);
            eng.plan_call("planner", "plan_save_steps", &json!({"steps": steps}))
                .unwrap()
        };
        let set = |v: serde_json::Value| {
            eng.with_db(|db| config::save_override(db, Some(P), &v))
                .unwrap()
        };
        assert!(!save(None).contains("plan_pick_model"), "advisor off");
        set(json!({"advisor_enabled": true, "advisor_planner_picks": false}));
        assert!(!save(None).contains("plan_pick_model"), "picks off");
        set(json!({"advisor_planner_picks": true}));
        assert!(save(None).contains("plan_pick_model"));
        pick_call(&eng, json!({"tier": "base", "reason": "Small."})).unwrap();
        assert!(!save(None).contains("plan_pick_model"), "picked");
        let (sub, _) = plan_add_subtask(
            &eng,
            P,
            id,
            "Part".into(),
            String::new(),
            String::new(),
            &Default::default(),
        )
        .unwrap();
        assert!(save(Some(sub)).contains("plan_pick_model"));
        pick_call(
            &eng,
            json!({"tier": "base", "reason": "Small.", "sub": sub}),
        )
        .unwrap();
        assert!(!save(Some(sub)).contains("plan_pick_model"));
    }

    #[test]
    fn model_pick_is_sent_only_while_it_can_change() {
        use crate::tickets::commands::{board_state, ticket_detail};
        let (eng, _wt, _d, id) = setup();
        let sent = || {
            let one = ticket_detail(&eng, P, id).unwrap().ticket.model_pick;
            let listed = board_state(&eng, P)
                .unwrap()
                .tickets
                .into_iter()
                .find(|t| t.id == id)
                .unwrap()
                .model_pick;
            assert_eq!(one, listed);
            one
        };
        let set = |v: serde_json::Value| {
            eng.with_db(|db| config::save_override(db, Some(P), &v))
                .unwrap()
        };
        assert_eq!(sent(), None, "advisor off");
        set(json!({"advisor_enabled": true}));
        let none = sent().expect("sent without a pick");
        assert_eq!(
            (none.tier.as_str(), none.by.clone(), none.reason.as_str()),
            ("base", None, "")
        );
        assert_eq!(none.base, "claude-sonnet-5-5");
        assert_eq!(none.stronger, "claude-opus-5-5");
        ticket_pick_model(&eng, P, id, ModelTier::Stronger).unwrap();
        set_state(&eng, id, TicketState::Backlog, Some(1));
        let owned = sent().expect("approved and waiting");
        assert_eq!(
            (owned.tier.as_str(), owned.by.as_deref()),
            ("stronger", Some("owner"))
        );
        set(json!({"advisor_planner_picks": false}));
        assert_eq!(sent(), None, "setting off");
        set(json!({"advisor_planner_picks": true, "advisor_base_model": "claude-opus-5-5"}));
        assert_eq!(sent(), None, "one model, nothing to pick");
        set(json!({"advisor_base_model": "claude-sonnet-5-5"}));
        set_state(&eng, id, TicketState::InProgress, Some(1));
        assert_eq!(sent(), None, "started");
        set_state(&eng, id, TicketState::Backlog, None);
        eng.with_db(|db| db.set_kind(P, id, TicketKind::Epic))
            .unwrap();
        assert_eq!(sent(), None, "epic");
    }

    #[test]
    fn save_design_records_before_after() {
        let (eng, _wt, _d, id) = setup();
        plan_save_design(&eng, P, id, "one".into()).unwrap();
        let ev = plan_save_design(&eng, P, id, "two".into()).unwrap();
        assert_eq!(get(&eng, id).design, "two");
        let e = event(&eng, id, ev);
        assert_eq!(e.kind, "plan_design");
        assert_eq!(e.payload, json!({"before": "one", "after": "two"}));
    }

    #[test]
    fn plan_call_save_steps_ignores_other_ids() {
        use crate::acp_runtime::TicketTools;
        let (eng, _wt, _d, mine) = setup();
        let other = eng.create(P, new_ticket("Other")).unwrap().id;
        eng.with_db(|db| db.set_plan_agent(P, mine, "planner"))
            .unwrap();
        let steps = json!([{
            "title": "a", "files": ["src/a.rs"], "change": "c", "check": "k"
        }]);
        let out = eng
            .plan_call(
                "planner",
                "plan_save_steps",
                &json!({"id": other, "steps": steps}),
            )
            .unwrap();
        assert!(out.contains("(undo: event "), "{out}");
        assert_eq!(get(&eng, mine).plan.len(), 1);
        assert!(get(&eng, other).plan.is_empty());
        let out = eng
            .plan_call(
                "planner",
                "plan_save_design",
                &json!({"id": other, "markdown": "D"}),
            )
            .unwrap();
        assert!(out.contains("(undo: event "), "{out}");
        assert_eq!(get(&eng, mine).design, "D");
        assert_eq!(get(&eng, other).design, "");
        // A plan error goes back to the planner unchanged.
        let bad = json!([{"title": "b", "files": ["src/nope.rs"], "change": "c", "check": "k"}]);
        assert_eq!(
            eng.plan_call("planner", "plan_save_steps", &json!({"steps": bad}))
                .unwrap_err(),
            "step 1: src/nope.rs does not exist in the project; read the code and use a real path, or mark it new"
        );
        // Malformed steps are an error, not a silent empty plan.
        assert!(eng
            .plan_call("planner", "plan_save_steps", &json!({"steps": "x"}))
            .is_err());
        // The design and numbered steps show in plan_ticket_get.
        let got = eng
            .plan_call("planner", "plan_ticket_get", &json!({}))
            .unwrap();
        assert!(got.contains("Design:\nD"), "{got}");
        assert!(got.contains("1. a"), "{got}");
    }

    #[test]
    fn plan_save_mock_writes_file() {
        use crate::acp_runtime::TicketTools;
        let (eng, _wt, _d, id) = setup();
        eng.with_db(|db| db.set_plan_agent(P, id, "planner"))
            .unwrap();
        let out = eng
            .plan_call("planner", "plan_save_mock", &json!({"html": "<p>x</p>"}))
            .unwrap();
        assert!(out.contains(&format!("T-{id}.html")), "{out}");
        let path = crate::tickets::plan::mock_path(&eng.host().mocks_root(), P, id);
        assert_eq!(std::fs::read_to_string(path).unwrap(), "<p>x</p>");
        let evs = eng.with_db(|db| db.events(P, id)).unwrap();
        assert!(evs.iter().any(|e| e.kind == "plan_mock"));
    }

    #[test]
    fn detail_mock_path_follows_save() {
        let (eng, _wt, _d, id) = setup();
        assert_eq!(ticket_detail(&eng, P, id).unwrap().ticket.mock_path, None);
        assert!(ticket_mock_path(&eng, P, id).is_err());
        let path = crate::tickets::plan::plan_save_mock(&eng, P, id, "<p>x</p>".into()).unwrap();
        assert_eq!(
            ticket_detail(&eng, P, id).unwrap().ticket.mock_path,
            Some(path.to_string_lossy().into_owned())
        );
        assert_eq!(ticket_mock_path(&eng, P, id).unwrap(), path);
    }

    #[test]
    fn plan_save_mock_overwrites() {
        let (eng, _wt, _d, id) = setup();
        let a = crate::tickets::plan::plan_save_mock(&eng, P, id, "one".into()).unwrap();
        let b = crate::tickets::plan::plan_save_mock(&eng, P, id, "two".into()).unwrap();
        assert_eq!(a, b);
        assert_eq!(std::fs::read_to_string(b).unwrap(), "two");
    }

    #[test]
    fn plan_save_mock_needs_html() {
        use crate::acp_runtime::TicketTools;
        let (eng, _wt, _d, id) = setup();
        eng.with_db(|db| db.set_plan_agent(P, id, "planner"))
            .unwrap();
        assert_eq!(
            eng.plan_call("planner", "plan_save_mock", &json!({}))
                .unwrap_err(),
            "plan_save_mock needs html"
        );
    }

    #[test]
    fn plan_call_save_design_needs_markdown() {
        use crate::acp_runtime::TicketTools;
        let (eng, _wt, _d, id) = setup();
        eng.with_db(|db| db.set_plan_agent(P, id, "planner"))
            .unwrap();
        plan_save_design(&eng, P, id, "keep".into()).unwrap();
        assert_eq!(
            eng.plan_call("planner", "plan_save_design", &json!({}))
                .unwrap_err(),
            "plan_save_design needs markdown"
        );
        assert_eq!(get(&eng, id).design, "keep");
    }

    #[test]
    fn plan_ticket_get_shows_step_sub_task() {
        use crate::acp_runtime::TicketTools;
        let (eng, _wt, _d, id) = setup();
        eng.with_db(|db| db.set_plan_agent(P, id, "planner"))
            .unwrap();
        let sub = eng
            .plan_call("planner", "plan_add_subtask", &json!({"title": "Part"}))
            .unwrap();
        let sub: u32 = sub
            .split("T-")
            .nth(1)
            .unwrap()
            .split(' ')
            .next()
            .unwrap()
            .parse()
            .unwrap();
        let steps = json!([
            {"title": "own", "files": ["src/a.rs"], "change": "c", "check": "k", "sub": sub},
            {"title": "loose", "files": ["src/a.rs"], "change": "c", "check": "k"}
        ]);
        eng.plan_call("planner", "plan_save_steps", &json!({"steps": steps}))
            .unwrap();
        let got = eng
            .plan_call("planner", "plan_ticket_get", &json!({}))
            .unwrap();
        assert!(got.contains(&format!("1. [T-{sub}] own")), "{got}");
        assert!(got.contains("\n2. loose\n"), "{got}");
    }

    #[test]
    fn save_steps_numbers_from_one() {
        let (eng, _wt, _d, id) = setup();
        let ev = plan_save_steps(
            &eng,
            P,
            id,
            vec![step("a", &["src/a.rs"], &[]), step("b", &["src/a.rs"], &[])],
        )
        .unwrap();
        let plan = get(&eng, id).plan;
        assert_eq!(plan.iter().map(|s| s.n).collect::<Vec<_>>(), [1, 2]);
        assert!(plan.iter().all(|s| s.status == StepStatus::Todo));
        let e = event(&eng, id, ev);
        assert_eq!(e.kind, "plan_steps");
        assert_eq!(e.payload["before"], json!([]));
        assert_eq!(e.payload["after"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn save_steps_refuses_missing_file() {
        let (eng, _wt, _d, id) = setup();
        let err = plan_save_steps(
            &eng,
            P,
            id,
            vec![
                step("a", &["src/a.rs"], &[]),
                step("b", &["src/nope.rs"], &[]),
            ],
        )
        .unwrap_err();
        assert_eq!(
            err.to_string(),
            "step 2: src/nope.rs does not exist in the project; read the code and use a real path, or mark it new"
        );
        assert!(get(&eng, id).plan.is_empty());
    }

    #[test]
    fn save_steps_allows_new_file_in_existing_dir() {
        let (eng, _wt, _d, id) = setup();
        plan_save_steps(
            &eng,
            P,
            id,
            vec![step("a", &["src/a.rs", "src/b.rs"], &["src/b.rs"])],
        )
        .unwrap();
        let err = plan_save_steps(&eng, P, id, vec![step("a", &[], &["nodir/b.rs"])]).unwrap_err();
        assert!(err
            .to_string()
            .starts_with("step 1: nodir/b.rs does not exist"));
    }

    #[test]
    fn save_steps_refuses_escaping_paths() {
        let (eng, _wt, _d, id) = setup();
        for p in ["../x", "/etc/passwd", "src/../../x"] {
            let err = plan_save_steps(&eng, P, id, vec![step("a", &[p], &[])]).unwrap_err();
            assert_eq!(
                err.to_string(),
                format!("step 1: {p} is outside the project")
            );
            let err = plan_save_steps(&eng, P, id, vec![step("a", &[], &[p])]).unwrap_err();
            assert_eq!(
                err.to_string(),
                format!("step 1: {p} is outside the project")
            );
        }
        #[cfg(unix)]
        {
            let (eng, _wt, d, id) = setup();
            std::os::unix::fs::symlink("/etc", d.path().join("link")).unwrap();
            let err =
                plan_save_steps(&eng, P, id, vec![step("a", &["link/hosts"], &[])]).unwrap_err();
            assert_eq!(err.to_string(), "step 1: link/hosts is outside the project");
        }
    }

    #[test]
    fn save_steps_refuses_empty_and_dot_paths() {
        let (eng, _wt, _d, id) = setup();
        for p in ["", ".", "src/.."] {
            for (files, new) in [(vec![p], vec![]), (vec![], vec![p])] {
                let err = plan_save_steps(&eng, P, id, vec![step("a", &files, &new)]).unwrap_err();
                assert_eq!(
                    err.to_string(),
                    format!("step 1: {p} does not exist in the project; read the code and use a real path, or mark it new")
                );
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn save_steps_refuses_new_file_symlinked_out() {
        let (eng, _wt, d, id) = setup();
        std::os::unix::fs::symlink("/nonexistent-out/x", d.path().join("dangling")).unwrap();
        std::os::unix::fs::symlink("/etc/hosts", d.path().join("live")).unwrap();
        for p in ["dangling", "live"] {
            let err = plan_save_steps(&eng, P, id, vec![step("a", &[p], &[p])]).unwrap_err();
            assert_eq!(
                err.to_string(),
                format!("step 1: {p} is outside the project")
            );
        }
    }

    #[test]
    fn save_steps_refuses_foreign_sub() {
        let (eng, _wt, _d, id) = setup();
        let other = eng.create(P, new_ticket("other")).unwrap().id;
        let mut s = step("a", &["src/a.rs"], &[]);
        s.sub = Some(other);
        let err = plan_save_steps(&eng, P, id, vec![s]).unwrap_err();
        assert_eq!(
            err.to_string(),
            format!("step 1: T-{other} is not a sub-task of T-{id}")
        );
    }

    #[test]
    fn undo_steps_restores_previous_plan() {
        let (eng, _wt, _d, id) = setup();
        plan_save_steps(&eng, P, id, vec![step("a", &["src/a.rs"], &[])]).unwrap();
        let ev = plan_save_steps(&eng, P, id, vec![step("b", &["src/a.rs"], &[])]).unwrap();
        ticket_plan_undo(&eng, P, id, ev).unwrap();
        assert_eq!(get(&eng, id).plan[0].title, "a");
        // Changed since: undo of the first save is refused.
        let ev1 = plan_save_steps(&eng, P, id, vec![step("c", &["src/a.rs"], &[])]).unwrap();
        plan_save_steps(&eng, P, id, vec![step("d", &["src/a.rs"], &[])]).unwrap();
        let err = ticket_plan_undo(&eng, P, id, ev1).unwrap_err();
        assert_eq!(
            err.to_string(),
            format!("T-{id} changed since; undo it by hand")
        );
    }

    #[test]
    fn undo_design_restores_previous_design() {
        let (eng, _wt, _d, id) = setup();
        plan_save_design(&eng, P, id, "one".into()).unwrap();
        let ev = plan_save_design(&eng, P, id, "two".into()).unwrap();
        ticket_plan_undo(&eng, P, id, ev).unwrap();
        assert_eq!(get(&eng, id).design, "one");
    }

    #[test]
    fn save_refused_outside_backlog() {
        let (eng, _wt, _d, id) = setup();
        eng.with_db(|db| {
            db.transition(P, id, |t| {
                t.state = TicketState::InProgress;
                Ok(vec![])
            })
        })
        .unwrap();
        let want =
            format!("T-{id} is in_progress; planning edits stop once a ticket leaves Backlog");
        let err = plan_save_design(&eng, P, id, "d".into()).unwrap_err();
        assert_eq!(err.to_string(), want);
        let err = plan_save_steps(&eng, P, id, vec![step("a", &["src/a.rs"], &[])]).unwrap_err();
        assert_eq!(err.to_string(), want);
    }

    fn ready(eng: &TicketEngine, id: u32) {
        plan_save_design(eng, P, id, "the design".into()).unwrap();
        plan_save_steps(eng, P, id, vec![step("a", &["src/a.rs"], &[])]).unwrap();
    }

    #[test]
    fn approve_needs_design_and_steps() {
        use crate::tickets::plan::ticket_plan_approve;
        let (eng, _wt, _d, id) = setup();
        let err = ticket_plan_approve(&eng, P, id).unwrap_err();
        assert_eq!(err.to_string(), format!("T-{id} has no design yet"));
        plan_save_design(&eng, P, id, "d".into()).unwrap();
        let err = ticket_plan_approve(&eng, P, id).unwrap_err();
        assert_eq!(err.to_string(), format!("T-{id} has no plan steps yet"));
    }

    #[test]
    fn approving_a_parked_subtask_before_its_epic_starts_releases_it() {
        use crate::tickets::plan::ticket_plan_approve;
        let (eng, _fake, _wt, _d, id) = setup_fake(json!({}));
        eng.with_db(|db| db.set_kind(P, id, TicketKind::Epic))
            .unwrap();
        let mut a = new_ticket("A");
        a.parent_id = Some(id);
        a.proposed = true;
        let a = eng.create(P, a).unwrap().id;
        ready(&eng, a);
        ticket_plan_approve(&eng, P, a).unwrap();
        let t = get(&eng, a);
        assert_eq!(t.state, TicketState::Backlog);
        assert!(t.plan_approved_ms.is_some());
        assert!(!t.proposed);
    }

    #[test]
    fn refused_start_of_an_approved_subtask_keeps_its_order() {
        use crate::tickets::plan::ticket_plan_approve;
        let (eng, _fake, _wt, _d, id) = setup_fake(json!({}));
        eng.with_db(|db| db.set_kind(P, id, TicketKind::Epic))
            .unwrap();
        let mut a = new_ticket("A");
        a.parent_id = Some(id);
        let a = eng.create(P, a).unwrap().id;
        let mut b = new_ticket("B");
        b.parent_id = Some(id);
        b.starts_after = vec![crate::tickets::Wait::Ticket(a)];
        let b = eng.create(P, b).unwrap().id;
        ready(&eng, b);
        ticket_plan_approve(&eng, P, b).unwrap();
        eng.with_db(|db| {
            db.transition(P, b, |t| {
                t.proposed = true;
                Ok(vec![])
            })
        })
        .unwrap();
        let events = eng.with_db(|db| db.events(P, b)).unwrap();

        ticket_start(&eng, P, b).unwrap();
        let t = get(&eng, b);
        assert_eq!(t.state, TicketState::Backlog);
        assert!(!t.proposed);
        assert_eq!(t.starts_after, [crate::tickets::Wait::Ticket(a)]);
        assert_eq!(eng.with_db(|db| db.events(P, b)).unwrap(), events);
    }

    #[test]
    fn approve_starts_ticket() {
        use crate::tickets::plan::ticket_plan_approve;
        let (eng, _wt, _d, id) = setup();
        ready(&eng, id);
        ticket_plan_approve(&eng, P, id).unwrap();
        let t = get(&eng, id);
        assert_eq!(t.state, TicketState::InProgress);
        assert!(t.plan_approved_ms.is_some());
        let ev = eng.with_db(|db| db.events(P, id)).unwrap();
        let e = ev.iter().find(|e| e.kind == "plan_approved").unwrap();
        assert_eq!(e.payload, json!({"steps": 1}));
    }

    #[test]
    fn start_refuses_a_planned_ticket_until_it_is_approved() {
        use crate::tickets::plan::ticket_plan_approve;
        let (eng, _wt, _d, id) = setup();
        ready(&eng, id);
        let err = ticket_start(&eng, P, id).unwrap_err();
        assert_eq!(
            err.to_string(),
            format!("T-{id} has a plan; approve it to start")
        );
        assert_eq!(get(&eng, id).state, TicketState::Backlog);
        // Approving sets the approval first, so its own start goes through.
        ticket_plan_approve(&eng, P, id).unwrap();
        assert_eq!(get(&eng, id).state, TicketState::InProgress);
    }

    #[test]
    fn approve_epic_copies_steps_to_subtasks() {
        use crate::tickets::plan::{plan_add_subtask, ticket_plan_approve};
        let (eng, _wt, _d, id) = setup();
        let (sub, _) = plan_add_subtask(
            &eng,
            P,
            id,
            "s".into(),
            "".into(),
            "".into(),
            &Default::default(),
        )
        .unwrap();
        plan_save_design(&eng, P, id, "d".into()).unwrap();
        let mut own = step("own", &["src/a.rs"], &[]);
        own.sub = Some(sub);
        plan_save_steps(&eng, P, id, vec![step("loose", &["src/a.rs"], &[]), own]).unwrap();
        ticket_plan_approve(&eng, P, id).unwrap();
        let s = get(&eng, sub);
        assert_eq!(s.plan.len(), 1);
        assert_eq!(s.plan[0].n, 2);
        assert_eq!(s.plan[0].title, "own");
        assert!(s.plan_approved_ms.is_some());
        let e = get(&eng, id);
        assert!(e.plan.iter().any(|p| p.sub.is_none() && p.n == 1));
    }

    #[test]
    fn approve_refuses_step_for_missing_subtask() {
        use crate::tickets::plan::{plan_add_subtask, ticket_plan_approve};
        let (eng, _wt, _d, id) = setup();
        let (sub, _) = plan_add_subtask(
            &eng,
            P,
            id,
            "s".into(),
            "".into(),
            "".into(),
            &Default::default(),
        )
        .unwrap();
        plan_save_design(&eng, P, id, "d".into()).unwrap();
        let mut own = step("own", &["src/a.rs"], &[]);
        own.sub = Some(sub);
        plan_save_steps(&eng, P, id, vec![own]).unwrap();
        eng.delete(P, sub).unwrap();
        let err = ticket_plan_approve(&eng, P, id).unwrap_err();
        assert_eq!(
            err.to_string(),
            format!("step 1: sub-task T-{sub} no longer exists")
        );
        assert_eq!(get(&eng, id).state, TicketState::Backlog);
        assert!(get(&eng, id).plan_approved_ms.is_none());
    }

    #[test]
    fn save_after_approve_is_refused() {
        use crate::tickets::plan::ticket_plan_approve;
        let (eng, _wt, _d, id) = setup();
        ready(&eng, id);
        ticket_plan_approve(&eng, P, id).unwrap();
        assert!(plan_save_design(&eng, P, id, "x".into()).is_err());
        assert!(plan_save_steps(&eng, P, id, vec![step("a", &["src/a.rs"], &[])]).is_err());
    }

    /// A plan of steps a, b, c on `src/a.rs`.
    fn abc(eng: &TicketEngine, id: u32) {
        let steps = ["a", "b", "c"]
            .iter()
            .map(|t| step(t, &["src/a.rs"], &[]))
            .collect();
        plan_save_steps(eng, P, id, steps).unwrap();
    }

    fn titles(eng: &TicketEngine, id: u32) -> Vec<String> {
        get(eng, id).plan.into_iter().map(|s| s.title).collect()
    }

    fn numbers(eng: &TicketEngine, id: u32) -> Vec<u32> {
        get(eng, id).plan.iter().map(|s| s.n).collect()
    }

    #[test]
    fn add_step_inserts_and_renumbers() {
        let (eng, _wt, _d, id) = setup();
        abc(&eng, id);
        let ev = plan_add_step(&eng, P, id, 1, step("x", &["src/a.rs"], &[])).unwrap();
        assert_eq!(titles(&eng, id), ["a", "x", "b", "c"]);
        assert_eq!(numbers(&eng, id), [1, 2, 3, 4]);
        assert!(get(&eng, id)
            .plan
            .iter()
            .all(|s| s.status == StepStatus::Todo));
        let e = event(&eng, id, ev);
        assert_eq!(e.kind, "plan_steps");
        assert_eq!(e.payload["before"].as_array().unwrap().len(), 3);
        assert_eq!(e.payload["after"].as_array().unwrap().len(), 4);
        plan_add_step(&eng, P, id, 0, step("first", &["src/a.rs"], &[])).unwrap();
        assert_eq!(titles(&eng, id)[0], "first");
        plan_add_step(&eng, P, id, 5, step("last", &["src/a.rs"], &[])).unwrap();
        assert_eq!(titles(&eng, id)[5], "last");
        assert_eq!(numbers(&eng, id), [1, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn add_step_refuses_bad_after() {
        let (eng, _wt, _d, id) = setup();
        abc(&eng, id);
        let err = plan_add_step(&eng, P, id, 4, step("x", &["src/a.rs"], &[])).unwrap_err();
        assert_eq!(err.to_string(), "no step 4; the plan has 3 steps");
        assert_eq!(titles(&eng, id), ["a", "b", "c"]);
    }

    #[test]
    fn update_step_patches_only_given_fields() {
        let (eng, _wt, _d, id) = setup();
        abc(&eng, id);
        plan_update_step(
            &eng,
            P,
            id,
            2,
            StepPatch {
                check: Some("new".into()),
                ..Default::default()
            },
        )
        .unwrap();
        let s = get(&eng, id).plan[1].clone();
        assert_eq!(s.check, "new");
        assert_eq!(s.title, "b");
        assert_eq!(s.files, ["src/a.rs"]);
        assert_eq!(numbers(&eng, id), [1, 2, 3]);
    }

    #[test]
    fn update_step_checks_only_that_step() {
        let (eng, _wt, _d, id) = setup();
        abc(&eng, id);
        let err = plan_update_step(
            &eng,
            P,
            id,
            2,
            StepPatch {
                files: Some(vec!["src/nope.rs".into()]),
                ..Default::default()
            },
        )
        .unwrap_err();
        assert!(
            err.to_string()
                .starts_with("step 2: src/nope.rs does not exist"),
            "{err}"
        );
        assert_eq!(get(&eng, id).plan[1].files, ["src/a.rs"]);
    }

    #[test]
    fn remove_step_renumbers() {
        let (eng, _wt, _d, id) = setup();
        abc(&eng, id);
        plan_remove_step(&eng, P, id, 2).unwrap();
        assert_eq!(titles(&eng, id), ["a", "c"]);
        assert_eq!(numbers(&eng, id), [1, 2]);
    }

    #[test]
    fn remove_only_step_refused() {
        let (eng, _wt, _d, id) = setup();
        plan_save_steps(&eng, P, id, vec![step("a", &["src/a.rs"], &[])]).unwrap();
        let err = plan_remove_step(&eng, P, id, 1).unwrap_err();
        assert_eq!(
            err.to_string(),
            "step 1 is the only step; use plan_save_steps to replace the plan"
        );
        assert_eq!(titles(&eng, id), ["a"]);
    }

    #[test]
    fn bad_n_refused() {
        let (eng, _wt, _d, id) = setup();
        abc(&eng, id);
        let want = "no step 9; the plan has 3 steps";
        let err = plan_update_step(&eng, P, id, 9, StepPatch::default()).unwrap_err();
        assert_eq!(err.to_string(), want);
        let err = plan_remove_step(&eng, P, id, 9).unwrap_err();
        assert_eq!(err.to_string(), want);
        assert_eq!(titles(&eng, id), ["a", "b", "c"]);
    }

    #[test]
    fn step_sub_must_be_own_subtask() {
        let (eng, _wt, _d, id) = setup();
        abc(&eng, id);
        let other = eng.create(P, new_ticket("other")).unwrap().id;
        let err = plan_update_step(
            &eng,
            P,
            id,
            2,
            StepPatch {
                sub: Some(other),
                ..Default::default()
            },
        )
        .unwrap_err();
        assert_eq!(
            err.to_string(),
            format!("step 2: T-{other} is not a sub-task of T-{id}")
        );
    }

    #[test]
    fn single_step_edits_undo_newest_first() {
        let (eng, _wt, _d, id) = setup();
        abc(&eng, id);
        let add = plan_add_step(&eng, P, id, 3, step("d", &["src/a.rs"], &[])).unwrap();
        let rem = plan_remove_step(&eng, P, id, 1).unwrap();
        assert_eq!(titles(&eng, id), ["b", "c", "d"]);
        let err = ticket_plan_undo(&eng, P, id, add).unwrap_err();
        assert_eq!(
            err.to_string(),
            format!("T-{id} changed since; undo it by hand")
        );
        ticket_plan_undo(&eng, P, id, rem).unwrap();
        ticket_plan_undo(&eng, P, id, add).unwrap();
        assert_eq!(titles(&eng, id), ["a", "b", "c"]);
    }

    #[test]
    fn plan_call_step_tools_reply_with_renumbering() {
        use crate::acp_runtime::TicketTools;
        let (eng, _wt, _d, id) = setup();
        eng.with_db(|db| db.set_plan_agent(P, id, "planner"))
            .unwrap();
        abc(&eng, id);
        let out = eng
            .plan_call("planner", "plan_remove_step", &json!({"n": 2}))
            .unwrap();
        assert!(out.starts_with("Removed step 2. Step 3 is now 2."), "{out}");
        assert!(out.contains("(undo: event "), "{out}");
        let step = json!({"title": "x", "files": ["src/a.rs"], "change": "c", "check": "k"});
        let out = eng
            .plan_call(
                "planner",
                "plan_add_step",
                &json!({"after": 0, "step": step}),
            )
            .unwrap();
        assert!(
            out.starts_with("Added step 1. Steps 1\u{2013}2 are now 2\u{2013}3."),
            "{out}"
        );
        assert!(out.contains("(undo: event "), "{out}");
        let out = eng
            .plan_call(
                "planner",
                "plan_update_step",
                &json!({"n": 1, "check": "z"}),
            )
            .unwrap();
        assert!(out.starts_with("Updated step 1."), "{out}");
        assert!(out.contains("(undo: event "), "{out}");
        assert_eq!(get(&eng, id).plan[0].check, "z");
        assert_eq!(
            eng.plan_call(
                "planner",
                "plan_update_step",
                &json!({"n": 1, "files": "x"})
            )
            .unwrap_err(),
            "plan_update_step needs files"
        );
        assert_eq!(
            eng.plan_call("planner", "plan_remove_step", &json!({}))
                .unwrap_err(),
            "plan_remove_step needs n"
        );
    }

    #[test]
    fn step_edits_refused_after_approval() {
        use crate::tickets::plan::ticket_plan_approve;
        let (eng, _wt, _d, id) = setup();
        ready(&eng, id);
        plan_add_step(&eng, P, id, 1, step("b", &["src/a.rs"], &[])).unwrap();
        ticket_plan_approve(&eng, P, id).unwrap();
        assert!(plan_add_step(&eng, P, id, 0, step("x", &["src/a.rs"], &[])).is_err());
        assert!(plan_update_step(&eng, P, id, 1, StepPatch::default()).is_err());
        assert!(plan_remove_step(&eng, P, id, 1).is_err());
        assert_eq!(titles(&eng, id), ["a", "b"]);
    }

    fn setup_fake(
        cfg: serde_json::Value,
    ) -> (
        TicketEngine,
        Arc<FakeHost>,
        tempfile::TempDir,
        tempfile::TempDir,
        u32,
    ) {
        let dir = project_repo();
        let wt = tempfile::tempdir().unwrap();
        let fake = Arc::new(FakeHost::new(
            Some(dir.path().to_path_buf()),
            wt.path().to_path_buf(),
        ));
        let mut db = Db::open_in_memory().unwrap();
        config::save_override(&mut db, Some(P), &json!({"auto_start": false})).unwrap();
        config::save_override(&mut db, Some(P), &cfg).unwrap();
        let eng = TicketEngine::new(db, fake.clone());
        let id = eng.create(P, new_ticket("T")).unwrap().id;
        (eng, fake, wt, dir, id)
    }

    fn approvals(eng: &TicketEngine, id: u32) -> usize {
        eng.with_db(|db| db.events(P, id))
            .unwrap()
            .iter()
            .filter(|e| e.kind == "plan_approved")
            .count()
    }

    #[test]
    fn approve_of_an_epic_without_subtasks_is_refused_before_it_locks_the_plan() {
        use crate::tickets::plan::{plan_add_subtask, ticket_plan_approve};
        use crate::tickets::TicketKind;
        let (eng, _fake, _wt, _d, id) = setup_fake(json!({}));
        eng.with_db(|db| db.set_kind(P, id, TicketKind::Epic))
            .unwrap();
        ready(&eng, id);
        let err = ticket_plan_approve(&eng, P, id).unwrap_err();
        assert_eq!(err.to_string(), "Add sub-tasks first");
        assert!(get(&eng, id).plan_approved_ms.is_none());
        assert_eq!(approvals(&eng, id), 0);
        // Still planning: add the sub-task and its step, then approve.
        let (sub, _) = plan_add_subtask(
            &eng,
            P,
            id,
            "s".into(),
            "".into(),
            "".into(),
            &Default::default(),
        )
        .unwrap();
        let mut own = step("own", &["src/a.rs"], &[]);
        own.sub = Some(sub);
        plan_save_steps(&eng, P, id, vec![own]).unwrap();
        ticket_plan_approve(&eng, P, id).unwrap();
        eng.idle();
        let after = get(&eng, id);
        assert_eq!(
            after.state,
            TicketState::InProgress,
            "{:?}",
            after.blocked_reason
        );
        assert_eq!(approvals(&eng, id), 1);
    }

    #[test]
    fn approve_stops_the_planner() {
        use crate::tickets::fake_host::HostCall;
        use crate::tickets::plan::ticket_plan_approve;
        let (eng, fake, _wt, _d, id) = setup_fake(json!({}));
        ready(&eng, id);
        eng.with_db(|db| db.set_plan_agent(P, id, "pl1")).unwrap();
        ticket_plan_approve(&eng, P, id).unwrap();
        assert!(fake.calls().contains(&HostCall::Stop("pl1".into())));
    }

    #[test]
    fn queued_approved_ticket_refuses_planner_saves() {
        use crate::tickets::engine::StartOutcome;
        use crate::tickets::plan::ticket_plan_approve;
        let (eng, _fake, _wt, _d, first) = setup_fake(json!({"max_concurrent": 1}));
        // Occupy the only slot directly: a real start races its own async
        // worktree effect, which can free the slot again.
        eng.with_db(|db| {
            db.transition(P, first, |t| {
                t.state = TicketState::InProgress;
                Ok(vec![])
            })
        })
        .unwrap();
        let id = eng.create(P, new_ticket("second")).unwrap().id;
        ready(&eng, id);
        let out = ticket_plan_approve(&eng, P, id).unwrap();
        assert!(matches!(out, StartOutcome::Queued(_)));
        let t = get(&eng, id);
        assert_eq!(t.state, TicketState::Backlog);
        assert!(t.plan_approved_ms.is_some());
        let want = format!("T-{id} has an approved plan; planning edits have stopped");
        let err = plan_save_design(&eng, P, id, "x".into()).unwrap_err();
        assert_eq!(err.to_string(), want);
        let err = plan_save_steps(&eng, P, id, vec![step("a", &["src/a.rs"], &[])]).unwrap_err();
        assert_eq!(err.to_string(), want);
        assert_eq!(get(&eng, id).design, "the design");
    }

    #[test]
    fn approve_retry_rechecks_subtasks() {
        use crate::tickets::plan::{plan_add_subtask, ticket_plan_approve};
        let (eng, _fake, _wt, _d, id) = setup_fake(json!({}));
        let (sub, _) = plan_add_subtask(
            &eng,
            P,
            id,
            "s".into(),
            "".into(),
            "".into(),
            &Default::default(),
        )
        .unwrap();
        plan_save_design(&eng, P, id, "d".into()).unwrap();
        let mut own = step("own", &["src/a.rs"], &[]);
        own.sub = Some(sub);
        plan_save_steps(&eng, P, id, vec![own]).unwrap();
        // The state a failed first attempt leaves: approved, still Backlog,
        // the sub-task never got its steps.
        eng.with_db(|db| {
            db.transition(P, id, |t| {
                t.plan_approved_ms = Some(1);
                Ok(vec![])
            })
        })
        .unwrap();
        // Retry copies the steps to the sub-task that still lacks them.
        ticket_plan_approve(&eng, P, id).unwrap();
        assert_eq!(get(&eng, sub).plan.len(), 1);
        assert!(get(&eng, sub).plan_approved_ms.is_some());
        assert_eq!(approvals(&eng, sub), 1);
    }

    #[test]
    fn approve_retry_refuses_a_deleted_subtask() {
        use crate::tickets::plan::{plan_add_subtask, ticket_plan_approve};
        let (eng, _fake, _wt, _d, id) = setup_fake(json!({}));
        let (sub, _) = plan_add_subtask(
            &eng,
            P,
            id,
            "s".into(),
            "".into(),
            "".into(),
            &Default::default(),
        )
        .unwrap();
        plan_save_design(&eng, P, id, "d".into()).unwrap();
        let mut own = step("own", &["src/a.rs"], &[]);
        own.sub = Some(sub);
        plan_save_steps(&eng, P, id, vec![own]).unwrap();
        eng.with_db(|db| {
            db.transition(P, id, |t| {
                t.plan_approved_ms = Some(1);
                Ok(vec![])
            })
        })
        .unwrap();
        eng.delete(P, sub).unwrap();
        let err = ticket_plan_approve(&eng, P, id).unwrap_err();
        assert_eq!(
            err.to_string(),
            format!("step 1: sub-task T-{sub} no longer exists")
        );
        assert_eq!(get(&eng, id).state, TicketState::Backlog);
    }
    fn board_stage(eng: &TicketEngine, id: u32) -> String {
        let b = board_state(eng, P).unwrap();
        b.tickets
            .into_iter()
            .find(|t| t.id == id)
            .unwrap()
            .plan_stage
    }

    #[test]
    fn ticket_dto_carries_plan_stage() {
        use crate::tickets::plan::{plan_ticket_update, ticket_plan_approve};
        let (eng, _wt, _d, id) = setup();
        assert_eq!(board_stage(&eng, id), "talk");
        plan_ticket_update(&eng, P, id, Some("New".into()), None, None).unwrap();
        assert_eq!(board_stage(&eng, id), "design");
        assert_eq!(
            ticket_detail(&eng, P, id).unwrap().ticket.plan_stage,
            "design"
        );
        plan_save_design(&eng, P, id, "the design".into()).unwrap();
        assert_eq!(board_stage(&eng, id), "plan");
        plan_save_steps(&eng, P, id, vec![step("a", &["src/a.rs"], &[])]).unwrap();
        assert_eq!(board_stage(&eng, id), "approve");
        let d = ticket_detail(&eng, P, id).unwrap().ticket;
        assert_eq!(d.plan_stage, "approve");
        assert_eq!((d.design.as_str(), d.plan.len()), ("the design", 1));
        ticket_plan_approve(&eng, P, id).unwrap();
        assert_eq!(board_stage(&eng, id), "approved");
        let d = ticket_detail(&eng, P, id).unwrap().ticket;
        assert_eq!(d.plan_stage, "approved");
        assert!(d.plan_approved_ms.is_some());
        let v = serde_json::to_value(&d).unwrap();
        assert_eq!(v["planStage"], "approved");
        assert!(v["planApprovedMs"].is_number());
        assert!(v["planChange"].is_null());
    }

    fn auto_start(eng: &TicketEngine) {
        eng.with_db(|db| {
            config::save_override(
                db,
                Some(P),
                &json!({"auto_start": true, "max_concurrent": 3}),
            )
        })
        .unwrap();
    }

    #[test]
    fn a_ticket_held_by_the_usage_limit_says_until_when() {
        let (_e, wt, dir, _id) = setup();
        let host = Arc::new(FakeHost::new(
            Some(dir.path().to_path_buf()),
            wt.path().to_path_buf(),
        ));
        let eng = TicketEngine::new(Db::open_in_memory().unwrap(), host.clone());
        auto_start(&eng);
        *host.limited_until.lock().unwrap() = Some(2_000);
        let held = eng.create(P, new_ticket("held")).unwrap().id;
        let draft = ticket_create(&eng, P, "Idea", "", "", &[], true, "task", None)
            .unwrap()
            .id;
        let until = |id: u32| {
            let b = board_state(&eng, P).unwrap();
            b.tickets.iter().find(|t| t.id == id).unwrap().limited_until
        };
        assert_eq!(until(held), Some(2_000));
        assert_eq!(until(draft), None, "a draft would not start anyway");
        *host.limited_until.lock().unwrap() = None;
        assert_eq!(until(held), None);
    }

    #[test]
    fn scheduler_skips_a_planned_ticket_until_it_is_approved() {
        use crate::tickets::plan::ticket_plan_approve;
        let (eng, _wt, _d, id) = setup();
        ready(&eng, id);
        auto_start(&eng);
        eng.schedule(P);
        assert_eq!(get(&eng, id).state, TicketState::Backlog);
        // Mark ready (un-park) does not change that.
        eng.with_db(|db| {
            db.transition(P, id, |t| {
                t.proposed = false;
                Ok(vec![])
            })
        })
        .unwrap();
        eng.schedule(P);
        assert_eq!(get(&eng, id).state, TicketState::Backlog);
        ticket_plan_approve(&eng, P, id).unwrap();
        assert_eq!(get(&eng, id).state, TicketState::InProgress);
    }

    #[test]
    fn approving_a_ticket_that_waits_queues_it_until_the_other_is_done() {
        use crate::tickets::engine::StartOutcome;
        use crate::tickets::plan::ticket_plan_approve;
        for again in [false, true] {
            let (eng, _wt, _d, id) = setup();
            ready(&eng, id);
            let first = ticket_create(&eng, P, "First", "", "", &[], true, "task", None)
                .unwrap()
                .id;
            eng.with_db(|db| {
                db.transition(P, id, |t| {
                    t.starts_after = vec![crate::tickets::Wait::Ticket(first)];
                    t.proposed = true;
                    Ok(vec![])
                })
            })
            .unwrap();
            auto_start(&eng);
            let out = ticket_plan_approve(&eng, P, id).unwrap();
            assert!(
                matches!(&out, StartOutcome::Queued(m) if m.contains(&format!("after T-{first}"))),
                "{out:?}"
            );
            eng.schedule(P);
            let t = get(&eng, id);
            assert_eq!(
                (t.state, t.starts_after),
                (
                    TicketState::Backlog,
                    vec![crate::tickets::Wait::Ticket(first)]
                )
            );
            if again {
                // Approving again starts it without waiting.
                ticket_plan_approve(&eng, P, id).unwrap();
            } else {
                eng.with_db(|db| {
                    db.transition(P, first, |t| {
                        t.state = TicketState::Done;
                        Ok(vec![])
                    })
                })
                .unwrap();
                eng.schedule(P);
            }
            assert_eq!(get(&eng, id).state, TicketState::InProgress);
        }
    }

    #[test]
    fn a_parked_plan_ticket_is_not_auto_started_and_approve_starts_it() {
        use crate::tickets::plan::ticket_plan_approve;
        let (eng, _wt, _d, _id) = setup();
        auto_start(&eng);
        let dto = ticket_create(&eng, P, "Idea", "", "", &[], true, "task", None).unwrap();
        let id = dto.id;
        assert_eq!(get(&eng, id).state, TicketState::Backlog);
        assert!(get(&eng, id).proposed);
        ready(&eng, id);
        eng.schedule(P);
        assert_eq!(get(&eng, id).state, TicketState::Backlog);
        ticket_plan_approve(&eng, P, id).unwrap();
        let t = get(&eng, id);
        assert_eq!(t.state, TicketState::InProgress);
        assert!(!t.proposed, "approve un-parks the ticket");
    }

    #[test]
    fn a_subtask_edited_before_its_epic_starts_still_starts_with_it() {
        use crate::tickets::plan::{plan_add_subtask, ticket_plan_approve};
        let (eng, _wt, _d, _id) = setup();
        auto_start(&eng);
        let id = ticket_create(&eng, P, "Idea", "", "", &[], true, "task", None)
            .unwrap()
            .id;
        let (a, _) = plan_add_subtask(
            &eng,
            P,
            id,
            "a".into(),
            "".into(),
            "".into(),
            &Default::default(),
        )
        .unwrap();
        plan_save_design(&eng, P, id, "d".into()).unwrap();
        let mut own = step("own", &["src/a.rs"], &[]);
        own.sub = Some(a);
        plan_save_steps(&eng, P, id, vec![own]).unwrap();
        // What the page does when the owner edits it.
        ticket_park(&eng, P, a).unwrap();
        ticket_update(&eng, P, a, Some("better".into()), None, None).unwrap();
        ticket_plan_approve(&eng, P, id).unwrap();
        eng.idle();
        assert_eq!(get(&eng, a).state, TicketState::InProgress);
    }

    #[test]
    fn approve_refuses_an_epic_with_a_subtask_that_has_no_steps() {
        use crate::tickets::plan::{plan_add_subtask, ticket_plan_approve};
        let (eng, _wt, _d, id) = setup();
        let (a, _) = plan_add_subtask(
            &eng,
            P,
            id,
            "a".into(),
            "".into(),
            "".into(),
            &Default::default(),
        )
        .unwrap();
        let (b, _) = plan_add_subtask(
            &eng,
            P,
            id,
            "b".into(),
            "".into(),
            "".into(),
            &Default::default(),
        )
        .unwrap();
        plan_save_design(&eng, P, id, "d".into()).unwrap();
        let mut own = step("own", &["src/a.rs"], &[]);
        own.sub = Some(a);
        plan_save_steps(&eng, P, id, vec![own]).unwrap();
        let err = ticket_plan_approve(&eng, P, id).unwrap_err();
        assert_eq!(err.to_string(), format!("step plan has nothing for T-{b}"));
        // Refused before any write.
        assert!(get(&eng, id).plan_approved_ms.is_none());
        assert!(get(&eng, a).plan_approved_ms.is_none());
        assert!(get(&eng, a).plan.is_empty());
    }

    #[test]
    fn reset_to_backlog_unlocks_planning_and_clears_progress() {
        use crate::tickets::plan::ticket_plan_approve;
        let (eng, _wt, _d, id) = setup();
        plan_save_design(&eng, P, id, "d".into()).unwrap();
        plan_save_steps(
            &eng,
            P,
            id,
            vec![step("a", &["src/a.rs"], &[]), step("b", &["src/a.rs"], &[])],
        )
        .unwrap();
        ticket_plan_approve(&eng, P, id).unwrap();
        let mut plan = get(&eng, id).plan;
        plan[0].status = StepStatus::Done;
        plan[0].note = "did it".into();
        eng.with_db(|db| db.set_plan(P, id, &plan)).unwrap();
        ticket_move(&eng, P, id, "backlog").unwrap();
        let t = get(&eng, id);
        assert_eq!(t.state, TicketState::Backlog);
        assert!(t.plan_approved_ms.is_none());
        assert_eq!(t.plan.len(), 2, "plan text kept");
        assert_eq!(t.plan[0].title, "a");
        assert!(t
            .plan
            .iter()
            .all(|s| s.status == StepStatus::Todo && s.note.is_empty()));
        // Planning is open again, and the owner can approve again.
        plan_save_design(&eng, P, id, "d2".into()).unwrap();
        ticket_plan_approve(&eng, P, id).unwrap();
        assert!(get(&eng, id).plan_approved_ms.is_some());
        assert_eq!(get(&eng, id).design, "d2");
    }

    #[test]
    fn reset_epic_clears_its_subtasks_approval_too() {
        use crate::tickets::plan::{plan_add_subtask, ticket_plan_approve};
        let (eng, _fake, _wt, _d, id) = setup_fake(json!({"max_concurrent": 1}));
        let (sub, _) = plan_add_subtask(
            &eng,
            P,
            id,
            "s".into(),
            "".into(),
            "".into(),
            &Default::default(),
        )
        .unwrap();
        plan_save_design(&eng, P, id, "d".into()).unwrap();
        let mut own = step("own", &["src/a.rs"], &[]);
        own.sub = Some(sub);
        plan_save_steps(&eng, P, id, vec![own]).unwrap();
        ticket_plan_approve(&eng, P, id).unwrap();
        assert!(get(&eng, sub).plan_approved_ms.is_some());
        ticket_move(&eng, P, id, "backlog").unwrap();
        let (e, s) = (get(&eng, id), get(&eng, sub));
        assert_eq!(e.state, TicketState::Backlog);
        assert!(e.plan_approved_ms.is_none());
        assert!(s.plan_approved_ms.is_none(), "re-approve copies again");
        assert!(s.plan.iter().all(|p| p.status == StepStatus::Todo));
    }
}

fn trigger_input(name: &str) -> TriggerInput {
    TriggerInput {
        name: name.into(),
        schedule: Schedule::Hours { n: 6 },
        description: "d".into(),
        acceptance: "a".into(),
        enabled: true,
    }
}

/// A schedule of `project` that has run once: `(schedule id, ticket id)`.
fn ran(eng: &TicketEngine, project: &str) -> (u32, u32) {
    let id = trigger_create(eng, project, trigger_input("QA"))
        .unwrap()
        .id;
    trigger_run_now(eng, project, id).unwrap();
    let ticket = trigger_list(eng, project).unwrap().triggers;
    let ticket = ticket.iter().find(|t| t.id == id).unwrap();
    (id, ticket.last.as_ref().unwrap().ticket_id)
}

#[test]
fn trigger_list_reports_each_result() {
    let (eng, _wt) = engine(None);
    let states = [
        ("backlog", "waiting"),
        ("in_progress", "running"),
        ("blocked", "needs_you"),
        ("review", "your_review"),
        ("done", "merged"),
        ("done", "nothing_to_do"),
    ];
    for (state, result) in states {
        let (id, ticket) = ran(&eng, P);
        eng.with_db(|db| {
            db.exec(&format!(
                "UPDATE tickets SET state = '{state}', updated_ms = 77 WHERE id = {ticket}"
            ));
            if result == "nothing_to_do" {
                db.exec(&format!(
                    "UPDATE tickets SET archived = 1 WHERE id = {ticket}; \
                     INSERT INTO ticket_runs (project_id, ticket_id, agent_id, branch, \
                     worktree_path, base_sha, config_json, started_ms, ended_ms, outcome, \
                     nudges, check_failures, created_count) VALUES ('{P}', {ticket}, 'a', 'b', \
                     '/w', 's', '{{}}', 1, 2, 'nothing_to_do', 0, 0, 0)"
                ));
                db.add_event(
                    P,
                    ticket,
                    "nothing_to_do",
                    &json!({"reason": "all current"}),
                    3,
                )
                .unwrap();
            }
        });
        let list = trigger_list(&eng, P).unwrap();
        let t = list.triggers.iter().find(|t| t.id == id).unwrap();
        assert_eq!(
            t.last,
            Some(TriggerLastDto {
                ticket_id: ticket,
                label: format!("T-{ticket}"),
                result: result.into(),
                ms: 77,
                reason: (result == "nothing_to_do").then(|| "all current".into()),
            })
        );
    }
}

#[test]
fn a_review_is_the_owners_only_with_nothing_in_flight() {
    let (eng, _wt) = engine(None);
    let (_, ticket) = ran(&eng, P);
    let result = |sub: &str| {
        eng.with_db(|db| {
            db.exec(&format!(
                "UPDATE tickets SET state = 'review', sub_status = {sub} WHERE id = {ticket}"
            ))
        });
        let mut list = trigger_list(&eng, P).unwrap();
        list.triggers.remove(0).last.unwrap().result
    };
    let event = |kind: &str| {
        eng.with_db(|db| db.add_event(P, ticket, kind, &json!({"error": "dirty"}), 3))
            .unwrap();
    };
    for sub in ["'reviewing'", "'merging'", "'waiting for main checkout'"] {
        assert_eq!(result(sub), "review", "{sub}");
    }
    assert_eq!(result("NULL"), "your_review");
    event("merge_error");
    assert_eq!(result("NULL"), "merge_failed");
    // Approved again: in flight, then the new failure or nothing.
    event("approve");
    assert_eq!(result("'merging'"), "review");
    assert_eq!(result("NULL"), "your_review");
}

#[test]
fn trigger_last_gone_after_delete() {
    let (eng, _wt) = engine(None);
    let (_, ticket) = ran(&eng, P);
    ticket_delete(&eng, P, ticket).unwrap();
    assert_eq!(trigger_list(&eng, P).unwrap().triggers[0].last, None);
}

#[test]
fn trigger_list_carries_the_schedule_and_board_settings() {
    let (eng, _wt) = engine(None);
    let made = trigger_create(&eng, P, trigger_input(" QA ")).unwrap();
    let list = trigger_list(&eng, P).unwrap();
    assert_eq!(list.triggers, vec![made.clone()]);
    assert_eq!((made.name.as_str(), made.last), ("QA", None));
    assert!(made.next_run_ms.is_some());
    assert_eq!(list.time_zone.as_deref(), Some("UTC"));
    assert!(!list.auto_start);
    let off = TriggerInput {
        enabled: false,
        ..trigger_input("QA")
    };
    let off = trigger_update(&eng, P, made.id, off).unwrap();
    assert_eq!((off.enabled, off.next_run_ms), (false, None));
}

#[test]
fn unattended_needs_all_three() {
    let (eng, _wt) = engine(None);
    for bits in 0..8u8 {
        let mode = if bits & 1 != 0 {
            "bypass_permissions"
        } else {
            "accept_edits"
        };
        let cfg = json!({
            "permission_mode": mode,
            "reviewer_enabled": bits & 2 != 0,
            "reviewer_auto_merge": bits & 4 != 0,
        });
        eng.with_db(|db| config::save_override(db, Some(P), &cfg))
            .unwrap();
        assert_eq!(
            trigger_list(&eng, P).unwrap().unattended,
            bits == 7,
            "{cfg}"
        );
    }
}

#[test]
fn trigger_commands_check_the_workspace() {
    let (eng, _wt) = engine(None);
    let id = trigger_create(&eng, P, trigger_input("QA")).unwrap().id;
    for err in [
        trigger_update(&eng, "other", id, trigger_input("x")).unwrap_err(),
        trigger_delete(&eng, "other", id).unwrap_err(),
        trigger_run_now(&eng, "other", id).unwrap_err(),
    ] {
        assert_eq!(err.to_string(), "no such schedule");
    }
    assert!(trigger_list(&eng, "other").unwrap().triggers.is_empty());
    assert_eq!(trigger_list(&eng, P).unwrap().triggers[0].name, "QA");
    trigger_delete(&eng, P, id).unwrap();
}

#[test]
fn trigger_preview_gives_the_next_time_or_why_not() {
    let (eng, _wt) = engine(None);
    let next = trigger_preview(&eng, &Schedule::Hours { n: 2 }).unwrap();
    let two_hours = 2 * 60 * 60 * 1000;
    let now = eng.host().now_ms();
    assert!(next <= now + two_hours && next + 60_000 > now + two_hours);
    let err = trigger_preview(&eng, &Schedule::Hours { n: 0 }).unwrap_err();
    assert_eq!(err.to_string(), "hours must be between 1 and 168");
}

const DAY_MS: u64 = 24 * 60 * 60 * 1000;

/// Move a ticket to `state` at `ms`, as the engine does.
fn enter(eng: &TicketEngine, id: u32, state: TicketState, sub: Option<&str>, ms: u64) {
    eng.with_db(|db| {
        db.transition(P, id, |t| {
            t.state = state;
            t.sub_status = sub.map(String::from);
            t.updated_ms = ms;
            Ok(vec![("state".into(), json!({"to": state.as_str()}))])
        })
    })
    .unwrap();
}

fn listed(eng: &TicketEngine, now: u64) -> Vec<crate::tickets::open_tickets::OpenTicket> {
    crate::tickets::open_tickets::open_tickets(eng, P, now).unwrap()
}

#[test]
fn open_tickets_leaves_out_backlog_archived_and_old() {
    let (eng, _wt) = engine(None);
    let ids: Vec<u32> = (0..7)
        .map(|n| eng.create(P, new_ticket(&format!("t{n}"))).unwrap().id)
        .collect();
    let now = 10 * DAY_MS;
    enter(&eng, ids[1], TicketState::InProgress, None, 1);
    enter(&eng, ids[2], TicketState::Blocked, None, 1);
    enter(&eng, ids[3], TicketState::Review, None, 1);
    enter(&eng, ids[4], TicketState::Done, None, now - DAY_MS);
    enter(&eng, ids[5], TicketState::Done, None, now - DAY_MS - 1);
    enter(&eng, ids[6], TicketState::Done, None, now);
    eng.with_db(|db| db.archive_ticket(P, ids[6])).unwrap();
    let mut got: Vec<u32> = listed(&eng, now).iter().map(|t| t.id).collect();
    got.sort_unstable();
    assert_eq!(got, ids[1..5]);
}

#[test]
fn only_a_settled_top_level_review_waits_for_the_owner() {
    let (eng, _wt) = epic_dto_engine();
    let waits = |id: u32| {
        listed(&eng, 9)
            .iter()
            .find(|t| t.id == id)
            .unwrap()
            .waits_for_owner
    };
    enter(&eng, 4, TicketState::Review, None, 1);
    assert!(waits(4));
    for sub in ["reviewing", "merging", "waiting for main checkout"] {
        enter(&eng, 4, TicketState::Review, Some(sub), 2);
        assert!(!waits(4), "{sub}");
    }
    enter(&eng, 4, TicketState::Blocked, None, 3);
    assert!(!waits(4));
    enter(&eng, 2, TicketState::Review, None, 1);
    assert!(!waits(2), "a sub-task is its lead's to merge");
}

#[test]
fn a_ticket_since_is_its_state_change_not_its_last_update() {
    let (eng, _wt) = engine(None);
    let t = eng.create(P, new_ticket("x")).unwrap();
    enter(&eng, t.id, TicketState::Review, None, 1_000);
    eng.with_db(|db| {
        db.transition(P, t.id, |t| {
            t.updated_ms = 9_000;
            Ok(vec![("progress".into(), json!({}))])
        })
    })
    .unwrap();
    assert_eq!(listed(&eng, 9_000)[0].since_ms, 1_000);
}

#[test]
fn a_done_ticket_keeps_the_agent_of_its_last_run() {
    let (eng, wt) = engine(None);
    let t = eng.create(P, new_ticket("x")).unwrap();
    let mut run = run_for(t.id, "feat", "s", "", wt.path());
    run.ended_ms = Some(5);
    run.outcome = Some("merged".into());
    eng.with_db(|db| db.insert_run(&run)).unwrap();
    enter(&eng, t.id, TicketState::Done, None, 5);
    let got = &listed(&eng, 6)[0];
    assert_eq!(got.agent_id.as_deref(), Some("a1"));
    assert_eq!((got.diff_stat, got.nothing_to_do), (None, false));
}

#[test]
fn nothing_to_do_is_not_a_merge() {
    let (eng, wt) = engine(None);
    let t = eng.create(P, new_ticket("x")).unwrap();
    let mut run = run_for(t.id, "feat", "s", "", wt.path());
    run.ended_ms = Some(5);
    run.outcome = Some("nothing_to_do".into());
    eng.with_db(|db| db.insert_run(&run)).unwrap();
    enter(&eng, t.id, TicketState::Done, None, 5);
    assert!(listed(&eng, 6)[0].nothing_to_do);
}

#[test]
fn a_ticket_waiting_for_the_owner_has_its_diff_and_base() {
    let dir = tempfile::tempdir().unwrap();
    let (init, _) = repo_with_feat(dir.path());
    let (eng, wt) = engine(Some(dir.path()));
    let t = eng.create(P, new_ticket("x")).unwrap();
    let cfg = json!({"base_branch": "main"}).to_string();
    let run = run_for(t.id, "feat", &init, &cfg, wt.path());
    eng.with_db(|db| db.insert_run(&run)).unwrap();
    enter(&eng, t.id, TicketState::Review, None, 5);
    listed(&eng, 6);
    eng.idle();
    let got = &listed(&eng, 6)[0];
    assert_eq!(got.base_branch.as_deref(), Some("main"));
    assert_eq!(got.diff_stat.map(|d| d[0]), Some(1));
    enter(&eng, t.id, TicketState::InProgress, None, 7);
    assert_eq!(
        listed(&eng, 8)[0].diff_stat,
        None,
        "only what waits is measured"
    );
}

#[test]
fn a_stored_diff_follows_the_branch_and_is_announced_once() {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    let (init, _) = repo_with_feat(r);
    let host = Arc::new(FakeHost::new(Some(r.to_path_buf()), r.join("wt")));
    let mut db = Db::open_in_memory().unwrap();
    config::save_override(&mut db, Some(P), &json!({"auto_start": false})).unwrap();
    let eng = TicketEngine::new(db, host.clone());
    let t = eng.create(P, new_ticket("x")).unwrap();
    let cfg = json!({"base_branch": "main"}).to_string();
    let run = run_for(t.id, "feat", &init, &cfg, r);
    let run = eng.with_db(|db| db.insert_run(&run)).unwrap();
    enter(&eng, t.id, TicketState::Review, None, 5);
    let refresh = || {
        let told = || {
            let calls = host.calls();
            calls
                .iter()
                .filter(|c| **c == crate::tickets::fake_host::HostCall::BoardChanged)
                .count()
        };
        let before = told();
        eng.refresh_diffs(P);
        eng.idle();
        let stored = eng.with_db(|db| db.run_diff(run)).unwrap().unwrap();
        (stored, told() - before)
    };
    let ((sha, stat), told) = refresh();
    assert_eq!((stat[0], told), (1, 1));
    assert_eq!(refresh(), ((sha.clone(), stat), 0), "nothing moved");

    run_git(r, &["checkout", "-q", "feat"]);
    std::fs::write(r.join("more.txt"), "one\ntwo\n").unwrap();
    run_git(r, &["add", "-A"]);
    run_git(r, &["commit", "-qm", "more"]);
    let ((moved, now), told) = refresh();
    assert_ne!(moved, sha);
    assert_eq!((now, told), ([stat[0] + 1, stat[1] + 2, stat[2]], 1));
}

#[test]
fn an_epic_counts_its_merged_sub_tasks() {
    let (eng, _wt) = epic_dto_engine();
    enter(&eng, 1, TicketState::InProgress, None, 1);
    enter(&eng, 2, TicketState::Done, None, 1);
    let all = listed(&eng, 9);
    let epic = all.iter().find(|t| t.id == 1).unwrap();
    assert_eq!(
        (epic.kind.as_str(), epic.subtasks, epic.subtasks_merged),
        ("epic", 2, 1)
    );
    let sub = all.iter().find(|t| t.id == 2).unwrap();
    assert_eq!((sub.label.as_str(), sub.parent_id), ("T-1.1", Some(1)));
}

// ---- Proof ----

fn a_proof(eng: &TicketEngine, id: u32, dir: &Path) -> i64 {
    use crate::tickets::proof::{Criterion, CriterionResult, ProofOutcome, ProofReport};
    let criterion = |text: &str, result, script: Option<&str>| Criterion {
        text: text.into(),
        own_reading: false,
        result,
        saw: "seen".into(),
        expected: None,
        script: script.map(String::from),
        keeps: false,
        shots: vec![],
        output: String::new(),
        looked_ms: None,
    };
    let submission = serde_json::from_value(
        json!({"scripts": [{"id": "a", "kind": "command", "body": "true"}]}),
    )
    .unwrap();
    eng.with_db(|db| {
        db.add_proof(&crate::tickets::db::NewProof {
            project_id: P.into(),
            ticket_id: id,
            run_id: 1,
            title: "x".into(),
            sha: "abc".into(),
            base_sha: "def".into(),
            dir: dir.to_path_buf(),
            report: ProofReport {
                outcome: ProofOutcome::Partly,
                reason: None,
                criteria: vec![
                    criterion("one", CriterionResult::Proved, Some("a")),
                    criterion("feels fast", CriterionResult::NeedsYou, None),
                ],
                findings: vec![],
                notes: vec![],
            },
            submission,
            started_ms: 1,
            ended_ms: 2,
        })
    })
    .unwrap()
}

#[test]
fn a_proof_is_shown_with_its_scripts_and_only_its_own_pictures() {
    let (eng, _wt) = engine(None);
    let t = eng.create(P, new_ticket("x")).unwrap();
    assert!(ticket_proof_get(&eng, P, t.id).unwrap().is_none());
    let dir = tempfile::tempdir().unwrap();
    a_proof(&eng, t.id, dir.path());
    let view = ticket_proof_get(&eng, P, t.id).unwrap().unwrap();
    assert_eq!(view.criteria[0].script.as_deref(), Some("true"));
    std::fs::write(dir.path().join("a.png"), b"\x89PNG\r\n\x1a\n").unwrap();
    let url = ticket_proof_picture(&eng, P, t.id, "a.png").unwrap();
    assert!(url.starts_with("data:"), "{url}");
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("b.png"), "x").unwrap();
    std::os::unix::fs::symlink(outside.path().join("b.png"), dir.path().join("l.png")).unwrap();
    for bad in ["../a.png", "/etc/hosts", "..", "", "l.png"] {
        assert!(ticket_proof_picture(&eng, P, t.id, bad).is_err(), "{bad}");
    }
}

#[test]
fn a_looked_at_check_leaves_the_list() {
    let (eng, _wt) = engine(None);
    let t = eng.create(P, new_ticket("x")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let proof = a_proof(&eng, t.id, dir.path());
    let checks = ticket_proof_checks(&eng, P).unwrap();
    assert_eq!(
        (checks.len(), checks[0].index, checks[0].deleted),
        (1, 1, false)
    );
    assert!(ticket_proof_looked(&eng, "other", proof, 1).is_err());
    assert!(ticket_proof_looked(&eng, P, proof, 0).is_err());
    ticket_proof_looked(&eng, P, proof, 1).unwrap();
    assert!(ticket_proof_checks(&eng, P).unwrap().is_empty());
}

#[test]
fn a_ticket_says_where_its_proof_stands() {
    let (eng, _wt) = engine(None);
    let t = eng.create(P, new_ticket("x")).unwrap();
    let after = |events: Vec<(&str, Value)>| {
        review_with_events(&eng, t.id, events);
        let proof = board_state(&eng, P).unwrap().tickets[0].proof.clone();
        assert_eq!(ticket_detail(&eng, P, t.id).unwrap().ticket.proof, proof);
        proof
    };
    let pass = json!({"outcome": "partly"});
    assert_eq!(after(vec![("proof_pass", pass)]).as_deref(), Some("partly"));
    assert_eq!(
        after(vec![("proof_held", json!({}))]).as_deref(),
        Some("held")
    );
    assert_eq!(
        after(vec![("proof_failed", json!({}))]).as_deref(),
        Some("failed")
    );
    assert_eq!(
        after(vec![("proof_gave_up", json!({}))]).as_deref(),
        Some("gave_up")
    );
    assert_eq!(after(vec![("submit", json!({}))]), None);
    assert_eq!(
        after(vec![("approve", json!({"without_proof": true}))]),
        None
    );
    assert_eq!(
        listed_criteria("- [ ] a\n* b\n3. c\nprose\n2026 is a year"),
        3
    );
}

#[test]
fn board_settings_carry_the_must_ask_note() {
    let (eng, _wt) = engine(None);
    for project in [None, Some(P)] {
        let dto = board_config_get(&eng, project).unwrap();
        assert_eq!(dto.must_ask_note, hmux_core::must_ask::settings_note());
    }
}

#[test]
fn waits_for_lists_every_entry_and_what_is_finished() {
    use crate::tickets::{BranchState, BranchWait, Wait};
    let (eng, _wt) = engine(None);
    let first = eng.create(P, new_ticket("first")).unwrap();
    let branch = |name: &str, own, state| {
        Wait::Branch(BranchWait {
            name: name.into(),
            tip: None,
            own,
            state,
        })
    };
    let mut c = new_ticket("waits");
    c.starts_after = vec![
        Wait::Ticket(first.id),
        Wait::Ticket(99),
        branch("merged", true, BranchState::Merged),
        branch("open", true, BranchState::Open),
        branch("fresh", false, BranchState::Open),
        branch("gone", true, BranchState::Gone),
    ];
    let child = eng.create(P, c).unwrap();
    let b = board_state(&eng, P).unwrap();
    let d = b.tickets.iter().find(|t| t.id == child.id).unwrap();
    let got: Vec<(&str, &str, bool)> = d
        .waits_for
        .iter()
        .map(|w| (w.label.as_str(), w.status.as_str(), w.done))
        .collect();
    let state = crate::tickets::overview::state_word(
        eng.with_db(|db| db.ticket(P, first.id))
            .unwrap()
            .unwrap()
            .state,
    );
    assert_eq!(
        got,
        [
            ("T-1", state, false),
            ("T-99", "Done", true),
            ("merged", "Merged", true),
            ("open", "Not merged yet", false),
            ("fresh", "No commits yet", false),
            ("gone", "Needs you", false),
        ]
    );
    assert_eq!(d.waits_for[0].ticket_id, Some(first.id));
    assert_eq!(d.waits_for[2].ticket_id, None);
    assert!(d.waits_for[5]
        .problem
        .as_deref()
        .unwrap()
        .starts_with("gone was deleted without being merged into "));
    let detail = ticket_detail(&eng, P, child.id).unwrap().ticket;
    assert_eq!(detail.waits_for, d.waits_for);
    let v = serde_json::to_value(d).unwrap();
    assert_eq!(v["waitsFor"][0]["ticketId"], first.id);
    assert!(b.tickets[0].waits_for.is_empty());
}
