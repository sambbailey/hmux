use std::path::Path;
use std::process::Command;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};

use super::*;
use crate::tickets::fake_host::{FakeHost, HostCall};
use crate::tickets::machine::Input;
use crate::tickets::{config, git};
use crate::tickets::{CreatedBy, NewTicket, TicketState};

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

struct Env {
    _repo: tempfile::TempDir,
    _wt: tempfile::TempDir,
    repo_path: std::path::PathBuf,
    host: Arc<FakeHost>,
    eng: TicketEngine,
}

fn env_with(cfg: Value, project_dir: Option<&dyn Fn(&Path) -> std::path::PathBuf>) -> Option<Env> {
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
    let repo_path = repo.path().canonicalize().unwrap();
    let dir = project_dir.map_or(repo_path.clone(), |f| f(&repo_path));
    let host = Arc::new(FakeHost::new(Some(dir), wt.path().to_path_buf()));
    let mut db = Db::open_in_memory().unwrap();
    config::save_override(&mut db, Some(P), &cfg).unwrap();
    let eng = TicketEngine::new(db, host.clone());
    Some(Env {
        _repo: repo,
        _wt: wt,
        repo_path,
        host,
        eng,
    })
}

fn env(cfg: Value) -> Option<Env> {
    env_with(cfg, None)
}

fn nt(title: &str, proposed: bool) -> NewTicket {
    NewTicket {
        title: title.into(),
        description: "desc".into(),
        acceptance: String::new(),
        created_by: CreatedBy::User,
        proposed,
    }
}

fn state(e: &Env, id: u32) -> Ticket {
    e.eng.detail(P, id).unwrap().ticket
}

fn submit() -> Input {
    Input::Submit {
        summary: "done".into(),
        has_commits: true,
        dirty: false,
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
fn autostart_respects_max_concurrent() {
    let Some(e) = env(json!({"max_concurrent": 2})) else {
        return;
    };
    for n in 1..=3 {
        e.eng.create(P, nt(&format!("job {n}"), false)).unwrap();
    }
    e.eng.idle();
    let states: Vec<_> = (1..=3).map(|i| state(&e, i).state).collect();
    assert_eq!(
        states,
        [
            TicketState::InProgress,
            TicketState::InProgress,
            TicketState::Backlog
        ]
    );
    e.eng.input(P, 1, submit()).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Review);
    assert_eq!(state(&e, 3).state, TicketState::InProgress);
}

#[test]
fn proposed_ticket_not_autostarted() {
    let Some(e) = env(json!({})) else { return };
    e.eng.create(P, nt("idea", true)).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Backlog);
    e.eng.create(P, nt("real", false)).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Backlog);
    assert_eq!(state(&e, 2).state, TicketState::InProgress);
}

#[test]
fn start_creates_worktree_from_base_and_prompts() {
    let Some(e) = env(json!({})) else { return };
    e.eng.create(P, nt("Add widget", false)).unwrap();
    e.eng.idle();
    let d = e.eng.detail(P, 1).unwrap();
    let run = d.run.expect("run");
    assert_eq!(d.ticket.state, TicketState::InProgress);
    assert_eq!(run.agent_id, "agent-1");
    assert!(
        run.branch.starts_with("hmux/t-1-add-widget"),
        "{}",
        run.branch
    );
    assert_eq!(run.base_sha, git::rev(&e.repo_path, "main").unwrap());
    assert!(run.worktree_path.join("a.txt").exists());
    let cwd = e.host.calls().into_iter().find_map(|c| match c {
        HostCall::CreateTab { cwd, .. } => Some(cwd),
        _ => None,
    });
    assert!(cwd.unwrap().starts_with(e._wt.path()));
    assert!(prompts(&e).iter().any(|p| p.contains("Add widget")));
    // base branch was pinned into the project override
    let base = e.eng.with_db(|db| config::load(db, P).unwrap().base_branch);
    assert_eq!(base.as_deref(), Some("main"));
}

#[test]
fn setup_failure_blocks_with_tail() {
    let Some(e) = env(json!({"setup_command": "echo boom-tail; exit 3"})) else {
        return;
    };
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.idle();
    let t = state(&e, 1);
    assert_eq!(t.state, TicketState::Blocked);
    let r = t.blocked_reason.unwrap();
    assert!(r.starts_with("error: setup failed"), "{r}");
    assert!(r.contains("boom-tail"), "{r}");
    assert!(!e
        .host
        .calls()
        .iter()
        .any(|c| matches!(c, HostCall::CreateTab { .. })));
}

#[test]
fn non_repo_project_blocks() {
    let plain = tempfile::tempdir().unwrap();
    let pp = plain.path().to_path_buf();
    let Some(e) = env_with(json!({}), Some(&move |_| pp.clone())) else {
        return;
    };
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.idle();
    let t = state(&e, 1);
    assert_eq!(t.state, TicketState::Blocked);
    assert!(t.blocked_reason.unwrap().contains("needs a git repo"));
}

#[test]
fn bypass_mode_never_blocks_on_permission() {
    let Some(e) = env(json!({"permission_mode": "bypass_permissions", "blocked_after_secs": 1}))
    else {
        return;
    };
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.idle();
    e.eng
        .on_agent_event("agent-1", AgentEvent::PermissionOpened);
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
}

#[test]
fn stale_permission_blocks_in_default_mode() {
    let Some(e) = env(json!({"permission_mode": "default", "blocked_after_secs": 1})) else {
        return;
    };
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.idle();
    e.eng
        .on_agent_event("agent-1", AgentEvent::PermissionOpened);
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
    std::thread::sleep(Duration::from_millis(1500));
    let t = state(&e, 1);
    assert_eq!(t.state, TicketState::Blocked);
    assert!(t.blocked_reason.unwrap().starts_with("permission"));
    let needs = |on| HostCall::NeedsYou {
        agent: "agent-1".into(),
        on,
    };
    assert!(e.host.calls().contains(&needs(true)));
    e.eng
        .on_agent_event("agent-1", AgentEvent::PermissionClosed);
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
    assert!(e.host.calls().contains(&needs(false)));
}

#[test]
fn closed_permission_does_not_fire_stale() {
    let Some(e) = env(json!({"permission_mode": "default", "blocked_after_secs": 1})) else {
        return;
    };
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.idle();
    e.eng
        .on_agent_event("agent-1", AgentEvent::PermissionOpened);
    e.eng
        .on_agent_event("agent-1", AgentEvent::PermissionClosed);
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
}

#[test]
fn checks_run_in_worktree_and_record() {
    let Some(e) = env(json!({"check_command": "test -f done.txt"})) else {
        return;
    };
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.idle();
    let run = e.eng.detail(P, 1).unwrap().run.unwrap();
    std::fs::write(run.worktree_path.join("done.txt"), "ok\n").unwrap();
    run_git(&run.worktree_path, &["add", "."]);
    run_git(&run.worktree_path, &["commit", "-q", "-m", "done"]);
    let t = e.eng.input(P, 1, submit()).unwrap();
    assert_eq!(t.sub_status.as_deref(), Some("running checks"));
    e.eng.idle();
    let d = e.eng.detail(P, 1).unwrap();
    assert_eq!(d.ticket.state, TicketState::Review);
    assert_eq!(d.checks.len(), 1);
    assert_eq!(d.checks[0].exit_code, Some(0));
    assert_eq!(d.checks[0].command, "test -f done.txt");
}

#[test]
fn failing_checks_prompt_with_output_and_count() {
    let Some(e) = env(json!({"check_command": "echo nope-output; exit 1"})) else {
        return;
    };
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.idle();
    e.eng.input(P, 1, submit()).unwrap();
    e.eng.idle();
    let d = e.eng.detail(P, 1).unwrap();
    assert_eq!(d.ticket.state, TicketState::InProgress);
    assert_eq!(d.run.unwrap().check_failures, 1);
    assert!(prompts(&e).iter().any(|p| p.contains("nope-output")));
}

#[test]
fn running_run_keeps_its_config_snapshot() {
    let Some(e) = env(json!({"nudge_prompt": "SNAPSHOT nudge for {{id}}"})) else {
        return;
    };
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.idle();
    e.eng.with_db(|db| {
        config::save_override(db, Some(P), &json!({"nudge_prompt": "CHANGED"})).unwrap()
    });
    e.eng.on_agent_event("agent-1", AgentEvent::TurnEnded);
    let ps = prompts(&e);
    assert!(ps.iter().any(|p| p == "SNAPSHOT nudge for 1"), "{ps:?}");
    assert_eq!(e.eng.detail(P, 1).unwrap().run.unwrap().nudges, 1);
}

#[test]
fn effect_failure_blocks_with_error() {
    let Some(e) = env(json!({})) else { return };
    e.host.fail_prompts.store(true, Ordering::SeqCst);
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.idle();
    let t = state(&e, 1);
    assert_eq!(t.state, TicketState::Blocked);
    assert_eq!(t.blocked_reason.as_deref(), Some("error: prompt refused"));
    assert!(e
        .eng
        .detail(P, 1)
        .unwrap()
        .events
        .iter()
        .any(|ev| ev.kind == "error"));
}

#[test]
fn exit_event_blocks_and_unknown_agent_is_ignored() {
    let Some(e) = env(json!({})) else { return };
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.idle();
    e.eng.on_agent_event("stranger", AgentEvent::TurnEnded);
    e.eng.on_agent_event(
        "agent-1",
        AgentEvent::Exited {
            error: Some("kaput".into()),
        },
    );
    let t = state(&e, 1);
    assert_eq!(t.state, TicketState::Blocked);
    assert_eq!(t.blocked_reason.as_deref(), Some("error: kaput"));
}

#[test]
fn reset_ends_run_and_removes_worktree() {
    let Some(e) = env(json!({"auto_start": false})) else {
        return;
    };
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Backlog);
    e.eng.input(P, 1, Input::Start).unwrap();
    e.eng.idle();
    let run = e.eng.detail(P, 1).unwrap().run.unwrap();
    e.eng.input(P, 1, Input::ResetToBacklog).unwrap();
    assert_eq!(state(&e, 1).state, TicketState::Backlog);
    assert!(!run.worktree_path.exists());
    assert!(e.host.calls().contains(&HostCall::Stop("agent-1".into())));
    assert!(e.eng.detail(P, 1).unwrap().run.is_none());
    assert!(git::rev(&e.repo_path, &run.branch).is_err());
}

#[test]
fn reset_during_setup_leaves_no_orphan() {
    let Some(e) = env(json!({"auto_start": false, "setup_command": "sleep 1"})) else {
        return;
    };
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.input(P, 1, Input::Start).unwrap();
    e.eng.input(P, 1, Input::ResetToBacklog).unwrap();
    e.eng.idle();
    let d = e.eng.detail(P, 1).unwrap();
    assert_eq!(d.ticket.state, TicketState::Backlog);
    assert!(d.run.is_none(), "orphan run");
    let leftovers = std::fs::read_dir(e._wt.path()).unwrap().count();
    assert_eq!(leftovers, 0, "worktree dir left behind");
    let branches = Command::new("git")
        .arg("-C")
        .arg(&e.repo_path)
        .args(["branch", "--list", "hmux/*"])
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&branches.stdout).trim().is_empty());
    assert!(prompts(&e).is_empty(), "no prompt for a reset ticket");
}

#[test]
fn worker_panic_blocks_ticket() {
    let Some(e) = env(json!({})) else { return };
    e.host.panic_on_create_tab.store(true, Ordering::SeqCst);
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.idle();
    let t = state(&e, 1);
    assert_eq!(t.state, TicketState::Blocked);
    assert!(t.blocked_reason.unwrap().starts_with("error: "));
}
