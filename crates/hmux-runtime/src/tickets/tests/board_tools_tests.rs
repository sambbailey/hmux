use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::*;
use crate::tickets::commands;
use crate::tickets::db::Db;
use crate::tickets::fake_host::{FakeHost, HostCall};
use crate::tickets::machine::Input;
use crate::tickets::{config, CreatedBy, NewTicket, Ticket, TicketState};

const P: &str = "p";
const CHAT: &str = "chat-1";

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

struct Env {
    _repo: tempfile::TempDir,
    _wt: tempfile::TempDir,
    host: Arc<FakeHost>,
    eng: TicketEngine,
}

/// A git project with an empty board and config `cfg`.
/// Chat tickets are parked unless a test opts into `auto`.
fn env(mut cfg: Value) -> Option<Env> {
    if let Some(m) = cfg.as_object_mut() {
        m.entry("agent_ticket_mode").or_insert(json!("hold"));
    }
    if Command::new("git").arg("--version").output().is_err() {
        println!("git not available; skipping");
        return None;
    }
    let repo = tempfile::tempdir().unwrap();
    let wt = tempfile::tempdir().unwrap();
    run_git(repo.path(), &["init", "-q", "-b", "main"]);
    std::fs::write(repo.path().join("a.txt"), "a\n").unwrap();
    run_git(repo.path(), &["add", "."]);
    run_git(repo.path(), &["commit", "-q", "-m", "init"]);
    let dir = repo.path().canonicalize().unwrap();
    let host = Arc::new(FakeHost::new(Some(dir), wt.path().to_path_buf()));
    let mut db = Db::open_in_memory().unwrap();
    config::save_override(&mut db, Some(P), &cfg).unwrap();
    let eng = TicketEngine::new(db, host.clone());
    Some(Env {
        _repo: repo,
        _wt: wt,
        host,
        eng,
    })
}

fn user_ticket(e: &Env, title: &str) -> Ticket {
    let t = e
        .eng
        .create(
            P,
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
            },
        )
        .unwrap();
    e.eng.idle();
    t
}

fn ticket(e: &Env, id: u32) -> Option<Ticket> {
    e.eng.with_db(|db| db.ticket(P, id)).unwrap()
}

fn call(e: &Env, tool: &str, args: Value) -> Result<String, String> {
    e.eng.board_call(CHAT, P, tool, &args)
}

/// Answer the next confirm from another thread, once it shows.
fn answer_next(e: &Env, allow: bool) -> std::thread::JoinHandle<()> {
    let eng = e.eng.clone();
    std::thread::spawn(move || {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(r) = eng.pending_confirms().first() {
                eng.respond_confirm(r.id, allow).unwrap();
                return;
            }
            assert!(Instant::now() < end, "no confirm showed");
            std::thread::sleep(Duration::from_millis(5));
        }
    })
}

/// An agent's ticket starts only with an approved plan: approve every Backlog
/// one and let the scheduler run.
fn approve_plans(e: &Env) {
    e.eng
        .with_db(|db| {
            for t in db.tickets(P)? {
                if t.state == TicketState::Backlog {
                    db.transition(P, t.id, |t| {
                        t.plan_approved_ms = Some(1);
                        Ok(vec![])
                    })?;
                }
            }
            Ok::<_, anyhow::Error>(())
        })
        .unwrap();
    e.eng.schedule(P);
    e.eng.idle();
}

fn confirm_calls(e: &Env) -> Vec<HostCall> {
    e.host
        .calls()
        .into_iter()
        .filter(|c| match c {
            HostCall::ConfirmsChanged(_) | HostCall::Alert { .. } => true,
            HostCall::NeedsYou { agent, .. } => agent == CHAT,
            _ => false,
        })
        .collect()
}

#[test]
fn parse_id_accepts_int_and_t_forms() {
    for v in [
        json!(4),
        json!("T-4"),
        json!("t-4"),
        json!("4"),
        json!(" T-4 "),
    ] {
        assert_eq!(parse_id(Some(&v)), Ok(4), "{v}");
    }
    for v in [
        json!("x"),
        json!(-1),
        json!(0),
        json!("T-"),
        json!(4.5),
        json!(null),
    ] {
        assert_eq!(
            parse_id(Some(&v)),
            Err("give the ticket number, e.g. 4 or T-4 (a sub-task: T-18.1)".into()),
            "{v}"
        );
    }
    assert!(parse_id(None).is_err());
}

#[test]
fn board_create_is_parked_in_hold_mode_even_with_auto_start() {
    let Some(e) = env(json!({
        "auto_start": true, "max_concurrent": 2, "agent_ticket_mode": "hold"
    })) else {
        return;
    };
    let out = call(
        &e,
        "board_create",
        json!({"title": " Fix login ", "description": "it loops"}),
    )
    .unwrap();
    e.eng.idle();
    assert!(
        out.contains("Created T-1") && out.contains("waits for the user to approve"),
        "{out}"
    );
    let t = ticket(&e, 1).unwrap();
    assert_eq!(
        (t.state, t.proposed, t.created_by),
        (TicketState::Backlog, true, CreatedBy::Chat)
    );
    assert_eq!(
        (t.title.as_str(), t.description.as_str()),
        ("Fix login", "it loops")
    );
    assert!(!e
        .host
        .calls()
        .iter()
        .any(|c| matches!(c, HostCall::CreateTab { .. })));
    assert!(call(&e, "board_create", json!({"title": "  "})).is_err());
}

#[test]
fn board_create_auto_mode_starts_without_confirm() {
    let Some(e) = env(json!({
        "auto_start": true, "max_concurrent": 2, "agent_ticket_mode": "auto"
    })) else {
        return;
    };
    let out = call(&e, "board_create", json!({"title": "Go now"})).unwrap();
    approve_plans(&e);
    assert!(
        out.contains("Created T-1") && !out.contains("parked"),
        "{out}"
    );
    let t = ticket(&e, 1).unwrap();
    assert_eq!(
        (t.state, t.proposed, t.created_by),
        (TicketState::InProgress, false, CreatedBy::Chat)
    );
    assert!(e.eng.pending_confirms().is_empty());
}

#[test]
fn board_create_auto_mode_waits_when_auto_start_off() {
    let Some(e) = env(json!({"auto_start": false, "agent_ticket_mode": "auto"})) else {
        return;
    };
    call(&e, "board_create", json!({"title": "Queued"})).unwrap();
    e.eng.idle();
    assert_eq!(ticket(&e, 1).unwrap().state, TicketState::Backlog);
}

/// A parked ticket as an earlier build left it, then a slot-free kick.
fn parked(e: &Env, title: &str, by: CreatedBy) -> Ticket {
    let t = e
        .eng
        .create(
            P,
            NewTicket {
                title: title.into(),
                description: String::new(),
                acceptance: String::new(),
                created_by: by,
                proposed: true,
                screenshots: Vec::new(),
                starts_after: Vec::new(),
                kind: crate::tickets::TicketKind::Task,
                parent_id: None,
            },
        )
        .unwrap();
    e.eng.idle();
    t
}

#[test]
fn auto_mode_releases_parked_chat_tickets_in_order() {
    // Created while chat tickets were held, then the owner flips to auto.
    let Some(e) = env(json!({
        "auto_start": true, "max_concurrent": 2, "agent_ticket_mode": "hold"
    })) else {
        return;
    };
    let a = parked(&e, "old chat 1", CreatedBy::Chat);
    let b = parked(&e, "old chat 2", CreatedBy::Chat);
    let c = parked(&e, "old chat 3", CreatedBy::Chat);
    let d = parked(&e, "owner draft", CreatedBy::User);
    let r = parked(&e, "reviewer idea", CreatedBy::Reviewer(9));
    assert!([&a, &b, &c, &d, &r]
        .iter()
        .all(|t| ticket(&e, t.id).unwrap().state == TicketState::Backlog));
    let auto = json!({
        "auto_start": true, "max_concurrent": 2, "agent_ticket_mode": "auto"
    });
    e.eng
        .with_db(|db| config::save_override(db, Some(P), &auto))
        .unwrap();
    approve_plans(&e);
    let st = |t: &Ticket| ticket(&e, t.id).unwrap().state;
    assert_eq!(st(&a), TicketState::InProgress);
    assert_eq!(st(&b), TicketState::InProgress);
    assert_eq!(st(&c), TicketState::Backlog, "max_concurrent respected");
    assert_eq!(st(&d), TicketState::Backlog, "owner draft stays parked");
    assert_eq!(st(&r), TicketState::Backlog, "reviewer ticket stays parked");
}

#[test]
fn hold_mode_keeps_parked_chat_tickets_parked() {
    let Some(e) = env(json!({
        "auto_start": true, "max_concurrent": 2, "agent_ticket_mode": "hold"
    })) else {
        return;
    };
    let a = parked(&e, "old chat", CreatedBy::Chat);
    e.eng.schedule(P);
    e.eng.idle();
    assert_eq!(ticket(&e, a.id).unwrap().state, TicketState::Backlog);
}

#[test]
fn owner_create_still_auto_starts() {
    let Some(e) = env(json!({})) else { return };
    commands::ticket_create(&e.eng, P, "Owner's", "", "", &[], false, "task", None).unwrap();
    e.eng.idle();
    assert_eq!(ticket(&e, 1).unwrap().state, TicketState::InProgress);
}

#[test]
fn board_list_groups_by_column_with_flags() {
    let Some(e) = env(json!({"auto_start": false})) else {
        return;
    };
    call(&e, "board_create", json!({"title": "Parked one"})).unwrap();
    user_ticket(&e, "Second");
    e.eng.input(P, 2, Input::Start).unwrap();
    e.eng.idle();
    e.eng
        .input(
            P,
            2,
            Input::Ask {
                question: "Which?".into(),
                detail: None,
                file: None,
                approval: false,
                level: None,
                must_ask_reason: None,
                options: vec![],
            },
        )
        .unwrap();
    let out = call(&e, "board_list", json!({})).unwrap();
    assert!(
        out.starts_with("Board: 0 of 2 agent slots in use; 0 of 1 reviewer slots in use (set in board settings); git: yes"),
        "{out}"
    );
    let backlog = out.find("Backlog (1)").unwrap();
    let progress = out.find("In Progress (1)").unwrap();
    let one = out
        .find("T-1 [backlog] Parked one {proposed, from chat}")
        .expect(&out);
    let two = out.find("T-2 [blocked: ask] Second").expect(&out);
    assert!(backlog < one && one < progress && progress < two, "{out}");
    assert!(out.contains("Review (0)\n  (empty)"), "{out}");
}

#[test]
fn board_get_includes_open_question_verbatim() {
    let Some(e) = env(json!({})) else { return };
    user_ticket(&e, "Pick a db");
    e.eng
        .input(
            P,
            1,
            Input::Ask {
                question: "Use Postgres?".into(),
                detail: None,
                file: None,
                approval: false,
                level: None,
                must_ask_reason: None,
                options: vec![],
            },
        )
        .unwrap();
    let out = call(&e, "board_get", json!({"id": "T-1"})).unwrap();
    assert!(
        out.starts_with("T-1: Pick a db\nState: blocked: ask"),
        "{out}"
    );
    assert!(out.contains("Blocked: Use Postgres?"), "{out}");
    assert!(out.contains("Branch: "), "{out}");
    assert_eq!(
        call(&e, "board_get", json!({"id": 9})),
        Err("no ticket T-9".into())
    );
}

#[test]
fn board_get_shows_the_asks_detail_and_file() {
    let Some(e) = env(json!({})) else { return };
    user_ticket(&e, "Pick a db");
    e.eng
        .input(
            P,
            1,
            Input::Ask {
                question: "Approve the mock?".into(),
                detail: Some("Grouped tabs.\nDark only.".into()),
                file: Some("docs/m.html".into()),
                approval: true,
                level: None,
                must_ask_reason: None,
                options: vec![],
            },
        )
        .unwrap();
    let out = call(&e, "board_get", json!({"id": "T-1"})).unwrap();
    assert!(
        out.contains(
            "Blocked: Approve the mock?\nDetails: Grouped tabs.\nDark only.\nFile: docs/m.html\n"
        ),
        "{out}"
    );
}

#[test]
fn board_update_edits_backlog_and_refuses_started() {
    let Some(e) = env(json!({"auto_start": false})) else {
        return;
    };
    call(&e, "board_create", json!({"title": "Old"})).unwrap();
    assert_eq!(
        call(
            &e,
            "board_update",
            json!({"id": 1, "title": "New", "acceptance": "works"})
        ),
        Ok("Updated T-1.".into())
    );
    let t = ticket(&e, 1).unwrap();
    assert_eq!((t.title.as_str(), t.acceptance.as_str()), ("New", "works"));
    user_ticket(&e, "Running");
    e.eng.input(P, 2, Input::Start).unwrap();
    e.eng.idle();
    let err = call(&e, "board_update", json!({"id": 2, "title": "x"})).unwrap_err();
    assert!(err.contains("only backlog tickets can be edited"), "{err}");
}

#[test]
fn board_reorder_sets_backlog_order() {
    let Some(e) = env(json!({"auto_start": false})) else {
        return;
    };
    for t in ["a", "b", "c"] {
        call(&e, "board_create", json!({"title": t})).unwrap();
    }
    assert_eq!(
        call(&e, "board_reorder", json!({"ids": ["T-3", 1]})),
        Ok("Backlog order: T-3, T-1, T-2".into())
    );
    assert!(call(&e, "board_reorder", json!({"ids": ["x"]})).is_err());
    assert!(call(&e, "board_reorder", json!({})).is_err());
}

#[test]
fn board_answer_delivers_to_open_question() {
    let Some(e) = env(json!({})) else { return };
    user_ticket(&e, "Pick a db");
    assert_eq!(
        call(&e, "board_answer", json!({"id": 1, "text": "yes"})),
        Err("T-1 is not waiting on a question.".into())
    );
    e.eng
        .input(
            P,
            1,
            Input::Ask {
                question: "Use Postgres?".into(),
                detail: None,
                file: None,
                approval: false,
                level: None,
                must_ask_reason: None,
                options: vec![],
            },
        )
        .unwrap();
    assert_eq!(
        call(
            &e,
            "board_answer",
            json!({"id": 1, "text": "Yes, Postgres"})
        ),
        Ok("Answered T-1.".into())
    );
    assert_eq!(ticket(&e, 1).unwrap().state, TicketState::InProgress);
    let prompted = e
        .host
        .calls()
        .into_iter()
        .any(|c| matches!(c, HostCall::Prompt { text, .. } if text.contains("Yes, Postgres")));
    assert!(prompted);
}

#[test]
fn board_changes_lists_files() {
    let Some(e) = env(json!({})) else { return };
    user_ticket(&e, "Work");
    assert_eq!(
        call(&e, "board_changes", json!({"id": 1})),
        Ok("No changes yet.".into())
    );
    let run = e.eng.detail(P, 1).unwrap().run.unwrap();
    std::fs::write(run.worktree_path.join("b.txt"), "one\ntwo\n").unwrap();
    run_git(&run.worktree_path, &["add", "."]);
    run_git(&run.worktree_path, &["commit", "-q", "-m", "work"]);
    assert_eq!(
        call(&e, "board_changes", json!({"id": 1})),
        Ok("A b.txt (+2 -0)".into())
    );
    assert!(call(&e, "board_changes", json!({"id": 5})).is_err());
}

#[test]
fn delete_allowed_deletes() {
    let Some(e) = env(json!({"auto_start": false})) else {
        return;
    };
    call(&e, "board_create", json!({"title": "Doomed"})).unwrap();
    let h = answer_next(&e, true);
    assert_eq!(
        call(&e, "board_delete", json!({"id": 1})),
        Ok("Deleted T-1.".into())
    );
    h.join().unwrap();
    assert!(ticket(&e, 1).is_none());
    assert_eq!(
        confirm_calls(&e),
        [
            HostCall::ConfirmsChanged(1),
            HostCall::NeedsYou {
                agent: CHAT.into(),
                on: true
            },
            HostCall::Alert {
                agent: CHAT.into(),
                title: "Claude needs you".into(),
                body: "Delete T-1?".into(),
                kind: "needs-you".into(),
                ticket: None
            },
            HostCall::NeedsYou {
                agent: CHAT.into(),
                on: false
            },
            HostCall::ConfirmsChanged(0),
        ]
    );
    assert!(e.eng.pending_confirms().is_empty());
}

#[test]
fn delete_denied_keeps_ticket_and_errors() {
    let Some(e) = env(json!({"auto_start": false})) else {
        return;
    };
    call(&e, "board_create", json!({"title": "Keep"})).unwrap();
    let h = answer_next(&e, false);
    assert_eq!(
        call(&e, "board_delete", json!({"id": 1})),
        Err("The user denied deleting T-1. Do not retry; ask them in chat if you need to.".into())
    );
    h.join().unwrap();
    assert!(ticket(&e, 1).is_some());
}

#[test]
fn auto_mode_skips_confirms_for_asking_tools() {
    let Some(e) = env(json!({"auto_start": false, "agent_ticket_mode": "auto"})) else {
        return;
    };
    call(&e, "board_create", json!({"title": "Gone"})).unwrap();
    assert_eq!(
        call(&e, "board_delete", json!({"id": 1})),
        Ok("Deleted T-1.".into())
    );
    assert!(ticket(&e, 1).is_none());
    assert!(e.eng.pending_confirms().is_empty());
}

#[test]
fn approve_only_applies_to_review_tickets() {
    let Some(e) = env(json!({"auto_start": false, "agent_ticket_mode": "auto"})) else {
        return;
    };
    call(&e, "board_create", json!({"title": "Early"})).unwrap();
    assert_eq!(
        call(&e, "board_approve", json!({"id": 1})),
        Err("T-1 is backlog; only a ticket in Review can be approved.".into())
    );
    assert!(e.eng.pending_confirms().is_empty());
}

#[test]
fn confirm_times_out_with_clear_error() {
    let Some(e) = env(json!({"auto_start": false, "confirm_timeout_secs": 600})) else {
        return;
    };
    call(&e, "board_create", json!({"title": "Keep"})).unwrap();
    e.eng.set_confirm_wait(Duration::from_millis(50));
    assert_eq!(
        call(&e, "board_reset", json!({"id": 1})),
        Err("No answer from the user within 10 minutes; nothing was changed. Ask them in chat before trying again.".into())
    );
    assert!(e.eng.pending_confirms().is_empty());
    assert!(e.eng.respond_confirm(1, true).is_err(), "too late to allow");
}

#[test]
fn cancel_confirms_ends_the_wait() {
    let Some(e) = env(json!({"auto_start": false})) else {
        return;
    };
    call(&e, "board_create", json!({"title": "Keep"})).unwrap();
    approve_plans(&e);
    let eng = e.eng.clone();
    let h = std::thread::spawn(move || {
        while eng.pending_confirms().is_empty() {
            std::thread::sleep(Duration::from_millis(5));
        }
        eng.cancel_confirms("someone-else");
        assert_eq!(eng.pending_confirms().len(), 1);
        eng.cancel_confirms(CHAT);
    });
    assert_eq!(
        call(&e, "board_start", json!({"id": 1})),
        Err("The request was cancelled (the turn was stopped or the tab closed); nothing was changed.".into())
    );
    h.join().unwrap();
    assert_eq!(ticket(&e, 1).unwrap().state, TicketState::Backlog);
}

#[test]
fn refusals_come_before_any_card() {
    let Some(e) = env(json!({"auto_start": false})) else {
        return;
    };
    call(&e, "board_create", json!({"title": "x"})).unwrap();
    assert_eq!(
        call(&e, "board_move", json!({"id": 1, "to": "done"})),
        Err("Use board_approve to approve and merge a ticket in Review.".into())
    );
    assert!(call(&e, "board_move", json!({"id": 1, "to": "blocked"})).is_err());
    assert_eq!(
        call(&e, "board_move", json!({"id": 1, "to": "review"})),
        Err("A ticket reaches Review when its agent submits; it cannot be moved there.".into())
    );
    assert_eq!(
        call(&e, "board_move", json!({"id": 1, "to": "backlog"})),
        Err("T-1 is backlog; it cannot move to backlog.".into())
    );
    assert_eq!(
        call(&e, "board_send_back", json!({"id": 1, "notes": " "})),
        Err("say what needs changing".into())
    );
    assert_eq!(
        call(&e, "board_delete", json!({"id": 7})),
        Err("There is no T-7 on this board.".into())
    );
    assert!(call(&e, "board_approve", json!({"id": 1})).is_err());
    assert!(confirm_calls(&e).is_empty(), "{:?}", confirm_calls(&e));
}

#[test]
fn start_allowed_clears_proposed_and_starts() {
    let Some(e) = env(json!({})) else { return };
    call(&e, "board_create", json!({"title": "Go"})).unwrap();
    approve_plans(&e);
    let h = answer_next(&e, true);
    assert_eq!(
        call(&e, "board_start", json!({"id": "T-1"})),
        Ok("Started T-1.".into())
    );
    h.join().unwrap();
    e.eng.idle();
    let t = ticket(&e, 1).unwrap();
    assert_eq!((t.state, t.proposed), (TicketState::InProgress, false));
}

#[test]
fn move_to_in_progress_starts_and_to_backlog_resets() {
    let Some(e) = env(json!({"auto_start": false})) else {
        return;
    };
    call(&e, "board_create", json!({"title": "Work"})).unwrap();
    approve_plans(&e);
    let h = answer_next(&e, true);
    assert_eq!(
        call(&e, "board_move", json!({"id": 1, "to": "in_progress"})),
        Ok("Moved T-1 to In Progress.".into())
    );
    h.join().unwrap();
    e.eng.idle();
    let t = ticket(&e, 1).unwrap();
    assert_eq!((t.state, t.proposed), (TicketState::InProgress, false));
    assert!(e
        .host
        .calls()
        .iter()
        .any(|c| matches!(c, HostCall::Alert { body, .. } if body == "Move T-1 to In Progress?")));
    let h = answer_next(&e, true);
    assert_eq!(
        call(&e, "board_move", json!({"id": 1, "to": "backlog"})),
        Ok("Moved T-1 to Backlog.".into())
    );
    h.join().unwrap();
    e.eng.idle();
    assert_eq!(ticket(&e, 1).unwrap().state, TicketState::Backlog);
}

#[test]
fn reset_allowed() {
    let Some(e) = env(json!({"auto_start": false})) else {
        return;
    };
    user_ticket(&e, "Work");
    e.eng.input(P, 1, Input::Start).unwrap();
    e.eng.idle();
    let h = answer_next(&e, true);
    assert_eq!(
        call(&e, "board_reset", json!({"id": 1})),
        Ok("Reset T-1 to Backlog.".into())
    );
    h.join().unwrap();
    e.eng.idle();
    assert_eq!(ticket(&e, 1).unwrap().state, TicketState::Backlog);
}

#[test]
fn resume_allowed_with_note() {
    let Some(e) = env(json!({})) else { return };
    user_ticket(&e, "Work");
    e.eng
        .input(
            P,
            1,
            Input::Ask {
                question: "Which?".into(),
                detail: None,
                file: None,
                approval: false,
                level: None,
                must_ask_reason: None,
                options: vec![],
            },
        )
        .unwrap();
    let h = answer_next(&e, true);
    assert_eq!(
        call(
            &e,
            "board_resume",
            json!({"id": 1, "note": "use the first"})
        ),
        Ok("Resumed T-1.".into())
    );
    h.join().unwrap();
    assert_eq!(ticket(&e, 1).unwrap().state, TicketState::InProgress);
    let told = e.host.calls().into_iter().any(|c| match c {
        HostCall::Prompt { text, .. } => text.contains("use the first"),
        _ => false,
    });
    assert!(told);
}

#[test]
fn engine_error_after_allow_is_the_tool_error() {
    let Some(e) = env(json!({"auto_start": false})) else {
        return;
    };
    call(&e, "board_create", json!({"title": "x"})).unwrap();
    let h = answer_next(&e, true);
    let err = call(&e, "board_send_back", json!({"id": 1, "notes": "redo"})).unwrap_err();
    h.join().unwrap();
    assert!(!err.contains("denied") && !err.is_empty(), "{err}");
    assert_eq!(ticket(&e, 1).unwrap().state, TicketState::Backlog);
}

#[test]
fn two_confirms_of_one_tab_keep_needs_you_until_both_end() {
    let Some(e) = env(json!({"auto_start": false})) else {
        return;
    };
    call(&e, "board_create", json!({"title": "a"})).unwrap();
    call(&e, "board_create", json!({"title": "b"})).unwrap();
    let (e1, e2) = (e.eng.clone(), e.eng.clone());
    let t1 = std::thread::spawn(move || e1.board_call(CHAT, P, "board_delete", &json!({"id": 1})));
    let end = Instant::now() + Duration::from_secs(10);
    while e.eng.pending_confirms().is_empty() {
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(5));
    }
    let t2 = std::thread::spawn(move || e2.board_call(CHAT, P, "board_delete", &json!({"id": 2})));
    while e.eng.pending_confirms().len() < 2 {
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(5));
    }
    let p = e.eng.pending_confirms();
    assert_eq!(
        p.iter().map(|r| r.ticket_id).collect::<Vec<_>>(),
        [1, 2],
        "oldest first"
    );
    e.eng.respond_confirm(p[0].id, false).unwrap();
    assert!(t1.join().unwrap().is_err());
    let offs = |e: &Env| {
        e.host
            .calls()
            .iter()
            .filter(|c| matches!(c, HostCall::NeedsYou { agent, on: false } if agent == CHAT))
            .count()
    };
    assert_eq!(offs(&e), 0, "T-2's confirm still needs you");
    e.eng.respond_confirm(p[1].id, true).unwrap();
    assert_eq!(t2.join().unwrap(), Ok("Deleted T-2.".into()));
    assert_eq!(offs(&e), 1);
    assert!(ticket(&e, 1).is_some() && ticket(&e, 2).is_none());
}

#[test]
fn start_and_move_on_a_full_board_report_queued() {
    let Some(e) = env(json!({"max_concurrent": 1})) else {
        return;
    };
    for t in ["a", "b", "c"] {
        call(&e, "board_create", json!({"title": t})).unwrap();
    }
    approve_plans(&e);
    let h = answer_next(&e, true);
    assert_eq!(
        call(&e, "board_start", json!({"id": 1})),
        Ok("Started T-1.".into())
    );
    h.join().unwrap();
    e.eng.idle();
    let h = answer_next(&e, true);
    assert_eq!(
        call(&e, "board_start", json!({"id": 2})),
        Ok("T-2 queued: Waiting for a free slot (1 of 1 running).".into())
    );
    h.join().unwrap();
    let h = answer_next(&e, true);
    assert_eq!(
        call(&e, "board_move", json!({"id": 3, "to": "in_progress"})),
        Ok("T-3 queued: Waiting for a free slot (1 of 1 running).".into())
    );
    h.join().unwrap();
    e.eng.idle();
    assert_eq!(ticket(&e, 2).unwrap().state, TicketState::Backlog);
    assert_eq!(ticket(&e, 3).unwrap().state, TicketState::Backlog);
}

#[test]
fn board_create_epic_and_child() {
    let Some(e) = env(json!({"auto_start": false})) else {
        return;
    };
    let out = call(&e, "board_create", json!({"title": "Big", "kind": "epic"})).unwrap();
    assert!(out.starts_with("Created T-1"), "{out}");
    let out = call(&e, "board_create", json!({"title": "Part", "parent_id": 1})).unwrap();
    assert!(out.starts_with("Created T-1.1"), "{out}");
    assert_eq!(
        ticket(&e, 1).unwrap().kind,
        crate::tickets::TicketKind::Epic
    );
    assert_eq!(ticket(&e, 2).unwrap().parent_id, Some(1));
    // Validation errors surface verbatim.
    let err = call(&e, "board_create", json!({"title": "Deep", "parent_id": 2})).unwrap_err();
    assert_eq!(err, "sub-tasks need an open epic as parent");
    let err = call(&e, "board_create", json!({"title": "X", "kind": "saga"})).unwrap_err();
    assert!(err.contains("saga"), "{err}");
}

#[test]
fn board_get_accepts_dotted_label() {
    let Some(e) = env(json!({"auto_start": false})) else {
        return;
    };
    call(&e, "board_create", json!({"title": "Big", "kind": "epic"})).unwrap();
    call(&e, "board_create", json!({"title": "Flat"})).unwrap();
    call(
        &e,
        "board_create",
        json!({"title": "Part A", "parent_id": 1}),
    )
    .unwrap();
    for r in ["T-1.1", "1.1"] {
        let out = call(&e, "board_get", json!({"id": r})).unwrap();
        assert!(out.starts_with("T-1.1: Part A"), "{out}");
    }
    let err = call(&e, "board_get", json!({"id": "T-1.7"})).unwrap_err();
    assert!(err.contains("There is no T-1.7"), "{err}");
    // A plain number still names the ticket by its real id.
    let out = call(&e, "board_get", json!({"id": 3})).unwrap();
    assert!(out.starts_with("T-1.1: Part A"), "{out}");
}

#[test]
fn board_tools_name_the_check_state() {
    let Some(e) = env(json!({"check_command": "sleep 1"})) else {
        return;
    };
    user_ticket(&e, "one");
    e.eng.idle();
    let slot = crate::tickets::checks::slot(&format!("hmux checks for T-7 of {P}"), || true);
    let submit = Input::Submit {
        summary: "done".into(),
        has_commits: true,
        dirty: false,
    };
    e.eng.input(P, 1, submit).unwrap();
    let until = |what: &str| {
        let end = Instant::now() + Duration::from_secs(20);
        while !call(&e, "board_list", json!({})).unwrap().contains(what) {
            assert!(Instant::now() < end, "never read {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    until("T-1 [in_progress: waiting to run checks, after T-7]");
    let got = call(&e, "board_get", json!({"id": 1})).unwrap();
    assert!(
        got.contains("State: in_progress: waiting to run checks, after T-7"),
        "{got}"
    );
    drop(slot);
    until("T-1 [in_progress: running checks for ");
    let got = call(&e, "board_get", json!({"id": 1})).unwrap();
    assert!(
        got.contains("State: in_progress: running checks for "),
        "{got}"
    );
    e.eng.idle();
}

#[test]
fn board_list_nests_children() {
    let Some(e) = env(json!({"auto_start": false})) else {
        return;
    };
    call(&e, "board_create", json!({"title": "Big", "kind": "epic"})).unwrap();
    call(&e, "board_create", json!({"title": "Flat"})).unwrap();
    call(
        &e,
        "board_create",
        json!({"title": "Part A", "parent_id": 1}),
    )
    .unwrap();
    call(
        &e,
        "board_create",
        json!({"title": "Part B", "parent_id": 1}),
    )
    .unwrap();
    let out = call(&e, "board_list", json!({})).unwrap();
    let epic = out.find("\n  T-1 [backlog] Big").expect(&out);
    let a = out.find("\n    T-1.1 [backlog] Part A").expect(&out);
    let b = out.find("\n    T-1.2 [backlog] Part B").expect(&out);
    assert!(epic < a && a < b, "{out}");
    // Sub-tasks are listed once, under their epic, and the column counts top-level cards.
    assert_eq!(out.matches("Part A").count(), 1, "{out}");
    assert!(out.contains("Backlog (2)"), "{out}");
}

#[test]
fn epic_create_and_start_warn_without_check_command() {
    let note = "No check command: tests won't run automatically. Set one in board settings.";
    let Some(e) = env(json!({})) else { return };
    let out = call(&e, "board_create", json!({"title": "Big", "kind": "epic"})).unwrap();
    assert!(out.ends_with(note), "{out}");
    let out = call(&e, "board_create", json!({"title": "Plain"})).unwrap();
    assert!(!out.contains("No check command"), "{out}");
    call(&e, "board_create", json!({"title": "Part", "parent_id": 1})).unwrap();
    approve_plans(&e);
    let h = answer_next(&e, true);
    let out = call(&e, "board_start", json!({"id": 1})).unwrap();
    h.join().unwrap();
    assert!(out.ends_with(note), "{out}");
    e.eng.idle();
}

#[test]
fn epic_create_is_quiet_with_a_check_command() {
    let Some(e) = env(json!({"check_command": "true"})) else {
        return;
    };
    let out = call(&e, "board_create", json!({"title": "Big", "kind": "epic"})).unwrap();
    assert!(!out.contains("No check command"), "{out}");
}

fn epic_with_subs(e: &Env, extra: &[Value]) -> Vec<String> {
    call(e, "board_create", json!({"title": "Big", "kind": "epic"})).unwrap();
    let out = extra
        .iter()
        .map(|x| {
            let mut args = json!({"title": "Part", "parent_id": 1});
            args.as_object_mut()
                .unwrap()
                .extend(x.as_object().unwrap().clone());
            call(e, "board_create", args).unwrap()
        })
        .collect();
    e.eng.idle();
    out
}

fn running(e: &Env) -> Vec<u32> {
    e.eng
        .tickets(P)
        .unwrap()
        .iter()
        .filter(|t| t.kind == crate::tickets::TicketKind::Task)
        .filter(|t| t.state == TicketState::InProgress)
        .map(|t| t.id)
        .collect()
}

fn finish(e: &Env, id: u32) {
    e.eng
        .with_db(|db| {
            db.transition(P, id, |t| {
                t.state = TicketState::Done;
                Ok(vec![])
            })
        })
        .unwrap();
    e.eng.after(P);
    e.eng.idle();
}

fn auto_env() -> Option<Env> {
    env(json!({"auto_start": true, "max_concurrent": 4, "agent_ticket_mode": "auto"}))
}

#[test]
fn chat_sub_tasks_start_one_at_a_time() {
    let Some(e) = auto_env() else {
        return;
    };
    let out = epic_with_subs(&e, &[json!({}), json!({}), json!({}), json!({})]);
    approve_plans(&e);
    assert!(!out[0].contains("starts after"), "{}", out[0]);
    assert!(out[1].contains("T-1.2 starts after T-1.1."), "{}", out[1]);
    assert!(out[3].contains("T-1.4 starts after T-1.3."), "{}", out[3]);
    for id in 2..=5 {
        assert_eq!(running(&e), [id]);
        finish(&e, id);
    }
}

#[test]
fn parallel_sub_tasks_start_together_within_the_limit() {
    let Some(e) = env(json!({
        "auto_start": true, "max_concurrent": 2, "agent_ticket_mode": "auto"
    })) else {
        return;
    };
    let p = json!({"parallel": true});
    let out = epic_with_subs(&e, &[p.clone(), p.clone(), p]);
    approve_plans(&e);
    assert!(out.iter().all(|o| !o.contains("starts after")), "{out:?}");
    assert_eq!(running(&e), [2, 3]);
}

#[test]
fn deleting_a_link_does_not_start_the_rest_early() {
    let Some(e) = auto_env() else {
        return;
    };
    epic_with_subs(&e, &[json!({}), json!({}), json!({})]);
    approve_plans(&e);
    e.eng.delete(P, 3).unwrap();
    e.eng.idle();
    assert_eq!(running(&e), [2]);
    assert_eq!(
        ticket(&e, 4).unwrap().starts_after,
        [crate::tickets::Wait::Ticket(2)]
    );
}

#[test]
fn after_names_what_to_wait_for_and_refuses_bad_references() {
    let Some(e) = env(json!({"auto_start": false})) else {
        return;
    };
    epic_with_subs(&e, &[json!({}), json!({})]);
    let top = call(&e, "board_create", json!({"title": "Alone"})).unwrap();
    assert!(!top.contains("starts after"), "{top}");
    assert_eq!(ticket(&e, 4).unwrap().starts_after, []);
    let out = call(
        &e,
        "board_create",
        json!({"title": "Later", "after": "T-4"}),
    )
    .unwrap();
    assert!(out.contains("T-5 starts after T-4."), "{out}");
    let out = call(
        &e,
        "board_create",
        json!({"title": "Part", "parent_id": 1, "after": "T-1.1"}),
    )
    .unwrap();
    assert!(out.contains("T-1.3 starts after T-1.1."), "{out}");
    let before = e.eng.tickets(P).unwrap().len();
    for (args, want) in [
        (json!({"after": "T-99"}), "no T-99"),
        (json!({"after": "T-1.9"}), "no T-1.9"),
        (json!({"after": "soon"}), "no ticket or local branch"),
        (json!({"after": "T-4", "parent_id": 1}), "sibling"),
        (json!({"after": "T-1.1", "parallel": true}), "not both"),
    ] {
        let mut a = args.clone();
        a["title"] = json!("Bad");
        let err = call(&e, "board_create", a).unwrap_err();
        assert!(err.contains(want), "{args}: {err}");
    }
    assert_eq!(e.eng.tickets(P).unwrap().len(), before);
}

#[test]
fn board_update_sets_and_clears_what_a_ticket_starts_after() {
    let Some(e) = env(json!({"auto_start": false})) else {
        return;
    };
    epic_with_subs(&e, &[json!({}), json!({})]); // 1, with 2 and 3
    for title in ["A", "B", "C"] {
        call(&e, "board_create", json!({"title": title})).unwrap(); // 4, 5, 6
    }
    let set = |id: u32, after: &str| call(&e, "board_update", json!({"id": id, "after": after}));
    let out = set(4, "T-5").unwrap();
    assert!(out.contains("T-4 starts after T-5."), "{out}");
    let out = call(&e, "board_get", json!({"id": 4})).unwrap();
    assert!(out.contains("Starts after: T-5"), "{out}");
    // Other edits leave the order alone.
    call(&e, "board_update", json!({"id": 4, "title": "A2"})).unwrap();
    assert_eq!(
        ticket(&e, 4).unwrap().starts_after,
        [crate::tickets::Wait::Ticket(5)]
    );
    set(5, "T-6").unwrap();
    set(1, "T-4").unwrap();
    for (id, after, want) in [
        (4, "T-4", "waiting for"),
        (6, "T-4", "waiting for"),
        // The epic waits for T-4, so its sub-tasks do too.
        (4, "T-1", "waiting for"),
        (4, "T-1.1", "waiting for"),
        (1, "T-1.2", "waiting for"),
        (2, "T-1.2", "waiting for"),
        (2, "T-4", "sibling"),
        (4, "T-99", "no T-99"),
    ] {
        let err = set(id, after).unwrap_err();
        assert!(err.contains(want), "{id} after {after}: {err}");
    }
    assert_eq!(
        ticket(&e, 4).unwrap().starts_after,
        [crate::tickets::Wait::Ticket(5)]
    );
    let out = set(4, "none").unwrap();
    assert!(out.contains("waits for no other ticket"), "{out}");
    assert_eq!(ticket(&e, 4).unwrap().starts_after, []);
    set(3, "none").unwrap();
    assert_eq!(ticket(&e, 3).unwrap().starts_after, []);
}

#[test]
fn board_start_and_move_refuse_an_unplanned_ticket_in_either_mode() {
    for mode in ["auto", "hold"] {
        let Some(e) = env(json!({"agent_ticket_mode": mode})) else {
            return;
        };
        call(&e, "board_create", json!({"title": "x"})).unwrap();
        for (tool, args) in [
            ("board_start", json!({"id": 1})),
            ("board_move", json!({"id": 1, "to": "in_progress"})),
        ] {
            let err = call(&e, tool, args).unwrap_err();
            assert!(err.contains("is being planned"), "{mode} {tool}: {err}");
        }
        assert!(confirm_calls(&e).is_empty());
        assert_eq!(ticket(&e, 1).unwrap().state, TicketState::Backlog);
    }
}

#[test]
fn a_leads_sub_task_on_a_running_epic_is_not_gated() {
    let Some(e) = env(json!({})) else {
        return;
    };
    let epic = e
        .eng
        .create(
            P,
            NewTicket {
                title: "e".into(),
                description: String::new(),
                acceptance: String::new(),
                created_by: CreatedBy::Chat,
                proposed: true,
                screenshots: Vec::new(),
                starts_after: Vec::new(),
                kind: crate::tickets::TicketKind::Epic,
                parent_id: None,
            },
        )
        .unwrap();
    let sub = e
        .eng
        .create(
            P,
            NewTicket {
                title: "s".into(),
                description: String::new(),
                acceptance: String::new(),
                created_by: CreatedBy::Ticket(epic.id),
                proposed: false,
                screenshots: Vec::new(),
                starts_after: Vec::new(),
                kind: crate::tickets::TicketKind::Task,
                parent_id: Some(epic.id),
            },
        )
        .unwrap();
    assert!(!crate::tickets::autoplan::unplanned(&sub, None));
}

#[test]
fn board_tools_name_both_states() {
    let dir = tempfile::tempdir().unwrap();
    let command = format!(
        "until [ -e '{g}' ]; do [ -d '{d}' ] || exit 1; sleep 0.02; done",
        g = dir.path().join("gate").display(),
        d = dir.path().display()
    );
    let Some(e) = env(json!({"reviewer_enabled": true, "check_command": command})) else {
        return;
    };
    user_ticket(&e, "one");
    e.eng.idle();
    let submit = Input::Submit {
        summary: "done".into(),
        has_commits: true,
        dirty: false,
    };
    e.eng.input(P, 1, submit).unwrap();
    let until = |what: &str| {
        let end = Instant::now() + Duration::from_secs(20);
        while !call(&e, "board_list", json!({})).unwrap().contains(what) {
            assert!(Instant::now() < end, "never read {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    until("T-1 [review: reviewing, running checks for ");
    let summary = "ok".into();
    e.eng.input(P, 1, Input::ReviewPass { summary }).unwrap();
    until("T-1 [review: review passed, running checks for ");
    std::fs::write(dir.path().join("gate"), "").unwrap();
    e.eng.idle();
}

#[test]
fn board_message_reaches_a_working_agent_only_with_the_setting() {
    let Some(e) = env(json!({"auto_start": false})) else {
        return;
    };
    user_ticket(&e, "Work");
    let send = || {
        call(
            &e,
            "board_message",
            json!({"id": 1, "text": "Login is back."}),
        )
    };
    assert!(send().unwrap_err().contains("does not let chats message"));
    e.eng
        .with_db(|db| {
            config::save_override(db, Some(P), &json!({"chats_message_ticket_agents": true}))
        })
        .unwrap();
    assert!(send().unwrap_err().contains("only a ticket in progress"));
    commands::ticket_start(&e.eng, P, 1).unwrap();
    e.eng.idle();
    assert_eq!(send().unwrap(), "Sent to T-1's agent.");
    let run = e.eng.with_db(|db| db.active_run(P, 1)).unwrap().unwrap();
    assert!(e.host.calls().iter().any(|c| matches!(c, HostCall::Prompt { agent, text, .. }
        if *agent == run.agent_id && text.contains("not from the user") && text.ends_with("Login is back."))));
}

fn linked(e: &Env, tool: &str, args: Value) -> Result<String, String> {
    e.eng
        .board_call(hmux_core::link_board::LINKED_CHAT, P, tool, &args)
}

/// The tool of each `linked_chat` line in a ticket's history, oldest first.
fn linked_lines(e: &Env, id: u32) -> Vec<String> {
    e.eng
        .with_db(|db| db.events(P, id))
        .unwrap()
        .iter()
        .filter(|ev| ev.kind == "linked_chat")
        .map(|ev| ev.payload["tool"].as_str().unwrap().to_string())
        .collect()
}

fn newest(e: &Env, id: u32) -> Option<String> {
    linked_lines(e, id).pop()
}

fn to_review(e: &Env, id: u32) {
    e.eng
        .with_db(|db| {
            db.transition(P, id, |t| {
                t.state = TicketState::Review;
                t.sub_status = None;
                Ok(vec![])
            })
        })
        .unwrap();
}

#[test]
fn a_linked_chats_changes_are_in_the_history() {
    let Some(e) = env(json!({"auto_start": false, "agent_ticket_mode": "auto"})) else {
        return;
    };
    linked(&e, "board_create", json!({"title": "From the Mac"})).unwrap();
    assert_eq!(newest(&e, 1).as_deref(), Some("board_create"));
    linked(&e, "board_update", json!({"id": 1, "title": "Renamed"})).unwrap();
    assert_eq!(newest(&e, 1).as_deref(), Some("board_update"));

    let t = user_ticket(&e, "Work").id;
    linked(&e, "board_start", json!({"id": t})).unwrap();
    e.eng.idle();
    assert_eq!(newest(&e, t).as_deref(), Some("board_start"));
    e.eng
        .input(
            P,
            t,
            Input::Ask {
                question: "Which?".into(),
                detail: None,
                file: None,
                approval: false,
                level: None,
                must_ask_reason: None,
                options: vec![],
            },
        )
        .unwrap();
    linked(&e, "board_answer", json!({"id": t, "text": "The first"})).unwrap();
    e.eng.idle();
    assert_eq!(newest(&e, t).as_deref(), Some("board_answer"));
    to_review(&e, t);
    linked(&e, "board_send_back", json!({"id": t, "notes": "redo"})).unwrap();
    e.eng.idle();
    assert_eq!(newest(&e, t).as_deref(), Some("board_send_back"));

    let p = user_ticket(&e, "Planned").id;
    let step = crate::tickets::PlanStep {
        n: 1,
        title: "s".into(),
        files: Vec::new(),
        new_files: Vec::new(),
        change: "c".into(),
        check: "k".into(),
        sub: None,
        status: crate::tickets::StepStatus::Todo,
        note: String::new(),
    };
    e.eng
        .with_db(|db| {
            db.set_design(P, p, "design")?;
            db.set_plan(P, p, &[step])
        })
        .unwrap();
    linked(&e, "board_approve_plan", json!({"id": p})).unwrap();
    e.eng.idle();
    assert_eq!(newest(&e, p).as_deref(), Some("board_approve_plan"));
}

#[test]
fn only_a_linked_chats_changes_are_marked() {
    let Some(e) = env(json!({"auto_start": false, "agent_ticket_mode": "auto"})) else {
        return;
    };
    call(&e, "board_create", json!({"title": "Here"})).unwrap();
    call(&e, "board_update", json!({"id": 1, "title": "Still here"})).unwrap();
    assert!(linked_lines(&e, 1).is_empty());
    linked(&e, "board_get", json!({"id": 1})).unwrap();
    linked(&e, "board_list", json!({})).unwrap();
    linked(&e, "board_reorder", json!({"ids": [1]})).unwrap();
    linked(&e, "board_answer", json!({"id": 1, "text": "yes"})).unwrap_err();
    assert!(linked_lines(&e, 1).is_empty());
}

// ---- after: several tickets and local branches ----

/// A local branch `name` off main with one commit of its own.
fn worked_branch(e: &Env, name: &str) {
    let repo = e._repo.path();
    run_git(repo, &["checkout", "-q", "-b", name]);
    std::fs::write(repo.join(format!("{name}.txt")), "x\n").unwrap();
    run_git(repo, &["add", "."]);
    run_git(repo, &["commit", "-q", "-m", "work"]);
    run_git(repo, &["checkout", "-q", "main"]);
}

fn waits(e: &Env, id: u32) -> Vec<crate::tickets::Wait> {
    ticket(e, id).unwrap().starts_after
}

fn branch_wait(e: &Env, id: u32) -> crate::tickets::BranchWait {
    waits(e, id)
        .into_iter()
        .find_map(|w| match w {
            crate::tickets::Wait::Branch(b) => Some(b),
            _ => None,
        })
        .expect("a branch wait")
}

/// Env with tickets T-1 "A" and T-2 "B", not auto-started.
fn two_tickets() -> Option<Env> {
    let e = env(json!({"auto_start": false}))?;
    for title in ["A", "B"] {
        call(&e, "board_create", json!({"title": title})).unwrap();
    }
    Some(e)
}

#[test]
fn after_takes_a_list_of_tickets_and_branches() {
    let Some(e) = two_tickets() else {
        return;
    };
    use crate::tickets::{BranchState, Wait};
    let out = call(
        &e,
        "board_create",
        json!({"title": "Both", "after": ["T-1", 2, "t-1"]}),
    )
    .unwrap();
    assert!(out.contains("T-3 starts after T-1 and T-2."), "{out}");
    assert_eq!(waits(&e, 3), [Wait::Ticket(1), Wait::Ticket(2)]);
    worked_branch(&e, "side");
    run_git(e._repo.path(), &["branch", "fresh"]);
    let out = call(
        &e,
        "board_create",
        json!({"title": "Mixed", "after": ["T-1", "side", "fresh"]}),
    )
    .unwrap();
    assert!(
        out.contains("T-4 starts after T-1, side and fresh."),
        "{out}"
    );
    assert!(out.contains("fresh has no commits of its own yet"), "{out}");
    assert!(!out.contains("side has no commits"), "{out}");
    let b = branch_wait(&e, 4);
    assert_eq!(
        (b.name.as_str(), b.own, b.state),
        ("side", true, BranchState::Open)
    );
    assert!(b.tip.is_some());
    for (after, want) in [
        (json!(["T-1", "none"]), "stands alone"),
        (json!(["T-1", ""]), "ticket number"),
        (json!("nope"), "no ticket or local branch \"nope\""),
        (json!("main"), "main is the base branch"),
    ] {
        let err = call(&e, "board_create", json!({"title": "Bad", "after": after})).unwrap_err();
        assert!(err.contains(want), "{after}: {err}");
    }
    // Clearing: "none" or an empty list.
    let out = call(&e, "board_update", json!({"id": 3, "after": []})).unwrap();
    assert!(out.contains("It waits for no other ticket."), "{out}");
    assert!(waits(&e, 3).is_empty());
}

#[test]
fn a_loop_through_any_entry_is_refused() {
    let Some(e) = two_tickets() else {
        return;
    };
    call(&e, "board_create", json!({"title": "C", "after": "T-1"})).unwrap();
    let err = call(
        &e,
        "board_update",
        json!({"id": 1, "after": ["T-2", "T-3"]}),
    )
    .unwrap_err();
    assert!(err.contains("T-1 can't start after T-3"), "{err}");
    assert!(waits(&e, 1).is_empty());
}

#[test]
fn a_running_tickets_branch_becomes_that_ticket_and_closes_a_loop() {
    let Some(e) = env(json!({"auto_start": false})) else {
        return;
    };
    user_ticket(&e, "Runs");
    e.eng.input(P, 1, Input::Start).unwrap();
    e.eng.idle();
    let branch = e
        .eng
        .with_db(|db| db.active_run(P, 1))
        .unwrap()
        .expect("running")
        .branch;
    call(
        &e,
        "board_create",
        json!({"title": "Next", "after": branch.clone()}),
    )
    .unwrap();
    assert_eq!(waits(&e, 2), [crate::tickets::Wait::Ticket(1)]);
    // Its own branch is itself. Put back by hand, so the run is still active.
    e.eng
        .with_db(|db| {
            db.transition(P, 1, |t| {
                t.state = TicketState::Backlog;
                Ok(vec![])
            })
        })
        .unwrap();
    let err = call(&e, "board_update", json!({"id": 1, "after": branch})).unwrap_err();
    assert!(err.contains("T-1 can't start after T-1"), "{err}");
}

#[test]
fn a_sub_task_cannot_wait_for_a_branch() {
    let Some(e) = env(json!({"auto_start": false})) else {
        return;
    };
    worked_branch(&e, "side");
    epic_with_subs(&e, &[json!({})]);
    let err = call(
        &e,
        "board_create",
        json!({"title": "Part", "parent_id": 1, "after": "side"}),
    )
    .unwrap_err();
    assert!(err.contains("let the epic wait for side"), "{err}");
    let err = call(&e, "board_update", json!({"id": 2, "after": "side"})).unwrap_err();
    assert!(err.contains("let the epic wait for side"), "{err}");
}

#[test]
fn an_edit_keeps_what_is_known_about_a_branch_that_stays() {
    let Some(e) = two_tickets() else {
        return;
    };
    run_git(e._repo.path(), &["branch", "side"]);
    call(&e, "board_create", json!({"title": "C", "after": "side"})).unwrap();
    e.eng
        .with_db(|db| {
            db.transition(P, 3, |t| {
                let crate::tickets::Wait::Branch(b) = &mut t.starts_after[0] else {
                    unreachable!()
                };
                b.own = true;
                b.tip = Some("abc".into());
                Ok(vec![])
            })
        })
        .unwrap();
    call(
        &e,
        "board_update",
        json!({"id": 3, "after": ["T-1", "side"]}),
    )
    .unwrap();
    let b = branch_wait(&e, 3);
    assert_eq!((b.own, b.tip.as_deref()), (true, Some("abc")));
    // Even one that is gone by now can stay.
    run_git(e._repo.path(), &["branch", "-q", "-D", "side"]);
    call(
        &e,
        "board_update",
        json!({"id": 3, "after": ["side", "T-2"]}),
    )
    .unwrap();
    assert_eq!(branch_wait(&e, 3).tip.as_deref(), Some("abc"));
}

#[test]
fn board_get_says_why_a_deleted_branch_needs_the_user() {
    let Some(e) = two_tickets() else {
        return;
    };
    // As after the first run, which saves the base branch.
    e.eng
        .with_db(|db| config::save_override(db, Some(P), &json!({"base_branch": "main"})))
        .unwrap();
    worked_branch(&e, "side");
    call(
        &e,
        "board_create",
        json!({"title": "C", "after": ["T-1", "side"]}),
    )
    .unwrap();
    let out = call(&e, "board_get", json!({"id": 3})).unwrap();
    assert!(
        out.contains("Starts after: T-1 (Backlog), side (Not merged yet)"),
        "{out}"
    );
    run_git(e._repo.path(), &["branch", "-q", "-D", "side"]);
    e.eng.check_branches(P);
    let want = "side was deleted without being merged into main.";
    let out = call(&e, "board_get", json!({"id": 3})).unwrap();
    assert!(out.contains(&format!("Needs the user: {want}")), "{out}");
    assert!(out.contains("side (Needs you)"), "{out}");
    let out = call(&e, "board_list", json!({})).unwrap();
    assert!(out.contains(&format!("needs the user: {want}")), "{out}");
}
