use std::path::Path;
use std::process::Command;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::*;
use crate::link::board::Fail;
use crate::tickets::db::Db;
use crate::tickets::engine::{AgentEvent, TicketEngine};
use crate::tickets::fake_host::{FakeHost, HostCall};
use crate::tickets::git;
use crate::tickets::machine::{Input, SUB_REVIEWING};
use crate::tickets::{
    config, CreatedBy, ModelPick, ModelTier, NewTicket, PickedBy, Ticket, TicketState,
};
use hmux_core::must_ask::{self, MustAsk, LEVEL_SCALE, OLD_LEVEL_SCALE, REASONS};

const P: &str = "p";
const AGENT: &str = "agent-1";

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

/// A project with one started ticket (T-1, agent-1) unless `start` is false.
fn env(cfg: Value) -> Option<Env> {
    env_with(cfg, true)
}

fn env_with(cfg: Value, first: bool) -> Option<Env> {
    if Command::new("git").arg("--version").output().is_err() {
        println!("git not available; skipping");
        return None;
    }
    let repo = tempfile::tempdir().unwrap();
    let wt = tempfile::tempdir().unwrap();
    run_git(repo.path(), &["init", "-q", "-b", "main"]);
    // The engine's own `git merge` has no -c flags: without a repo identity it
    // fails on a machine with no global one (CI), so the tests would too.
    run_git(repo.path(), &["config", "user.name", "t"]);
    run_git(repo.path(), &["config", "user.email", "t@t"]);
    std::fs::write(repo.path().join("a.txt"), "a\n").unwrap();
    run_git(repo.path(), &["add", "."]);
    run_git(repo.path(), &["commit", "-q", "-m", "init"]);
    let dir = repo.path().canonicalize().unwrap();
    let host = Arc::new(FakeHost::new(Some(dir), wt.path().to_path_buf()));
    let mut db = Db::open_in_memory().unwrap();
    config::save_override(&mut db, Some(P), &cfg).unwrap();
    let eng = TicketEngine::new(db, host.clone());
    if first {
        eng.create(P, new_ticket("Add widget", false, None))
            .unwrap();
    }
    eng.idle();
    Some(Env {
        _repo: repo,
        _wt: wt,
        host,
        eng,
    })
}

fn new_ticket(title: &str, proposed: bool, parent: Option<u32>) -> NewTicket {
    NewTicket {
        title: title.into(),
        description: "make a widget".into(),
        acceptance: "widget exists".into(),
        created_by: CreatedBy::User,
        proposed,
        screenshots: Vec::new(),
        starts_after: Vec::new(),
        kind: crate::tickets::TicketKind::Task,
        parent_id: parent,
    }
}

fn ticket(e: &Env, id: u32) -> Ticket {
    e.eng.detail(P, id).unwrap().ticket
}

fn call(e: &Env, tool: &str, args: Value) -> Result<String, String> {
    e.eng.call(AGENT, tool, &args)
}

fn commit_file(e: &Env, name: &str) {
    let run = e.eng.detail(P, 1).unwrap().run.unwrap();
    std::fs::write(run.worktree_path.join(name), "x\n").unwrap();
    run_git(&run.worktree_path, &["add", "."]);
    run_git(&run.worktree_path, &["commit", "-q", "-m", "work"]);
}

fn wait_until(what: &str, f: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn prompts(e: &Env) -> Vec<String> {
    e.host
        .calls()
        .into_iter()
        .filter_map(|c| match c {
            HostCall::Prompt { text, .. } => Some(text),
            _ => None,
        })
        .collect()
}

#[test]
fn only_agents_with_an_active_run_are_ticket_agents() {
    let Some(e) = env(json!({})) else { return };
    assert!(e.eng.is_ticket_agent(AGENT));
    assert!(!e.eng.is_ticket_agent("stranger"));
    let err = e
        .eng
        .call("stranger", "ticket_get", &json!({}))
        .unwrap_err();
    assert!(err.contains("not working on a ticket"), "{err}");
    assert!(call(&e, "ticket_bogus", json!({})).is_err());
}

#[test]
fn get_lists_the_ticket_and_send_back_notes() {
    let Some(e) = env(json!({"check_command": "true"})) else {
        return;
    };
    commit_file(&e, "w.txt");
    call(&e, "ticket_submit_for_review", json!({"summary": "done"})).unwrap();
    e.eng
        .input(
            P,
            1,
            Input::SendBack {
                notes: "rename the widget".into(),
            },
        )
        .unwrap();
    let t = call(&e, "ticket_get", json!({})).unwrap();
    for want in [
        "Add widget",
        "make a widget",
        "widget exists",
        "rename the widget",
        "main",
        "true",
        "hmux/t-1-add-widget",
    ] {
        assert!(t.contains(want), "missing {want:?} in:\n{t}");
    }
}

#[test]
fn progress_sets_text_and_notifies_board() {
    let Some(e) = env(json!({})) else { return };
    let before = e.host.calls().len();
    assert_eq!(
        call(&e, "ticket_progress", json!({"text": "halfway"})).unwrap(),
        "Noted."
    );
    assert_eq!(ticket(&e, 1).progress.as_deref(), Some("halfway"));
    assert!(e.host.calls()[before..].contains(&HostCall::BoardChanged));
    assert!(e
        .eng
        .detail(P, 1)
        .unwrap()
        .events
        .iter()
        .any(|ev| ev.kind == "progress"));
}

#[test]
fn create_limit_per_run() {
    let Some(e) = env(json!({"max_created_per_run": 2, "agent_ticket_mode": "hold"})) else {
        return;
    };
    for n in 0..2 {
        call(
            &e,
            "ticket_create",
            json!({"title": format!("follow-up {n}")}),
        )
        .unwrap();
    }
    let err = call(&e, "ticket_create", json!({"title": "one too many"})).unwrap_err();
    assert_eq!(
        err,
        "Ticket limit for this run reached (2). Mention the rest in your summary."
    );
    assert_eq!(e.eng.tickets(P).unwrap().len(), 3);
    assert_eq!(e.eng.detail(P, 1).unwrap().run.unwrap().created_count, 2);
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

#[test]
fn held_tickets_never_autostart() {
    let Some(e) = env(json!({"agent_ticket_mode": "hold"})) else {
        return;
    };
    let out = call(&e, "ticket_create", json!({"title": "idea"})).unwrap();
    assert!(out.contains("T-2"), "{out}");
    e.eng.idle();
    let t = ticket(&e, 2);
    assert!(t.proposed);
    assert_eq!(t.state, TicketState::Backlog);
}

#[test]
fn auto_mode_created_tickets_start() {
    let Some(e) = env(json!({"agent_ticket_mode": "auto"})) else {
        return;
    };
    call(&e, "ticket_create", json!({"title": "idea"})).unwrap();
    approve_plans(&e);
    assert!(!ticket(&e, 2).proposed);
    assert_eq!(ticket(&e, 2).state, TicketState::InProgress);
}

#[test]
fn created_ticket_records_parent() {
    let Some(e) = env(json!({"agent_ticket_mode": "hold"})) else {
        return;
    };
    call(
        &e,
        "ticket_create",
        json!({"title": "child", "description": "d", "acceptance": "a"}),
    )
    .unwrap();
    let t = ticket(&e, 2);
    assert_eq!(t.created_by, CreatedBy::Ticket(1));
    assert_eq!((t.description.as_str(), t.acceptance.as_str()), ("d", "a"));
    assert!(call(&e, "ticket_create", json!({"title": "  "})).is_err());
}

#[test]
fn subtask_created_ticket_names_its_creator_by_label() {
    let Some(e) = epic_env(json!({"max_concurrent": 3})) else {
        return;
    };
    let out = e
        .eng
        .call(
            &agent(&e, 2),
            "ticket_create",
            &json!({"title": "child", "after_this": true}),
        )
        .unwrap();
    assert!(out.starts_with("Created T-4."), "{out}");
    assert!(out.contains("It will start after T-1.1 is done."), "{out}");
    let d = crate::tickets::commands::ticket_detail(&e.eng, P, 4).unwrap();
    assert_eq!(d.ticket.created_by_label.as_deref(), Some("T-1.1"));
}

#[test]
fn create_with_after_this_records_the_parent() {
    let Some(e) = env(json!({"max_concurrent": 3})) else {
        return;
    };
    let out = call(
        &e,
        "ticket_create",
        json!({"title": "child", "after_this": true}),
    )
    .unwrap();
    assert!(out.contains("It will start after T-1 is done."), "{out}");
    e.eng.idle();
    let t = ticket(&e, 2);
    assert_eq!(t.starts_after, [crate::tickets::Wait::Ticket(1)]);
    assert_eq!(t.state, TicketState::Backlog, "waits for T-1");
}

#[test]
fn create_without_flag_is_unchanged() {
    let Some(e) = env(json!({"max_concurrent": 3})) else {
        return;
    };
    let out = call(
        &e,
        "ticket_create",
        json!({"title": "child", "after_this": false}),
    )
    .unwrap();
    assert_eq!(
        out,
        "Created T-2. It is planned first, then starts on its own."
    );
    call(&e, "ticket_create", json!({"title": "other"})).unwrap();
    approve_plans(&e);
    assert_eq!(ticket(&e, 2).starts_after, []);
    assert_eq!(ticket(&e, 3).starts_after, []);
    assert_eq!(ticket(&e, 2).state, TicketState::InProgress);
}

#[test]
fn create_with_after_this_in_hold_mode_is_still_proposed_and_waiting() {
    let Some(e) = env(json!({"agent_ticket_mode": "hold"})) else {
        return;
    };
    let out = call(
        &e,
        "ticket_create",
        json!({"title": "c", "after_this": true}),
    )
    .unwrap();
    assert!(out.contains("waits for the user to approve"), "{out}");
    assert!(out.contains("It will start after T-1 is done."), "{out}");
    let t = ticket(&e, 2);
    assert!(t.proposed);
    assert_eq!(t.starts_after, [crate::tickets::Wait::Ticket(1)]);
}

#[test]
fn ask_blocks_until_answer() {
    let Some(e) = env(json!({})) else { return };
    let eng = e.eng.clone();
    let h = std::thread::spawn(move || {
        eng.call(AGENT, "ticket_ask", &json!({"question": "which db?"}))
    });
    wait_until("blocked on ask", || {
        ticket(&e, 1).state == TicketState::Blocked
    });
    assert!(ticket(&e, 1).blocked_reason.unwrap().contains("which db?"));
    e.eng.answer(P, 1, "postgres").unwrap();
    assert_eq!(h.join().unwrap().unwrap(), "postgres");
    assert_eq!(ticket(&e, 1).state, TicketState::InProgress);
    assert!(
        !prompts(&e)
            .iter()
            .any(|p| p.contains("Answer to your question")),
        "waiter got it directly"
    );
}

#[test]
fn ask_extras_reach_the_open_ask() {
    let Some(e) = env(json!({})) else { return };
    assert_eq!(
        crate::tickets::commands::ticket_open_ask(&e.eng, AGENT).unwrap(),
        None
    );
    let eng = e.eng.clone();
    let h = std::thread::spawn(move || {
        eng.call(
            AGENT,
            "ticket_ask",
            &json!({"question": "Approve the mock?\nLong background", "detail": "More", "file": "docs/m.html", "approval": true}),
        )
    });
    wait_until("blocked on ask", || {
        ticket(&e, 1).state == TicketState::Blocked
    });
    let a = crate::tickets::commands::ticket_open_ask(&e.eng, AGENT)
        .unwrap()
        .unwrap();
    assert_eq!(a.question, "Approve the mock?");
    assert_eq!(a.detail.as_deref(), Some("Long background\n\nMore"));
    assert_eq!(a.file.as_deref(), Some("docs/m.html"));
    assert!(a.approval);
    assert_eq!((a.workspace_id.as_str(), a.id), (P, 1));
    let wt = e.eng.detail(P, 1).unwrap().run.unwrap().worktree_path;
    std::fs::write(wt.join("m.html"), "x").unwrap();
    let ok = crate::tickets::commands::ticket_file_path(&e.eng, P, 1, "m.html").unwrap();
    assert_eq!(ok, wt.canonicalize().unwrap().join("m.html"));
    for bad in ["../outside.txt", "/etc/passwd", "missing.html"] {
        assert!(
            crate::tickets::commands::ticket_file_path(&e.eng, P, 1, bad).is_err(),
            "{bad}"
        );
    }
    e.eng.answer(P, 1, "yes").unwrap();
    assert_eq!(h.join().unwrap().unwrap(), "yes");
    assert_eq!(
        crate::tickets::commands::ticket_open_ask(&e.eng, AGENT).unwrap(),
        None
    );
}

fn model_switches(e: &Env) -> Vec<String> {
    e.host
        .calls()
        .into_iter()
        .filter_map(|c| match c {
            HostCall::SetModel { model, .. } => Some(model),
            _ => None,
        })
        .collect()
}

#[test]
fn advisor_ask_escalates_once_logs_it_and_persists() {
    let Some(e) = env(json!({"advisor_enabled": true, "advisor_escalate_on_ask": true})) else {
        return;
    };
    assert!(model_switches(&e).is_empty(), "starts on the base model");
    let eng = e.eng.clone();
    let h = std::thread::spawn(move || eng.call(AGENT, "ticket_ask", &json!({"question": "q?"})));
    wait_until("blocked on ask", || {
        ticket(&e, 1).state == TicketState::Blocked
    });
    // The ticket is committed as Blocked before the effects run, so the host
    // call, the event and the run's model each can still be missing when the
    // state flips. `switch_model` does them in that order.
    wait_until("model switch", || !model_switches(&e).is_empty());
    assert_eq!(model_switches(&e), ["claude-opus-5-5"]);
    wait_until("escalation is logged", || {
        let evs = e.eng.detail(P, 1).unwrap().events;
        evs.iter().any(|ev| ev.kind == "advisor_escalated")
    });
    wait_until("run remembers it is escalated", || {
        let snap: serde_json::Value =
            serde_json::from_str(&e.eng.detail(P, 1).unwrap().run.unwrap().config_json).unwrap();
        snap["model"] == "claude-opus-5-5"
    });
    e.eng.answer(P, 1, "pg").unwrap();
    h.join().unwrap().unwrap();
    // A second ask on the same run does not switch again.
    let eng = e.eng.clone();
    let h =
        std::thread::spawn(move || eng.call(AGENT, "ticket_ask", &json!({"question": "again?"})));
    wait_until("blocked again", || {
        ticket(&e, 1).state == TicketState::Blocked
    });
    e.eng.answer(P, 1, "ok").unwrap();
    h.join().unwrap().unwrap();
    assert_eq!(model_switches(&e).len(), 1);
}

#[test]
fn failed_model_switch_is_not_recorded_as_escalated_and_retries_at_next_trigger() {
    let Some(e) = env(json!({"advisor_enabled": true, "advisor_escalate_on_ask": true})) else {
        return;
    };
    e.host
        .fail_set_model
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let ask_and_answer = |q: &'static str| {
        let eng = e.eng.clone();
        let h = std::thread::spawn(move || eng.call(AGENT, "ticket_ask", &json!({"question": q})));
        wait_until("blocked on ask", || {
            ticket(&e, 1).state == TicketState::Blocked
        });
        e.eng.answer(P, 1, "ok").unwrap();
        h.join().unwrap().unwrap();
    };
    ask_and_answer("one?");
    let kinds = || {
        e.eng
            .detail(P, 1)
            .unwrap()
            .events
            .into_iter()
            .map(|ev| ev.kind)
            .collect::<Vec<_>>()
    };
    assert!(kinds().contains(&"advisor_escalation_failed".to_string()));
    assert!(
        !kinds().contains(&"advisor_escalated".to_string()),
        "a failed switch is not an escalation"
    );
    let snap: serde_json::Value =
        serde_json::from_str(&e.eng.detail(P, 1).unwrap().run.unwrap().config_json).unwrap();
    assert!(
        snap["model"].is_null(),
        "the run still counts as on the base model"
    );
    assert_eq!(
        ticket(&e, 1).state,
        TicketState::InProgress,
        "a failed switch does not block the ticket"
    );
    // Next trigger tries again and, once the switch works, records it.
    e.host
        .fail_set_model
        .store(false, std::sync::atomic::Ordering::SeqCst);
    ask_and_answer("two?");
    assert!(kinds().contains(&"advisor_escalated".to_string()));
    assert_eq!(model_switches(&e), ["claude-opus-5-5"]);
}

#[test]
fn advisor_on_ignores_a_leftover_model_setting() {
    let Some(e) = env(
        json!({"advisor_enabled": true, "advisor_escalate_on_ask": true, "model": "claude-haiku-4-5"}),
    ) else {
        return;
    };
    let snap: serde_json::Value =
        serde_json::from_str(&e.eng.detail(P, 1).unwrap().run.unwrap().config_json).unwrap();
    assert!(
        snap["model"].is_null(),
        "the run starts on the advisor's base model, not the old Model"
    );
}

#[test]
fn advisor_off_ask_never_switches_models() {
    let Some(e) = env(json!({})) else { return };
    let eng = e.eng.clone();
    let h = std::thread::spawn(move || eng.call(AGENT, "ticket_ask", &json!({"question": "q?"})));
    wait_until("blocked on ask", || {
        ticket(&e, 1).state == TicketState::Blocked
    });
    e.eng.answer(P, 1, "pg").unwrap();
    h.join().unwrap().unwrap();
    assert!(model_switches(&e).is_empty());
    assert!(!e
        .eng
        .detail(P, 1)
        .unwrap()
        .events
        .iter()
        .any(|ev| ev.kind == "advisor_escalated"));
}

#[test]
fn ask_times_out_then_answer_prompts() {
    let Some(e) = env(json!({"ask_timeout_secs": 1})) else {
        return;
    };
    let out = call(&e, "ticket_ask", json!({"question": "which db?"})).unwrap();
    assert_eq!(
        out,
        "No answer yet. End your turn; the answer will arrive as a message."
    );
    assert_eq!(ticket(&e, 1).state, TicketState::Blocked);
    e.eng.answer(P, 1, "postgres").unwrap();
    assert_eq!(ticket(&e, 1).state, TicketState::InProgress);
    assert!(prompts(&e).contains(&"Answer to your question: postgres".to_string()));
}

#[test]
fn answer_when_not_asking_is_an_error() {
    let Some(e) = env(json!({})) else { return };
    assert!(e.eng.answer(P, 1, "x").is_err());
}

#[test]
fn submit_passes_checks_and_reports_review() {
    let Some(e) = env(json!({"check_command": "true"})) else {
        return;
    };
    commit_file(&e, "w.txt");
    let out = call(&e, "ticket_submit_for_review", json!({"summary": "done"})).unwrap();
    assert_eq!(out, "Checks passed; ticket is in Review.");
    assert_eq!(ticket(&e, 1).state, TicketState::Review);
}

#[test]
fn submit_reports_failed_checks_with_tail() {
    let Some(e) = env(json!({"check_command": "echo nope-output; exit 1"})) else {
        return;
    };
    commit_file(&e, "w.txt");
    let out = call(&e, "ticket_submit_for_review", json!({"summary": "done"})).unwrap();
    assert!(out.contains("nope-output"), "{out}");
    assert_eq!(ticket(&e, 1).state, TicketState::InProgress);
}

#[test]
fn submit_reports_blocked_after_too_many_failures() {
    let Some(e) = env(json!({"check_command": "exit 1", "max_check_retries": 1})) else {
        return;
    };
    commit_file(&e, "w.txt");
    let out = call(&e, "ticket_submit_for_review", json!({"summary": "done"})).unwrap();
    assert!(out.starts_with("Ticket is blocked: "), "{out}");
}

#[test]
fn submit_refused_when_dirty_or_without_commits() {
    let Some(e) = env(json!({"check_command": "true"})) else {
        return;
    };
    let out = call(&e, "ticket_submit_for_review", json!({"summary": "done"})).unwrap();
    assert!(out.to_lowercase().contains("commit"), "{out}");
    commit_file(&e, "w.txt");
    let run = e.eng.detail(P, 1).unwrap().run.unwrap();
    std::fs::write(run.worktree_path.join("dirty.txt"), "x").unwrap();
    let out = call(&e, "ticket_submit_for_review", json!({"summary": "done"})).unwrap();
    assert!(out.to_lowercase().contains("uncommitted"), "{out}");
    assert_eq!(ticket(&e, 1).state, TicketState::InProgress);
}

#[test]
fn submit_without_summary_rejected_then_valid_reaches_review() {
    let Some(e) = env(json!({"check_command": "true"})) else {
        return;
    };
    commit_file(&e, "w.txt");
    for blank in ["", "  \n "] {
        let out = call(&e, "ticket_submit_for_review", json!({"summary": blank})).unwrap();
        assert!(out.contains("no summary"), "{out}");
        assert!(out.contains("Submit again with a summary"), "{out}");
        assert_eq!(ticket(&e, 1).state, TicketState::InProgress);
    }
    let events = e.eng.detail(P, 1).unwrap().events;
    assert!(events
        .iter()
        .any(|ev| ev.kind == "submit_rejected" && ev.payload["reason"] == "no summary"));
    assert!(!events.iter().any(|ev| ev.kind == "submit"));
    let out = call(&e, "ticket_submit_for_review", json!({"summary": "did it"})).unwrap();
    assert_eq!(out, "Checks passed; ticket is in Review.");
    assert_eq!(ticket(&e, 1).state, TicketState::Review);
    let events = e.eng.detail(P, 1).unwrap().events;
    let sub = events.iter().rev().find(|ev| ev.kind == "submit").unwrap();
    assert_eq!(sub.payload["summary"], "did it");
}

#[test]
fn submit_outside_in_progress_is_an_error() {
    let Some(e) = env(json!({"check_command": "true"})) else {
        return;
    };
    commit_file(&e, "w.txt");
    call(&e, "ticket_submit_for_review", json!({"summary": "done"})).unwrap();
    let err = call(&e, "ticket_submit_for_review", json!({"summary": "again"})).unwrap_err();
    assert!(err.contains("not allowed"), "{err}");
}

// ---- Task 10: ask waiters per run, bounded submit wait ----

fn spawn_ask(e: &Env, agent: &str) -> std::sync::mpsc::Receiver<Result<String, String>> {
    // The ticket auto-starts asynchronously; asking before it is In Progress is refused.
    wait_until("in progress before asking", || {
        ticket(e, 1).state == TicketState::InProgress
    });
    let (tx, rx) = std::sync::mpsc::channel();
    let eng = e.eng.clone();
    let agent = agent.to_string();
    std::thread::spawn(move || {
        let _ = tx.send(eng.call(&agent, "ticket_ask", &json!({"question": "which db?"})));
    });
    rx
}

fn recv(rx: &std::sync::mpsc::Receiver<Result<String, String>>, what: &str) -> String {
    rx.recv_timeout(Duration::from_secs(5))
        .unwrap_or_else(|_| panic!("{what}: waiter did not return"))
        .unwrap()
}

#[test]
fn stale_ask_waiter_does_not_swallow_answer() {
    let Some(e) = env(json!({})) else { return };
    let old = spawn_ask(&e, AGENT);
    wait_until("blocked on ask", || {
        ticket(&e, 1).state == TicketState::Blocked
    });
    // Reset ends run 1; auto-start begins run 2 on agent-2.
    e.eng.input(P, 1, Input::ResetToBacklog).unwrap();
    e.eng.idle();
    assert_eq!(e.eng.detail(P, 1).unwrap().run.unwrap().agent_id, "agent-2");
    assert!(recv(&old, "old run").contains("moved on"));

    let new = spawn_ask(&e, "agent-2");
    wait_until("run 2 blocked on ask", || {
        ticket(&e, 1).state == TicketState::Blocked
    });
    e.eng.answer(P, 1, "pg").unwrap();
    assert_eq!(recv(&new, "new run"), "pg");
}

#[test]
fn resume_wakes_ask_waiter() {
    let Some(e) = env(json!({})) else { return };
    let rx = spawn_ask(&e, AGENT);
    wait_until("blocked on ask", || {
        ticket(&e, 1).state == TicketState::Blocked
    });
    e.eng.input(P, 1, Input::Resume { note: None }).unwrap();
    assert!(recv(&rx, "after resume").contains("moved on"));
}

#[test]
fn ask_answered_before_it_returns_is_not_refused() {
    let Some(e) = env(json!({})) else { return };
    wait_until("in progress before asking", || {
        ticket(&e, 1).state == TicketState::InProgress
    });
    // The owner resumes the moment the ticket blocks, before the ask call returns.
    let eng = e.eng.clone();
    *e.host.on_needs_you.lock().unwrap() = Some(Box::new(move |_, on| {
        assert!(on, "first change is the ask blocking");
        eng.input(P, 1, Input::Resume { note: None }).unwrap();
    }));
    let out = call(&e, "ticket_ask", json!({"question": "which db?"})).unwrap();
    assert!(out.contains("moved on"), "{out}");
}

#[test]
fn submit_wait_is_bounded() {
    let Some(e) = env(json!({"check_command": "sleep 2", "check_timeout_secs": 60})) else {
        return;
    };
    commit_file(&e, "w.txt");
    *crate::tickets::engine::lock(&e.eng.inner.submit_wait) = Some(Duration::from_millis(200));
    let started = Instant::now();
    let out = call(&e, "ticket_submit_for_review", json!({"summary": "done"})).unwrap();
    assert_eq!(out, "Still running checks; you'll be told the result.");
    assert!(
        started.elapsed() < Duration::from_millis(1500),
        "returned at the bound"
    );
    // The agent's call is over; its checks are not.
    assert_eq!(
        e.eng.agent_checks().get(AGENT).map(|c| c.state),
        Some(crate::tickets::live_checks::ChecksState::Running)
    );
    e.eng.idle();
    assert_eq!(
        ticket(&e, 1).state,
        TicketState::Review,
        "checks still finish"
    );
}

#[test]
fn answer_failure_never_reaches_waiter() {
    let Some(e) = env(json!({})) else { return };
    let rx = spawn_ask(&e, AGENT);
    wait_until("blocked on ask", || {
        ticket(&e, 1).state == TicketState::Blocked
    });
    // The ticket leaves Blocked behind the engine's back, so Answered is refused.
    e.eng
        .with_db(|db| {
            db.transition(P, 1, |t| {
                t.state = TicketState::Review;
                t.blocked_reason = None;
                Ok(vec![])
            })
        })
        .unwrap();
    assert!(e.eng.answer(P, 1, "pg").is_err());
    let out = recv(&rx, "after failed answer");
    assert!(out.contains("moved on"), "waiter got {out:?}");
    assert!(
        !prompts(&e).iter().any(|p| p.contains("pg")),
        "no stray prompt either"
    );
}

// ---- review_* tools ----

/// A ticket under review by a live reviewer tab; returns the tab id.
fn under_review(mut cfg: Value) -> Option<(Env, String)> {
    cfg["reviewer_enabled"] = json!(true);
    cfg["check_command"] = json!("true");
    let e = env(cfg)?;
    commit_file(&e, "w.txt");
    call(&e, "ticket_submit_for_review", json!({"summary": "done"})).unwrap();
    e.eng.idle();
    let t = ticket(&e, 1);
    assert_eq!(t.sub_status.as_deref(), Some("reviewing"));
    let agent = e
        .eng
        .detail(P, 1)
        .unwrap()
        .run
        .and_then(|r| r.review_agent_id)
        .expect("reviewer tab");
    Some((e, agent))
}

fn rcall(e: &Env, agent: &str, tool: &str, args: Value) -> Result<String, String> {
    e.eng.review_call(agent, tool, &args)
}

fn titles(e: &Env) -> Vec<String> {
    e.eng
        .tickets(P)
        .unwrap()
        .into_iter()
        .map(|t| t.title)
        .collect()
}

#[test]
fn reviewer_agent_is_recognised_and_ticket_agent_is_not() {
    let Some((e, rv)) = under_review(json!({})) else {
        return;
    };
    assert!(e.eng.is_reviewer_agent(&rv));
    assert!(!e.eng.is_reviewer_agent(AGENT));
    assert!(!e.eng.is_reviewer_agent("stranger"));
    assert!(e.eng.is_ticket_agent(AGENT));
    assert!(
        !e.eng.is_ticket_agent(&rv),
        "reviewer is not a ticket agent"
    );
}

#[test]
fn review_pass_without_auto_merge_leaves_the_ticket_for_the_owner() {
    let Some((e, rv)) = under_review(json!({})) else {
        return;
    };
    let out = rcall(&e, &rv, "review_pass", json!({"summary": "looks right"})).unwrap();
    assert!(out.contains("owner will approve"), "{out}");
    e.eng.idle();
    let t = ticket(&e, 1);
    assert_eq!((t.state, t.sub_status), (TicketState::Review, None));
    let ev = e.eng.detail(P, 1).unwrap().events;
    let pass = ev.iter().find(|x| x.kind == "review_pass").unwrap();
    assert_eq!(pass.payload["summary"], "looks right");
}

#[test]
fn review_pass_with_auto_merge_merges() {
    let Some((e, rv)) = under_review(json!({"reviewer_auto_merge": true})) else {
        return;
    };
    rcall(&e, &rv, "review_pass", json!({"summary": "ok"})).unwrap();
    e.eng.idle();
    let d = e.eng.detail(P, 1).unwrap();
    assert_eq!(
        d.ticket.state,
        TicketState::Done,
        "ticket: {:?}\nevents: {:?}",
        d.ticket,
        d.events
    );
}

#[test]
fn review_send_back_sends_notes_to_the_agent() {
    let Some((e, rv)) = under_review(json!({})) else {
        return;
    };
    let out = rcall(&e, &rv, "review_send_back", json!({"notes": "add a test"})).unwrap();
    assert!(out.contains("sent back"), "{out}");
    e.eng.idle();
    assert_eq!(ticket(&e, 1).state, TicketState::InProgress);
    assert!(prompts(&e).iter().any(|p| p.contains("add a test")));
    assert_eq!(e.eng.detail(P, 1).unwrap().run.unwrap().review_rounds, 1);
}

#[test]
fn review_send_back_at_the_round_cap_waits_for_the_owner() {
    let Some((e, rv)) = under_review(json!({"reviewer_max_rounds": 0})) else {
        return;
    };
    let out = rcall(&e, &rv, "review_send_back", json!({"notes": "again"})).unwrap();
    assert!(out.contains("limit"), "{out}");
    e.eng.idle();
    let t = ticket(&e, 1);
    assert_eq!((t.state, t.sub_status), (TicketState::Review, None));
    assert!(e
        .eng
        .detail(P, 1)
        .unwrap()
        .events
        .iter()
        .any(|x| x.kind == "review_gave_up"));
}

#[test]
fn second_verdict_is_ignored() {
    let Some((e, rv)) = under_review(json!({})) else {
        return;
    };
    rcall(&e, &rv, "review_pass", json!({"summary": "ok"})).unwrap();
    assert!(rcall(&e, &rv, "review_send_back", json!({"notes": "no"})).is_err());
    assert!(rcall(&e, &rv, "review_pass", json!({"summary": "again"})).is_err());
    e.eng.idle();
    let t = ticket(&e, 1);
    assert_eq!((t.state, t.sub_status), (TicketState::Review, None));
    let ev = e.eng.detail(P, 1).unwrap().events;
    assert_eq!(ev.iter().filter(|x| x.kind == "review_pass").count(), 1);
    assert!(!ev.iter().any(|x| x.kind == "review_send_back"));
}

#[test]
fn review_tools_refused_for_ticket_agent_and_strangers() {
    let Some((e, rv)) = under_review(json!({})) else {
        return;
    };
    for who in [AGENT, "stranger"] {
        for (tool, args) in [
            ("review_pass", json!({"summary": "s"})),
            ("review_send_back", json!({"notes": "n"})),
            (
                "review_raise_ticket",
                json!({"title": "t", "description": "d"}),
            ),
        ] {
            assert!(rcall(&e, who, tool, args).is_err(), "{who} {tool}");
        }
    }
    assert_eq!(ticket(&e, 1).sub_status.as_deref(), Some("reviewing"));
    assert!(rcall(&e, &rv, "review_bogus", json!({})).is_err());
}

#[test]
fn ticket_tools_refused_for_the_reviewer() {
    let Some((e, rv)) = under_review(json!({})) else {
        return;
    };
    for tool in ["ticket_get", "ticket_submit_for_review", "ticket_create"] {
        let err = e.eng.call(&rv, tool, &json!({"title": "x"})).unwrap_err();
        assert!(err.contains("not working on a ticket"), "{tool}: {err}");
    }
}

#[test]
fn verdicts_need_their_text() {
    let Some((e, rv)) = under_review(json!({})) else {
        return;
    };
    assert!(rcall(&e, &rv, "review_pass", json!({"summary": " "})).is_err());
    assert!(rcall(&e, &rv, "review_send_back", json!({})).is_err());
    assert!(rcall(&e, &rv, "review_raise_ticket", json!({})).is_err());
    assert_eq!(ticket(&e, 1).sub_status.as_deref(), Some("reviewing"));
}

#[test]
fn raise_creates_parked_ticket_tagged_with_source() {
    let Some((e, rv)) = under_review(json!({})) else {
        return;
    };
    let out = rcall(
        &e,
        &rv,
        "review_raise_ticket",
        json!({"title": "Fix flaky test", "description": "it flakes", "acceptance": "stable"}),
    )
    .unwrap();
    assert!(out.contains("T-2"), "{out}");
    e.eng.idle();
    let t = ticket(&e, 2);
    assert_eq!(t.state, TicketState::Backlog);
    assert!(t.proposed, "parked, never auto-started");
    assert_eq!(t.created_by, CreatedBy::Reviewer(1));
    assert_eq!(t.description, "it flakes");
    assert_eq!(t.acceptance, "stable");
    // The reviewed ticket is untouched and records what was raised.
    let t1 = ticket(&e, 1);
    assert_eq!(t1.sub_status.as_deref(), Some("reviewing"));
    let ev = e.eng.detail(P, 1).unwrap().events;
    let raised = ev.iter().find(|x| x.kind == "review_raised").unwrap();
    assert_eq!(raised.payload["ticket"], 2);
    assert_eq!(raised.payload["label"], "T-2");
}

#[test]
fn raise_over_cap_is_skipped() {
    let Some((e, rv)) = under_review(json!({"reviewer_max_raised": 1})) else {
        return;
    };
    rcall(
        &e,
        &rv,
        "review_raise_ticket",
        json!({"title": "one", "description": "d"}),
    )
    .unwrap();
    let out = rcall(
        &e,
        &rv,
        "review_raise_ticket",
        json!({"title": "two", "description": "d"}),
    )
    .unwrap();
    assert!(out.contains("Skipped") && out.contains("limit"), "{out}");
    assert!(!titles(&e).contains(&"two".to_string()));
    assert_eq!(e.eng.detail(P, 1).unwrap().run.unwrap().review_raised, 1);
}

#[test]
fn raise_duplicate_open_title_is_skipped() {
    let Some((e, rv)) = under_review(json!({})) else {
        return;
    };
    let out = rcall(
        &e,
        &rv,
        "review_raise_ticket",
        json!({"title": " add WIDGET ", "description": "d"}),
    )
    .unwrap();
    assert!(out.contains("Skipped") && out.contains("T-1"), "{out}");
    rcall(
        &e,
        &rv,
        "review_raise_ticket",
        json!({"title": "dup", "description": "d"}),
    )
    .unwrap();
    let again = rcall(
        &e,
        &rv,
        "review_raise_ticket",
        json!({"title": "DUP", "description": "d"}),
    )
    .unwrap();
    assert!(again.contains("Skipped"), "{again}");
    assert_eq!(e.eng.tickets(P).unwrap().len(), 2, "only one was created");
    assert_eq!(e.eng.detail(P, 1).unwrap().run.unwrap().review_raised, 1);
}

const RAISED: &str = "Earlier reviews of this ticket already raised these";

/// Send the reviewed ticket back and submit it again; returns the next
/// reviewer's prompt and tab id.
fn review_again(e: &Env, rv: &str) -> (String, String) {
    rcall(e, rv, "review_send_back", json!({"notes": "fix it"})).unwrap();
    e.eng.idle();
    commit_file(e, "again.txt");
    call(e, "ticket_submit_for_review", json!({"summary": "again"})).unwrap();
    e.eng.idle();
    let next = e
        .eng
        .detail(P, 1)
        .unwrap()
        .run
        .and_then(|r| r.review_agent_id)
        .expect("a second reviewer tab");
    let prompt = e
        .host
        .calls()
        .into_iter()
        .rev()
        .find_map(|c| match c {
            HostCall::Prompt { agent, text, .. } if agent == next => Some(text),
            _ => None,
        })
        .expect("a second review prompt");
    (prompt, next)
}

fn raise(e: &Env, rv: &str, title: &str, description: &str) -> String {
    rcall(
        e,
        rv,
        "review_raise_ticket",
        json!({"title": title, "description": description}),
    )
    .unwrap()
}

#[test]
fn a_later_review_is_given_what_earlier_ones_raised() {
    let Some((e, rv)) = under_review(json!({})) else {
        return;
    };
    let first = prompts(&e).pop().unwrap();
    assert!(!first.contains(RAISED), "{first}");
    raise(&e, &rv, "Fix flaky test", "it flakes\non CI");

    let (second, rv2) = review_again(&e, &rv);
    assert!(second.contains(RAISED), "{second}");
    assert!(
        second.contains("Do not raise the same problem again, even in other words"),
        "{second}"
    );
    assert!(
        second
            .lines()
            .any(|l| l == "- T-2 \"Fix flaky test\": it flakes on CI"),
        "{second}"
    );
    let again = raise(&e, &rv2, "FIX flaky test", "d");
    assert!(
        again.contains("Skipped") && again.contains("T-2"),
        "{again}"
    );
}

#[test]
fn a_later_review_is_given_only_its_own_open_raised_tickets() {
    let Some((e, rv)) = under_review(json!({})) else {
        return;
    };
    let add = |project: &str, title: &str, by: CreatedBy| {
        let mut t = new_ticket(title, true, None);
        t.created_by = by;
        t.description = String::new();
        e.eng
            .with_db(|db| db.create_ticket(project, t, 1))
            .unwrap()
            .id
    };
    let open = add(P, "Open one", CreatedBy::Reviewer(1));
    let done = add(P, "Finished one", CreatedBy::Reviewer(1));
    e.eng
        .with_db(|db| {
            db.transition(P, done, |t| {
                t.state = TicketState::Done;
                Ok(Vec::new())
            })
        })
        .unwrap();
    add(P, "Other review", CreatedBy::Reviewer(99));
    add(P, "Agent follow-up", CreatedBy::Ticket(1));
    add("q", "Other workspace", CreatedBy::Reviewer(1));

    let (second, _) = review_again(&e, &rv);
    let line = format!("- T-{open} \"Open one\"");
    assert!(second.lines().any(|l| l == line), "{second}");
    for title in [
        "Finished one",
        "Other review",
        "Agent follow-up",
        "Other workspace",
    ] {
        assert!(!second.contains(title), "{title}: {second}");
    }
}

#[test]
fn a_later_review_with_nothing_raised_has_no_empty_section() {
    let Some((e, rv)) = under_review(json!({})) else {
        return;
    };
    let (second, _) = review_again(&e, &rv);
    assert!(!second.contains(RAISED), "{second}");
}

#[test]
fn a_custom_reviewer_prompt_gets_the_raised_tickets_too() {
    let Some((e, rv)) = under_review(json!({"reviewer_prompt": "Review {{label}} please."})) else {
        return;
    };
    raise(&e, &rv, "Fix flaky test", &"x".repeat(400));
    let (second, _) = review_again(&e, &rv);
    assert!(second.starts_with("Review T-1 please."), "{second}");
    assert!(second.contains(RAISED), "{second}");
    assert!(second.contains(&"x".repeat(300)), "{second}");
    assert!(!second.contains(&"x".repeat(301)), "{second}");
}

#[test]
fn reviewer_may_read_and_run_the_check_command_but_edits_are_not_listed() {
    let Some((e, rv)) = under_review(json!({})) else {
        return;
    };
    let allowed = e.eng.reviewer_allowed_tools(&rv);
    assert!(allowed.contains(&"Read".to_string()));
    assert!(allowed.contains(&"Bash(git diff:*)".to_string()));
    assert!(allowed.contains(&"Bash(true:*)".to_string()), "{allowed:?}");
    assert!(!allowed
        .iter()
        .any(|t| t.starts_with("Edit") || t.starts_with("Write")));
    assert!(e.eng.reviewer_allowed_tools(AGENT).is_empty());
}

// ---- epic_* tools ----

use crate::tickets::machine::{SUB_CONFLICT, SUB_READY};
use crate::tickets::TicketKind;

/// T-1 epic (lead), T-2 and T-3 sub-tasks, all started.
fn epic_env(cfg: Value) -> Option<Env> {
    let e = env_with(cfg, false)?;
    let mut epic = new_ticket("Big", true, None);
    epic.kind = TicketKind::Epic;
    e.eng.create(P, epic).unwrap();
    e.eng
        .create(P, new_ticket("Part A", false, Some(1)))
        .unwrap();
    e.eng
        .create(P, new_ticket("Part B", false, Some(1)))
        .unwrap();
    crate::tickets::commands::ticket_start(&e.eng, P, 1).unwrap();
    e.eng.idle();
    Some(e)
}

fn agent(e: &Env, id: u32) -> String {
    e.eng.detail(P, id).unwrap().run.unwrap().agent_id
}

fn ecall(e: &Env, tool: &str, args: Value) -> Result<String, String> {
    e.eng.epic_call(&agent(e, 1), tool, &args)
}

fn wt(e: &Env, id: u32) -> std::path::PathBuf {
    e.eng.detail(P, id).unwrap().run.unwrap().worktree_path
}

/// Commit `name` in a sub-task, submit and approve it to "ready to merge".
fn sub_ready(e: &Env, id: u32, name: &str, body: &str) {
    let w = wt(e, id);
    std::fs::write(w.join(name), body).unwrap();
    run_git(&w, &["add", "."]);
    run_git(&w, &["commit", "-q", "-m", "work"]);
    e.eng
        .call(
            &agent(e, id),
            "ticket_submit_for_review",
            &json!({"summary": "done"}),
        )
        .unwrap();
    e.eng.input(P, id, Input::Approve).unwrap();
    e.eng.idle();
    assert_eq!(ticket(e, id).sub_status.as_deref(), Some(SUB_READY));
}

/// An epic board whose sub-task 2 is ready to merge with nothing checked on
/// its commit, as after a review that gave up. `flag` is made after that.
fn unchecked_sub(command: &str, flag: &std::path::Path) -> Option<Env> {
    let command = command.replace("FLAG", &flag.display().to_string());
    let e = epic_env(json!({"max_concurrent": 3, "check_command": command}))?;
    sub_ready(&e, 2, "sub.txt", "x\n");
    std::fs::write(flag, "").unwrap();
    let run = e.eng.detail(P, 2).unwrap().run.unwrap().id;
    e.eng.with_db(|db| db.clear_checked_sha(run)).unwrap();
    Some(e)
}

#[test]
fn epic_merge_says_the_checks_failed() {
    let dir = tempfile::tempdir().unwrap();
    let flag = dir.path().join("flag");
    let Some(e) = unchecked_sub("test ! -e 'FLAG'", &flag) else {
        return;
    };
    let out = ecall(&e, "epic_merge", json!({"subtask": 2})).unwrap();
    assert!(
        out.starts_with("Not merged: T-1.1's checks failed"),
        "{out}"
    );
    assert_eq!(ticket(&e, 2).state, TicketState::InProgress);
}

#[test]
fn epic_merge_says_the_checks_are_running() {
    let dir = tempfile::tempdir().unwrap();
    let flag = dir.path().join("flag");
    // Ends by itself if the test fails and the folder goes.
    let command = "while [ -e 'FLAG' ]; do sleep 0.02; done";
    let Some(e) = unchecked_sub(command, &flag) else {
        return;
    };
    *crate::tickets::engine::lock(&e.eng.inner.submit_wait) = Some(Duration::from_millis(200));
    let out = ecall(&e, "epic_merge", json!({"subtask": 2})).unwrap();
    assert_eq!(out, super::MERGE_CHECKING_TEXT);
    std::fs::remove_file(&flag).unwrap();
    e.eng.idle();
    assert_eq!(ticket(&e, 2).state, TicketState::Done);
}

#[test]
fn epic_tools_refuse_non_children() {
    let Some(e) = epic_env(json!({"max_concurrent": 3})) else {
        return;
    };
    e.eng.create(P, new_ticket("flat", false, None)).unwrap();
    e.eng.idle();
    for tool in [
        "epic_merge",
        "epic_merge_resolved",
        "epic_tell",
        "epic_answer",
    ] {
        // The epic itself, a flat ticket and a missing ticket are not sub-tasks.
        for sub in [json!("T-1"), json!(4), json!("T-99")] {
            let err = ecall(&e, tool, json!({"subtask": sub, "text": "x"})).unwrap_err();
            assert!(err.contains("not a sub-task of this epic"), "{tool}: {err}");
        }
    }
    let err = ecall(
        &e,
        "epic_add_subtask",
        json!({"title": "x", "after": "T-4"}),
    )
    .unwrap_err();
    assert!(err.contains("not a sub-task of this epic"), "{err}");
    // A ticket agent that is not a lead has no epic tools at all.
    let err = e
        .eng
        .epic_call(&agent(&e, 4), "epic_status", &json!({}))
        .unwrap_err();
    assert!(err.contains("not an epic lead"), "{err}");
    assert!(!e.eng.is_epic_lead(&agent(&e, 4)));
    assert!(e.eng.is_epic_lead(&agent(&e, 1)));
    assert!(!e.eng.is_epic_lead("stranger"));
}

#[test]
fn epic_status_lists_subtasks_and_merged_count() {
    let Some(e) = epic_env(json!({"max_concurrent": 3})) else {
        return;
    };
    sub_ready(&e, 2, "a.new", "a\n");
    let out = ecall(&e, "epic_status", json!({})).unwrap();
    assert!(out.contains("T-1.1 review/ready to merge Part A"), "{out}");
    assert!(out.contains("T-1.2 in_progress Part B"), "{out}");
    assert!(out.contains("0/2 merged"), "{out}");
    ecall(&e, "epic_merge", json!({"subtask": 2})).unwrap();
    let out = ecall(&e, "epic_status", json!({})).unwrap();
    assert!(out.contains("1/2 merged"), "{out}");
}

#[test]
fn epic_merge_accepts_dotted_label() {
    let Some(e) = epic_env(json!({"max_concurrent": 3})) else {
        return;
    };
    sub_ready(&e, 2, "sub.txt", "sub\n");
    // Unknown dotted label: the usual not-a-sub-task error, naming what was asked.
    let err = ecall(&e, "epic_merge", json!({"subtask": "T-1.9"})).unwrap_err();
    assert!(
        err.contains("T-1.9 is not a sub-task of this epic"),
        "{err}"
    );
    let out = ecall(&e, "epic_merge", json!({"subtask": "1.1"})).unwrap();
    assert_eq!(out, "Merged T-1.1.");
    assert_eq!(ticket(&e, 2).state, TicketState::Done);
}

#[test]
fn epic_status_lists_labels() {
    let Some(e) = epic_env(json!({"max_concurrent": 3})) else {
        return;
    };
    let out = ecall(&e, "epic_status", json!({})).unwrap();
    assert!(out.contains("T-1.1 ") && out.contains("T-1.2 "), "{out}");
    assert!(!out.contains("T-2 ") && !out.contains("T-3 "), "{out}");
}

#[test]
fn epic_merge_waits_out_a_locked_epic_worktree() {
    let Some(e) = epic_env(json!({"max_concurrent": 3})) else {
        return;
    };
    sub_ready(&e, 2, "sub.txt", "sub\n");
    let held = git::git_path(&wt(&e, 1), "index.lock").unwrap();
    std::fs::write(&held, "").unwrap();
    let has = |kind: &str| {
        let events = e.eng.detail(P, 2).unwrap().events;
        events.iter().any(|v| v.kind == kind)
    };
    let out = std::thread::scope(|scope| {
        let call = scope.spawn(|| ecall(&e, "epic_merge", json!({"subtask": 2})));
        let end = Instant::now() + Duration::from_secs(20);
        while !has("merge_waiting") {
            assert!(Instant::now() < end, "no merge_waiting event");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(held.exists(), "hmux never removes a lock");
        std::fs::remove_file(&held).unwrap();
        call.join().unwrap()
    });
    assert_eq!(out.unwrap(), "Merged T-1.1.");
    assert_eq!(ticket(&e, 2).state, TicketState::Done);
    assert!(!has("merge_error"));
}

#[test]
fn epic_merge_merges_ready_subtask() {
    let Some(e) = epic_env(json!({"max_concurrent": 3})) else {
        return;
    };
    sub_ready(&e, 2, "sub.txt", "sub\n");
    let out = ecall(&e, "epic_merge", json!({"subtask": "T-2"})).unwrap();
    assert_eq!(out, "Merged T-1.1.");
    assert_eq!(ticket(&e, 2).state, TicketState::Done);
    assert!(wt(&e, 1).join("sub.txt").exists());
}

#[test]
fn epic_merge_reports_a_conflict_then_resolved_finishes_it() {
    let Some(e) = epic_env(json!({"max_concurrent": 3})) else {
        return;
    };
    // The epic and the sub-task edit a.txt differently.
    let (ew, sw) = (wt(&e, 1), wt(&e, 2));
    std::fs::write(ew.join("a.txt"), "epic\n").unwrap();
    run_git(&ew, &["commit", "-q", "-am", "epic edit"]);
    std::fs::write(sw.join("a.txt"), "sub\n").unwrap();
    run_git(&sw, &["commit", "-q", "-am", "sub edit"]);
    sub_ready(&e, 2, "b.new", "b\n");
    let out = ecall(&e, "epic_merge", json!({"subtask": 2})).unwrap();
    assert!(out.contains("conflict") && out.contains("a.txt"), "{out}");
    assert_eq!(ticket(&e, 2).sub_status.as_deref(), Some(SUB_CONFLICT));
    // Unresolved: refused and says what is left.
    let err = ecall(&e, "epic_merge_resolved", json!({"subtask": 2})).unwrap_err();
    assert!(err.contains("a.txt") || err.contains("merge"), "{err}");
    assert_eq!(ticket(&e, 2).sub_status.as_deref(), Some(SUB_CONFLICT));
    // Resolve and commit.
    std::fs::write(ew.join("a.txt"), "both\n").unwrap();
    run_git(&ew, &["add", "a.txt"]);
    run_git(&ew, &["commit", "-q", "-m", "resolve"]);
    let out = ecall(&e, "epic_merge_resolved", json!({"subtask": 2})).unwrap();
    assert_eq!(out, "Merged T-1.1.");
    e.eng.idle();
    assert_eq!(ticket(&e, 2).state, TicketState::Done);
}

#[test]
fn epic_merge_resolved_checks_worktree() {
    let Some(e) = epic_env(json!({"max_concurrent": 3})) else {
        return;
    };
    // Not in conflict at all.
    sub_ready(&e, 2, "sub.txt", "sub\n");
    let err = ecall(&e, "epic_merge_resolved", json!({"subtask": 2})).unwrap_err();
    assert!(err.contains("not in conflict"), "{err}");
}

#[test]
fn epic_merge_resolved_names_what_is_left_until_finished() {
    let Some(e) = epic_env(json!({"max_concurrent": 3})) else {
        return;
    };
    let (ew, sw) = (wt(&e, 1), wt(&e, 2));
    std::fs::write(ew.join("a.txt"), "epic\n").unwrap();
    run_git(&ew, &["commit", "-q", "-am", "epic edit"]);
    std::fs::write(sw.join("a.txt"), "sub\n").unwrap();
    run_git(&sw, &["commit", "-q", "-am", "sub edit"]);
    sub_ready(&e, 2, "b.new", "b\n");
    let branch = e.eng.detail(P, 2).unwrap().run.unwrap().branch;
    let out = ecall(&e, "epic_merge", json!({"subtask": 2})).unwrap();
    assert!(out.contains("a.txt"), "{out}");
    let resolved = || ecall(&e, "epic_merge_resolved", json!({"subtask": 2}));
    let still_conflict = || ticket(&e, 2).sub_status.as_deref() == Some(SUB_CONFLICT);

    // 1. Left unresolved: the unmerged path is named.
    let err = resolved().unwrap_err();
    assert!(err.contains("not finished: unmerged paths: a.txt"), "{err}");
    assert!(still_conflict());

    // 2. Resolved and staged, not committed.
    std::fs::write(ew.join("a.txt"), "both\n").unwrap();
    run_git(&ew, &["add", "a.txt"]);
    let err = resolved().unwrap_err();
    assert!(
        err.contains("not finished: uncommitted changes: a.txt"),
        "{err}"
    );
    assert!(still_conflict());

    // 3. The lead aborted the merge: nothing merged any more.
    run_git(&ew, &["merge", "--abort"]);
    let err = resolved().unwrap_err();
    assert!(
        err.contains(&format!("{branch} is not merged into this branch")),
        "{err}"
    );
    assert!(still_conflict());

    // 4. Merge again by hand, resolve, commit: accepted.
    let st = Command::new("git")
        .arg("-C")
        .arg(&ew)
        .args(["merge", "--no-ff", "-m", "m", &branch])
        .output()
        .unwrap();
    assert!(!st.status.success(), "conflicts again");
    std::fs::write(ew.join("a.txt"), "both\n").unwrap();
    run_git(&ew, &["add", "a.txt"]);
    run_git(&ew, &["commit", "-q", "-m", "resolve"]);
    assert_eq!(resolved().unwrap(), "Merged T-1.1.");
    e.eng.idle();
    assert_eq!(ticket(&e, 2).state, TicketState::Done);
    assert!(ew.join("b.new").exists());
}

#[test]
fn another_epics_lead_and_a_reviewer_cannot_use_epic_tools() {
    let Some(e) = epic_env(json!({"max_concurrent": 5, "epic_max_concurrent": 2})) else {
        return;
    };
    let mut epic = new_ticket("Other", true, None);
    epic.kind = TicketKind::Epic;
    e.eng.create(P, epic).unwrap();
    e.eng
        .create(P, new_ticket("Other part", false, Some(4)))
        .unwrap();
    crate::tickets::commands::ticket_start(&e.eng, P, 4).unwrap();
    e.eng.idle();
    assert_eq!(ticket(&e, 4).state, TicketState::InProgress);
    let (lead1, lead4) = (agent(&e, 1), agent(&e, 4));
    assert!(e.eng.is_epic_lead(&lead4));
    sub_ready(&e, 2, "sub.txt", "sub\n");
    for tool in [
        "epic_merge",
        "epic_merge_resolved",
        "epic_tell",
        "epic_answer",
    ] {
        let err = e
            .eng
            .epic_call(&lead4, tool, &json!({"subtask": "T-2", "text": "x"}))
            .unwrap_err();
        assert!(
            err.contains("T-2 is not a sub-task of this epic"),
            "{tool}: {err}"
        );
    }
    let err = e
        .eng
        .epic_call(
            &lead4,
            "epic_add_subtask",
            &json!({"title": "x", "after": "T-2"}),
        )
        .unwrap_err();
    assert!(err.contains("not a sub-task of this epic"), "{err}");
    // Nothing moved, and the sub-task's own lead still can.
    assert_eq!(ticket(&e, 2).sub_status.as_deref(), Some(SUB_READY));
    assert_eq!(
        e.eng
            .epic_call(&lead1, "epic_merge", &json!({"subtask": 2}))
            .unwrap(),
        "Merged T-1.1."
    );
}

#[test]
fn a_reviewer_tab_has_no_epic_tools() {
    let Some((e, rv)) = under_review(json!({})) else {
        return;
    };
    assert!(!e.eng.is_epic_lead(&rv));
    for tool in [
        "epic_status",
        "epic_merge",
        "epic_merge_resolved",
        "epic_tell",
        "epic_answer",
        "epic_add_subtask",
    ] {
        let err = e
            .eng
            .epic_call(&rv, tool, &json!({"subtask": 1, "title": "x", "text": "x"}))
            .unwrap_err();
        assert!(err.contains("not working on a ticket"), "{tool}: {err}");
    }
    assert_eq!(e.eng.tickets(P).unwrap().len(), 1, "nothing created");
}

#[test]
fn epic_merge_refuses_not_ready() {
    let Some(e) = epic_env(json!({"max_concurrent": 3})) else {
        return;
    };
    let err = ecall(&e, "epic_merge", json!({"subtask": 2})).unwrap_err();
    assert!(err.contains("not ready to merge"), "{err}");
    assert_eq!(ticket(&e, 2).state, TicketState::InProgress);
}

#[test]
fn epic_answer_unblocks_subtask() {
    let Some(e) = epic_env(json!({"max_concurrent": 3, "epic_questions_to": "lead"})) else {
        return;
    };
    let sub_agent = agent(&e, 2);
    let eng = e.eng.clone();
    let h = std::thread::spawn(move || {
        eng.call(&sub_agent, "ticket_ask", &json!({"question": "which db?"}))
    });
    wait_until("sub-task blocked", || {
        ticket(&e, 2).state == TicketState::Blocked
    });
    let out = ecall(
        &e,
        "epic_answer",
        json!({"subtask": "T-2", "text": "sqlite"}),
    )
    .unwrap();
    assert!(out.contains("T-1.1"), "{out}");
    assert_eq!(h.join().unwrap().unwrap(), "sqlite");
    assert_eq!(ticket(&e, 2).state, TicketState::InProgress);
    // Nothing open any more.
    let err = ecall(&e, "epic_answer", json!({"subtask": 2, "text": "x"})).unwrap_err();
    assert!(err.contains("no open question"), "{err}");
}

#[test]
fn epic_tell_prompts_the_subtask_agent() {
    let Some(e) = epic_env(json!({"max_concurrent": 3})) else {
        return;
    };
    ecall(&e, "epic_tell", json!({"subtask": 2, "text": "use serde"})).unwrap();
    assert!(
        e.host.calls().iter().any(|c| matches!(c,
            HostCall::Prompt { agent: a, text, .. } if *a == agent(&e, 2) && text.contains("use serde"))),
        "{:?}",
        prompts(&e)
    );
    assert!(ecall(&e, "epic_tell", json!({"subtask": 2, "text": " "})).is_err());
}

#[test]
fn epic_add_subtask_respects_cap() {
    let Some(e) = epic_env(json!({"max_concurrent": 3, "max_created_per_run": 2})) else {
        return;
    };
    let out = ecall(
        &e,
        "epic_add_subtask",
        json!({"title": "C", "after": "T-2"}),
    )
    .unwrap();
    assert_eq!(out, "T-1.3");
    let t = ticket(&e, 4);
    assert_eq!((t.parent_id, t.kind), (Some(1), TicketKind::Task));
    assert!(!t.proposed);
    assert_eq!(t.starts_after, [crate::tickets::Wait::Ticket(2)]);
    assert_eq!(
        ecall(&e, "epic_add_subtask", json!({"title": "D"})).unwrap(),
        "T-1.4"
    );
    let err = ecall(&e, "epic_add_subtask", json!({"title": "E"})).unwrap_err();
    assert!(err.contains("limit"), "{err}");
    assert!(ecall(&e, "epic_add_subtask", json!({"title": "  "})).is_err());
}

#[test]
fn epic_lead_cannot_submit_with_open_children() {
    let Some(e) = epic_env(json!({"max_concurrent": 3})) else {
        return;
    };
    let err = e
        .eng
        .call(
            &agent(&e, 1),
            "ticket_submit_for_review",
            &json!({"summary": "s"}),
        )
        .unwrap_err();
    assert_eq!(
        err,
        "2 sub-tasks are not merged yet; once they all are, you integrate the epic and submit it"
    );
}

#[test]
fn subtask_agent_has_no_epic_tools() {
    let Some(e) = epic_env(json!({"max_concurrent": 3})) else {
        return;
    };
    let a = agent(&e, 2);
    assert!(!e.eng.is_epic_lead(&a));
    let err = e.eng.epic_call(&a, "epic_status", &json!({})).unwrap_err();
    assert!(err.contains("not an epic lead"), "{err}");
}

// ---- epics: review raise ----

#[test]
fn review_raise_on_epic_creates_proposed_child() {
    let Some(e) = env_with(
        json!({"max_concurrent": 3, "reviewer_enabled": true, "check_command": "true"}),
        false,
    ) else {
        return;
    };
    let mut epic = new_ticket("Big", true, None);
    epic.kind = TicketKind::Epic;
    e.eng.create(P, epic).unwrap();
    e.eng
        .create(P, new_ticket("Part A", false, Some(1)))
        .unwrap();
    crate::tickets::commands::ticket_start(&e.eng, P, 1).unwrap();
    e.eng.idle();
    // Sub-task: submit, reviewer passes, owner approves, lead merges.
    let w = wt(&e, 2);
    std::fs::write(w.join("a.new"), "a\n").unwrap();
    run_git(&w, &["add", "."]);
    run_git(&w, &["commit", "-q", "-m", "work"]);
    e.eng
        .call(
            &agent(&e, 2),
            "ticket_submit_for_review",
            &json!({"summary": "d"}),
        )
        .unwrap();
    e.eng.idle();
    let rv = e
        .eng
        .detail(P, 2)
        .unwrap()
        .run
        .and_then(|r| r.review_agent_id)
        .expect("sub-task reviewer");
    rcall(&e, &rv, "review_pass", json!({"summary": "ok"})).unwrap();
    e.eng.idle();
    e.eng.input(P, 2, Input::Approve).unwrap();
    e.eng.idle();
    if ticket(&e, 2).state != TicketState::Done {
        e.eng.input(P, 2, Input::LeadMerge).unwrap();
        e.eng.idle();
    }
    assert_eq!(ticket(&e, 2).state, TicketState::Done);
    // The lead integrates and submits; the epic is then under review itself.
    e.eng
        .input(
            P,
            1,
            Input::Submit {
                summary: "done".into(),
                has_commits: true,
                dirty: false,
            },
        )
        .unwrap();
    e.eng.idle();
    let t1 = ticket(&e, 1);
    assert_eq!(t1.state, TicketState::Review, "{t1:?}");
    assert_eq!(t1.sub_status.as_deref(), Some("reviewing"));
    let erv = e
        .eng
        .detail(P, 1)
        .unwrap()
        .run
        .and_then(|r| r.review_agent_id)
        .expect("epic reviewer");
    let out = rcall(
        &e,
        &erv,
        "review_raise_ticket",
        json!({"title": "Follow up", "description": "later"}),
    )
    .unwrap();
    assert!(out.contains("T-1.2"), "{out}");
    e.eng.idle();
    let t = ticket(&e, 3);
    assert_eq!(t.parent_id, Some(1), "child of the reviewed epic");
    assert!(t.proposed);
    assert_eq!(t.state, TicketState::Backlog, "never auto-started");
    assert_eq!(t.created_by, CreatedBy::Reviewer(1));
    // A raise from a sub-task review stays top-level (one level only).
}

#[test]
fn epic_merge_blocked_text_never_has_an_empty_reason() {
    let said = epic_merge_blocked("T-4", "commit your changes first: a.txt");
    assert!(
        said.starts_with("Not merged: commit your changes first: a.txt."),
        "{said}"
    );
    let none = epic_merge_blocked("T-4", "");
    assert!(!none.contains("Not merged: ."), "{none}");
    assert!(
        none.contains("check git status") && none.contains("T-4"),
        "{none}"
    );
}

// ---- epic_overview ----

#[test]
fn subtask_agent_can_call_epic_overview() {
    let Some(e) = epic_env(json!({"max_concurrent": 3})) else {
        return;
    };
    let a = agent(&e, 2);
    assert!(e.eng.is_subtask_agent(&a));
    assert!(!e.eng.is_subtask_agent(&agent(&e, 1)));
    let out = e.eng.overview_call(&a).unwrap();
    assert!(out.starts_with("Epic T-1 \"Big\""), "{out}");
    assert!(out.contains("T-1.1  Part A"), "{out}");
    assert!(
        out.lines()
            .any(|l| l.contains("T-1.1") && l.ends_with("← you")),
        "{out}"
    );
    assert!(
        !out.lines()
            .any(|l| l.contains("T-1.2") && l.contains("← you")),
        "{out}"
    );
    // The lead sees it too, with nobody marked.
    let lead = e.eng.overview_call(&agent(&e, 1)).unwrap();
    assert!(lead.starts_with("Epic T-1 \"Big\""), "{lead}");
    assert!(!lead.contains("← you"), "{lead}");
}

#[test]
fn reviewer_of_subtask_gets_overview() {
    let Some(e) = epic_env(json!({
        "max_concurrent": 3,
        "reviewer_enabled": true,
        "check_command": "true",
    })) else {
        return;
    };
    let w = wt(&e, 2);
    std::fs::write(w.join("r.txt"), "r\n").unwrap();
    run_git(&w, &["add", "."]);
    run_git(&w, &["commit", "-q", "-m", "work"]);
    e.eng
        .call(
            &agent(&e, 2),
            "ticket_submit_for_review",
            &json!({"summary": "done"}),
        )
        .unwrap();
    e.eng.idle();
    let rv = e
        .eng
        .detail(P, 2)
        .unwrap()
        .run
        .and_then(|r| r.review_agent_id)
        .expect("reviewer tab");
    let out = e.eng.overview_call(&rv).unwrap();
    assert!(out.starts_with("Epic T-1 \"Big\""), "{out}");
    assert!(out.contains("Part B"), "{out}");
}

#[test]
fn reviewer_is_told_what_the_agent_decided_alone() {
    let Some(e) = env(json!({"reviewer_enabled": true, "check_command": "true"})) else {
        return;
    };
    let args = json!({"question": "which db?", "decision": "sqlite", "level": 5});
    call(&e, "ticket_ask", args).unwrap();
    submit_subtask(&e, 1);
    let sent = prompts(&e);
    assert!(
        sent.iter()
            .any(|p| p.contains("Level 5: which db?") && p.contains("Decided: sqlite")),
        "{sent:?}"
    );
}

#[test]
fn reviewer_is_told_what_the_owner_answered() {
    let Some(e) = env(json!({
        "ask_timeout_secs": 1,
        "reviewer_enabled": true,
        "check_command": "true",
    })) else {
        return;
    };
    let args = json!({"question": "Drop the export button?", "level": 9});
    call(&e, "ticket_ask", args).unwrap();
    e.eng.answer(P, 1, "yes, drop it").unwrap();
    submit_subtask(&e, 1);
    let sent = prompts(&e);
    assert!(
        sent.iter()
            .any(|p| p.contains("Asked: Drop the export button?")
                && p.contains("The owner answered: yes, drop it")),
        "{sent:?}"
    );
}

#[test]
fn a_rated_question_from_a_subtask_goes_to_the_owner_not_the_lead() {
    let Some(e) = epic_env(json!({
        "max_concurrent": 3,
        "epic_questions_to": "lead",
        "ask_timeout_secs": 1,
    })) else {
        return;
    };
    let args = json!({"question": "Delete the old table?", "level": 10});
    e.eng.call(&agent(&e, 2), "ticket_ask", &args).unwrap();
    e.eng.idle();
    assert!(!prompts(&e)
        .iter()
        .any(|p| p.contains("asks: Delete the old table?")));
    let err = ecall(&e, "epic_answer", json!({"subtask": 2, "text": "ok"})).unwrap_err();
    assert_eq!(err, "T-1.1's question is for the owner to answer.");
    assert_eq!(ticket(&e, 2).state, TicketState::Blocked);
    e.eng.answer(P, 2, "no").unwrap();
    assert_eq!(ticket(&e, 2).state, TicketState::InProgress);
}

#[test]
fn a_stale_block_does_not_stop_the_agent_deciding() {
    let Some(e) = env(json!({"ask_timeout_secs": 1})) else {
        return;
    };
    approved(&e);
    e.eng.input(P, 1, Input::PermissionStale).unwrap();
    assert_eq!(ticket(&e, 1).state, TicketState::Blocked);
    let args = json!({"question": "q?", "decision": "a", "level": 3});
    call(&e, "ticket_ask", args).unwrap();
    assert_eq!(ticket(&e, 1).state, TicketState::InProgress);
    e.eng.input(P, 1, Input::PermissionStale).unwrap();
    let args = json!({"n": 2, "reason": "r", "level": 3, "title": "New"});
    call(&e, "ticket_plan_change", args).unwrap();
    assert_eq!(ticket(&e, 1).state, TicketState::InProgress);
    assert_eq!(ticket(&e, 1).plan[1].title, "New");
}

#[test]
fn epic_reviewer_sees_the_subtasks_current_steps_and_decisions() {
    let Some(e) = epic_env(json!({"max_concurrent": 3, "reviewer_enabled": true})) else {
        return;
    };
    let mut own = step(1, "Old title");
    own.sub = Some(2);
    e.eng
        .with_db(|db| {
            for id in [1, 2] {
                db.set_plan(P, id, &[own.clone()])?;
                db.transition(P, id, |t| {
                    t.plan_approved_ms = Some(5);
                    Ok(vec![])
                })?;
            }
            Ok::<_, anyhow::Error>(())
        })
        .unwrap();
    let sub = agent(&e, 2);
    let args = json!({"n": 1, "reason": "no such API", "level": 4, "title": "New title"});
    e.eng.call(&sub, "ticket_plan_change", &args).unwrap();
    let args = json!({"n": 1, "note": "done it"});
    e.eng.call(&sub, "ticket_step_done", &args).unwrap();
    e.eng
        .with_db(|db| {
            db.transition(P, 1, |t| {
                t.state = TicketState::Review;
                t.sub_status = Some(SUB_REVIEWING.into());
                Ok(vec![])
            })
        })
        .unwrap();
    // The claim a free reviewer slot makes before its tab is started.
    e.eng
        .with_db(|db| db.set_review_agent(P, 1, Some("starting")))
        .unwrap();
    e.eng.start_reviewer(P, 1).unwrap();
    let sent = prompts(&e);
    let text = sent.last().unwrap();
    for want in [
        "T-1.1",
        "1. New title",
        "Status: Marked done",
        "Level 4: changed step 1: no such API",
        "Was: Old title",
    ] {
        assert!(text.contains(want), "{want}: {text}");
    }
    assert!(!text.contains("1. Old title"), "{text}");
}

#[test]
fn reviewer_of_flat_ticket_is_told_it_is_not_in_an_epic() {
    let Some((e, rv)) = under_review(json!({})) else {
        return;
    };
    assert_eq!(
        e.eng.overview_call(&rv).unwrap(),
        "This ticket is not part of an epic."
    );
}

#[test]
fn chat_tab_and_flat_ticket_refused_epic_overview() {
    let Some(e) = env(json!({})) else {
        return;
    };
    assert!(!e.eng.is_subtask_agent(AGENT));
    let err = e.eng.overview_call(AGENT).unwrap_err();
    assert!(err.contains("not part of an epic"), "{err}");
    let err = e.eng.overview_call("a-chat-tab").unwrap_err();
    assert!(err.contains("not working on a ticket"), "{err}");
    assert!(!e.eng.is_subtask_agent("a-chat-tab"));
}

#[test]
fn ticket_get_for_subtask_includes_overview() {
    let Some(e) = epic_env(json!({"max_concurrent": 3})) else {
        return;
    };
    let out = e.eng.call(&agent(&e, 2), "ticket_get", &json!({})).unwrap();
    assert!(out.contains("T-1.1: Part A"), "{out}");
    assert!(out.contains("Epic T-1 \"Big\""), "{out}");
    assert!(out.contains("← you"), "{out}");
    // A flat ticket's ticket_get has no overview.
    let Some(f) = env(json!({})) else {
        return;
    };
    let out = call(&f, "ticket_get", json!({})).unwrap();
    assert!(!out.contains("Epic T-"), "{out}");
}

// ---- epic_scope in prompts ----

/// Submit sub-task `id` (T-1.n) so its reviewer starts; returns the prompts sent.
fn submit_subtask(e: &Env, id: u32) {
    let w = wt(e, id);
    std::fs::write(w.join("r.txt"), "r\n").unwrap();
    run_git(&w, &["add", "."]);
    run_git(&w, &["commit", "-q", "-m", "work"]);
    e.eng
        .call(
            &agent(e, id),
            "ticket_submit_for_review",
            &json!({"summary": "done"}),
        )
        .unwrap();
    e.eng.idle();
}

#[test]
fn subtask_reviewer_prompt_has_scope_block() {
    let Some(e) = epic_env(json!({
        "max_concurrent": 3,
        "reviewer_enabled": true,
        "check_command": "true",
    })) else {
        return;
    };
    submit_subtask(&e, 2);
    let all = prompts(&e);
    let p = all
        .iter()
        .find(|p| p.contains("read-only reviewer"))
        .expect("reviewer prompt");
    assert!(
        p.contains("This is T-1.1, a sub-task of epic T-1 \"Big\"."),
        "{p}"
    );
    assert!(p.contains("call `epic_overview`"), "{p}");
    assert!(p.contains("T-1.2  Part B"), "{p}");
    assert!(p.contains("← you"), "{p}");
    // The ticket agent's first prompt carries it too.
    let first = all
        .iter()
        .find(|p| p.contains("Your single goal is ticket T-1.1"))
        .expect("agent prompt");
    assert!(first.contains("a sub-task of epic T-1"), "{first}");
}

#[test]
fn custom_reviewer_template_gets_scope_appended() {
    let Some(e) = epic_env(json!({
        "max_concurrent": 3,
        "reviewer_enabled": true,
        "check_command": "true",
        "reviewer_prompt": "Review {{label}} please.",
    })) else {
        return;
    };
    submit_subtask(&e, 2);
    let p = prompts(&e)
        .into_iter()
        .find(|p| p.starts_with("Review T-1.1 please."))
        .expect("reviewer prompt");
    assert!(p.contains("a sub-task of epic T-1 \"Big\""), "{p}");
    assert!(p.contains("Epic T-1 \"Big\""), "{p}");
}

#[test]
fn flat_ticket_prompt_has_no_scope_block() {
    let Some(e) = env(json!({"reviewer_enabled": true, "check_command": "true"})) else {
        return;
    };
    commit_file(&e, "w.txt");
    call(&e, "ticket_submit_for_review", json!({"summary": "done"})).unwrap();
    e.eng.idle();
    let all = prompts(&e);
    assert!(
        all.iter().any(|p| p.contains("read-only reviewer")),
        "{all:?}"
    );
    for p in &all {
        assert!(!p.contains("epic_overview") && !p.contains("{{"), "{p}");
    }
}

mod planning {
    use super::*;
    use crate::tickets::commands::ticket_start;
    use crate::tickets::plan::{planning_notes, ticket_plan_open, PlanOpen};

    fn backlog_env() -> Option<Env> {
        env_with(json!({"auto_start": false}), true)
    }

    fn planner_tabs(e: &Env) -> usize {
        e.host
            .calls()
            .iter()
            .filter(|c| matches!(c, HostCall::CreatePlannerTab { .. }))
            .count()
    }

    fn prompt_to(e: &Env, agent: &str) -> Option<String> {
        e.host.calls().into_iter().rev().find_map(|c| match c {
            HostCall::Prompt { agent: a, text, .. } if a == agent => Some(text),
            _ => None,
        })
    }

    #[test]
    fn plan_open_creates_once_and_reuses() {
        let Some(e) = backlog_env() else { return };
        let a = ticket_plan_open(&e.eng, P, 1, PlanOpen::default()).unwrap();
        assert_eq!(planner_tabs(&e), 1);
        assert_eq!(
            e.eng.with_db(|db| db.plan_agent(P, 1)).unwrap().as_deref(),
            Some(a.as_str())
        );
        let first = prompt_to(&e, &a).unwrap();
        assert!(
            first.contains("T-1") && first.contains("plan_ticket_update"),
            "{first}"
        );
        assert_eq!(
            ticket_plan_open(&e.eng, P, 1, PlanOpen::default()).unwrap(),
            a
        );
        assert_eq!(planner_tabs(&e), 1, "a live planner is reused");
    }

    #[test]
    fn plan_open_sends_ticket_screenshots() {
        let Some(e) = env_with(json!({"auto_start": false}), false) else {
            return;
        };
        let shots = vec!["/shots/a.png".to_string()];
        let mut nt = new_ticket("Shots", false, None);
        nt.screenshots = shots.clone();
        let id = e.eng.create(P, nt).unwrap().id;
        let a = ticket_plan_open(&e.eng, P, id, PlanOpen::default()).unwrap();
        let files = e.host.calls().into_iter().find_map(|c| match c {
            HostCall::Prompt { agent, files, .. } if agent == a => Some(files),
            _ => None,
        });
        assert_eq!(files, Some(shots));
    }

    #[test]
    fn plan_open_hands_over_files_with_the_first_turn() {
        let Some(e) = backlog_env() else { return };
        let with = || PlanOpen {
            files: vec!["/data/chats/1/Board".into()],
            ..PlanOpen::default()
        };
        let sent = |e: &Env| -> Vec<(bool, Vec<String>)> {
            let calls = e.host.calls().into_iter();
            calls
                .filter_map(|c| match c {
                    HostCall::Prompt { text, files, .. } => Some((text.is_empty(), files)),
                    _ => None,
                })
                .collect()
        };
        ticket_plan_open(&e.eng, P, 1, with()).unwrap();
        assert_eq!(sent(&e), [(false, with().files)]);
        // It has the copy of a mentioned agent's chat, but may not message anyone.
        let calls = e.host.calls();
        assert!(!calls
            .iter()
            .any(|c| matches!(c, HostCall::AllowAsks { .. })));
        // A planner that is there already still gets them.
        ticket_plan_open(&e.eng, P, 1, with()).unwrap();
        assert_eq!(sent(&e)[1], (true, with().files));
    }

    #[test]
    fn planner_tab_uses_planner_model() {
        let Some(e) = backlog_env() else { return };
        ticket_plan_open(&e.eng, P, 1, PlanOpen::default()).unwrap();
        let picks = e.host.calls().into_iter().find_map(|c| match c {
            HostCall::CreatePlannerTab { model, effort, .. } => Some((model, effort)),
            _ => None,
        });
        assert_eq!(picks, Some((Some("claude-opus-5-5".to_string()), None)));
    }

    #[test]
    fn planner_tab_uses_the_picks_it_was_opened_with() {
        let Some(e) = backlog_env() else { return };
        let (model, effort) = ("claude-sonnet-5-5".to_string(), "high".to_string());
        let with = PlanOpen {
            model: Some(model.clone()),
            effort: Some(effort.clone()),
            ..PlanOpen::default()
        };
        ticket_plan_open(&e.eng, P, 1, with).unwrap();
        let picks = e.host.calls().into_iter().find_map(|c| match c {
            HostCall::CreatePlannerTab { model, effort, .. } => Some((model, effort)),
            _ => None,
        });
        assert_eq!(picks, Some((Some(model), Some(effort))));
    }

    #[test]
    fn picks_do_not_touch_a_live_planner() {
        let Some(e) = backlog_env() else { return };
        let a = ticket_plan_open(&e.eng, P, 1, PlanOpen::default()).unwrap();
        let b = ticket_plan_open(
            &e.eng,
            P,
            1,
            PlanOpen {
                model: Some("claude-sonnet-5-5".into()),
                ..PlanOpen::default()
            },
        )
        .unwrap();
        assert_eq!(a, b);
        assert_eq!(planner_tabs(&e), 1);
    }

    #[test]
    fn plan_open_resumes_a_disconnected_planner_instead_of_replacing_it() {
        let Some(e) = backlog_env() else { return };
        let a = ticket_plan_open(&e.eng, P, 1, PlanOpen::default()).unwrap();
        e.host.mark_dead(&a);
        assert_eq!(
            ticket_plan_open(&e.eng, P, 1, PlanOpen::default()).unwrap(),
            a
        );
        assert_eq!(planner_tabs(&e), 1, "the chat is kept");
    }

    #[test]
    fn deleting_a_planned_ticket_closes_its_planner() {
        let Some(e) = backlog_env() else { return };
        let a = ticket_plan_open(&e.eng, P, 1, PlanOpen::default()).unwrap();
        e.eng.delete(P, 1).unwrap();
        let calls = e.host.calls();
        assert!(calls.contains(&HostCall::Stop(a.clone())), "{calls:?}");
        assert!(calls.contains(&HostCall::Archive(a)), "{calls:?}");
    }

    #[test]
    fn plan_open_refused_outside_backlog() {
        let Some(e) = env(json!({})) else { return };
        let err = ticket_plan_open(&e.eng, P, 1, PlanOpen::default())
            .unwrap_err()
            .to_string();
        assert!(err.contains("Backlog"), "{err}");
        assert_eq!(planner_tabs(&e), 0);
    }

    #[test]
    fn planning_notes_are_capped_keeping_the_newest() {
        let lines: Vec<(bool, String)> = (0..300)
            .map(|i| (i % 2 == 0, format!("line {i} {}", "x".repeat(40))))
            .collect();
        let n = planning_notes(&lines, 8000);
        assert!(n.chars().count() <= 8000);
        assert!(
            n.ends_with(&format!("Claude: line 299 {}", "x".repeat(40))),
            "{}",
            &n[n.len() - 80..]
        );
        assert!(!n.contains("line 0 "));
        assert_eq!(
            planning_notes(&[(true, "hi".into()), (false, "ok".into())], 8000),
            "Owner: hi\nClaude: ok"
        );
    }

    #[test]
    fn start_includes_planning_notes_and_stops_planner() {
        let Some(e) = backlog_env() else { return };
        let p = ticket_plan_open(&e.eng, P, 1, PlanOpen::default()).unwrap();
        e.host.set_chat(
            &p,
            vec![(true, "Same as tabs".into()), (false, "Got it".into())],
        );
        ticket_start(&e.eng, P, 1).unwrap();
        e.eng.idle();
        let agent = e
            .eng
            .with_db(|db| db.active_run(P, 1))
            .unwrap()
            .unwrap()
            .agent_id;
        let text = prompt_to(&e, &agent).unwrap();
        assert!(text.contains("Planning chat with the owner"), "{text}");
        assert!(
            text.contains("Owner: Same as tabs\nClaude: Got it"),
            "{text}"
        );
        assert!(e.host.calls().contains(&HostCall::Stop(p.clone())));
        assert_eq!(
            e.eng.with_db(|db| db.plan_agent(P, 1)).unwrap(),
            Some(p),
            "the chat is kept"
        );
    }

    /// T-1 planned to an agreed design and mock but no steps, then started.
    /// Returns the building agent's first prompt and the mock's path.
    fn start_with_design_only(cfg: Value) -> Option<(String, String)> {
        let e = env_with(cfg, true)?;
        let p = ticket_plan_open(&e.eng, P, 1, PlanOpen::default()).unwrap();
        e.host.set_chat(&p, vec![(true, "Same as tabs".into())]);
        crate::tickets::plan::plan_save_design(&e.eng, P, 1, "Use a timer".into()).unwrap();
        let mock =
            crate::tickets::plan::plan_save_mock(&e.eng, P, 1, "<p>mock</p>".into()).unwrap();
        ticket_start(&e.eng, P, 1).unwrap();
        e.eng.idle();
        let run = e.eng.with_db(|db| db.active_run(P, 1)).unwrap().unwrap();
        let text = prompt_to(&e, &run.agent_id).unwrap();
        Some((text, mock.to_string_lossy().into_owned()))
    }

    #[test]
    fn start_without_steps_passes_the_agreed_design() {
        let Some((text, mock)) = start_with_design_only(json!({"auto_start": false})) else {
            return;
        };
        assert!(text.contains("Use a timer"), "{text}");
        assert!(
            text.contains(&format!("Agreed mock (build it as drawn): {mock}")),
            "{text}"
        );
        assert!(text.contains("Owner: Same as tabs"), "{text}");
    }

    #[test]
    fn start_without_steps_passes_the_design_to_an_old_template() {
        let cfg = json!({"auto_start": false, "prompt_template": "Do {{title}}."});
        let Some((text, mock)) = start_with_design_only(cfg) else {
            return;
        };
        assert!(text.starts_with("Do Add widget."), "{text}");
        assert_eq!(text.matches("Use a timer").count(), 1, "{text}");
        assert!(text.contains(&mock), "{text}");
    }

    #[test]
    fn park_takes_a_queued_ticket_out_of_the_queue() {
        use crate::tickets::autoplan::{AutoPlan, Phase};
        use crate::tickets::commands::{ticket_park, ticket_ready};
        let Some(e) = env_with(json!({"auto_start": false}), false) else {
            return;
        };
        for by in [CreatedBy::User, CreatedBy::Chat] {
            let mut t = new_ticket("Queued", true, None);
            t.created_by = by;
            let id = e.eng.create(P, t).unwrap().id;
            // Planning is over for it: parking is the owner's again.
            e.eng
                .with_db(|db| db.set_auto_plan(P, id, &AutoPlan::new(Phase::Skipped)))
                .unwrap();
            ticket_ready(&e.eng, P, id).unwrap();
            ticket_park(&e.eng, P, id).unwrap();
            // Parked already: nothing to do, no error.
            ticket_park(&e.eng, P, id).unwrap();
        }
        e.eng
            .with_db(|db| config::save_override(db, Some(P), &json!({"auto_start": true})))
            .unwrap();
        e.eng.schedule(P);
        e.eng.idle();
        for id in [1, 2] {
            let t = e.eng.with_db(|db| db.ticket(P, id)).unwrap().unwrap();
            assert_eq!(
                (t.state, t.proposed),
                (TicketState::Backlog, true),
                "T-{id}"
            );
        }
        // Queued again, it starts: only the parking held it back.
        ticket_ready(&e.eng, P, 1).unwrap();
        e.eng.idle();
        assert!(ticket_park(&e.eng, P, 1).is_err(), "in progress");
    }

    #[test]
    fn park_refuses_an_approved_ticket() {
        let Some(e) = backlog_env() else { return };
        e.eng
            .with_db(|db| {
                db.transition(P, 1, |t| {
                    t.plan_approved_ms = Some(1);
                    Ok(vec![])
                })
            })
            .unwrap();
        assert!(crate::tickets::commands::ticket_park(&e.eng, P, 1).is_err());
    }

    #[test]
    fn start_without_planner_has_no_planning_block() {
        let Some(e) = backlog_env() else { return };
        ticket_start(&e.eng, P, 1).unwrap();
        e.eng.idle();
        let agent = e
            .eng
            .with_db(|db| db.active_run(P, 1))
            .unwrap()
            .unwrap()
            .agent_id;
        let text = prompt_to(&e, &agent).unwrap();
        assert!(
            !text.contains("Planning chat") && !text.contains("{{planning"),
            "{text}"
        );
    }
}

// ---- plan-first: agents follow the approved plan ----

fn step(n: u32, title: &str) -> crate::tickets::PlanStep {
    crate::tickets::PlanStep {
        n,
        title: title.into(),
        files: vec!["a.txt".into()],
        new_files: vec![],
        change: "edit it".into(),
        check: "cat a.txt".into(),
        sub: None,
        status: crate::tickets::StepStatus::Todo,
        note: String::new(),
    }
}

/// T-1 in progress with a two-step plan the owner approved.
fn approved(e: &Env) {
    wait_until("in progress", || {
        ticket(e, 1).state == TicketState::InProgress
    });
    e.eng
        .with_db(|db| {
            db.set_plan(P, 1, &[step(1, "First"), step(2, "Second")])?;
            db.transition(P, 1, |t| {
                t.plan_approved_ms = Some(5);
                Ok(vec![])
            })
        })
        .unwrap();
}

fn event_kinds(e: &Env) -> Vec<String> {
    e.eng
        .with_db(|db| db.events(P, 1))
        .unwrap()
        .into_iter()
        .map(|ev| ev.kind)
        .collect()
}

#[test]
fn plan_tools_refused_without_approved_plan() {
    let Some(e) = env(json!({})) else { return };
    wait_until("in progress", || {
        ticket(&e, 1).state == TicketState::InProgress
    });
    for t in ["ticket_step_done", "ticket_plan_change"] {
        let err = call(&e, t, json!({"n": 1, "note": "x", "reason": "y"})).unwrap_err();
        assert_eq!(err, "This ticket has no approved plan.");
    }
}

#[test]
fn step_done_marks_and_reports_progress() {
    let Some(e) = env(json!({})) else { return };
    approved(&e);
    call(&e, "ticket_step_done", json!({"n": 1, "note": "did it"})).unwrap();
    let t = ticket(&e, 1);
    assert_eq!(t.plan[0].status, crate::tickets::StepStatus::Done);
    assert_eq!(t.plan[0].note, "did it");
    assert_eq!(t.plan[1].status, crate::tickets::StepStatus::Todo);
    assert_eq!(t.progress.as_deref(), Some("step 1/2: First"));
    let ev = e
        .eng
        .with_db(|db| db.events(P, 1))
        .unwrap()
        .into_iter()
        .find(|ev| ev.kind == "step_done")
        .unwrap();
    assert_eq!(ev.payload, json!({"n": 1, "note": "did it"}));
}

#[test]
fn step_done_twice_is_idempotent() {
    let Some(e) = env(json!({})) else { return };
    approved(&e);
    call(&e, "ticket_step_done", json!({"n": 1, "note": "first"})).unwrap();
    call(&e, "ticket_step_done", json!({"n": 1, "note": "again"})).unwrap();
    let t = ticket(&e, 1);
    assert_eq!(t.plan[0].note, "first");
    assert_eq!(t.progress.as_deref(), Some("step 1/2: First"));
    let n = event_kinds(&e).iter().filter(|k| *k == "step_done").count();
    assert_eq!(n, 1);
}

#[test]
fn step_done_out_of_range() {
    let Some(e) = env(json!({})) else { return };
    approved(&e);
    let err = call(&e, "ticket_step_done", json!({"n": 3, "note": "x"})).unwrap_err();
    assert_eq!(err, "no step 3; the plan has 2 steps");
}

/// Proposes a change above the agent's limit, which waits for the answer.
fn spawn_change(e: &Env, mut args: Value) -> std::thread::JoinHandle<Result<String, String>> {
    args["level"] = json!(9);
    let eng = e.eng.clone();
    std::thread::spawn(move || eng.call(AGENT, "ticket_plan_change", &args))
}

#[test]
fn plan_change_applies_without_waiting() {
    let Some(e) = env(json!({"ask_timeout_secs": 1})) else {
        return;
    };
    approved(&e);
    let out = call(
        &e,
        "ticket_plan_change",
        json!({"n": 2, "reason": "no such API", "level": 6, "title": "Second v2"}),
    )
    .unwrap();
    assert_eq!(out, "Step 2 updated to \"Second v2\". Carry on.");
    let t = ticket(&e, 1);
    assert_eq!(t.state, TicketState::InProgress);
    assert_eq!(t.plan[1].title, "Second v2");
    assert_eq!(t.plan[1].status, crate::tickets::StepStatus::Changed);
    assert!(t.plan_change.is_none());
    assert!(!event_kinds(&e).contains(&"ask".to_string()));
    let ev = e
        .eng
        .with_db(|db| db.events(P, 1))
        .unwrap()
        .into_iter()
        .find(|ev| ev.kind == "plan_change_applied")
        .unwrap();
    assert_eq!(ev.payload["n"], 2);
    assert_eq!(ev.payload["reason"], "no such API");
    assert_eq!(ev.payload["level"], 6);
    assert_eq!(ev.payload["before"]["title"], "Second");
    assert_eq!(ev.payload["after"]["title"], "Second v2");
}

#[test]
fn plan_change_reopens_a_done_step() {
    let Some(e) = env(json!({"ask_timeout_secs": 1})) else {
        return;
    };
    approved(&e);
    call(&e, "ticket_step_done", json!({"n": 1, "note": "did it"})).unwrap();
    call(
        &e,
        "ticket_plan_change",
        json!({"n": 1, "reason": "wrong check", "level": 2, "check": "ls"}),
    )
    .unwrap();
    assert_eq!(
        ticket(&e, 1).plan[0].status,
        crate::tickets::StepStatus::Changed
    );
    call(&e, "ticket_step_done", json!({"n": 1, "note": "again"})).unwrap();
    let t = ticket(&e, 1);
    assert_eq!(t.plan[0].status, crate::tickets::StepStatus::Done);
    assert_eq!(t.plan[0].note, "again");
}

#[test]
fn plan_change_with_nothing_changed_is_refused() {
    let Some(e) = env(json!({"ask_timeout_secs": 1})) else {
        return;
    };
    approved(&e);
    let err = call(
        &e,
        "ticket_plan_change",
        json!({"n": 2, "reason": "r", "level": 2}),
    )
    .unwrap_err();
    assert_eq!(err, "Nothing in step 2 changes. Fix the problem, note it in ticket_step_done or your review summary, and carry on.");
    assert!(!event_kinds(&e).contains(&"plan_change_applied".to_string()));
}

#[test]
fn plan_change_refused_while_blocked() {
    let Some(e) = env(json!({"ask_timeout_secs": 1})) else {
        return;
    };
    approved(&e);
    // The ask times out, so nothing waits on it but the ticket stays blocked.
    call(&e, "ticket_ask", json!({"question": "which db?"})).unwrap();
    assert_eq!(ticket(&e, 1).state, TicketState::Blocked);
    let err = call(
        &e,
        "ticket_plan_change",
        json!({"n": 2, "reason": "r", "level": 2, "title": "Second v2"}),
    )
    .unwrap_err();
    assert_eq!(
        err,
        "You are waiting on the owner. End your turn; the answer arrives as a message."
    );
    assert_eq!(ticket(&e, 1).plan[1].title, "Second");
}

/// Whether a plan change with these args went to the owner.
fn change_asks(cfg: Value, args: Value) -> Option<bool> {
    let e = env(cfg)?;
    approved(&e);
    call(&e, "ticket_plan_change", args).unwrap();
    Some(ticket(&e, 1).state == TicketState::Blocked)
}

#[test]
fn plan_change_above_the_limit_asks() {
    let cfg = json!({"ask_timeout_secs": 1});
    let args = json!({"n": 2, "reason": "r", "title": "New", "level": 7});
    assert_ne!(change_asks(cfg, args), Some(false));
}

#[test]
fn level_ten_always_asks() {
    let cfg = json!({"ask_timeout_secs": 1, "agents_decide_up_to": 9});
    let args = |l: u32| json!({"n": 2, "reason": "r", "title": "New", "level": l});
    assert_ne!(change_asks(cfg.clone(), args(9)), Some(true));
    assert_ne!(change_asks(cfg, args(10)), Some(false));
}

#[test]
fn a_change_without_a_level_asks() {
    let cfg = json!({"ask_timeout_secs": 1});
    let args = json!({"n": 2, "reason": "r", "title": "New"});
    assert_ne!(change_asks(cfg, args), Some(false));
}

#[test]
fn ask_within_the_limit_goes_with_the_agents_decision() {
    let Some(e) = env(json!({"ask_timeout_secs": 1})) else {
        return;
    };
    let out = call(
        &e,
        "ticket_ask",
        json!({"question": "which db?", "detail": "both work", "decision": "sqlite", "level": 5}),
    )
    .unwrap();
    assert_eq!(
        out,
        "This one is yours to decide. Go with your decision and carry on: sqlite"
    );
    assert_eq!(ticket(&e, 1).state, TicketState::InProgress);
    assert!(!event_kinds(&e).contains(&"ask".to_string()));
    let ev = e
        .eng
        .with_db(|db| db.events(P, 1))
        .unwrap()
        .into_iter()
        .find(|ev| ev.kind == "decided")
        .unwrap();
    assert!(ev.run_id.is_some());
    assert_eq!(
        ev.payload,
        json!({
            "question": "which db?", "detail": "both work", "decision": "sqlite", "level": 5,
            "agent": "agent-1", "mark": null
        })
    );
}

#[test]
fn switching_it_off_reaches_a_running_ticket() {
    let Some(e) = env(json!({"ask_timeout_secs": 1, "check_command": "true", "unattended": true}))
    else {
        return;
    };
    let ask = json!({"question": "q?", "decision": "a", "level": 7});
    let out = call(&e, "ticket_ask", ask.clone()).unwrap();
    assert!(out.starts_with("This one is yours to decide"), "{out}");
    e.eng
        .with_db(|db| config::save_override(db, Some(P), &json!({"unattended": false})))
        .unwrap();
    call(&e, "ticket_ask", ask).ok();
    assert!(event_kinds(&e).contains(&"ask".to_string()));
}

#[test]
fn level_10_still_asks() {
    let Some(e) = env(json!({"ask_timeout_secs": 1, "check_command": "true", "unattended": true}))
    else {
        return;
    };
    call(&e, "ticket_ask", json!({"question": "push?", "level": 10})).ok();
    assert!(event_kinds(&e).contains(&"ask".to_string()));
}

#[test]
fn ask_within_the_limit_needs_a_decision() {
    let Some(e) = env(json!({"ask_timeout_secs": 1})) else {
        return;
    };
    let err = call(&e, "ticket_ask", json!({"question": "q?", "level": 5})).unwrap_err();
    assert_eq!(
        err,
        "This one is yours to decide. Call again with decision: what you will do and why."
    );
    assert_eq!(ticket(&e, 1).state, TicketState::InProgress);
}

#[test]
fn a_raised_limit_reaches_a_running_ticket() {
    let Some(e) = env(json!({"ask_timeout_secs": 1})) else {
        return;
    };
    e.eng
        .with_db(|db| config::save_override(db, Some(P), &json!({"agents_decide_up_to": 8})))
        .unwrap();
    let args = json!({"question": "q?", "decision": "a", "level": 8});
    call(&e, "ticket_ask", args).unwrap();
    assert_eq!(ticket(&e, 1).state, TicketState::InProgress);
}

#[test]
fn asks_cannot_be_decided_while_blocked() {
    let Some(e) = env(json!({"ask_timeout_secs": 1})) else {
        return;
    };
    call(&e, "ticket_ask", json!({"question": "q?", "level": 9})).unwrap();
    let args = json!({"question": "q?", "decision": "a", "level": 1});
    let err = call(&e, "ticket_ask", args).unwrap_err();
    assert!(err.starts_with("You are waiting on the owner."), "{err}");
    assert!(!event_kinds(&e).contains(&"decided".to_string()));
}

#[test]
fn level_must_be_one_to_eleven() {
    let Some(e) = env(json!({"ask_timeout_secs": 1})) else {
        return;
    };
    for bad in [json!(0), json!(12), json!("high"), json!(2.5)] {
        let args = json!({"question": "q?", "decision": "a", "level": bad});
        let err = call(&e, "ticket_ask", args).unwrap_err();
        assert_eq!(err, "level must be a whole number from 1 to 11");
    }
}

#[test]
fn plan_change_blocks_with_question() {
    let Some(e) = env(json!({})) else { return };
    approved(&e);
    let h = spawn_change(
        &e,
        json!({"n": 2, "reason": "no such API", "title": "Second, differently", "change": "use b"}),
    );
    wait_until("blocked on ask", || {
        ticket(&e, 1).state == TicketState::Blocked
    });
    let t = ticket(&e, 1);
    assert!(t
        .blocked_reason
        .unwrap()
        .contains("Plan change for step 2: no such API"));
    let c = t.plan_change.unwrap();
    assert_eq!((c.n, c.reason.as_str()), (2, "no such API"));
    assert_eq!(c.after.title, "Second, differently");
    assert_eq!(c.after.files, vec!["a.txt".to_string()]);
    // The plan itself is untouched until the owner approves.
    assert_eq!(t.plan[1].title, "Second");
    let ev = e
        .eng
        .with_db(|db| db.events(P, 1))
        .unwrap()
        .into_iter()
        .find(|ev| ev.kind == "plan_change")
        .unwrap();
    assert_eq!(ev.payload["before"]["title"], "Second");
    assert_eq!(ev.payload["after"]["title"], "Second, differently");
    e.eng.answer(P, 1, "no").unwrap();
    assert_eq!(h.join().unwrap().unwrap(), "no");
}

#[test]
fn plan_change_grounds_against_the_worktree() {
    let Some(e) = env(json!({})) else { return };
    approved(&e);
    let err = call(
        &e,
        "ticket_plan_change",
        json!({"n": 2, "reason": "r", "files": ["nope.rs"]}),
    )
    .unwrap_err();
    assert_eq!(
        err,
        "step 2: nope.rs does not exist in the project; read the code and use a real path, or mark it new"
    );
    assert!(ticket(&e, 1).plan_change.is_none());
    assert_eq!(ticket(&e, 1).state, TicketState::InProgress);
}

#[test]
fn plan_change_approve_edits_step_and_answers() {
    let Some(e) = env(json!({})) else { return };
    approved(&e);
    let h = spawn_change(
        &e,
        json!({"n": 2, "reason": "r", "title": "Second v2", "check": "ls"}),
    );
    wait_until("blocked on ask", || {
        ticket(&e, 1).state == TicketState::Blocked
    });
    crate::tickets::commands::ticket_plan_change_approve(&e.eng, P, 1).unwrap();
    assert_eq!(
        h.join().unwrap().unwrap(),
        "Plan change approved: step 2 is now \"Second v2\". Carry on from step 2."
    );
    let t = ticket(&e, 1);
    assert_eq!(t.state, TicketState::InProgress);
    assert!(t.plan_change.is_none());
    assert_eq!(t.plan[1].title, "Second v2");
    assert_eq!(t.plan[1].check, "ls");
    assert_eq!(t.plan[1].status, crate::tickets::StepStatus::Changed);
    assert_eq!(t.plan[0].title, "First");
    assert!(event_kinds(&e).contains(&"plan_change_approved".to_string()));
}

#[test]
fn answer_clears_plan_change_without_editing() {
    let Some(e) = env(json!({})) else { return };
    approved(&e);
    let h = spawn_change(&e, json!({"n": 1, "reason": "r", "title": "Other"}));
    wait_until("blocked on ask", || {
        ticket(&e, 1).state == TicketState::Blocked
    });
    e.eng.answer(P, 1, "keep it").unwrap();
    assert_eq!(h.join().unwrap().unwrap(), "keep it");
    let t = ticket(&e, 1);
    assert!(t.plan_change.is_none());
    assert_eq!(t.plan[0].title, "First");
    assert_eq!(t.plan[0].status, crate::tickets::StepStatus::Todo);
}

fn blocked_on_change(e: &Env, args: Value) -> std::thread::JoinHandle<Result<String, String>> {
    approved(e);
    let h = spawn_change(e, args);
    wait_until("blocked on ask", || {
        ticket(e, 1).state == TicketState::Blocked
    });
    h
}

#[test]
fn plan_change_approve_when_not_blocked_edits_nothing() {
    let Some(e) = env(json!({})) else { return };
    let h = blocked_on_change(&e, json!({"n": 2, "reason": "r", "title": "Second v2"}));
    // The owner resumes instead: the ticket moves on and the request is dropped.
    e.eng.input(P, 1, Input::Resume { note: None }).unwrap();
    let _ = h.join();
    assert!(ticket(&e, 1).plan_change.is_none());
    let err = crate::tickets::commands::ticket_plan_change_approve(&e.eng, P, 1).unwrap_err();
    assert_eq!(err.to_string(), "T-1 is not waiting on a plan change");
    assert_eq!(ticket(&e, 1).plan[1].title, "Second");
    assert!(!event_kinds(&e).contains(&"plan_change_approved".to_string()));
}

#[test]
fn stale_plan_change_cannot_be_approved() {
    let Some(e) = env(json!({})) else { return };
    approved(&e);
    // A request left over in storage while the ticket works on.
    let c = crate::tickets::PlanChange {
        n: 2,
        reason: "r".into(),
        after: step(2, "Stale"),
    };
    e.eng
        .with_db(|db| db.set_plan_change(P, 1, Some(&c)))
        .unwrap();
    let err = crate::tickets::commands::ticket_plan_change_approve(&e.eng, P, 1).unwrap_err();
    assert_eq!(err.to_string(), "T-1 is not waiting on a plan change");
    assert_eq!(ticket(&e, 1).plan[1].title, "Second");
}

#[test]
fn plan_change_approve_after_reply_errors() {
    let Some(e) = env(json!({})) else { return };
    let h = blocked_on_change(&e, json!({"n": 2, "reason": "r", "title": "Second v2"}));
    e.eng.answer(P, 1, "keep it").unwrap();
    assert_eq!(h.join().unwrap().unwrap(), "keep it");
    assert!(crate::tickets::commands::ticket_plan_change_approve(&e.eng, P, 1).is_err());
    assert_eq!(ticket(&e, 1).plan[1].title, "Second");
}

#[test]
fn plan_change_out_of_range() {
    let Some(e) = env(json!({})) else { return };
    approved(&e);
    let err = call(&e, "ticket_plan_change", json!({"n": 5, "reason": "r"})).unwrap_err();
    assert_eq!(err, "no step 5; the plan has 2 steps");
    assert!(ticket(&e, 1).plan_change.is_none());
}

#[test]
fn new_proposal_right_after_an_answer_survives() {
    let Some(e) = env(json!({})) else { return };
    let h = blocked_on_change(&e, json!({"n": 1, "reason": "r1", "title": "One"}));
    e.eng.answer(P, 1, "no").unwrap();
    h.join().unwrap().unwrap();
    // The agent proposes again at once.
    let h2 = spawn_change(&e, json!({"n": 2, "reason": "r2", "title": "Two"}));
    wait_until("blocked on second ask", || {
        let t = ticket(&e, 1);
        t.state == TicketState::Blocked && t.plan_change.as_ref().is_some_and(|c| c.n == 2)
    });
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(ticket(&e, 1).plan_change.unwrap().after.title, "Two");
    crate::tickets::commands::ticket_plan_change_approve(&e.eng, P, 1).unwrap();
    h2.join().unwrap().unwrap();
    assert_eq!(ticket(&e, 1).plan[1].title, "Two");
}

fn plan_step(n: u32, title: &str, sub: Option<u32>) -> crate::tickets::PlanStep {
    crate::tickets::PlanStep {
        n,
        title: title.into(),
        files: vec!["src/a.rs".into()],
        new_files: Vec::new(),
        change: "change it".into(),
        check: "cargo test".into(),
        sub,
        status: crate::tickets::StepStatus::Todo,
        note: String::new(),
    }
}

fn approve_with_steps(e: &Env, id: u32, design: &str, steps: Vec<crate::tickets::PlanStep>) {
    e.eng
        .with_db(|db| {
            db.set_design(P, id, design)?;
            db.set_plan(P, id, &steps)?;
            db.transition(P, id, |t| {
                t.plan_approved_ms = Some(1);
                Ok(Vec::new())
            })
        })
        .unwrap();
}

#[test]
fn approved_epic_lead_gets_design_and_grouped_steps_not_the_chat() {
    let Some(e) = env_with(json!({"max_concurrent": 3}), false) else {
        return;
    };
    let mut epic = new_ticket("Big", true, None);
    epic.kind = TicketKind::Epic;
    e.eng.create(P, epic).unwrap();
    e.eng
        .create(P, new_ticket("Part A", false, Some(1)))
        .unwrap();
    approve_with_steps(
        &e,
        1,
        "One thing, two parts.",
        vec![
            plan_step(1, "Build part A", Some(2)),
            plan_step(2, "Glue it together", None),
        ],
    );
    crate::tickets::commands::ticket_start(&e.eng, P, 1).unwrap();
    e.eng.idle();
    let lead = prompts(&e)
        .into_iter()
        .find(|p| p.contains("You are the lead of epic"))
        .expect("lead prompt");
    assert!(lead.contains("One thing, two parts."), "{lead}");
    assert!(
        lead.contains("T-1.1") && lead.contains("1. Build part A"),
        "{lead}"
    );
    assert!(lead.contains("coordinate, don't execute"), "{lead}");
    assert!(
        lead.contains("Your own steps") && lead.contains("2. Glue it together"),
        "{lead}"
    );
    assert!(lead.contains("ticket_step_done"), "{lead}");
    assert!(!lead.contains("Planning chat with the owner"), "{lead}");
}

#[test]
fn reviewer_with_custom_template_gets_the_plan_appended() {
    let Some(e) = epic_env(json!({
        "max_concurrent": 3,
        "reviewer_enabled": true,
        "check_command": "true",
        "reviewer_prompt": "Review {{label}} please.",
    })) else {
        return;
    };
    approve_with_steps(&e, 2, "d", vec![plan_step(1, "Build part A", None)]);
    submit_subtask(&e, 2);
    let p = prompts(&e)
        .into_iter()
        .find(|p| p.starts_with("Review T-1.1 please."))
        .expect("reviewer prompt");
    assert!(p.contains("1. Build part A"), "{p}");
    assert!(p.contains("Not marked done"), "{p}");
}

#[test]
fn epic_add_subtask_in_an_approved_epic_is_parked() {
    let Some(e) = epic_env(json!({"max_concurrent": 3})) else {
        return;
    };
    e.eng
        .with_db(|db| {
            db.transition(P, 1, |t| {
                t.plan_approved_ms = Some(1);
                Ok(vec![])
            })
        })
        .unwrap();
    let out = ecall(&e, "epic_add_subtask", json!({"title": "Extra"})).unwrap();
    assert!(out.starts_with("T-1.3"), "{out}");
    assert!(out.contains("owner must plan and approve"), "{out}");
    let t = ticket(&e, 4);
    assert!(t.proposed, "parked, so the scheduler never starts it");
    assert_eq!(t.state, TicketState::Backlog);
}

mod plan_open_race {
    use super::*;
    use crate::tickets::plan::{ticket_plan_open, PlanOpen};

    #[test]
    fn concurrent_opens_share_one_planner() {
        let Some(e) = env_with(json!({"auto_start": false}), true) else {
            return;
        };
        let agents: Vec<String> = std::thread::scope(|s| {
            let hs: Vec<_> = (0..4)
                .map(|_| s.spawn(|| ticket_plan_open(&e.eng, P, 1, PlanOpen::default()).unwrap()))
                .collect();
            hs.into_iter().map(|h| h.join().unwrap()).collect()
        });
        assert!(agents.iter().all(|a| a == &agents[0]), "{agents:?}");
        let tabs = e
            .host
            .calls()
            .iter()
            .filter(|c| matches!(c, HostCall::CreatePlannerTab { .. }))
            .count();
        assert_eq!(tabs, 1);
    }
}

/// A project with one started ticket that a schedule created.
fn scheduled_env(cfg: Value) -> Option<Env> {
    let e = env_with(cfg, false)?;
    let mut t = new_ticket("Check deps", false, None);
    t.created_by = CreatedBy::Trigger(1);
    e.eng.create(P, t).unwrap();
    e.eng.idle();
    Some(e)
}

fn nothing_to_do(e: &Env, reason: &str) -> Result<String, String> {
    call(e, "ticket_nothing_to_do", json!({"reason": reason}))
}

#[test]
fn nothing_to_do_cleans_up() {
    let Some(e) = scheduled_env(json!({})) else {
        return;
    };
    assert!(e.eng.is_scheduled_agent(AGENT));
    let run = e.eng.detail(P, 1).unwrap().run.unwrap();
    nothing_to_do(&e, "all current").unwrap();
    e.eng.idle();
    assert!(!run.worktree_path.exists());
    let branches = Command::new("git")
        .args(["branch", "--list", &run.branch])
        .current_dir(e._repo.path())
        .output()
        .unwrap();
    assert!(branches.stdout.is_empty());
    assert!(e.eng.tickets(P).unwrap().is_empty());
    assert_eq!(ticket(&e, 1).state, TicketState::Done);
    assert!(e
        .host
        .calls()
        .contains(&HostCall::Archive(AGENT.to_string())));
}

#[test]
fn nothing_to_do_shows_as_the_schedules_last_result() {
    use crate::tickets::commands::{trigger_create, trigger_list, trigger_run_now};
    use crate::tickets::trigger::{Schedule, TriggerInput};
    let Some(e) = env_with(json!({}), false) else {
        return;
    };
    let input = TriggerInput {
        name: "QA".into(),
        schedule: Schedule::Hours { n: 6 },
        description: String::new(),
        acceptance: String::new(),
        enabled: true,
    };
    let id = trigger_create(&e.eng, P, input).unwrap().id;
    trigger_run_now(&e.eng, P, id).unwrap();
    e.eng.idle();
    nothing_to_do(&e, "all current").unwrap();
    e.eng.idle();
    let last = trigger_list(&e.eng, P).unwrap().triggers[0].last.clone();
    let last = last.unwrap();
    assert_eq!(
        (last.result.as_str(), last.reason.as_deref()),
        ("nothing_to_do", Some("all current"))
    );
}

#[test]
fn nothing_to_do_is_refused() {
    let refused = |e: &Env, reason: &str, why: &str| {
        assert_eq!(nothing_to_do(e, reason).unwrap_err(), why);
        assert_eq!(ticket(e, 1).state, TicketState::InProgress);
        assert!(e
            .eng
            .detail(P, 1)
            .unwrap()
            .run
            .unwrap()
            .worktree_path
            .exists());
    };
    let Some(e) = env(json!({})) else { return };
    assert!(!e.eng.is_scheduled_agent(AGENT));
    refused(
        &e,
        "r",
        "Only a scheduled ticket can end with nothing to do.",
    );

    let e = scheduled_env(json!({})).unwrap();
    refused(
        &e,
        "  ",
        "Say what you checked and why nothing needs changing.",
    );
    let dir = e.eng.detail(P, 1).unwrap().run.unwrap().worktree_path;
    let dirty = "You have uncommitted changes: commit and submit them, or discard them first.";
    // Untracked files count, even where the owner's git hides them.
    run_git(
        e._repo.path(),
        &["config", "status.showUntrackedFiles", "no"],
    );
    std::fs::write(dir.join("new.txt"), "x").unwrap();
    refused(&e, "r", dirty);
    let has_commits = "Your branch has commits: call ticket_submit_for_review.";
    commit_file(&e, "w.txt");
    refused(&e, "r", has_commits);
    // Commits stay on the ticket's branch when HEAD is moved off them.
    run_git(&dir, &["checkout", "-q", "--detach", "HEAD~1"]);
    refused(&e, "r", has_commits);
}

#[test]
fn nothing_to_do_is_refused_when_git_cannot_be_read() {
    let Some(e) = scheduled_env(json!({})) else {
        return;
    };
    let dir = e.eng.detail(P, 1).unwrap().run.unwrap().worktree_path;
    std::fs::remove_file(dir.join(".git")).unwrap();
    assert!(nothing_to_do(&e, "r").is_err());
    assert_eq!(ticket(&e, 1).state, TicketState::InProgress);
    assert!(dir.exists());
}

fn refused_keeping_the_worktree(e: &Env, why: &str) {
    let err = nothing_to_do(e, "r").unwrap_err();
    assert!(err.starts_with(why), "{err}");
    assert_eq!(ticket(e, 1).state, TicketState::InProgress);
    assert!(e
        .eng
        .detail(P, 1)
        .unwrap()
        .run
        .unwrap()
        .worktree_path
        .exists());
}

#[test]
fn nothing_to_do_counts_submodule_changes_that_git_config_hides() {
    let Some(e) = scheduled_env(json!({})) else {
        return;
    };
    let run = e.eng.detail(P, 1).unwrap().run.unwrap();
    let dir = run.worktree_path;
    // A gitlink in the base, so the branch has no commits of its own.
    let sub = dir.join("sub");
    std::fs::create_dir(&sub).unwrap();
    run_git(&sub, &["init", "-q"]);
    std::fs::write(sub.join("s.txt"), "s\n").unwrap();
    run_git(&sub, &["add", "."]);
    run_git(&sub, &["commit", "-q", "-m", "s"]);
    run_git(&dir, &["add", "sub"]);
    run_git(&dir, &["commit", "-q", "-m", "gitlink"]);
    let base = git::rev(&dir, "HEAD").unwrap();
    e.eng
        .with_db(|db| db.exec(&format!("UPDATE ticket_runs SET base_sha = '{base}'")));
    run_git(e._repo.path(), &["config", "diff.ignoreSubmodules", "all"]);
    std::fs::write(sub.join("s.txt"), "changed\n").unwrap();
    refused_keeping_the_worktree(&e, "You have uncommitted changes");
}

#[test]
fn nothing_to_do_is_refused_when_the_folder_belongs_to_a_parent_repo() {
    let Some(e) = scheduled_env(json!({})) else {
        return;
    };
    let run = e.eng.detail(P, 1).unwrap().run.unwrap();
    // A parent repo around the worktree, holding the same branch and base.
    let parent = run.worktree_path.parent().unwrap();
    run_git(parent, &["init", "-q"]);
    let repo = e._repo.path().canonicalize().unwrap();
    run_git(
        parent,
        &[
            "fetch",
            "-q",
            repo.to_str().unwrap(),
            &format!("{0}:{0}", run.branch),
        ],
    );
    run_git(parent, &["checkout", "-q", &run.branch]);
    std::fs::write(
        parent.join(".git/info/exclude"),
        format!(
            "{}/\n",
            run.worktree_path.file_name().unwrap().to_str().unwrap()
        ),
    )
    .unwrap();
    std::fs::remove_file(run.worktree_path.join(".git")).unwrap();
    refused_keeping_the_worktree(&e, "This folder is no longer the ticket's worktree");
}

#[test]
fn nothing_to_do_says_when_the_branch_cannot_be_read() {
    let Some(e) = scheduled_env(json!({})) else {
        return;
    };
    e.eng
        .with_db(|db| db.exec("UPDATE ticket_runs SET branch = 'gone'"));
    refused_keeping_the_worktree(&e, "Cannot read your ticket's branch");
}

#[test]
fn nothing_to_do_reports_a_database_error_as_internal() {
    let Some(e) = scheduled_env(json!({})) else {
        return;
    };
    e.eng
        .with_db(|db| db.exec("UPDATE tickets SET state = 'nonsense'"));
    assert_eq!(nothing_to_do(&e, "r").unwrap_err(), "internal error");
}

#[test]
fn nothing_to_do_late_agent_events_change_nothing() {
    let Some(e) = scheduled_env(json!({})) else {
        return;
    };
    nothing_to_do(&e, "all current").unwrap();
    e.eng.idle();
    let before = e.eng.detail(P, 1).unwrap().events.len();
    let calls = e.host.calls().len();
    e.eng.on_agent_event(AGENT, AgentEvent::TurnEnded);
    e.eng
        .on_agent_event(AGENT, AgentEvent::Exited { error: None });
    e.eng.idle();
    assert_eq!(ticket(&e, 1).state, TicketState::Done);
    assert!(e.eng.tickets(P).unwrap().is_empty());
    assert_eq!(e.eng.detail(P, 1).unwrap().events.len(), before);
    assert_eq!(e.host.calls().len(), calls);
}

#[test]
fn nothing_to_do_is_named_in_a_scheduled_tickets_first_prompt() {
    let Some(e) = scheduled_env(json!({})) else {
        return;
    };
    assert!(prompts(&e)[0].contains("ticket_nothing_to_do"));
    let e = scheduled_env(json!({"prompt_template": "Do {{title}}."})).unwrap();
    assert!(prompts(&e)[0].starts_with("Do Check deps."));
    assert!(prompts(&e)[0].contains("ticket_nothing_to_do"));
    let e = env(json!({})).unwrap();
    assert!(!prompts(&e)[0].contains("ticket_nothing_to_do"));
}

// ---- the owner's open questions ----

use crate::tickets::commands::{answer_owner_ask, owner_asks, AskReply, OwnerAsk};

type Asking = std::thread::JoinHandle<Result<String, String>>;

fn ask_as(e: &Env, agent: &str, id: u32, args: Value) -> Asking {
    let (eng, agent) = (e.eng.clone(), agent.to_string());
    let h = std::thread::spawn(move || eng.call(&agent, "ticket_ask", &args));
    wait_until("blocked on ask", || {
        ticket(e, id).state == TicketState::Blocked
    });
    h
}

fn one_ask(e: &Env) -> OwnerAsk {
    let mut l = owner_asks(&e.eng, P).unwrap();
    assert_eq!(l.len(), 1, "{l:?}");
    l.remove(0)
}

#[test]
fn owner_asks_lists_the_open_question() {
    let Some(e) = env(json!({})) else { return };
    assert_eq!(owner_asks(&e.eng, P).unwrap(), vec![]);
    let h = ask_as(
        &e,
        AGENT,
        1,
        json!({"question": "Like this?", "detail": "More", "file": "m.html", "approval": true}),
    );
    let a = one_ask(&e);
    assert_eq!((a.project.as_str(), a.ticket), (P, 1));
    assert_eq!(a.question, "Like this?");
    assert_eq!(a.detail.as_deref(), Some("More"));
    assert_eq!(a.file.as_deref(), Some("m.html"));
    assert!(a.approval && !a.plan_change);
    assert!(answer_owner_ask(&e.eng, P, 1, a.ask_id, AskReply::Text("ok".into())).unwrap());
    assert_eq!(h.join().unwrap().unwrap(), "ok");
    assert_eq!(owner_asks(&e.eng, P).unwrap(), vec![]);
}

#[test]
fn a_plan_change_says_everything_it_changes() {
    let Some(e) = env(json!({})) else { return };
    approved(&e);
    let before = ticket(&e, 1).plan[1].clone();
    let eng = e.eng.clone();
    let h = std::thread::spawn(move || {
        let args =
            json!({"n": 2, "reason": "no such API", "title": "New title", "check": "new check"});
        eng.call(AGENT, "ticket_plan_change", &args)
    });
    wait_until("blocked on ask", || {
        ticket(&e, 1).state == TicketState::Blocked
    });
    let a = one_ask(&e);
    assert!(a.plan_change && a.approval);
    assert_eq!(
        a.detail.as_deref(),
        Some(
            format!(
                "title\nWas: {}\nNow: New title\n\ncheck\nWas: {}\nNow: new check",
                before.title, before.check
            )
            .as_str()
        )
    );
    assert!(answer_owner_ask(&e.eng, P, 1, a.ask_id, AskReply::Approve).unwrap());
    h.join().unwrap().unwrap();
    assert_eq!(ticket(&e, 1).plan[1].title, "New title");
}

#[test]
fn a_question_for_the_lead_is_not_the_owners() {
    for (to, shown) in [("lead", 0), ("owner", 1)] {
        let Some(e) = epic_env(json!({"max_concurrent": 3, "epic_questions_to": to})) else {
            return;
        };
        let h = ask_as(&e, &agent(&e, 2), 2, json!({"question": "which?"}));
        assert_eq!(owner_asks(&e.eng, P).unwrap().len(), shown, "{to}");
        e.eng.answer(P, 2, "this").unwrap();
        h.join().unwrap().unwrap();
    }
}

#[test]
fn a_late_answer_does_not_reach_the_next_question() {
    let Some(e) = env(json!({})) else { return };
    let h = ask_as(&e, AGENT, 1, json!({"question": "one?"}));
    let first = one_ask(&e).ask_id;
    e.eng.answer(P, 1, "1").unwrap();
    assert_eq!(h.join().unwrap().unwrap(), "1");
    let late = || answer_owner_ask(&e.eng, P, 1, first, AskReply::Text("late".into())).unwrap();
    assert!(!late(), "nothing is open");

    let h = ask_as(&e, AGENT, 1, json!({"question": "two?"}));
    assert!(!late(), "another question is open");
    assert_eq!(ticket(&e, 1).state, TicketState::Blocked);
    let second = one_ask(&e);
    assert_eq!(second.question, "two?");
    assert!(answer_owner_ask(&e.eng, P, 1, second.ask_id, AskReply::Text("2".into())).unwrap());
    assert_eq!(h.join().unwrap().unwrap(), "2");
}

#[test]
fn an_ask_whose_call_timed_out_is_answered_with_a_prompt() {
    let Some(e) = env(json!({"ask_timeout_secs": 1})) else {
        return;
    };
    ask_as(&e, AGENT, 1, json!({"question": "slow?"}))
        .join()
        .unwrap()
        .unwrap();
    let id = one_ask(&e).ask_id;
    assert!(answer_owner_ask(&e.eng, P, 1, id, AskReply::Text("here".into())).unwrap());
    assert!(prompts(&e).iter().any(|p| p.contains("here")));
}

#[test]
fn approving_a_plan_change_updates_the_step() {
    let Some(e) = env(json!({})) else { return };
    approved(&e);
    let h = spawn_change(
        &e,
        json!({"n": 2, "reason": "no such API", "title": "Second v2"}),
    );
    wait_until("blocked on the change", || {
        ticket(&e, 1).state == TicketState::Blocked
    });
    let a = one_ask(&e);
    assert!(a.approval && a.plan_change);
    assert!(!answer_owner_ask(&e.eng, P, 1, a.ask_id - 1, AskReply::Approve).unwrap());
    assert_eq!(ticket(&e, 1).plan[1].title, "Second");
    assert!(answer_owner_ask(&e.eng, P, 1, a.ask_id, AskReply::Approve).unwrap());
    assert!(h.join().unwrap().unwrap().contains("Plan change approved"));
    let t = ticket(&e, 1);
    assert_eq!(t.plan[1].title, "Second v2");
    assert!(t.plan_change.is_none());
}

#[test]
fn approve_and_changes_use_the_macs_words() {
    let Some(e) = env(json!({})) else { return };
    for (reply, want) in [
        (AskReply::Approve, "Approved. Go ahead."),
        (
            AskReply::Changes("bigger".into()),
            "Changes requested: bigger",
        ),
    ] {
        let h = ask_as(&e, AGENT, 1, json!({"question": "ok?", "approval": true}));
        assert!(answer_owner_ask(&e.eng, P, 1, one_ask(&e).ask_id, reply).unwrap());
        assert_eq!(h.join().unwrap().unwrap(), want);
    }
}

// ---- design options and typed messages ----

/// Two pictures in the run's worktree, as `options` for `ticket_ask`.
fn options(e: &Env) -> Value {
    let root = e.eng.detail(P, 1).unwrap().run.unwrap().worktree_path;
    for f in ["a.png", "b.png"] {
        std::fs::write(root.join(f), b"png").unwrap();
    }
    json!([
        {"name": "Cards", "line": "Side by side.", "picture": "a.png"},
        {"name": "List", "line": "One row each.", "picture": "b.png"},
    ])
}

#[test]
fn options_reach_the_open_ask_and_a_typed_letter_picks_one() {
    let Some(e) = env(json!({})) else { return };
    let h = ask_as(
        &e,
        AGENT,
        1,
        json!({"question": "Which?", "options": options(&e)}),
    );
    let names: Vec<String> = one_ask(&e).options.into_iter().map(|o| o.name).collect();
    assert_eq!(names, ["Cards", "List"]);
    e.eng.on_owner_message(AGENT, "pick B.");
    assert_eq!(ticket(&e, 1).state, TicketState::InProgress);
    let d = e.eng.detail(P, 1).unwrap();
    let answer = d.events.iter().rfind(|ev| ev.kind == "answer").unwrap();
    assert_eq!(answer.payload["answer"], "List");
    h.join().unwrap().unwrap();
}

#[test]
fn another_typed_message_leaves_the_question_open_until_the_agent_closes_it() {
    let Some(e) = env(json!({})) else { return };
    let h = ask_as(
        &e,
        AGENT,
        1,
        json!({"question": "Which?", "options": options(&e)}),
    );
    // Only the owner's message lets the agent close it.
    assert!(call(&e, "ticket_answer", json!({"answer": "Cards"})).is_err());
    e.eng.on_owner_message(AGENT, "I can't see it");
    let told = h.join().unwrap().unwrap();
    assert!(told.contains("still open"), "{told}");
    assert_eq!(ticket(&e, 1).state, TicketState::Blocked);
    assert_eq!(one_ask(&e).question, "Which?");
    call(&e, "ticket_answer", json!({"answer": "Cards, smaller"})).unwrap();
    assert_eq!(ticket(&e, 1).state, TicketState::InProgress);
}

#[test]
fn yes_closes_an_approval_and_other_words_do_not() {
    let Some(e) = env(json!({})) else { return };
    let h = ask_as(&e, AGENT, 1, json!({"question": "OK?", "approval": true}));
    e.eng.on_owner_message(AGENT, "open it");
    h.join().unwrap().unwrap();
    assert_eq!(ticket(&e, 1).state, TicketState::Blocked);
    e.eng.on_owner_message(AGENT, "Yes, ok");
    assert_eq!(ticket(&e, 1).state, TicketState::InProgress);
}

#[test]
fn options_need_two_named_pictures_inside_the_worktree() {
    let Some(e) = env(json!({})) else { return };
    let good = options(&e);
    let (a, b) = (good[0].clone(), good[1].clone());
    let with = |k: &str, v: &str| {
        let mut o = b.clone();
        o[k] = json!(v);
        json!([a, o])
    };
    for bad in [
        json!([a]),
        with("name", "cards"),
        with("line", " "),
        with("picture", "none.png"),
        with("picture", "/etc/hosts"),
    ] {
        let args = json!({"question": "Which?", "options": bad});
        assert!(call(&e, "ticket_ask", args.clone()).is_err(), "{args}");
    }
    let args = json!({"question": "OK?", "approval": true, "options": good});
    assert!(call(&e, "ticket_ask", args).is_err());
    assert_eq!(ticket(&e, 1).state, TicketState::InProgress);
}

#[test]
fn yes_typed_to_a_plan_change_leaves_it_open() {
    let Some(e) = env(json!({})) else { return };
    approved(&e);
    let before = ticket(&e, 1).plan[1].clone();
    let eng = e.eng.clone();
    let h = std::thread::spawn(move || {
        let args = json!({"n": 2, "reason": "no such API", "title": "New title"});
        eng.call(AGENT, "ticket_plan_change", &args)
    });
    wait_until("blocked on ask", || {
        ticket(&e, 1).state == TicketState::Blocked
    });
    e.eng.on_owner_message(AGENT, "yes");
    let told = h.join().unwrap().unwrap();
    assert!(told.contains("buttons"), "{told}");
    let t = ticket(&e, 1);
    assert_eq!(t.state, TicketState::Blocked);
    assert!(t.plan_change.is_some());
    assert_eq!(t.plan[1], before);
    assert!(call(&e, "ticket_answer", json!({"answer": "yes"})).is_err());
    // The buttons still decide it.
    let a = one_ask(&e);
    assert!(answer_owner_ask(&e.eng, P, 1, a.ask_id, AskReply::Approve).unwrap());
    assert_eq!(ticket(&e, 1).plan[1].title, "New title");
}

const LEVEL_TOOLS: [&str; 2] = ["ticket_ask", "ticket_plan_change"];

/// A question or a plan change, with `extra` laid over the arguments.
fn rated(e: &Env, tool: &str, extra: Value) -> Result<String, String> {
    let mut args = match tool {
        "ticket_ask" => json!({"question": "q?", "decision": "a"}),
        _ => json!({"n": 2, "reason": "r", "title": "New"}),
    };
    for (k, v) in extra.as_object().unwrap() {
        args[k] = v.clone();
    }
    call(e, tool, args)
}

/// An approved ticket on a board where agents decide up to `up_to`.
fn rated_env(up_to: u32, unattended: bool) -> Option<Env> {
    let e = env(json!({
        "ask_timeout_secs": 1,
        "agents_decide_up_to": up_to,
        "unattended": unattended,
        "check_command": "true",
    }))?;
    approved(&e);
    Some(e)
}

fn event(e: &Env, kind: &str) -> Option<Value> {
    e.eng
        .with_db(|db| db.events(P, 1))
        .unwrap()
        .into_iter()
        .find(|ev| ev.kind == kind)
        .map(|ev| ev.payload)
}

#[test]
fn a_10_is_the_agents_at_10() {
    for (tool, kind) in LEVEL_TOOLS
        .into_iter()
        .zip(["decided", "plan_change_applied"])
    {
        let Some(e) = rated_env(10, false) else {
            return;
        };
        let args = json!({"level": 10, "level_scale": LEVEL_SCALE});
        rated(&e, tool, args).unwrap();
        assert_eq!(ticket(&e, 1).state, TicketState::InProgress);
        assert_eq!(event(&e, kind).expect(kind)["level"], 10);
        assert!(event(&e, "ask").is_none());
    }
}

/// The question goes to the owner.
fn assert_asks(e: &Env, tool: &str, extra: Value) {
    rated(e, tool, extra).unwrap();
    assert_eq!(ticket(e, 1).state, TicketState::Blocked, "{tool}");
    assert!(event(e, "ask").is_some(), "{tool}");
}

#[test]
fn a_10_asks_at_9() {
    for tool in LEVEL_TOOLS {
        let Some(e) = rated_env(9, false) else { return };
        assert_asks(&e, tool, json!({"level": 10, "level_scale": LEVEL_SCALE}));
    }
}

#[test]
fn a_10_from_an_old_tab_asks() {
    for tool in LEVEL_TOOLS {
        let Some(e) = rated_env(10, false) else {
            return;
        };
        assert_asks(&e, tool, json!({"level": 10}));
    }
}

#[test]
fn a_10_from_an_old_run_asks() {
    for tool in LEVEL_TOOLS {
        let Some(e) = rated_env(10, false) else {
            return;
        };
        e.eng
            .with_db(|db| {
                let mut run = db.active_run(P, 1)?.unwrap();
                run.level_scale = OLD_LEVEL_SCALE;
                db.update_run(&run)
            })
            .unwrap();
        assert_asks(&e, tool, json!({"level": 10, "level_scale": LEVEL_SCALE}));
    }
}

#[test]
fn an_11_always_asks() {
    for unattended in [false, true] {
        for r in &REASONS {
            for tool in LEVEL_TOOLS {
                let Some(e) = rated_env(10, unattended) else {
                    return;
                };
                let args = json!({
                    "level": LEVEL_SCALE,
                    "level_scale": LEVEL_SCALE,
                    "must_ask_reason": r.key,
                });
                assert_asks(&e, tool, args);
                let ev = event(&e, "ask").unwrap();
                assert_eq!(ev["must_ask_reason"], r.key);
                assert_eq!(ev["must_ask_label"], r.label);
            }
        }
    }
}

#[test]
fn an_11_without_a_valid_reason_is_refused() {
    for tool in LEVEL_TOOLS {
        let Some(e) = rated_env(10, false) else {
            return;
        };
        for bad in [
            json!({"level": LEVEL_SCALE}),
            json!({"level": LEVEL_SCALE, "must_ask_reason": null}),
            json!({"level": LEVEL_SCALE, "must_ask_reason": "because"}),
        ] {
            assert_eq!(rated(&e, tool, bad).unwrap_err(), must_ask::refusal());
        }
        assert!(event(&e, "ask").is_none());
        assert!(event(&e, "plan_change").is_none());
        let t = ticket(&e, 1);
        assert!(t.plan_change.is_none());
        assert_eq!(t.state, TicketState::InProgress);
        let args = json!({"level": LEVEL_SCALE, "must_ask_reason": MustAsk::Money.key()});
        assert_asks(&e, tool, args);
    }
}

#[test]
fn an_open_must_ask_carries_its_label() {
    let label = MustAsk::Network.label();
    for tool in LEVEL_TOOLS {
        let Some(e) = rated_env(10, false) else {
            return;
        };
        let args = json!({"level": LEVEL_SCALE, "must_ask_reason": MustAsk::Network.key()});
        assert_asks(&e, tool, args);
        assert_eq!(one_ask(&e).must_ask.as_deref(), Some(label), "{tool}");
        let open = crate::tickets::commands::ticket_open_ask(&e.eng, AGENT)
            .unwrap()
            .expect("open ask");
        assert_eq!(open.must_ask.as_deref(), Some(label), "{tool}");
    }
}

// ---- checks and review at the same time ----

/// T-1 on a board with a reviewer and a check that waits for the returned
/// file, which gives its exit code; submitted through the tool.
fn submitted_to_both() -> Option<(Env, tempfile::TempDir, String)> {
    let dir = tempfile::tempdir().unwrap();
    let command = format!(
        "until [ -e '{g}' ]; do [ -d '{d}' ] || exit 1; sleep 0.02; done; exit $(cat '{g}')",
        g = dir.path().join("gate").display(),
        d = dir.path().display()
    );
    let e = env(json!({"reviewer_enabled": true, "check_command": command}))?;
    commit_file(&e, "w.txt");
    let out = call(&e, "ticket_submit_for_review", json!({"summary": "done"})).unwrap();
    assert!(
        out.starts_with("Submitted. The checks and the review"),
        "{out}"
    );
    Some((e, dir, out))
}

fn gate(dir: &Path, code: &str) {
    std::fs::write(dir.join("tmp"), code).unwrap();
    std::fs::rename(dir.join("tmp"), dir.join("gate")).unwrap();
}

fn agent_messages(e: &Env) -> Vec<String> {
    e.host
        .calls()
        .into_iter()
        .filter_map(|c| match c {
            HostCall::Prompt { agent, text, .. } if agent == AGENT => Some(text),
            _ => None,
        })
        .collect()
}

#[test]
fn submit_returns_while_both_run() {
    let Some((e, dir, _)) = submitted_to_both() else {
        return;
    };
    let t = ticket(&e, 1);
    assert_eq!(t.sub_status.as_deref(), Some("checking and reviewing"));
    let before = agent_messages(&e).len();
    gate(dir.path(), "1");
    e.eng.idle();
    assert_eq!(agent_messages(&e).len(), before + 1);
    assert_eq!(ticket(&e, 1).state, TicketState::InProgress);
}

#[test]
fn a_pass_during_the_checks_says_so() {
    let Some((e, dir, _)) = submitted_to_both() else {
        return;
    };
    let reviewer = || e.eng.detail(P, 1).unwrap().run.unwrap().review_agent_id;
    let end = Instant::now() + Duration::from_secs(20);
    let tab = loop {
        if let Some(a) = reviewer().filter(|a| a != "starting") {
            break a;
        }
        assert!(Instant::now() < end, "no reviewer");
        std::thread::sleep(Duration::from_millis(10));
    };
    let out = rcall(&e, &tab, "review_pass", json!({"summary": "ok"})).unwrap();
    assert!(out.contains("The checks are still running"), "{out}");
    gate(dir.path(), "0");
    e.eng.idle();
}

// ---- the model a ticket starts on ----

const SONNET: &str = "claude-sonnet-5-5";
const OPUS: &str = "claude-opus-5-5";

/// T-1 given `pick`, then started.
fn started(mut cfg: Value, pick: Option<ModelPick>) -> Option<Env> {
    cfg["auto_start"] = json!(false);
    let e = env(cfg)?;
    e.eng
        .with_db(|db| db.set_model_pick(P, 1, pick.as_ref()))
        .unwrap();
    crate::tickets::commands::ticket_start(&e.eng, P, 1).unwrap();
    e.eng.idle();
    Some(e)
}

fn picked(tier: ModelTier, by: PickedBy) -> Option<ModelPick> {
    Some(ModelPick {
        tier,
        reason: "Because.".into(),
        by,
    })
}

fn payloads(e: &Env, kind: &str) -> Vec<Value> {
    e.eng
        .detail(P, 1)
        .unwrap()
        .events
        .into_iter()
        .filter(|ev| ev.kind == kind)
        .map(|ev| ev.payload)
        .collect()
}

fn started_as(e: &Env) -> (Option<String>, Value) {
    let models = e.host.ticket_models.lock().unwrap().clone();
    assert_eq!(models.len(), 1, "{models:?}");
    let events = payloads(e, "model_started");
    assert_eq!(events.len(), 1, "{events:?}");
    (models[0].clone(), events[0].clone())
}

#[test]
fn starts_on_the_stronger_pick() {
    let cfg = json!({
        "advisor_enabled": true,
        "check_command": "false",
        "advisor_escalate_after_check_failures": 1,
    });
    let Some(e) = started(cfg, picked(ModelTier::Stronger, PickedBy::Planner)) else {
        return;
    };
    let (model, event) = started_as(&e);
    assert_eq!(model.as_deref(), Some(OPUS));
    assert_eq!(
        event,
        json!({"model": OPUS, "tier": "stronger", "by": "planner", "reason": "Because."})
    );
    commit_file(&e, "w.txt");
    let _ = call(&e, "ticket_submit_for_review", json!({"summary": "done"}));
    e.eng.idle();
    assert!(!payloads(&e, "checks_failed").is_empty());
    assert!(
        model_switches(&e).is_empty(),
        "already on the stronger model"
    );
}

#[test]
fn starts_on_the_base_pick() {
    let cfg = json!({"advisor_enabled": true});
    let Some(e) = started(cfg, picked(ModelTier::Base, PickedBy::Planner)) else {
        return;
    };
    let (model, event) = started_as(&e);
    assert_eq!(model.as_deref(), Some(SONNET));
    assert_eq!(
        event,
        json!({"model": SONNET, "tier": "base", "by": "planner", "reason": "Because."})
    );
}

#[test]
fn no_pick_starts_on_the_base_model() {
    let Some(e) = started(json!({"advisor_enabled": true}), None) else {
        return;
    };
    let (model, event) = started_as(&e);
    assert_eq!(model.as_deref(), Some(SONNET));
    assert_eq!(
        event,
        json!({"model": SONNET, "tier": "base", "by": "default", "reason": ""})
    );
}

#[test]
fn owner_pick_is_what_starts() {
    let cfg = json!({"advisor_enabled": true});
    let Some(e) = started(cfg, picked(ModelTier::Stronger, PickedBy::Owner)) else {
        return;
    };
    let (model, event) = started_as(&e);
    assert_eq!(model.as_deref(), Some(OPUS));
    assert_eq!(event["by"], "owner");
}

#[test]
fn pick_is_ignored_with_the_setting_off() {
    let cfg = json!({"advisor_enabled": true, "advisor_planner_picks": false});
    let Some(e) = started(cfg, picked(ModelTier::Stronger, PickedBy::Planner)) else {
        return;
    };
    let (model, event) = started_as(&e);
    assert_eq!(model.as_deref(), Some(SONNET));
    assert_eq!(
        event,
        json!({"model": SONNET, "tier": null, "by": "settings", "reason": ""})
    );
}

#[test]
fn pick_is_ignored_with_the_advisor_off() {
    let cfg = json!({"model": "claude-haiku-4-5"});
    let Some(e) = started(cfg, picked(ModelTier::Stronger, PickedBy::Planner)) else {
        return;
    };
    let (model, event) = started_as(&e);
    assert_eq!(model.as_deref(), Some("claude-haiku-4-5"));
    assert_eq!(event["by"], "settings");
    assert_eq!(event["model"], "claude-haiku-4-5");
}

#[test]
fn an_epic_lead_ignores_a_pick() {
    let Some(e) = env_with(json!({"advisor_enabled": true}), false) else {
        return;
    };
    let mut epic = new_ticket("Big", true, None);
    epic.kind = TicketKind::Epic;
    e.eng.create(P, epic).unwrap();
    e.eng
        .create(P, new_ticket("Part A", true, Some(1)))
        .unwrap();
    e.eng
        .with_db(|db| {
            db.set_model_pick(P, 1, picked(ModelTier::Stronger, PickedBy::Owner).as_ref())
        })
        .unwrap();
    crate::tickets::commands::ticket_start(&e.eng, P, 1).unwrap();
    e.eng.idle();
    let lead = payloads(&e, "model_started");
    assert_eq!(lead[0]["model"], SONNET);
    assert_eq!(lead[0]["by"], "settings");
}

/// Commit, submit, and hand back the new reviewer's tab.
fn submit_for_reviewer(e: &Env, file: &str) -> String {
    commit_file(e, file);
    call(e, "ticket_submit_for_review", json!({"summary": "done"})).unwrap();
    e.eng.idle();
    e.eng
        .detail(P, 1)
        .unwrap()
        .run
        .and_then(|r| r.review_agent_id)
        .expect("reviewer tab")
}

#[test]
fn review_verdicts_say_if_they_were_first() {
    let Some((e, rv)) = under_review(json!({})) else {
        return;
    };
    rcall(&e, &rv, "review_send_back", json!({"notes": "n"})).unwrap();
    e.eng.idle();
    let rv = submit_for_reviewer(&e, "w2.txt");
    rcall(&e, &rv, "review_pass", json!({"summary": "ok"})).unwrap();
    e.eng.idle();
    assert_eq!(payloads(&e, "review_send_back")[0]["first"], true);
    assert_eq!(payloads(&e, "review_pass")[0]["first"], false);
}

#[test]
fn review_verdicts_do_not_count_a_failed_reviewer() {
    let Some((e, _)) = under_review(json!({})) else {
        return;
    };
    e.eng
        .apply(P, 1, Input::ReviewerFailed { error: "x".into() })
        .unwrap();
    e.eng.idle();
    crate::tickets::commands::ticket_send_back(&e.eng, P, 1, "again").unwrap();
    e.eng.idle();
    let rv = submit_for_reviewer(&e, "w2.txt");
    rcall(&e, &rv, "review_pass", json!({"summary": "ok"})).unwrap();
    e.eng.idle();
    assert_eq!(payloads(&e, "review_pass")[0]["first"], true);
}

#[test]
fn submit_records_its_size() {
    let Some(e) = env(json!({})) else { return };
    commit_file(&e, "w.txt");
    call(&e, "ticket_submit_for_review", json!({"summary": "done"})).unwrap();
    e.eng.idle();
    assert_eq!(payloads(&e, "submit")[0]["diff"], json!([1, 1, 0]));
}

#[test]
fn agent_of_ticket_finds_the_building_agent() {
    let Some(e) = env(json!({})) else { return };
    let found = |t: &str| e.eng.agent_of_ticket(P, t);
    assert_eq!(found("T-1"), Some(Ok(agent(&e, 1))));
    assert_eq!(found(" t-1 "), Some(Ok(agent(&e, 1))));
    assert_eq!(found("1"), None);
    assert_eq!(found("widget"), None);
    assert_eq!(
        found("T-99"),
        Some(Err("There is no T-99 on this board.".into()))
    );

    let Some(e) = epic_env(json!({})) else { return };
    assert_eq!(e.eng.agent_of_ticket(P, "T-1.1"), Some(Ok(agent(&e, 2))));
}

#[test]
fn agent_of_ticket_says_when_nobody_works_on_it() {
    let Some(e) = env_with(json!({"auto_start": false}), true) else {
        return;
    };
    assert_eq!(
        e.eng.agent_of_ticket(P, "T-1"),
        Some(Err(
            "T-1 has no running agent, so nothing was sent. Tell the user.".into()
        ))
    );
}

#[test]
fn chats_message_ticket_agents_reads_the_live_config() {
    let Some(e) = env(json!({})) else { return };
    assert!(!e.eng.chats_message_ticket_agents(P));
    e.eng
        .with_db(|db| {
            config::save_override(db, Some(P), &json!({"chats_message_ticket_agents": true}))
        })
        .unwrap();
    assert!(e.eng.chats_message_ticket_agents(P));
}

/// A board with no tickets, in a workspace linked to `machine`.
fn linked_env(machine: Option<&str>, new_there: bool) -> Option<Env> {
    let e = env_with(json!({"auto_start": false}), false)?;
    *e.host.linked.lock().unwrap() = machine.map(String::from);
    e.host.new_on_linked.store(new_there, Ordering::SeqCst);
    Some(e)
}

fn chat_call(e: &Env, tool: &str, args: Value) -> Result<String, String> {
    TicketTools::board_call(&e.eng, "chat-1", P, tool, &args)
}

fn says(e: &Env, answer: Result<&str, Fail>) {
    let answer = answer.map(String::from);
    e.host.linked_says.lock().unwrap().push_back(answer);
}

fn linked_calls(e: &Env) -> Vec<(String, String, Value)> {
    e.host.linked_calls.lock().unwrap().clone()
}

fn here(e: &Env) -> usize {
    e.eng.tickets(P).unwrap().len()
}

#[test]
fn a_new_ticket_goes_where_new_tickets_run() {
    let Some(e) = linked_env(Some("devbox"), true) else {
        return;
    };
    says(&e, Ok("Created T-9 in Backlog."));
    let out = chat_call(&e, "board_create", json!({"title": "Export"})).unwrap();
    assert!(out.starts_with("Created T-9 in Backlog."), "{out}");
    assert!(
        out.contains("devbox's board") && out.contains("machine: \"devbox\""),
        "{out}"
    );
    assert_eq!(linked_calls(&e).len(), 1);
    assert_eq!(linked_calls(&e)[0].0, "devbox");
    assert_eq!(linked_calls(&e)[0].1, "board_create");
    assert_eq!(here(&e), 0);
    let list = chat_call(&e, "board_list", json!({})).unwrap();
    assert!(list.contains("New tickets go there"), "{list}");

    // Named, it says so too.
    says(&e, Ok("Created T-10 in Backlog."));
    let named = json!({"title": "Named", "machine": "Devbox"});
    let out = chat_call(&e, "board_create", named).unwrap();
    assert!(out.contains("devbox's board"), "{out}");

    let Some(e) = linked_env(Some("devbox"), false) else {
        return;
    };
    let out = chat_call(&e, "board_create", json!({"title": "Export"})).unwrap();
    assert!(out.ends_with("It is on this Mac's board."), "{out}");
    assert!(linked_calls(&e).is_empty());
    assert_eq!(here(&e), 1);
    let list = chat_call(&e, "board_list", json!({})).unwrap();
    assert!(!list.contains("New tickets go there"), "{list}");
}

#[test]
fn a_new_ticket_is_made_here_while_the_remote_is_away() {
    for why in [
        Fail::NotSent("devbox did not answer. Nothing was sent.".into()),
        Fail::Unlinked("devbox is no longer a saved remote.".into()),
    ] {
        let Some(e) = linked_env(Some("devbox"), true) else {
            return;
        };
        says(&e, Err(why.clone()));
        let out = chat_call(&e, "board_create", json!({"title": "Export"})).unwrap();
        assert!(out.contains(&why.text()), "{out}");
        assert!(out.contains("on this Mac's board"), "{out}");
        assert_eq!(here(&e), 1);
    }
}

#[test]
fn a_new_ticket_is_never_made_twice() {
    for why in [
        Fail::Lost("The call may have gone through.".into()),
        Fail::Refused("The board there says no.".into()),
    ] {
        let Some(e) = linked_env(Some("devbox"), true) else {
            return;
        };
        says(&e, Err(why.clone()));
        let err = chat_call(&e, "board_create", json!({"title": "Export"})).unwrap_err();
        assert_eq!(err, why.text());
        assert_eq!(here(&e), 0);
    }
}

#[test]
fn this_macs_own_name_means_here() {
    for (linked, machine) in [
        ("devbox", "Studio"),
        ("devbox", "this mac"),
        ("devbox", "This Machine"),
        ("studio", "studio"),
    ] {
        let Some(e) = linked_env(Some(linked), true) else {
            return;
        };
        let args = json!({"title": "Export", "machine": machine});
        let out = chat_call(&e, "board_create", args).unwrap();
        assert!(out.contains("this Mac's board"), "{machine}: {out}");
        assert!(linked_calls(&e).is_empty(), "{machine}");
        assert_eq!(here(&e), 1, "{machine}");
    }
}

#[test]
fn a_ticket_number_needs_its_machine() {
    let Some(e) = linked_env(Some("devbox"), true) else {
        return;
    };
    for extra in [("parent_id", json!(5)), ("after", json!("T-5"))] {
        let mut args = json!({"title": "Export"});
        args[extra.0] = extra.1;
        let err = chat_call(&e, "board_create", args.clone()).unwrap_err();
        assert!(err.contains("Pass machine"), "{err}");
        assert!(linked_calls(&e).is_empty());
        assert_eq!(here(&e), 0);
        says(&e, Ok("Created T-9 in Backlog."));
        args["machine"] = json!("devbox");
        chat_call(&e, "board_create", args).unwrap();
        assert_eq!(linked_calls(&e).len(), 1);
        e.host.linked_calls.lock().unwrap().clear();
    }
}

#[test]
fn an_unlinked_board_says_nothing_of_machines() {
    let Some(e) = linked_env(None, false) else {
        return;
    };
    let out = chat_call(&e, "board_create", json!({"title": "Export"})).unwrap();
    assert!(
        !out.contains("board:") && !out.contains("this Mac") && !out.contains("'s board"),
        "{out}"
    );
    assert_eq!(here(&e), 1);
}

/// T-1 asks through `ticket_ask` and waits; T-2 then fills the only slot.
fn asking_on_a_full_board() -> Option<(Env, std::thread::JoinHandle<Result<String, String>>)> {
    let e = env(json!({"max_concurrent": 1}))?;
    let eng = e.eng.clone();
    let h = std::thread::spawn(move || {
        eng.call(AGENT, "ticket_ask", &json!({"question": "which db?"}))
    });
    wait_until("blocked on ask", || {
        ticket(&e, 1).state == TicketState::Blocked
    });
    e.eng.create(P, new_ticket("Other", false, None)).unwrap();
    e.eng.idle();
    assert_eq!(ticket(&e, 2).state, TicketState::InProgress);
    Some((e, h))
}

#[test]
fn the_open_ask_call_gets_the_answer() {
    let Some((e, h)) = asking_on_a_full_board() else {
        return;
    };
    e.eng.answer(P, 1, "postgres").unwrap();
    e.eng.idle();
    let t = ticket(&e, 1);
    assert_eq!(t.sub_status.as_deref(), Some("waiting for slot"), "{t:?}");
    std::thread::sleep(Duration::from_millis(200));
    assert!(!h.is_finished(), "the call waits with the answer");
    e.eng.input(P, 2, Input::ResetToBacklog).unwrap();
    e.eng.idle();
    assert_eq!(h.join().unwrap().unwrap(), "postgres");
    assert_eq!(ticket(&e, 1).sub_status, None);
    assert_eq!(
        ticket(&e, 2).state,
        TicketState::Backlog,
        "the answer went first"
    );
    assert!(!prompts(&e)
        .iter()
        .any(|p| p.contains("Answer to your question")));
}

#[test]
fn an_answer_typed_in_the_tab_goes_on_at_once() {
    let Some((e, h)) = asking_on_a_full_board() else {
        return;
    };
    // The owner writes in the tab; the agent takes it as the answer.
    e.eng
        .on_owner_message(AGENT, "hmm, let me think: postgres I guess");
    e.eng.idle();
    let out = call(&e, "ticket_answer", json!({"answer": "postgres"})).unwrap();
    assert!(out.contains("Question closed"), "{out}");
    let _ = h.join();
    let t = ticket(&e, 1);
    assert_eq!(t.state, TicketState::InProgress);
    assert_eq!(t.sub_status, None, "over the limit, on purpose");
}
