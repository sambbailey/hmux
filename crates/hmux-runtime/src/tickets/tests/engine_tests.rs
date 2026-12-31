use crate::tickets::live_checks::{ChecksDto, ChecksState};
use std::path::Path;
use std::process::Command;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::*;
use crate::acp_runtime::TicketTools;
use crate::tickets::fake_host::{FakeHost, HostCall};
use crate::tickets::host::EditSession;
use crate::tickets::machine::{Effect, Input};
use crate::tickets::{config, git};
use crate::tickets::{CreatedBy, NewTicket, TicketKind, TicketState};

use crate::tickets::merge_turn;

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

/// Polls `f` until it holds, failing after a generous timeout. Use instead of
/// fixed sleeps: background work can be slow under a parallel `cargo test`.
/// The limit leaves room for a few locked merge tries, 3 s of pauses each.
fn wait_until(what: &str, f: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn env_with(cfg: Value, project_dir: Option<&dyn Fn(&Path) -> std::path::PathBuf>) -> Option<Env> {
    if Command::new("git").arg("--version").output().is_err() {
        println!("git not available; skipping");
        return None;
    }
    let repo = tempfile::tempdir().unwrap();
    let wt = tempfile::tempdir().unwrap();
    run_git(repo.path(), &["init", "-q", "-b", "main"]);
    // The engine's own merges commit without `-c` overrides: pin identity,
    // signing and hooks in the repo so CI (no global identity) behaves.
    for (k, v) in [
        ("user.name", "t"),
        ("user.email", "t@t"),
        ("commit.gpgsign", "false"),
        ("core.hooksPath", "/dev/null"),
    ] {
        run_git(repo.path(), &["config", k, v]);
    }
    std::fs::write(repo.path().join("a.txt"), "a\n").unwrap();
    run_git(repo.path(), &["add", "."]);
    run_git(repo.path(), &["commit", "-q", "-m", "init"]);
    let repo_path = repo.path().canonicalize().unwrap();
    let dir = project_dir.map_or(repo_path.clone(), |f| f(&repo_path));
    let host = Arc::new(FakeHost::new(Some(dir), wt.path().to_path_buf()));
    let mut db = Db::open_in_memory().unwrap();
    // Off unless a test turns it on: conflicts go to the ticket's agent.
    config::save_override(&mut db, Some(P), &json!({"merger_for": "off"})).unwrap();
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
        screenshots: Vec::new(),
        starts_after: Vec::new(),
        kind: crate::tickets::TicketKind::Task,
        parent_id: None,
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
fn screenshots_ride_on_the_first_prompt_only() {
    let Some(e) = env(json!({"max_concurrent": 1})) else {
        return;
    };
    let mut t = nt("with shots", false);
    t.screenshots = vec!["/s/screenshot-1.png".into(), "/s/screenshot-2.png".into()];
    e.eng.create(P, t).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
    let first: Vec<(String, Vec<String>)> = e
        .host
        .calls()
        .into_iter()
        .filter_map(|c| match c {
            HostCall::Prompt { text, files, .. } => Some((text, files)),
            _ => None,
        })
        .collect();
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].1, ["/s/screenshot-1.png", "/s/screenshot-2.png"]);
    assert!(
        first[0].0.contains("- /s/screenshot-2.png"),
        "{}",
        first[0].0
    );
    // Later prompts (a nudge) carry no files.
    e.eng.input(P, 1, Input::TurnEnded).unwrap();
    let later: Vec<Vec<String>> = e
        .host
        .calls()
        .into_iter()
        .filter_map(|c| match c {
            HostCall::Prompt { files, .. } => Some(files),
            _ => None,
        })
        .skip(1)
        .collect();
    assert!(later.iter().all(Vec::is_empty), "{later:?}");
}

fn planned(e: &Env) {
    use crate::tickets::{PlanStep, StepStatus};
    let step = PlanStep {
        n: 1,
        title: "Add the helper".into(),
        files: vec!["src/a.rs".into()],
        new_files: Vec::new(),
        change: "add fn a".into(),
        check: "cargo test a".into(),
        sub: None,
        status: StepStatus::Todo,
        note: String::new(),
    };
    e.eng
        .with_db(|db| {
            db.set_design(P, 1, "Keep it small.")?;
            db.set_plan(P, 1, &[step])?;
            db.transition(P, 1, |t| {
                t.plan_approved_ms = Some(1);
                Ok(Vec::new())
            })
        })
        .unwrap();
}

#[test]
fn approved_plan_rides_the_first_prompt() {
    let Some(e) = env(json!({"max_concurrent": 1})) else {
        return;
    };
    e.eng.create(P, nt("planned", true)).unwrap();
    planned(&e);
    e.eng.start_if_free(P, 1).unwrap();
    e.eng.idle();
    let first = prompts(&e).remove(0);
    assert!(first.contains("1. Add the helper"), "{first}");
    assert!(first.contains("Keep it small."), "{first}");
    assert!(first.contains("ticket_step_done"), "{first}");
    assert!(!first.contains("Planning chat with the owner"), "{first}");
}

#[test]
fn custom_template_gets_the_plan_appended() {
    let Some(e) = env(json!({"max_concurrent": 1, "prompt_template": "Do {{label}}."})) else {
        return;
    };
    e.eng.create(P, nt("planned", true)).unwrap();
    planned(&e);
    e.eng.start_if_free(P, 1).unwrap();
    e.eng.idle();
    let first = prompts(&e).remove(0);
    assert!(first.starts_with("Do T-1."), "{first}");
    assert!(first.contains("1. Add the helper"), "{first}");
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
fn setup_failure_returns_to_backlog_with_tail() {
    let Some(e) = env(json!({"setup_command": "echo boom-tail; exit 3"})) else {
        return;
    };
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.idle();
    let t = state(&e, 1);
    assert_eq!(t.state, TicketState::Backlog);
    let r = t.blocked_reason.unwrap();
    assert!(r.starts_with("start: setup failed"), "{r}");
    assert!(r.contains("boom-tail"), "{r}");
    assert!(!e
        .host
        .calls()
        .iter()
        .any(|c| matches!(c, HostCall::CreateTab { .. })));
}

#[test]
fn setup_output_is_not_taken_for_a_stop() {
    let Some(e) = env(json!({"setup_command": "echo hmux is stopped; exit 3"})) else {
        return;
    };
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.idle();
    let r = state(&e, 1).blocked_reason.unwrap();
    assert!(r.starts_with("start: setup failed"), "{r}");
}

#[test]
fn work_refused_by_a_stop_blocks_without_an_alert() {
    let Some(e) = env(json!({})) else {
        return;
    };
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.idle();
    let refused = anyhow::Error::from(crate::stop_all::Stopped).context("starting the agent");
    e.eng.fail(P, 1, &refused);
    let t = state(&e, 1);
    assert_eq!(t.state, TicketState::Blocked);
    assert!(t.blocked_reason.unwrap().starts_with("stopped: "));
    let calls = e.host.calls();
    assert!(!calls.iter().any(|c| matches!(c, HostCall::Notify { .. })));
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
    assert_eq!(t.state, TicketState::Backlog);
    let r = t.blocked_reason.unwrap();
    assert!(
        r.starts_with("start: ") && r.contains("needs a git repo"),
        "{r}"
    );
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
fn activity_disarms_pending_permission_timer() {
    for activity in ["turn_ended", "ask"] {
        let Some(e) = env(json!({"permission_mode": "default", "blocked_after_secs": 1})) else {
            return;
        };
        e.eng.create(P, nt("x", false)).unwrap();
        e.eng.idle();
        e.eng
            .on_agent_event("agent-1", AgentEvent::PermissionOpened);
        if activity == "turn_ended" {
            e.eng.on_agent_event("agent-1", AgentEvent::TurnEnded);
            std::thread::sleep(Duration::from_millis(1500));
            assert_eq!(state(&e, 1).state, TicketState::InProgress);
        } else {
            let t = e
                .eng
                .input(
                    P,
                    1,
                    Input::Ask {
                        question: "q".into(),
                        detail: None,
                        file: None,
                        approval: false,
                        level: None,
                        must_ask_reason: None,
                        options: vec![],
                    },
                )
                .unwrap();
            assert_eq!(t.state, TicketState::Blocked);
            std::thread::sleep(Duration::from_millis(1500));
            let reason = state(&e, 1).blocked_reason.unwrap();
            assert!(reason.starts_with("ask"), "{reason}");
        }
    }
}

#[test]
fn submit_disarms_pending_permission_timer() {
    let Some(e) = env(json!({"permission_mode": "default", "blocked_after_secs": 1})) else {
        return;
    };
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.idle();
    e.eng
        .on_agent_event("agent-1", AgentEvent::PermissionOpened);
    // Dirty submit keeps the ticket in progress; the timer must not fire.
    let t = e
        .eng
        .input(
            P,
            1,
            Input::Submit {
                summary: "done".into(),
                has_commits: true,
                dirty: true,
            },
        )
        .unwrap();
    assert_eq!(t.state, TicketState::InProgress);
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
}

#[test]
fn ask_from_stale_permission_block_proceeds_without_repeat_alert() {
    let Some(e) = env(json!({"permission_mode": "default", "blocked_after_secs": 1})) else {
        return;
    };
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.idle();
    e.eng
        .on_agent_event("agent-1", AgentEvent::PermissionOpened);
    std::thread::sleep(Duration::from_millis(1500));
    assert!(state(&e, 1)
        .blocked_reason
        .unwrap()
        .starts_with("permission"));
    let t = e
        .eng
        .input(
            P,
            1,
            Input::Ask {
                question: "q".into(),
                detail: None,
                file: None,
                approval: false,
                level: None,
                must_ask_reason: None,
                options: vec![],
            },
        )
        .unwrap();
    assert!(t.blocked_reason.unwrap().starts_with("ask"));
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
    assert!(prompts(&e)
        .iter()
        .any(|p| p.contains("nope-output") && p.contains("rerun what failed")));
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

/// A restart took the agent's work: it is told what, and carries on.
fn lose(e: &Env, agent: &str) {
    e.host
        .lost
        .lock()
        .unwrap()
        .insert(agent.to_string(), "LOST `make`".to_string());
    e.eng.on_agent_event(agent, AgentEvent::WorkLost);
    e.eng.idle();
}

fn nudges(e: &Env) -> u32 {
    e.eng.detail(P, 1).unwrap().run.unwrap().nudges
}

fn told(e: &Env, agent: &str) -> usize {
    agent_prompts(e, agent)
        .iter()
        .filter(|p| p.contains("LOST `make`"))
        .count()
}

#[test]
fn lost_work_wakes_the_agent_without_a_nudge() {
    let Some(e) = started(json!({"max_nudges": 1})) else {
        return;
    };
    lose(&e, "agent-1");
    assert_eq!(told(&e, "agent-1"), 1);
    assert_eq!(nudges(&e), 0);
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
}

#[test]
fn lost_work_does_not_wake_for_ever() {
    let Some(e) = started(json!({"max_nudges": 1})) else {
        return;
    };
    for _ in 0..3 {
        lose(&e, "agent-1");
    }
    assert_eq!(nudges(&e), 0);
    lose(&e, "agent-1");
    assert_eq!(nudges(&e), 1, "from here it counts as a stop");
    lose(&e, "agent-1");
    assert_eq!(state(&e, 1).state, TicketState::Blocked);
}

#[test]
fn an_agent_the_owner_stopped_is_not_woken_by_lost_work() {
    let Some(e) = started(json!({})) else { return };
    e.eng.on_agent_event("agent-1", AgentEvent::OwnerStopped);
    let before = agent_prompts(&e, "agent-1").len();
    lose(&e, "agent-1");
    assert_eq!(agent_prompts(&e, "agent-1").len(), before);
    assert_eq!(state(&e, 1).state, TicketState::Blocked);
}

#[test]
fn a_reviewer_that_lost_work_is_told_and_keeps_reviewing() {
    let Some((e, reviewer)) = reviewing(reviewer_cfg()) else {
        return;
    };
    lose(&e, &reviewer);
    assert_eq!(told(&e, &reviewer), 1);
    assert_eq!(state(&e, 1).state, TicketState::Review);
    assert_eq!(e.eng.agents_at_work(), vec![reviewer]);
}

#[test]
fn an_agent_resumed_after_an_hmux_restart_is_told_what_it_lost() {
    let Some(e) = started(json!({"on_restart": "auto_resume"})) else {
        return;
    };
    e.host.mark_dead("agent-1");
    e.host
        .lost
        .lock()
        .unwrap()
        .insert("agent-1".into(), "LOST `make`".into());
    e.eng.reconcile_all();
    e.eng.idle();
    assert_eq!(told(&e, "agent-1"), 1);
    assert_eq!(nudges(&e), 0);
}

/// After the tmux server died the revival tells each agent; the board must not too.
#[test]
fn after_tmux_died_the_board_leaves_the_telling_to_the_revival() {
    let Some(e) = started(json!({})) else { return };
    e.host.tmux_died.store(true, Ordering::SeqCst);
    e.host.mark_dead("agent-1");
    e.host
        .lost
        .lock()
        .unwrap()
        .insert("agent-1".into(), "LOST `make`".into());
    let before = agent_prompts(&e, "agent-1").len();
    e.eng.reconcile_all();
    e.eng.idle();
    assert_eq!(agent_prompts(&e, "agent-1").len(), before);
    use crate::tickets::host::TicketHost;
    assert!(e.host.tab_alive("agent-1"), "still resumed");
    assert!(e.host.has_lost("agent-1"), "left for the revival to say");
}

/// Without `unattended` a crash blocks the ticket for the owner to decide, and
/// restarting the tab does not get round that. Resume says what was lost.
#[test]
fn a_crash_block_holds_until_resumed_and_resume_says_what_was_lost() {
    let Some(e) = started(json!({})) else { return };
    e.eng
        .on_agent_event("agent-1", AgentEvent::Exited { error: None });
    let before = agent_prompts(&e, "agent-1").len();
    lose(&e, "agent-1");
    assert_eq!(state(&e, 1).state, TicketState::Blocked);
    assert_eq!(agent_prompts(&e, "agent-1").len(), before);
    e.eng.input(P, 1, Input::Resume { note: None }).unwrap();
    e.eng.idle();
    assert_eq!(told(&e, "agent-1"), 1);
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

// ---- Delete ----

#[test]
fn delete_in_progress_stops_agent_and_removes_everything() {
    let Some(e) = env(json!({"max_concurrent": 1})) else {
        return;
    };
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.idle();
    let run = e.eng.detail(P, 1).unwrap().run.unwrap();
    std::fs::write(run.worktree_path.join("w.txt"), "w\n").unwrap();
    run_git(&run.worktree_path, &["add", "."]);
    run_git(&run.worktree_path, &["commit", "-q", "-m", "work"]);
    e.eng.delete(P, 1).unwrap();
    e.eng.idle();
    assert!(e.eng.detail(P, 1).is_err(), "ticket gone");
    assert!(e.eng.tickets(P).unwrap().is_empty());
    assert!(!run.worktree_path.exists(), "worktree removed");
    assert!(!branch_exists(&e, &run.branch), "branch deleted");
    let calls = e.host.calls();
    assert!(calls.contains(&HostCall::Stop("agent-1".into())));
    assert!(calls.contains(&HostCall::Archive("agent-1".into())));
    assert!(calls.contains(&HostCall::BoardChanged));
    assert!(!e.repo_path.join("w.txt").exists(), "base untouched");
}

#[test]
fn delete_frees_slot_for_next_ticket() {
    let Some(e) = env(json!({"max_concurrent": 1})) else {
        return;
    };
    e.eng.create(P, nt("one", false)).unwrap();
    e.eng.create(P, nt("two", false)).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 2).state, TicketState::Backlog);
    e.eng.delete(P, 1).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 2).state, TicketState::InProgress);
}

#[test]
fn delete_review_and_blocked_tickets() {
    let Some(e) = env(json!({})) else { return };
    e.eng.create(P, nt("one", false)).unwrap();
    e.eng.create(P, nt("two", false)).unwrap();
    e.eng.idle();
    to_review(&e, 1, "b.txt", "b\n");
    let r1 = e.eng.detail(P, 1).unwrap().run.unwrap();
    let r2 = e.eng.detail(P, 2).unwrap().run.unwrap();
    e.eng
        .input(
            P,
            2,
            Input::Ask {
                question: "?".into(),
                detail: None,
                file: None,
                approval: false,
                level: None,
                must_ask_reason: None,
                options: vec![],
            },
        )
        .unwrap();
    assert_eq!(state(&e, 2).state, TicketState::Blocked);
    e.eng.delete(P, 1).unwrap();
    e.eng.delete(P, 2).unwrap();
    e.eng.idle();
    assert!(e.eng.tickets(P).unwrap().is_empty());
    for r in [r1, r2] {
        assert!(!r.worktree_path.exists());
        assert!(!branch_exists(&e, &r.branch));
    }
    assert!(
        !e.repo_path.join("b.txt").exists(),
        "review work not merged"
    );
}

#[test]
fn delete_during_setup_leaves_no_orphan() {
    let Some(e) = env(json!({"auto_start": false, "setup_command": "sleep 1"})) else {
        return;
    };
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.input(P, 1, Input::Start).unwrap();
    e.eng.delete(P, 1).unwrap();
    e.eng.idle();
    assert!(e.eng.tickets(P).unwrap().is_empty());
    let leftovers = std::fs::read_dir(e._wt.path()).unwrap().count();
    assert_eq!(leftovers, 0, "worktree dir left behind");
    let branches = Command::new("git")
        .arg("-C")
        .arg(&e.repo_path)
        .args(["branch", "--list", "hmux/*"])
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&branches.stdout).trim().is_empty());
    assert!(prompts(&e).is_empty(), "no prompt for a deleted ticket");
}

#[test]
fn delete_refused_while_checks_or_merge_in_flight() {
    let Some(e) = env(json!({"auto_start": false})) else {
        return;
    };
    e.eng.create(P, nt("x", false)).unwrap();
    for sub in ["running checks", "merging"] {
        e.eng
            .with_db(|db| {
                db.transition(P, 1, |t| {
                    t.state = TicketState::InProgress;
                    t.sub_status = Some(sub.into());
                    Ok(vec![])
                })
            })
            .unwrap();
        let err = e.eng.delete(P, 1).unwrap_err().to_string();
        assert!(err.contains(sub), "{err}");
        assert!(e.eng.detail(P, 1).is_ok(), "still there");
    }
}

#[test]
fn delete_backlog_ticket_touches_no_agent() {
    let Some(e) = env(json!({"auto_start": false})) else {
        return;
    };
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.delete(P, 1).unwrap();
    assert!(e.eng.tickets(P).unwrap().is_empty());
    assert!(e.eng.delete(P, 1).is_err(), "unknown ticket");
    assert!(!e
        .host
        .calls()
        .iter()
        .any(|c| matches!(c, HostCall::Stop(_))));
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

// ---- Task 9: approve / merge / behind-base ----

fn work(e: &Env, id: u32, file: &str, body: &str) {
    let run = e.eng.detail(P, id).unwrap().run.unwrap();
    std::fs::write(run.worktree_path.join(file), body).unwrap();
    run_git(&run.worktree_path, &["add", "."]);
    run_git(&run.worktree_path, &["commit", "-q", "-m", "work"]);
}

fn to_review(e: &Env, id: u32, file: &str, body: &str) {
    work(e, id, file, body);
    e.eng.input(P, id, submit()).unwrap();
    e.eng.idle();
    assert_eq!(state(e, id).state, TicketState::Review, "T-{id} in review");
}

fn base_sha(e: &Env) -> String {
    git::rev(&e.repo_path, "main").unwrap()
}

fn branch_exists(e: &Env, branch: &str) -> bool {
    git::rev(&e.repo_path, &format!("refs/heads/{branch}")).is_ok()
}

#[test]
fn approve_merges_and_cleans_up() {
    let Some(e) = env(json!({})) else { return };
    e.eng.create(P, nt("Add widget", false)).unwrap();
    e.eng.idle();
    let run = e.eng.detail(P, 1).unwrap().run.unwrap();
    to_review(&e, 1, "b.txt", "b\n");
    let t = e.eng.approve(P, 1).unwrap();
    assert_eq!(t.sub_status.as_deref(), Some("merging"));
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Done);
    let subject = Command::new("git")
        .arg("-C")
        .arg(&e.repo_path)
        .args(["log", "-1", "--format=%s", "main"])
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&subject.stdout).trim(),
        "T-1: Add widget"
    );
    assert!(e.repo_path.join("b.txt").exists());
    assert!(!run.worktree_path.exists(), "worktree removed");
    assert!(!branch_exists(&e, &run.branch), "branch deleted");
    assert!(e
        .host
        .calls()
        .contains(&HostCall::Archive("agent-1".into())));
    assert!(e.eng.detail(P, 1).unwrap().run.is_none());
}

#[test]
fn a_commit_added_after_submit_needs_another_approve() {
    let Some(e) = env(json!({"check_command": "test ! -e bad.txt"})) else {
        return;
    };
    e.eng.create(P, nt("Add widget", false)).unwrap();
    e.eng.idle();
    let before = base_sha(&e);
    to_review(&e, 1, "b.txt", "b\n");
    work(&e, 1, "late.txt", "unseen\n");
    // Submitting again from Review does not wave the new commit through.
    let _ = e.eng.input(P, 1, submit());
    e.eng.idle();

    e.eng.approve(P, 1).unwrap();
    e.eng.idle();
    let t = state(&e, 1);
    assert_eq!((t.state, t.sub_status), (TicketState::Review, None));
    assert_eq!(base_sha(&e), before, "nothing merged");
    let events = e.eng.detail(P, 1).unwrap().events;
    let err = events
        .iter()
        .rev()
        .find(|e| e.kind == "merge_error")
        .unwrap();
    assert!(err
        .payload
        .to_string()
        .contains("changed after it was submitted"));

    // The owner looked again: this approve lands it.
    e.eng.approve(P, 1).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Done);
    assert!(e.repo_path.join("late.txt").exists());
}

#[test]
fn a_late_commit_that_fails_the_checks_goes_back_to_the_agent() {
    let Some(e) = env(json!({"check_command": "test ! -e bad.txt"})) else {
        return;
    };
    e.eng.create(P, nt("Add widget", false)).unwrap();
    e.eng.idle();
    let before = base_sha(&e);
    to_review(&e, 1, "b.txt", "b\n");
    work(&e, 1, "bad.txt", "x\n");
    e.eng.approve(P, 1).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
    assert_eq!(base_sha(&e), before);
}

/// Every prompt (immediate or queued) sent to `agent`.
/// The agent a ticket's run got. Concurrent starts race for host agent ids, so
/// never assume `agent-N` belongs to `T-N`; call this while the run is active.
fn agent_of(e: &Env, id: u32) -> String {
    e.eng.detail(P, id).unwrap().run.unwrap().agent_id
}

fn agent_prompts(e: &Env, agent: &str) -> Vec<String> {
    e.host
        .calls()
        .into_iter()
        .filter_map(|c| match c {
            HostCall::Prompt { agent: a, text, .. } if a == agent => Some(text),
            _ => None,
        })
        .collect()
}

fn log_subjects(e: &Env, rev: &str) -> String {
    let o = Command::new("git")
        .arg("-C")
        .arg(&e.repo_path)
        .args(["log", "--format=%s", rev])
        .output()
        .unwrap();
    String::from_utf8_lossy(&o.stdout).to_string()
}

#[test]
fn conflicting_review_ticket_is_sent_back_once_and_the_branch_left_alone() {
    let Some(e) = env(json!({"rebase_prompt": "REBASE T-{{id}} {{notes}}"})) else {
        return;
    };
    e.eng.create(P, nt("one", false)).unwrap();
    e.eng.create(P, nt("two", false)).unwrap();
    e.eng.idle();
    let a2 = agent_of(&e, 2);
    to_review(&e, 1, "a.txt", "one\n");
    to_review(&e, 2, "a.txt", "two\n");
    e.eng.approve(P, 1).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Done);
    let after_first = base_sha(&e);
    let t2 = state(&e, 2);
    assert!(t2.behind_base);
    assert_eq!(t2.base_conflicts, vec!["a.txt"], "conflict paths recorded");
    assert_eq!(t2.state, TicketState::InProgress, "sent back to rebase");
    let rebases: Vec<_> = agent_prompts(&e, &a2)
        .into_iter()
        .filter(|p| p.starts_with("REBASE T-2"))
        .collect();
    assert_eq!(rebases, vec!["REBASE T-2 Conflicting files: a.txt"]);
    // The branch was not touched by the board.
    let run = e.eng.detail(P, 2).unwrap().run.unwrap();
    assert_eq!(base_sha(&e), after_first);
    assert!(!git::contains(&e.repo_path, &run.branch, &after_first));
    assert!(!git::is_dirty(&run.worktree_path));
}

#[test]
fn clean_catch_up_merges_without_an_agent_turn() {
    let flag = tempfile::tempdir().unwrap();
    let hit = flag.path().join("combined");
    // Passes everywhere; records when it ran on code that has both tickets' files.
    let cmd = format!(
        "if [ -f x.txt ] && [ -f y.txt ]; then echo hit >> {}; fi; true",
        hit.display()
    );
    let Some(e) = env(json!({"check_command": cmd})) else {
        return;
    };
    e.eng.create(P, nt("one", false)).unwrap();
    e.eng.create(P, nt("two", false)).unwrap();
    e.eng.create(P, nt("three", false)).unwrap();
    e.eng.idle();
    to_review(&e, 1, "x.txt", "x\n");
    to_review(&e, 2, "y.txt", "y\n");
    to_review(&e, 3, "z.txt", "z\n");
    e.eng.approve(P, 1).unwrap();
    e.eng.idle();
    for id in [2, 3] {
        let t = state(&e, id);
        assert_eq!(t.state, TicketState::Review, "T-{id} stays in review");
        assert!(t.behind_base && t.base_conflicts.is_empty(), "T-{id}");
        assert_eq!(agent_prompts(&e, &format!("agent-{id}")).len(), 1, "T-{id}");
    }
    assert!(!hit.exists(), "nothing ran on combined code yet");
    e.eng.approve(P, 2).unwrap();
    e.eng.idle();
    let d = e.eng.detail(P, 2).unwrap();
    assert_eq!(d.ticket.state, TicketState::Done);
    assert_eq!(agent_prompts(&e, "agent-2").len(), 1, "no agent turn");
    assert!(e.repo_path.join("x.txt").exists() && e.repo_path.join("y.txt").exists());
    assert_eq!(
        std::fs::read_to_string(&hit).unwrap(),
        "hit\n",
        "checks ran on combined code"
    );
    let log = log_subjects(&e, "main");
    assert!(log.contains("Merge branch 'main' into"), "{log}");
    assert!(log.contains("T-2: two"), "{log}");
    assert!(
        d.events.iter().any(|ev| ev.kind == "caught_up"),
        "catch-up recorded"
    );
    // T-3 is behind again, still quietly.
    let t3 = state(&e, 3);
    assert!(t3.behind_base && t3.base_conflicts.is_empty());
    assert_eq!(agent_prompts(&e, "agent-3").len(), 1);
}

#[test]
fn catch_up_then_checks_fail_sends_back_with_output() {
    // Each ticket passes alone; together they fail.
    let Some(e) = env(json!({
        "check_command": "if [ -f x.txt ] && [ -f y.txt ]; then echo COMBINED-BROKE; exit 1; fi",
        "checks_failed_prompt": "FAILED {{output}}",
    })) else {
        return;
    };
    e.eng.create(P, nt("one", false)).unwrap();
    e.eng.create(P, nt("two", false)).unwrap();
    e.eng.idle();
    let a2 = agent_of(&e, 2);
    to_review(&e, 1, "x.txt", "x\n");
    to_review(&e, 2, "y.txt", "y\n");
    e.eng.approve(P, 1).unwrap();
    e.eng.idle();
    let after_first = base_sha(&e);
    e.eng.approve(P, 2).unwrap();
    e.eng.idle();
    assert_eq!(base_sha(&e), after_first, "base unchanged");
    let t2 = state(&e, 2);
    assert_eq!(t2.state, TicketState::InProgress);
    let sent = agent_prompts(&e, &a2);
    let last = sent.last().unwrap();
    assert!(last.starts_with("FAILED "), "{sent:?}");
    assert!(last.contains("catching up to main"), "{last}");
    assert!(last.contains("COMBINED-BROKE"), "{last}");
    // The agent continues from the caught-up branch; nothing was lost.
    let run = e.eng.detail(P, 2).unwrap().run.unwrap();
    assert!(git::contains(&e.repo_path, &run.branch, &after_first));
    assert!(run.worktree_path.join("y.txt").exists());
}

#[test]
fn catch_up_never_touches_a_dirty_worktree() {
    let Some(e) = env(json!({"rebase_prompt": "REBASE {{notes}}"})) else {
        return;
    };
    e.eng.create(P, nt("one", false)).unwrap();
    e.eng.create(P, nt("two", false)).unwrap();
    e.eng.idle();
    let a2 = agent_of(&e, 2);
    to_review(&e, 1, "x.txt", "x\n");
    to_review(&e, 2, "y.txt", "y\n");
    e.eng.approve(P, 1).unwrap();
    e.eng.idle();
    let after_first = base_sha(&e);
    let run = e.eng.detail(P, 2).unwrap().run.unwrap();
    let tip = git::rev(&e.repo_path, &run.branch).unwrap();
    std::fs::write(run.worktree_path.join("y.txt"), "unsaved\n").unwrap();
    e.eng.approve(P, 2).unwrap();
    e.eng.idle();
    assert_eq!(base_sha(&e), after_first);
    assert_eq!(
        git::rev(&e.repo_path, &run.branch).unwrap(),
        tip,
        "branch untouched"
    );
    assert_eq!(
        std::fs::read_to_string(run.worktree_path.join("y.txt")).unwrap(),
        "unsaved\n"
    );
    assert_eq!(state(&e, 2).state, TicketState::InProgress);
    let sent = agent_prompts(&e, &a2);
    assert!(
        sent.last().unwrap().contains("uncommitted changes"),
        "{sent:?}"
    );
}

fn rebase_prompts(e: &Env, agent: &str) -> Vec<String> {
    agent_prompts(e, agent)
        .into_iter()
        .filter(|t| t.starts_with("REBASE"))
        .collect()
}

/// Three tickets; T-2 is in progress with work that conflicts with T-1 (a.txt)
/// and T-3 (b.txt). Returns the env and T-2's agent.
fn conflict_env(cfg: Value) -> Option<(Env, String)> {
    let mut c = json!({"max_concurrent": 3, "rebase_prompt": "REBASE {{notes}}"});
    c.as_object_mut()
        .unwrap()
        .extend(cfg.as_object().unwrap().clone());
    let e = env(c)?;
    for n in ["one", "two", "three"] {
        e.eng.create(P, nt(n, false)).unwrap();
    }
    e.eng.idle();
    let a2 = agent_of(&e, 2);
    work(&e, 2, "a.txt", "two\n");
    work(&e, 2, "b.txt", "two\n");
    Some((e, a2))
}

#[test]
fn idle_agent_gets_the_rebase_message_at_once_and_once() {
    let Some((e, a2)) = conflict_env(json!({})) else {
        return;
    };
    to_review(&e, 1, "a.txt", "one\n");
    e.eng.approve(P, 1).unwrap();
    e.eng.idle();
    let t2 = state(&e, 2);
    assert_eq!(t2.state, TicketState::InProgress);
    assert_eq!(t2.base_conflicts, vec!["a.txt"]);
    assert_eq!(t2.rebase_status.as_deref(), Some("sent"));
    assert_eq!(
        rebase_prompts(&e, &a2),
        vec!["REBASE Conflicting files: a.txt"]
    );
    // Base moves again with the same conflict set: nothing more is sent.
    to_review(&e, 3, "z.txt", "z\n");
    e.eng.approve(P, 3).unwrap();
    e.eng.idle();
    assert_eq!(rebase_prompts(&e, &a2).len(), 1);
}

#[test]
fn busy_agent_message_waits_then_goes_when_the_turn_ends() {
    let Some((e, a2)) = conflict_env(json!({"rebase_steer_after_secs": 3600})) else {
        return;
    };
    e.host.set_busy(&a2, true);
    to_review(&e, 1, "a.txt", "one\n");
    e.eng.approve(P, 1).unwrap();
    e.eng.idle();
    let t2 = state(&e, 2);
    assert_eq!(t2.rebase_status.as_deref(), Some("queued"));
    assert!(rebase_prompts(&e, &a2).is_empty());
    assert!(e
        .eng
        .detail(P, 2)
        .unwrap()
        .events
        .iter()
        .any(|ev| ev.kind == "rebase_queued"));
    // The turn ends: the rebase message replaces the generic nudge.
    e.host.set_busy(&a2, false);
    e.eng.on_agent_event(&a2, AgentEvent::TurnEnded);
    e.eng.idle();
    assert_eq!(state(&e, 2).rebase_status.as_deref(), Some("sent"));
    let sent = agent_prompts(&e, &a2);
    assert_eq!(rebase_prompts(&e, &a2).len(), 1, "{sent:?}");
    assert_eq!(sent.len(), 2, "first prompt + rebase, no nudge: {sent:?}");
}

#[test]
fn busy_agent_is_steered_after_the_timeout_during_a_long_turn() {
    let Some((e, a2)) = conflict_env(json!({"rebase_steer_after_secs": 1})) else {
        return;
    };
    e.host.set_busy(&a2, true); // never goes idle
    to_review(&e, 1, "a.txt", "one\n");
    e.eng.approve(P, 1).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 2).rebase_status.as_deref(), Some("queued"));
    wait_until("steered rebase message", || {
        !rebase_prompts(&e, &a2).is_empty()
    });
    assert_eq!(state(&e, 2).rebase_status.as_deref(), Some("sent"));
    let ev = e.eng.detail(P, 2).unwrap().events;
    let sent = ev.iter().find(|x| x.kind == "rebase_sent").unwrap();
    assert_eq!(sent.payload["steered"], true);
    assert_eq!(rebase_prompts(&e, &a2).len(), 1);
}

#[test]
fn second_base_move_updates_the_pending_message_instead_of_duplicating() {
    let Some((e, a2)) = conflict_env(json!({"rebase_steer_after_secs": 3600})) else {
        return;
    };
    e.host.set_busy(&a2, true);
    to_review(&e, 1, "a.txt", "one\n");
    e.eng.approve(P, 1).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 2).base_conflicts, vec!["a.txt"]);
    to_review(&e, 3, "b.txt", "three\n");
    e.eng.approve(P, 3).unwrap();
    e.eng.idle();
    let t2 = state(&e, 2);
    assert_eq!(t2.base_conflicts, vec!["a.txt", "b.txt"]);
    assert_eq!(t2.rebase_status.as_deref(), Some("queued"));
    assert!(rebase_prompts(&e, &a2).is_empty());
    e.host.set_busy(&a2, false);
    e.eng.on_agent_event(&a2, AgentEvent::TurnEnded);
    e.eng.idle();
    assert_eq!(
        rebase_prompts(&e, &a2),
        vec!["REBASE Conflicting files: a.txt, b.txt"],
        "one message with the latest list"
    );
}

#[test]
fn a_changed_conflict_set_resends_after_the_first_was_sent() {
    let Some((e, a2)) = conflict_env(json!({})) else {
        return;
    };
    to_review(&e, 1, "a.txt", "one\n");
    e.eng.approve(P, 1).unwrap();
    e.eng.idle();
    to_review(&e, 3, "b.txt", "three\n");
    e.eng.approve(P, 3).unwrap();
    e.eng.idle();
    assert_eq!(
        rebase_prompts(&e, &a2),
        vec![
            "REBASE Conflicting files: a.txt",
            "REBASE Conflicting files: a.txt, b.txt"
        ]
    );
}

#[test]
fn queued_rebase_message_survives_a_restart() {
    let Some((e, a2)) = conflict_env(json!({"rebase_steer_after_secs": 3600})) else {
        return;
    };
    e.host.set_busy(&a2, true);
    to_review(&e, 1, "a.txt", "one\n");
    e.eng.approve(P, 1).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 2).rebase_status.as_deref(), Some("queued"));
    // hmux restarts: the agent is idle again and the timer thread is gone.
    e.host.set_busy(&a2, false);
    e.eng.reconcile_all();
    e.eng.idle();
    assert_eq!(state(&e, 2).rebase_status.as_deref(), Some("sent"));
    assert_eq!(rebase_prompts(&e, &a2).len(), 1);
}

#[test]
fn queued_rebase_message_survives_blocked_and_goes_on_resume() {
    let Some((e, a2)) = conflict_env(json!({"rebase_steer_after_secs": 3600})) else {
        return;
    };
    e.host.set_busy(&a2, true);
    to_review(&e, 1, "a.txt", "one\n");
    e.eng.approve(P, 1).unwrap();
    e.eng.idle();
    e.eng.input(P, 2, Input::PermissionStale).unwrap();
    let t2 = state(&e, 2);
    assert_eq!(t2.state, TicketState::Blocked);
    assert_eq!(
        t2.rebase_status.as_deref(),
        Some("queued"),
        "kept while blocked"
    );
    e.host.set_busy(&a2, false);
    e.eng.input(P, 2, Input::PermissionClosed).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 2).state, TicketState::InProgress);
    assert_eq!(rebase_prompts(&e, &a2).len(), 1);
}

#[test]
fn review_ticket_that_falls_behind_with_conflicts_is_sent_back_with_the_message() {
    let Some((e, _)) = conflict_env(json!({})) else {
        return;
    };
    let a2 = agent_of(&e, 2);
    e.eng.input(P, 2, submit()).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 2).state, TicketState::Review);
    to_review(&e, 1, "a.txt", "one\n");
    e.eng.approve(P, 1).unwrap();
    e.eng.idle();
    let t2 = state(&e, 2);
    assert_eq!(t2.state, TicketState::InProgress, "sent back to the agent");
    assert_eq!(t2.rebase_status.as_deref(), Some("sent"));
    assert_eq!(rebase_prompts(&e, &a2).len(), 1);
}

#[test]
fn unrelated_dirty_checkout_still_merges() {
    let Some(e) = env(json!({})) else { return };
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.idle();
    to_review(&e, 1, "b.txt", "b\n");
    std::fs::write(e.repo_path.join("a.txt"), "dirty\n").unwrap();
    let before = base_sha(&e);
    e.eng.approve(P, 1).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Done);
    assert_ne!(base_sha(&e), before);
    assert_eq!(
        std::fs::read_to_string(e.repo_path.join("a.txt")).unwrap(),
        "dirty\n"
    );
    assert!(e.repo_path.join("b.txt").exists());
}

/// A lock file as another git process leaves it while it works.
fn hold_lock(e: &Env, file: &str) -> std::path::PathBuf {
    let lock = e.repo_path.join(".git").join(file);
    std::fs::write(&lock, "").unwrap();
    lock
}

fn alerts(e: &Env) -> Vec<String> {
    e.host
        .calls()
        .into_iter()
        .filter_map(|c| match c {
            HostCall::Alert { body, .. } => Some(body),
            _ => None,
        })
        .collect()
}

#[test]
fn merge_waits_out_a_briefly_held_lock() {
    let Some(e) = env(json!({})) else { return };
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.idle();
    to_review(&e, 1, "b.txt", "b\n");
    std::fs::write(e.repo_path.join("a.txt"), "dirty\n").unwrap();
    let lock = hold_lock(&e, "index.lock");
    e.eng.approve(P, 1).unwrap();
    std::thread::sleep(Duration::from_millis(1000));
    assert!(lock.exists(), "hmux never removes a lock");
    std::fs::remove_file(&lock).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Done);
    assert!(!has_event(&e, 1, "merge_error"));
    assert!(!has_event(&e, 1, "merge_waiting"));
    assert!(alerts(&e).is_empty());
    assert_eq!(
        std::fs::read_to_string(e.repo_path.join("a.txt")).unwrap(),
        "dirty\n"
    );
}

#[test]
fn a_lasting_lock_waits_alerts_once_and_merges_when_it_goes() {
    let Some(e) = env(json!({})) else { return };
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.idle();
    to_review(&e, 1, "b.txt", "b\n");
    let before = base_sha(&e);
    let lock = hold_lock(&e, "refs/heads/main.lock");
    e.eng.approve(P, 1).unwrap();
    wait_until("merge_waiting", || has_event(&e, 1, "merge_waiting"));
    assert!(alerts(&e).is_empty(), "not before 15 minutes");
    e.host.set_now(e.host.now_ms() + 15 * 60 * 1000);
    wait_until("the alert", || !alerts(&e).is_empty());
    e.host.set_now(e.host.now_ms() + 60 * 60 * 1000);
    // A merge that keeps waiting is one stop that counts its tries.
    let waits = || merge_waits(&e);
    let seen = waits();
    wait_until("another try", || waits() > seen);
    let said = alerts(&e);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].contains("main.lock"), "{said:?}");
    assert!(lock.exists(), "hmux never removes a lock");
    assert_eq!(base_sha(&e), before);
    assert!(!git::has_uncommitted(&e.repo_path), "half merged");
    std::fs::remove_file(&lock).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Done);
    assert!(!has_event(&e, 1, "merge_error"));
}

#[test]
fn catch_up_waits_for_a_locked_worktree() {
    let Some(e) = env(json!({})) else { return };
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.idle();
    to_review(&e, 1, "b.txt", "b\n");
    std::fs::write(e.repo_path.join("c.txt"), "c\n").unwrap();
    run_git(&e.repo_path, &["add", "."]);
    run_git(&e.repo_path, &["commit", "-q", "-m", "moved"]);
    let run = e.eng.detail(P, 1).unwrap().run.unwrap();
    let dir = git::git_path(&run.worktree_path, "index.lock").unwrap();
    std::fs::write(&dir, "").unwrap();
    e.eng.approve(P, 1).unwrap();
    wait_until("merge_waiting", || has_event(&e, 1, "merge_waiting"));
    assert!(dir.exists());
    std::fs::remove_file(&dir).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Done);
    assert!(!has_event(&e, 1, "merge_error"));
}

#[test]
fn a_new_lock_is_not_blamed_for_an_earlier_wait() {
    let Some(e) = env(json!({})) else { return };
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.idle();
    to_review(&e, 1, "b.txt", "b\n");
    std::fs::write(e.repo_path.join("c.txt"), "c\n").unwrap();
    run_git(&e.repo_path, &["add", "."]);
    run_git(&e.repo_path, &["commit", "-q", "-m", "moved"]);
    let run = e.eng.detail(P, 1).unwrap().run.unwrap();
    let worktree = git::git_path(&run.worktree_path, "index.lock").unwrap();
    std::fs::write(&worktree, "").unwrap();
    let main = hold_lock(&e, "index.lock");
    // A merge that keeps waiting is one stop that counts its tries.
    let waits = || merge_waits(&e);
    e.eng.approve(P, 1).unwrap();
    wait_until("the worktree wait", || waits() > 0);
    std::fs::remove_file(&worktree).unwrap();
    // 15 minutes pass before the merge first meets the main checkout's lock.
    e.host.set_now(e.host.now_ms() + 15 * 60 * 1000);
    let seen = waits();
    wait_until("the merge to wait", || waits() > seen + 1);
    assert!(alerts(&e).is_empty(), "{:?}", alerts(&e));
    std::fs::remove_file(&main).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Done);
}

/// How many times ticket 1's merge has waited.
fn merge_waits(e: &Env) -> u32 {
    stops(e)
        .iter()
        .filter(|s| s.ticket_id == 1 && s.kind == StopKind::MergeWaiting)
        .map(|s| s.tries)
        .sum()
}

/// Wait (bounded) until ticket 1 has logged a `merge_waiting` event.
fn wait_for_merge_waiting(e: &Env) {
    for _ in 0..2000 {
        if has_event(e, 1, "merge_waiting") {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    panic!("no merge_waiting event");
}

#[test]
fn dirty_checkout_merges_once_clean() {
    let Some(e) = env(json!({})) else { return };
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.idle();
    to_review(&e, 1, "a.txt", "ticket\n");
    std::fs::write(e.repo_path.join("a.txt"), "dirty\n").unwrap();
    let before = base_sha(&e);
    e.eng.approve(P, 1).unwrap();
    wait_for_merge_waiting(&e);
    // Waiting, or already resuming between two tries.
    let sub = state(&e, 1).sub_status;
    assert!(
        matches!(
            sub.as_deref(),
            Some("waiting for main checkout" | "merging")
        ),
        "{sub:?}"
    );
    let ok = std::process::Command::new("git")
        .args(["checkout", "--", "a.txt"])
        .current_dir(&e.repo_path)
        .status()
        .unwrap()
        .success();
    assert!(ok);
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Done);
    assert_ne!(base_sha(&e), before);
    assert!(!has_event(&e, 1, "merge_error"));
}

#[test]
fn waiting_merge_stops_when_sent_back() {
    let Some(e) = env(json!({})) else { return };
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.idle();
    to_review(&e, 1, "a.txt", "ticket\n");
    std::fs::write(e.repo_path.join("a.txt"), "dirty\n").unwrap();
    let before = base_sha(&e);
    e.eng.approve(P, 1).unwrap();
    wait_for_merge_waiting(&e);
    // Between two tries the merge is briefly busy again: retry until it is not.
    let sent = (0..2000).any(|_| {
        e.eng
            .input(
                P,
                1,
                Input::SendBack {
                    notes: "again".into(),
                },
            )
            .is_ok()
            || {
                std::thread::sleep(std::time::Duration::from_millis(1));
                false
            }
    });
    assert!(sent);
    std::process::Command::new("git")
        .args(["checkout", "--", "a.txt"])
        .current_dir(&e.repo_path)
        .status()
        .unwrap();
    e.eng.idle();
    assert_eq!(base_sha(&e), before);
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
}

#[test]
fn approve_while_waiting_leaves_one_worker() {
    let Some(e) = env(json!({})) else { return };
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.idle();
    to_review(&e, 1, "a.txt", "ticket\n");
    std::fs::write(e.repo_path.join("a.txt"), "dirty\n").unwrap();
    let before = base_sha(&e);
    e.eng.approve(P, 1).unwrap();
    wait_for_merge_waiting(&e);
    // Approve again, retrying while the first worker is mid-try (busy).
    let approved = (0..2000).any(|_| {
        e.eng.approve(P, 1).is_ok() || {
            std::thread::sleep(std::time::Duration::from_millis(1));
            false
        }
    });
    assert!(approved);
    std::process::Command::new("git")
        .args(["checkout", "--", "a.txt"])
        .current_dir(&e.repo_path)
        .status()
        .unwrap();
    e.eng.idle();
    let d = e.eng.detail(P, 1).unwrap();
    assert_eq!(d.ticket.state, TicketState::Done);
    assert_ne!(base_sha(&e), before);
    assert!(d.ticket.blocked_reason.is_none());
    let kinds: Vec<_> = d.events.iter().map(|ev| ev.kind.as_str()).collect();
    let ok = kinds
        .iter()
        .rposition(|k| *k == "merge_ok" || *k == "state")
        .unwrap();
    assert!(
        !kinds[ok..]
            .iter()
            .any(|k| matches!(*k, "error" | "fail" | "blocked")),
        "{kinds:?}"
    );
}

fn waiting_alerts(e: &Env) -> Vec<String> {
    e.host
        .calls()
        .into_iter()
        .filter_map(|c| match c {
            HostCall::Alert { title, body, .. } if title.contains("waiting to merge") => Some(body),
            _ => None,
        })
        .collect()
}

fn discard(e: &Env, file: &str) {
    let ok = std::process::Command::new("git")
        .args(["checkout", "--", file])
        .current_dir(&e.repo_path)
        .status()
        .unwrap()
        .success();
    assert!(ok);
}

#[test]
fn a_clash_with_the_merger_off_waits_and_alerts_once() {
    let Some(e) = env(json!({"merger_for": "off"})) else {
        return;
    };
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.idle();
    to_review(&e, 1, "a.txt", "ticket\n");
    std::fs::write(e.repo_path.join("a.txt"), "dirty\n").unwrap();
    e.eng.approve(P, 1).unwrap();
    wait_for_merge_waiting(&e);
    // Not worth an alert yet: the owner usually commits soon.
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert!(waiting_alerts(&e).is_empty());
    e.host.set_now(e.host.now_ms() + 15 * 60 * 1000);
    wait_until("the waiting alert", || !waiting_alerts(&e).is_empty());
    // Far more tries than the old limit of 30, and still no second alert.
    // Each try runs git several times: give a loaded machine time.
    let end = Instant::now() + Duration::from_secs(90);
    while stop_of(&e, 1).tries <= 31 {
        assert!(Instant::now() < end, "only {} tries", stop_of(&e, 1).tries);
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(state(&e, 1).state, TicketState::Review);
    let alerts = waiting_alerts(&e);
    assert_eq!(alerts.len(), 1, "{alerts:?}");
    assert!(alerts[0].contains("a.txt"), "{alerts:?}");
    discard(&e, "a.txt");
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Done);
}

#[test]
fn another_ticket_merges_while_one_waits() {
    let Some(e) = env(json!({})) else { return };
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.create(P, nt("y", false)).unwrap();
    e.eng.idle();
    to_review(&e, 1, "a.txt", "ticket\n");
    to_review(&e, 2, "b.txt", "b\n");
    std::fs::write(e.repo_path.join("a.txt"), "dirty\n").unwrap();
    e.eng.approve(P, 1).unwrap();
    wait_for_merge_waiting(&e);
    e.eng.approve(P, 2).unwrap();
    for _ in 0..2000 {
        if state(&e, 2).state == TicketState::Done {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert_eq!(state(&e, 2).state, TicketState::Done);
    assert_eq!(state(&e, 1).state, TicketState::Review);
    discard(&e, "a.txt");
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Done);
}

#[test]
fn merger_settings_are_read_live() {
    let Some(e) = env(json!({"combine_local_edits": false})) else {
        return;
    };
    std::fs::write(e.repo_path.join("c.txt"), "one\n2\n3\n4\n5\nsix\n").unwrap();
    run_git(&e.repo_path, &["add", "c.txt"]);
    run_git(&e.repo_path, &["commit", "-q", "-m", "c"]);
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.idle();
    to_review(&e, 1, "c.txt", "ONE\n2\n3\n4\n5\nsix\n");
    std::fs::write(e.repo_path.join("c.txt"), "one\n2\n3\n4\n5\nSIX\n").unwrap();
    e.eng.approve(P, 1).unwrap();
    wait_for_merge_waiting(&e);
    // Turned on after the run started: the waiting merge combines.
    e.eng
        .with_db(|db| config::save_override(db, Some(P), &json!({"combine_local_edits": true})))
        .unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Done);
    assert_eq!(
        std::fs::read_to_string(e.repo_path.join("c.txt")).unwrap(),
        "ONE\n2\n3\n4\n5\nSIX\n"
    );
}

#[test]
fn non_conflicting_others_flagged_behind_base() {
    let Some(e) = env(json!({"max_concurrent": 3})) else {
        return;
    };
    for n in ["one", "two", "three"] {
        e.eng.create(P, nt(n, false)).unwrap();
    }
    e.eng.idle();
    to_review(&e, 1, "x.txt", "x\n");
    work(&e, 2, "y.txt", "y\n"); // still in progress, branch lacks the new base
                                 // T-3 has no commits and stays in progress too.
    e.eng.approve(P, 1).unwrap();
    e.eng.idle();
    assert!(state(&e, 2).behind_base);
    assert!(state(&e, 3).behind_base);
    assert_eq!(state(&e, 1).state, TicketState::Done);
    assert!(!state(&e, 1).behind_base);
    // A clean move never interrupts an in-progress agent.
    for id in [2, 3] {
        assert!(state(&e, id).base_conflicts.is_empty());
        assert_eq!(state(&e, id).state, TicketState::InProgress);
        assert_eq!(agent_prompts(&e, &format!("agent-{id}")).len(), 1, "T-{id}");
    }
}

#[test]
fn approve_reruns_checks_and_failure_sends_back() {
    let flag = tempfile::tempdir().unwrap();
    let flag_file = flag.path().join("broken");
    let cmd = format!("test ! -f {}", flag_file.display());
    let Some(e) = env(json!({
        "check_command": cmd,
        "rerun_checks_before_merge": "always",
    })) else {
        return;
    };
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.idle();
    to_review(&e, 1, "b.txt", "b\n");
    std::fs::write(&flag_file, "x").unwrap();
    let before = base_sha(&e);
    e.eng.approve(P, 1).unwrap();
    e.eng.idle();
    let d = e.eng.detail(P, 1).unwrap();
    assert_eq!(d.ticket.state, TicketState::InProgress);
    assert_eq!(d.checks.len(), 2, "submit run + pre-merge run");
    assert_eq!(base_sha(&e), before);
    assert!(prompts(&e).len() >= 2, "checks_failed prompt sent");
    // Fixed: resubmit, approve, merged.
    std::fs::remove_file(&flag_file).unwrap();
    work(&e, 1, "c.txt", "c\n");
    e.eng.input(P, 1, submit()).unwrap();
    e.eng.idle();
    e.eng.approve(P, 1).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Done);
}

fn checked_sha(e: &Env, run: i64) -> Option<String> {
    e.eng.with_db(|db| db.checked_sha(run)).unwrap()
}

#[test]
fn a_passed_check_records_its_commit() {
    let Some(e) = started(json!({"check_command": "true"})) else {
        return;
    };
    to_review(&e, 1, "b.txt", "b\n");
    let run = e.eng.detail(P, 1).unwrap().run.unwrap();
    let head = git::rev(&run.worktree_path, "HEAD").unwrap();
    assert_eq!(checked_sha(&e, run.id), Some(head));
}

#[test]
fn a_failed_check_records_nothing() {
    let Some(e) = started(json!({"check_command": "false"})) else {
        return;
    };
    work(&e, 1, "b.txt", "b\n");
    e.eng.input(P, 1, submit()).unwrap();
    e.eng.idle();
    let run = e.eng.detail(P, 1).unwrap().run.unwrap();
    assert_eq!(e.eng.detail(P, 1).unwrap().checks.len(), 1);
    assert_eq!(checked_sha(&e, run.id), None);
}

#[test]
fn reviewed_sha_set_on_send_back() {
    let Some(e) = env(json!({})) else { return };
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.idle();
    to_review(&e, 1, "b.txt", "b\n");
    // First review: no baseline yet.
    assert_eq!(e.eng.detail(P, 1).unwrap().run.unwrap().reviewed_sha, None);
    let run = e.eng.detail(P, 1).unwrap().run.unwrap();
    let tip = git::rev(&e.repo_path, &run.branch).unwrap();
    e.eng
        .input(
            P,
            1,
            Input::SendBack {
                notes: "more".into(),
            },
        )
        .unwrap();
    assert_eq!(
        e.eng.detail(P, 1).unwrap().run.unwrap().reviewed_sha,
        Some(tip.clone())
    );
    // Work continues; a second review does not move the baseline.
    to_review(&e, 1, "c.txt", "c\n");
    assert_eq!(
        e.eng.detail(P, 1).unwrap().run.unwrap().reviewed_sha,
        Some(tip)
    );
}

#[test]
fn notify_carries_the_runs_agent_id() {
    let Some(e) = env(json!({})) else { return };
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.idle();
    to_review(&e, 1, "b.txt", "b\n");
    assert!(e.host.calls().contains(&HostCall::Notify {
        id: 1,
        agent: Some("agent-1".into()),
        state: TicketState::Review
    }));
}

#[test]
fn resubmit_clears_behind_base_only_when_branch_contains_base() {
    let Some(e) = env(json!({})) else { return };
    e.eng.create(P, nt("one", false)).unwrap();
    e.eng.create(P, nt("two", false)).unwrap();
    e.eng.idle();
    to_review(&e, 1, "x.txt", "x\n");
    work(&e, 2, "y.txt", "y\n");
    e.eng.approve(P, 1).unwrap();
    e.eng.idle();
    assert!(state(&e, 2).behind_base);
    // Resubmit without rebasing: still behind.
    e.eng.input(P, 2, submit()).unwrap();
    e.eng.idle();
    let t = state(&e, 2);
    assert_eq!(t.state, TicketState::Review);
    assert!(t.behind_base, "branch still lacks base");
    // Rebase onto base, back to work, resubmit: flag clears.
    e.eng
        .input(P, 2, Input::SendBack { notes: "go".into() })
        .unwrap();
    let run = e.eng.detail(P, 2).unwrap().run.unwrap();
    run_git(&run.worktree_path, &["rebase", "-q", "main"]);
    e.eng.input(P, 2, submit()).unwrap();
    e.eng.idle();
    let t = state(&e, 2);
    assert_eq!(t.state, TicketState::Review);
    assert!(!t.behind_base);
}

#[test]
fn run_exists_before_the_first_prompt() {
    let Some(e) = env(json!({})) else { return };
    let seen: Arc<std::sync::Mutex<Vec<bool>>> = Arc::default();
    let (eng, rec) = (e.eng.clone(), seen.clone());
    *e.host.on_prompt.lock().unwrap() = Some(Box::new(move |agent| {
        let has_run = eng.with_db(|db| db.run_by_agent(agent).unwrap().is_some());
        rec.lock().unwrap().push(has_run);
    }));
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.idle();
    assert_eq!(*seen.lock().unwrap(), [true], "first prompt saw its run");
}

// ---- Fix round 1: merges are serialized per repo ----

#[test]
fn base_moving_during_checks_catches_up_again_and_lands() {
    // T-2's pre-merge checks are slow (a marker file in its branch); T-1 merges meanwhile.
    // The sleep is T-1's window to merge, so keep it wide enough for a loaded machine.
    // Checks run one at a time, so T-1 must not re-run any before its merge.
    let Some(e) = env(json!({"check_command": "true", "rerun_checks_before_merge": "never"}))
    else {
        return;
    };
    e.eng.create(P, nt("one", false)).unwrap();
    e.eng.idle();
    let slow = json!({
        "check_command": "test ! -f slow || sleep 2",
        "rerun_checks_before_merge": "always",
    });
    e.eng
        .with_db(|db| config::save_override(db, Some(P), &slow))
        .unwrap();
    e.eng.create(P, nt("two", false)).unwrap();
    e.eng.idle();
    let a2 = agent_of(&e, 2);
    let run2 = e.eng.detail(P, 2).unwrap().run.unwrap().id;
    to_review(&e, 1, "x.txt", "x\n");
    to_review(&e, 2, "slow", "y\n");
    e.eng.approve(P, 2).unwrap(); // up to date: no catch-up yet, checks start
    e.eng.approve(P, 1).unwrap();
    wait_until("T-1 to merge while T-2 checks", || {
        state(&e, 1).state == TicketState::Done
    });
    e.eng.idle();
    // Inside the lock T-2 saw the moved base, caught up again and re-checked.
    // (A finished ticket has no active run, so read the run's checks directly.)
    assert_eq!(state(&e, 2).state, TicketState::Done);
    let checks = e.eng.with_db(|db| db.checks(run2)).unwrap();
    assert_eq!(checks.len(), 3, "submit + pre-merge + after catching up");
    assert_eq!(agent_prompts(&e, &a2).len(), 1, "no agent turn");
    assert!(e.repo_path.join("x.txt").exists() && e.repo_path.join("slow").exists());
}

#[test]
fn simultaneous_approves_both_land() {
    let Some(e) = env(json!({})) else { return };
    e.eng.create(P, nt("one", false)).unwrap();
    e.eng.create(P, nt("two", false)).unwrap();
    e.eng.idle();
    to_review(&e, 1, "x.txt", "x\n");
    to_review(&e, 2, "y.txt", "y\n");
    let barrier = std::sync::Barrier::new(2);
    std::thread::scope(|s| {
        for id in [1, 2] {
            let (eng, b) = (&e.eng, &barrier);
            s.spawn(move || {
                b.wait();
                let _ = eng.approve(P, id);
            });
        }
    });
    e.eng.idle();
    // Whoever lost the race is sent to rebase; finish it the way the agent would.
    for id in [1, 2] {
        if state(&e, id).state == TicketState::Done {
            continue;
        }
        let run = e.eng.detail(P, id).unwrap().run.unwrap();
        run_git(&run.worktree_path, &["rebase", "-q", "main"]);
        if state(&e, id).state == TicketState::Review {
            e.eng
                .input(P, id, Input::SendBack { notes: "r".into() })
                .unwrap();
        }
        e.eng.input(P, id, submit()).unwrap();
        e.eng.idle();
        e.eng.approve(P, id).unwrap();
        e.eng.idle();
    }
    assert_eq!(state(&e, 1).state, TicketState::Done);
    assert_eq!(state(&e, 2).state, TicketState::Done);
    assert!(e.repo_path.join("x.txt").exists() && e.repo_path.join("y.txt").exists());
    let merges = Command::new("git")
        .arg("-C")
        .arg(&e.repo_path)
        .args(["log", "--merges", "--format=%s", "main"])
        .output()
        .unwrap();
    let merges = String::from_utf8_lossy(&merges.stdout).to_string();
    assert!(
        merges.contains("T-1: one") && merges.contains("T-2: two"),
        "{merges}"
    );
}

#[test]
fn merge_worker_error_does_not_stick() {
    let Some(e) = env(json!({})) else { return };
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.idle();
    to_review(&e, 1, "b.txt", "b\n");
    *e.host.project_dir.lock().unwrap() = None;
    e.eng.approve(P, 1).unwrap();
    e.eng.idle();
    let t = state(&e, 1);
    assert_eq!(t.state, TicketState::Blocked);
    assert_eq!(t.sub_status, None);
    assert!(t.blocked_reason.unwrap().starts_with("error: "));
}

// ---- Task 10: restart reconcile and notifications ----

fn started(cfg: Value) -> Option<Env> {
    let e = env(cfg)?;
    e.eng.create(P, nt("Add widget", false)).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
    Some(e)
}

/// Force a ticket's sub_status as a crash mid-effect would have left it.
fn leave_sub_status(e: &Env, id: u32, sub: &str) {
    e.eng
        .with_db(|db| {
            db.transition(P, id, |t| {
                t.sub_status = Some(sub.to_string());
                Ok(vec![])
            })
        })
        .unwrap();
}

#[test]
fn reconcile_marks_dead_runs_blocked() {
    let Some(e) = started(json!({})) else { return };
    e.host.mark_dead("agent-1");
    e.eng.reconcile_all();
    let t = state(&e, 1);
    assert_eq!(t.state, TicketState::Blocked);
    assert!(
        t.blocked_reason.unwrap().contains("hmux restarted"),
        "reason names the restart"
    );
}

#[test]
fn reconcile_leaves_live_runs_alone() {
    let Some(e) = started(json!({})) else { return };
    let before = e.host.calls().len();
    e.eng.reconcile_all();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
    assert!(!e.host.calls()[before..]
        .iter()
        .any(|c| matches!(c, HostCall::Prompt { .. } | HostCall::SetModel { .. })));
}

/// The picks a run of `agent-1` or another worker on the stronger model gets back.
fn escalated_picks(agent: &str, mode: &str, effort: Option<&str>) -> HostCall {
    HostCall::RestorePicks {
        agent: agent.into(),
        mode: mode.into(),
        model: Some(config::BoardConfig::default().advisor_model),
        effort: effort.map(String::from),
    }
}

fn escalate_cfg() -> Value {
    json!({"reviewer_enabled": true, "advisor_enabled": true, "max_concurrent": 2})
}

#[test]
fn a_restart_gives_an_escalated_run_its_picks_back_before_its_tab_resumes() {
    let Some(e) = started(json!({"on_restart": "auto_resume", "advisor_enabled": true,
        "permission_mode": "accept_edits", "effort": "high"}))
    else {
        return;
    };
    e.eng
        .with_db(|db| {
            let mut run = db.active_run(P, 1)?.expect("run");
            let mut cfg: Value = serde_json::from_str(&run.config_json)?;
            cfg["model"] = json!(config::BoardConfig::default().advisor_model);
            run.config_json = cfg.to_string();
            db.update_run(&run)
        })
        .unwrap();
    e.host.mark_dead("agent-1");
    let before = e.host.calls().len();
    e.eng.reconcile_all();
    e.eng.idle();
    let calls = e.host.calls()[before..].to_vec();
    let at = |want: &HostCall| calls.iter().position(|c| c == want);
    let restored = at(&escalated_picks("agent-1", "acceptEdits", Some("high")));
    let resumed = at(&HostCall::Resume("agent-1".into()));
    assert!(restored.is_some() && resumed.is_some(), "{calls:?}");
    assert!(restored < resumed, "{calls:?}");
}

#[test]
fn a_restart_restores_picks_for_blocked_and_reviewed_tickets_too() {
    let Some((e, _reviewer)) = reviewing(escalate_cfg()) else {
        return;
    };
    e.eng.create(P, nt("Second", false)).unwrap();
    e.eng.idle();
    e.eng
        .with_db(|db| {
            db.transition(P, 2, |t| {
                t.state = TicketState::Blocked;
                Ok(vec![])
            })
        })
        .unwrap();
    let workers: Vec<String> = [1, 2]
        .iter()
        .map(|&id| {
            e.eng
                .with_db(|db| db.active_run(P, id))
                .unwrap()
                .expect("run")
                .agent_id
        })
        .collect();
    e.host.mark_dead(&workers[0]);
    let before = e.host.calls().len();
    e.eng.reconcile_all();
    e.eng.idle();
    let calls = e.host.calls()[before..].to_vec();
    for worker in &workers {
        assert!(
            calls
                .iter()
                .any(|c| matches!(c, HostCall::RestorePicks { agent, .. } if agent == worker)),
            "{worker}: {calls:?}"
        );
    }
}

#[test]
fn a_send_back_after_a_restart_moves_the_worker_and_the_next_restart_keeps_it() {
    let Some((e, _reviewer)) = reviewing(escalate_cfg()) else {
        return;
    };
    let strong = config::BoardConfig::default().advisor_model;
    let worker = e
        .eng
        .with_db(|db| db.active_run(P, 1))
        .unwrap()
        .expect("run")
        .agent_id;
    e.host.mark_dead(&worker);
    e.eng.reconcile_all();
    e.eng.idle();
    let before = e.host.calls().len();
    e.eng
        .input(
            P,
            1,
            Input::ReviewSendBack {
                notes: "add a test".into(),
            },
        )
        .unwrap();
    e.eng.idle();
    let calls = e.host.calls()[before..].to_vec();
    let moved = calls.iter().position(|c| {
        *c == HostCall::SetModel {
            agent: worker.clone(),
            model: strong.clone(),
        }
    });
    let prompted = calls
        .iter()
        .position(|c| matches!(c, HostCall::Prompt { agent, .. } if *agent == worker));
    assert!(moved.is_some() && prompted.is_some(), "{calls:?}");
    assert!(moved < prompted, "{calls:?}");
    let kinds: Vec<String> = e
        .eng
        .detail(P, 1)
        .unwrap()
        .events
        .iter()
        .map(|h| h.kind.clone())
        .collect();
    assert!(
        kinds.contains(&"advisor_escalated".to_string()),
        "{kinds:?}"
    );
    assert!(
        !kinds.contains(&"advisor_escalation_failed".to_string()),
        "{kinds:?}"
    );
    let before = e.host.calls().len();
    e.eng.reconcile_all();
    e.eng.idle();
    assert!(e.host.calls()[before..].iter().any(|c| matches!(c,
        HostCall::RestorePicks { agent, model, .. }
            if *agent == worker && model.as_ref() == Some(&strong))));
}

#[test]
fn reconcile_auto_resume() {
    let Some(e) = started(json!({"on_restart": "auto_resume"})) else {
        return;
    };
    e.host.mark_dead("agent-1");
    e.eng.reconcile_all();
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
    use crate::tickets::host::TicketHost;
    assert!(e.host.tab_alive("agent-1"), "tab resumed");
}

#[test]
fn a_ticket_goes_on_after_tmux_died_even_when_restarts_block() {
    let Some(e) = started(json!({"on_restart": "block"})) else {
        return;
    };
    e.host.mark_dead("agent-1");
    e.host
        .tmux_died
        .store(true, std::sync::atomic::Ordering::SeqCst);
    e.eng.reconcile_all();
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
}

#[test]
fn only_an_agent_whose_ticket_waits_for_nothing_is_at_work() {
    let Some(e) = started(json!({})) else { return };
    assert_eq!(e.eng.agents_at_work(), ["agent-1"]);
    leave_sub_status(&e, 1, "running checks");
    assert!(e.eng.agents_at_work().is_empty(), "its checks run");
    leave_sub_status(&e, 1, "integrating");
    assert_eq!(e.eng.agents_at_work(), ["agent-1"]);
    let ask = Input::Ask {
        question: "Blue?".into(),
        detail: None,
        file: None,
        approval: false,
        level: None,
        must_ask_reason: None,
        options: vec![],
    };
    e.eng.input(P, 1, ask).unwrap();
    assert!(e.eng.agents_at_work().is_empty(), "it waits for the owner");
}

#[test]
fn reconcile_missing_worktree() {
    let Some(e) = started(json!({})) else { return };
    let run = e.eng.detail(P, 1).unwrap().run.unwrap();
    std::fs::remove_dir_all(&run.worktree_path).unwrap();
    e.eng.reconcile_all();
    let t = state(&e, 1);
    assert_eq!(t.state, TicketState::Blocked);
    assert!(t.blocked_reason.unwrap().contains("worktree missing"));
}

#[test]
fn review_survives_restart() {
    let Some(e) = started(json!({})) else { return };
    to_review(&e, 1, "b.txt", "b\n");
    e.host.mark_dead("agent-1");
    e.eng.reconcile_all();
    assert_eq!(state(&e, 1).state, TicketState::Review);
}

#[test]
fn blocked_raises_needs_you() {
    let Some(e) = started(json!({})) else { return };
    e.eng
        .on_agent_event("agent-1", AgentEvent::Exited { error: None });
    assert_eq!(state(&e, 1).state, TicketState::Blocked);
    let calls = e.host.calls();
    assert!(calls.contains(&HostCall::NeedsYou {
        agent: "agent-1".into(),
        on: true
    }));
    assert!(calls.contains(&HostCall::Notify {
        id: 1,
        agent: Some("agent-1".into()),
        state: TicketState::Blocked
    }));
    e.eng.input(P, 1, Input::Resume { note: None }).unwrap();
    assert!(e.host.calls().contains(&HostCall::NeedsYou {
        agent: "agent-1".into(),
        on: false
    }));
}

#[test]
fn reconcile_notifies_when_it_blocks() {
    let Some(e) = started(json!({})) else { return };
    e.host.mark_dead("agent-1");
    e.eng.reconcile_all();
    let calls = e.host.calls();
    assert!(calls.contains(&HostCall::NeedsYou {
        agent: "agent-1".into(),
        on: true
    }));
    assert!(calls.contains(&HostCall::Notify {
        id: 1,
        agent: Some("agent-1".into()),
        state: TicketState::Blocked
    }));
}

#[test]
fn reconcile_resumes_interrupted_merge() {
    let Some(e) = started(json!({})) else { return };
    to_review(&e, 1, "b.txt", "b\n");
    leave_sub_status(&e, 1, "merging");
    e.eng.reconcile_all();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Done);
    assert!(e.repo_path.join("b.txt").exists(), "merged into base");
}

#[test]
fn reconcile_interrupted_merge_already_landed() {
    let Some(e) = started(json!({})) else { return };
    to_review(&e, 1, "b.txt", "b\n");
    let run = e.eng.detail(P, 1).unwrap().run.unwrap();
    run_git(
        &e.repo_path,
        &["merge", "-q", "--no-ff", "-m", "m", &run.branch],
    );
    leave_sub_status(&e, 1, "merging");
    e.eng.reconcile_all();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Done);
    // The merge the restart found is recorded as the base's tip.
    assert_eq!(state(&e, 1).merge_sha, Some(base_sha(&e)));
}

#[test]
fn reconcile_interrupted_checks() {
    let Some(e) = started(json!({"check_command": "true"})) else {
        return;
    };
    work(&e, 1, "w.txt", "w\n");
    leave_sub_status(&e, 1, "running checks");
    e.eng.reconcile_all();
    let t = state(&e, 1);
    assert_eq!(t.state, TicketState::Blocked);
    assert!(t.sub_status.is_none());
    assert!(t
        .blocked_reason
        .unwrap()
        .contains("hmux restarted during checks"));
    assert_eq!(e.eng.checks_of(P, 1), None);
}

#[test]
fn reconcile_interrupted_checks_auto_resume_resubmits() {
    // The turn is free, and then held by another run.
    for held in [false, true] {
        let Some(e) = started(json!({"check_command": "sleep 1", "on_restart": "auto_resume"}))
        else {
            return;
        };
        work(&e, 1, "w.txt", "w\n");
        leave_sub_status(&e, 1, "running checks");
        let slot = held.then(|| crate::tickets::checks::slot("a test", || true));
        e.eng.reconcile_all();
        if held {
            wait_until("waiting again", || is(&e, 1, ChecksState::Waiting));
        }
        drop(slot);
        wait_until("running again", || is(&e, 1, ChecksState::Running));
        e.eng.idle();
        assert_eq!(state(&e, 1).state, TicketState::Review);
    }
}

#[test]
fn reconcile_sweeps_orphan_worktree() {
    let Some(e) = env(json!({})) else { return };
    e.eng.create(P, nt("held", true)).unwrap(); // T-1 stays in Backlog
    e.eng.create(P, nt("live", false)).unwrap(); // T-2 runs
    e.eng.idle();
    let root = e.host.worktree_root.clone();
    let orphan = crate::acp_runtime::worktree::create_from(
        &e.repo_path,
        &root,
        "hmux/t-1-held",
        "HEAD",
        &e.repo_path,
    )
    .unwrap();
    let foreign = crate::acp_runtime::worktree::create_from(
        &e.repo_path,
        &root,
        "feature/other",
        "HEAD",
        &e.repo_path,
    )
    .unwrap();
    let live = e.eng.detail(P, 2).unwrap().run.unwrap();
    e.eng.reconcile_all();
    assert!(!orphan.path.exists(), "orphan dir removed");
    assert!(!branch_exists(&e, &orphan.branch), "orphan branch removed");
    assert!(foreign.path.exists(), "non-ticket worktree kept");
    assert!(live.worktree_path.exists(), "live run kept");
    assert_eq!(state(&e, 2).state, TicketState::InProgress);
}

// ---- Task 10 fix round 1 ----

fn held_with_orphan(cfg: Value) -> Option<(Env, hmux_core::store::AgentWorktree)> {
    let e = env(cfg)?;
    e.eng.create(P, nt("held", true)).unwrap(); // T-1 stays in Backlog
    e.eng.idle();
    let wt = crate::acp_runtime::worktree::create_from(
        &e.repo_path,
        &e.host.worktree_root,
        "hmux/t-1-held",
        "HEAD",
        &e.repo_path,
    )
    .unwrap();
    Some((e, wt))
}

#[test]
fn sweep_keeps_dirty_worktree() {
    let Some((e, wt)) = held_with_orphan(json!({})) else {
        return;
    };
    std::fs::write(wt.path.join("a.txt"), "edited\n").unwrap();
    e.eng.reconcile_all();
    assert!(wt.path.exists(), "uncommitted work kept");
    assert!(branch_exists(&e, &wt.branch));
}

#[test]
fn sweep_keeps_unmerged_commits() {
    let Some((e, wt)) = held_with_orphan(json!({})) else {
        return;
    };
    std::fs::write(wt.path.join("new.txt"), "n\n").unwrap();
    run_git(&wt.path, &["add", "."]);
    run_git(&wt.path, &["commit", "-q", "-m", "unmerged"]);
    e.eng.reconcile_all();
    assert!(wt.path.exists(), "unmerged commits kept");
    assert!(branch_exists(&e, &wt.branch));
}

#[test]
fn sweep_keeps_branch_when_delete_branch_off() {
    let Some(e) = started(json!({"delete_branch_on_merge": false})) else {
        return;
    };
    let run = e.eng.detail(P, 1).unwrap().run.unwrap();
    to_review(&e, 1, "b.txt", "b\n");
    e.eng.approve(P, 1).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Done);
    assert!(branch_exists(&e, &run.branch), "branch kept after merge");
    // Leave a clean checkout of the kept branch behind, as a crash would.
    run_git(
        &e.repo_path,
        &[
            "worktree",
            "add",
            "-q",
            run.worktree_path.to_str().unwrap(),
            &run.branch,
        ],
    );
    e.eng.reconcile_all();
    assert!(!run.worktree_path.exists(), "clean worktree removed");
    assert!(
        branch_exists(&e, &run.branch),
        "kept branch survives the sweep"
    );
}

#[test]
fn reconcile_skips_ticket_started_concurrently() {
    let Some(e) = env(json!({"auto_start": false})) else {
        return;
    };
    e.eng.create(P, nt("racing", false)).unwrap();
    e.eng
        .with_db(|db| {
            db.transition(P, 1, |t| {
                t.state = TicketState::InProgress;
                Ok(vec![])
            })
        })
        .unwrap();
    // The scheduler holds `sched` while it starts a ticket; reconcile must wait
    // for it and then see the run the start produced.
    let guard = lock(&e.eng.inner.sched);
    let eng = e.eng.clone();
    let h = std::thread::spawn(move || eng.reconcile_all());
    std::thread::sleep(Duration::from_millis(200));
    let run = crate::tickets::Run {
        id: 0,
        ticket_id: 1,
        project_id: P.into(),
        agent_id: "agent-x".into(),
        branch: "hmux/t-1-racing".into(),
        worktree_path: e.repo_path.clone(),
        base_sha: base_sha(&e),
        config_json: serde_json::to_string(&config::BoardConfig::default()).unwrap(),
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
    e.eng.with_db(|db| db.insert_run(&run)).unwrap();
    drop(guard);
    h.join().unwrap();
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
}

#[test]
fn owner_message_resumes_blocked_ticket_without_extra_prompt() {
    let Some(e) = started(json!({})) else { return };
    e.eng
        .on_agent_event("agent-1", AgentEvent::Exited { error: None });
    assert_eq!(state(&e, 1).state, TicketState::Blocked);
    let before = prompts(&e).len();
    e.eng.on_owner_message("agent-1", "keep going");
    let t = state(&e, 1);
    assert_eq!(t.state, TicketState::InProgress);
    assert_eq!(prompts(&e).len(), before, "engine must not prompt");
    assert!(e.host.calls().contains(&HostCall::NeedsYou {
        agent: "agent-1".into(),
        on: false
    }));
}

#[test]
fn owner_message_in_free_words_leaves_the_question_open() {
    let Some(e) = started(json!({})) else { return };
    e.eng
        .input(
            P,
            1,
            Input::Ask {
                question: "which db?".into(),
                detail: None,
                file: None,
                approval: false,
                level: None,
                must_ask_reason: None,
                options: vec![],
            },
        )
        .unwrap();
    assert_eq!(state(&e, 1).state, TicketState::Blocked);
    e.eng.on_owner_message("agent-1", "postgres");
    assert_eq!(state(&e, 1).state, TicketState::Blocked);
    let d = e.eng.detail(P, 1).unwrap();
    assert!(d.events.iter().any(|ev| ev.kind == "owner_message"));
}

#[test]
fn owner_message_ignored_unless_blocked_or_not_a_ticket() {
    let Some(e) = started(json!({})) else { return };
    e.eng.on_owner_message("agent-1", "hi");
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
    e.eng.on_owner_message("not-a-ticket-tab", "hi");
}

#[test]
fn resume_with_note_prompts_the_agent() {
    let Some(e) = started(json!({})) else { return };
    e.eng
        .on_agent_event("agent-1", AgentEvent::Exited { error: None });
    e.eng
        .input(
            P,
            1,
            Input::Resume {
                note: Some("try again".into()),
            },
        )
        .unwrap();
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
    assert!(prompts(&e).iter().any(|p| p.contains("try again")));
}

#[test]
fn owner_stop_and_tab_close_block_the_ticket() {
    let Some(e) = started(json!({})) else { return };
    e.eng.on_agent_event("agent-1", AgentEvent::OwnerStopped);
    let t = state(&e, 1);
    assert_eq!(t.state, TicketState::Blocked);
    assert!(t.blocked_reason.unwrap().contains("stopped by you"));

    let Some(e) = started(json!({})) else { return };
    e.eng.on_agent_event(
        "agent-1",
        AgentEvent::Exited {
            error: Some("tab closed".into()),
        },
    );
    let t = state(&e, 1);
    assert_eq!(t.state, TicketState::Blocked);
    assert!(t.blocked_reason.unwrap().contains("tab closed"));
}

#[test]
fn worktree_root_setting_is_honoured() {
    let custom = tempfile::tempdir().unwrap();
    let custom_path = custom.path().canonicalize().unwrap();
    let Some(e) = started(json!({"worktree_root": custom_path.to_str().unwrap()})) else {
        return;
    };
    let run = e.eng.detail(P, 1).unwrap().run.unwrap();
    assert!(
        run.worktree_path.starts_with(&custom_path),
        "{:?} not under {custom_path:?}",
        run.worktree_path
    );
    assert!(!run.worktree_path.starts_with(&e.host.worktree_root));
}

// ---- starts_after: a ticket that waits for its parent to be Done ----

fn waiting(title: &str, parent: u32) -> NewTicket {
    let mut t = nt(title, false);
    t.starts_after = vec![crate::tickets::Wait::Ticket(parent)];
    t
}

/// T-1 running, T-2 waiting on it.
fn parent_and_child(e: &Env) {
    e.eng.create(P, nt("parent", false)).unwrap();
    e.eng.create(P, waiting("child", 1)).unwrap();
    e.eng.idle();
    assert_eq!(state(e, 1).state, TicketState::InProgress);
    assert_eq!(state(e, 2).state, TicketState::Backlog);
}

#[test]
fn waiting_ticket_is_not_auto_started() {
    let Some(e) = env(json!({"max_concurrent": 3})) else {
        return;
    };
    parent_and_child(&e);
    e.eng.schedule(P);
    e.eng.idle();
    assert_eq!(state(&e, 2).state, TicketState::Backlog);
}

#[test]
fn starts_only_when_both_tickets_are_done() {
    let Some(e) = env(json!({"max_concurrent": 3})) else {
        return;
    };
    e.eng.create(P, nt("one", false)).unwrap();
    e.eng.create(P, nt("two", false)).unwrap();
    let mut both = waiting("child", 1);
    both.starts_after.push(crate::tickets::Wait::Ticket(2));
    e.eng.create(P, both).unwrap();
    e.eng.idle();
    to_review(&e, 1, "one.txt", "1\n");
    e.eng.approve(P, 1).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 3).state, TicketState::Backlog, "one of two");
    to_review(&e, 2, "two.txt", "2\n");
    e.eng.approve(P, 2).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 3).state, TicketState::InProgress);
}

#[test]
fn child_starts_when_parent_is_merged() {
    let Some(e) = env(json!({"max_concurrent": 3})) else {
        return;
    };
    parent_and_child(&e);
    to_review(&e, 1, "b.txt", "b\n");
    assert_eq!(
        state(&e, 2).state,
        TicketState::Backlog,
        "review still waits"
    );
    e.eng.approve(P, 1).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Done);
    assert_eq!(state(&e, 2).state, TicketState::InProgress);
    // Branched after the merge: the parent's change is in the child's tree.
    let run = e.eng.detail(P, 2).unwrap().run.unwrap();
    assert!(run.worktree_path.join("b.txt").exists());
}

#[test]
fn child_keeps_waiting_while_parent_is_blocked_review_or_reset() {
    let Some(e) = env(json!({"max_concurrent": 3})) else {
        return;
    };
    parent_and_child(&e);
    e.eng
        .with_db(|db| {
            db.transition(P, 1, |t| {
                t.state = TicketState::Blocked;
                Ok(vec![])
            })
        })
        .unwrap();
    e.eng.schedule(P);
    e.eng.idle();
    assert_eq!(state(&e, 2).state, TicketState::Backlog, "blocked parent");
    e.eng.input(P, 1, Input::ResetToBacklog).unwrap();
    e.eng.idle();
    assert_eq!(
        state(&e, 1).state,
        TicketState::InProgress,
        "parent restarted"
    );
    assert_eq!(state(&e, 2).state, TicketState::Backlog, "reset parent");
    to_review(&e, 1, "b.txt", "b\n");
    e.eng.schedule(P);
    assert_eq!(state(&e, 2).state, TicketState::Backlog, "review parent");
}

#[test]
fn deleted_or_archived_done_parent_releases_child() {
    let Some(e) = env(json!({"max_concurrent": 3})) else {
        return;
    };
    // Deleted parent.
    parent_and_child(&e);
    e.eng.delete(P, 1).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 2).state, TicketState::InProgress);
    // Archived Done parent.
    e.eng.create(P, nt("parent b", false)).unwrap();
    e.eng.create(P, waiting("child b", 3)).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 4).state, TicketState::Backlog);
    to_review(&e, 3, "c.txt", "c\n");
    e.eng.approve(P, 3).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 4).state, TicketState::InProgress);
    // And archiving after the fact keeps it released (no longer listed).
    e.eng.archive_done(P).unwrap();
    e.eng.schedule(P);
    assert_eq!(state(&e, 4).state, TicketState::InProgress);
}

#[test]
fn archived_done_parent_releases_a_still_waiting_child() {
    let Some(e) = env(json!({"max_concurrent": 1})) else {
        return;
    };
    e.eng.create(P, nt("parent", false)).unwrap();
    e.eng.idle();
    to_review(&e, 1, "b.txt", "b\n");
    // Child created while the parent is in Review, with no free slot... then
    // the parent merges and is archived before the child could start.
    e.eng.create(P, waiting("child", 1)).unwrap();
    e.eng.approve(P, 1).unwrap();
    e.eng.idle();
    e.eng.archive_done(P).unwrap();
    e.eng.schedule(P);
    e.eng.idle();
    assert_eq!(state(&e, 2).state, TicketState::InProgress);
}

#[test]
fn waiting_ticket_does_not_block_others() {
    let Some(e) = env(json!({"max_concurrent": 2})) else {
        return;
    };
    e.eng.create(P, nt("parent", false)).unwrap();
    e.eng.create(P, waiting("child", 1)).unwrap();
    e.eng.create(P, nt("other", false)).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
    assert_eq!(state(&e, 2).state, TicketState::Backlog);
    assert_eq!(state(&e, 3).state, TicketState::InProgress);
}

#[test]
fn waiting_ticket_does_not_use_a_slot() {
    let Some(e) = env(json!({"max_concurrent": 2})) else {
        return;
    };
    parent_and_child(&e);
    // One running, one waiting: the second slot is still free.
    e.eng.create(P, nt("other", false)).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 3).state, TicketState::InProgress);
}

#[test]
fn manual_start_overrides_and_clears_the_wait() {
    let Some(e) = env(json!({"max_concurrent": 3})) else {
        return;
    };
    parent_and_child(&e);
    crate::tickets::commands::ticket_start(&e.eng, P, 2).unwrap();
    e.eng.idle();
    let d = e.eng.detail(P, 2).unwrap();
    assert_eq!(d.ticket.state, TicketState::InProgress);
    assert_eq!(d.ticket.starts_after, []);
    assert!(d.events.iter().any(|ev| ev.kind == "start_after_cleared"));
}

#[test]
fn proposed_waiting_ticket_stays_parked_after_parent_done() {
    let Some(e) = env(json!({"max_concurrent": 3})) else {
        return;
    };
    e.eng.create(P, nt("parent", false)).unwrap();
    let mut c = waiting("child", 1);
    c.proposed = true;
    e.eng.create(P, c).unwrap();
    e.eng.idle();
    to_review(&e, 1, "b.txt", "b\n");
    e.eng.approve(P, 1).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Done);
    assert_eq!(state(&e, 2).state, TicketState::Backlog);
}

// ---- T-51: every start obeys max_concurrent ----

/// Three parked (proposed) tickets; the first two are started by hand.
fn full_board(cfg: Value) -> Option<Env> {
    let e = env(cfg)?;
    for n in 1..=3 {
        e.eng.create(P, nt(&format!("job {n}"), true)).unwrap();
    }
    for id in [1, 2] {
        assert_eq!(
            crate::tickets::commands::ticket_start(&e.eng, P, id).unwrap(),
            StartOutcome::Started
        );
    }
    e.eng.idle();
    Some(e)
}

fn queued(e: &Env) -> StartOutcome {
    let out = crate::tickets::commands::ticket_start(&e.eng, P, 3).unwrap();
    e.eng.idle();
    out
}

#[test]
fn manual_start_on_a_full_board_queues() {
    let Some(e) = full_board(json!({"max_concurrent": 2})) else {
        return;
    };
    assert_eq!(
        queued(&e),
        StartOutcome::Queued("Waiting for a free slot (2 of 2 running)".into())
    );
    let t = state(&e, 3);
    assert_eq!(t.state, TicketState::Backlog);
    assert!(!t.proposed, "queued ticket is released to the scheduler");
}

#[test]
fn queued_ticket_starts_when_a_slot_frees() {
    for free in ["review", "blocked", "done"] {
        let Some(e) = full_board(json!({"max_concurrent": 2})) else {
            return;
        };
        queued(&e);
        match free {
            "review" => {
                e.eng.input(P, 1, submit()).unwrap();
            }
            "blocked" => e.eng.on_agent_event("agent-1", AgentEvent::OwnerStopped),
            _ => {
                to_review(&e, 1, "b.txt", "b\n");
                e.eng.approve(P, 1).unwrap();
            }
        }
        e.eng.idle();
        assert_eq!(state(&e, 3).state, TicketState::InProgress, "after {free}");
    }
}

#[test]
fn max_concurrent_change_applies_to_next_start() {
    let Some(e) = full_board(json!({"max_concurrent": 2})) else {
        return;
    };
    crate::tickets::commands::board_config_set(&e.eng, Some(P), &json!({"max_concurrent": 3}))
        .unwrap();
    assert_eq!(queued(&e), StartOutcome::Started);
    assert_eq!(state(&e, 3).state, TicketState::InProgress);
}

#[test]
fn lowered_limit_queues_manual_start() {
    let Some(e) = env(json!({"max_concurrent": 3})) else {
        return;
    };
    e.eng.create(P, nt("a", true)).unwrap();
    e.eng.create(P, nt("b", true)).unwrap();
    crate::tickets::commands::ticket_start(&e.eng, P, 1).unwrap();
    crate::tickets::commands::board_config_set(&e.eng, Some(P), &json!({"max_concurrent": 1}))
        .unwrap();
    assert!(matches!(
        crate::tickets::commands::ticket_start(&e.eng, P, 2).unwrap(),
        StartOutcome::Queued(_)
    ));
    assert_eq!(state(&e, 2).state, TicketState::Backlog);
}

#[test]
fn resume_from_blocked_obeys_the_limit() {
    let Some(e) = full_board(json!({"max_concurrent": 2})) else {
        return;
    };
    wait_until("T-1 setup done", || state(&e, 1).sub_status.is_none());
    let a = e.eng.detail(P, 1).unwrap().run.unwrap().agent_id;
    e.eng.on_agent_event(&a, AgentEvent::OwnerStopped);
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Blocked);
    // Blocked frees the slot, so the queued ticket takes it...
    queued(&e);
    assert_eq!(state(&e, 3).state, TicketState::InProgress);
    // ...and the resume now has to wait.
    let err = crate::tickets::commands::ticket_resume(&e.eng, P, 1, None).unwrap_err();
    assert!(err.to_string().contains("2 of 2 running"), "{err}");
    assert_eq!(state(&e, 1).state, TicketState::Blocked);
}

#[test]
fn start_after_parent_obeys_the_limit() {
    let Some(e) = env(json!({"max_concurrent": 2})) else {
        return;
    };
    parent_and_child(&e);
    e.eng.create(P, nt("other", false)).unwrap();
    e.eng.idle();
    to_review(&e, 1, "b.txt", "b\n");
    e.eng.create(P, nt("filler", false)).unwrap();
    e.eng.idle();
    e.eng.approve(P, 1).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Done);
    assert_eq!(state(&e, 2).state, TicketState::Backlog, "board is full");
    let running = (1..=4)
        .filter(|i| state(&e, *i).state == TicketState::InProgress)
        .count();
    assert_eq!(running, 2);
    e.eng.input(P, 3, submit()).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 2).state, TicketState::InProgress);
}

#[test]
fn reconcile_never_starts_past_the_limit() {
    let Some(e) = env(json!({"max_concurrent": 2})) else {
        return;
    };
    for n in 1..=3 {
        e.eng.create(P, nt(&format!("job {n}"), false)).unwrap();
    }
    e.eng.idle();
    e.eng.reconcile_all();
    e.eng.idle();
    let running = (1..=3)
        .filter(|i| state(&e, *i).state == TicketState::InProgress)
        .count();
    assert_eq!(running, 2);
    assert_eq!(state(&e, 3).state, TicketState::Backlog);
}

#[test]
fn reset_then_restart_obeys_the_limit() {
    let Some(e) = full_board(json!({"max_concurrent": 2})) else {
        return;
    };
    // Reset frees the slot; the released T-1 is first in line and retakes it.
    e.eng.input(P, 1, Input::ResetToBacklog).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
    assert!(matches!(queued(&e), StartOutcome::Queued(_)));
    assert_eq!(state(&e, 3).state, TicketState::Backlog);
}

// ---- Reviewer agent ----

fn reviewer_cfg() -> Value {
    json!({"reviewer_enabled": true, "reviewer_model": "opus", "reviewer_effort": "high", "max_concurrent": 2})
}

fn reviewer_of(e: &Env, id: u32) -> Option<String> {
    e.eng
        .detail(P, id)
        .unwrap()
        .run
        .and_then(|r| r.review_agent_id)
}

fn reviewer_tabs(e: &Env) -> usize {
    e.host
        .calls()
        .iter()
        .filter(|c| matches!(c, HostCall::CreateReviewerTab { .. }))
        .count()
}

fn has_event(e: &Env, id: u32, kind: &str) -> bool {
    e.eng
        .detail(P, id)
        .unwrap()
        .events
        .iter()
        .any(|ev| ev.kind == kind)
}

/// A ticket in Review with its reviewer tab running; returns the tab id.
fn reviewing(cfg: Value) -> Option<(Env, String)> {
    let e = started(cfg)?;
    to_review(&e, 1, "b.txt", "b\n");
    let a = reviewer_of(&e, 1).expect("reviewer tab");
    Some((e, a))
}

#[test]
fn a_reviewer_is_at_work_until_its_verdict_and_the_ticket_agent_is_not() {
    let Some((e, reviewer)) = reviewing(reviewer_cfg()) else {
        return;
    };
    assert_eq!(e.eng.agents_at_work(), std::slice::from_ref(&reviewer));
    e.eng
        .on_agent_event(&reviewer, AgentEvent::Exited { error: None });
    assert!(e.eng.agents_at_work().is_empty(), "the review is over");
}

#[test]
fn reviewer_tab_starts_in_worktree_after_checks_pass() {
    let Some((e, agent)) = reviewing(reviewer_cfg()) else {
        return;
    };
    let t = state(&e, 1);
    assert_eq!(t.state, TicketState::Review);
    assert_eq!(t.sub_status.as_deref(), Some("reviewing"));
    let run = e.eng.detail(P, 1).unwrap().run.unwrap();
    let tab = e.host.calls().into_iter().find_map(|c| match c {
        HostCall::CreateReviewerTab {
            name,
            cwd,
            model,
            effort,
            parent,
        } => Some((name, cwd, model, effort, parent)),
        _ => None,
    });
    let (name, cwd, model, effort, parent) = tab.expect("reviewer tab created");
    assert_eq!(
        parent, run.agent_id,
        "reviewer attaches to the ticket agent's tab"
    );
    assert_eq!(name, "T-1 review");
    assert_eq!(cwd, run.worktree_path);
    assert_eq!(model.as_deref(), Some("opus"));
    assert_eq!(effort.as_deref(), Some("high"));
    let texts = agent_prompts(&e, &agent);
    assert_eq!(texts.len(), 1, "{texts:?}");
    assert!(texts[0].contains("Add widget"), "{}", texts[0]);
    assert!(texts[0].contains("done"), "agent summary rides along");
    assert!(texts[0].contains("review_pass"));
    // No review notification yet: the owner hears about the verdict.
    assert!(!e.host.calls().iter().any(|c| matches!(
        c,
        HostCall::Notify {
            state: TicketState::Review,
            ..
        }
    )));
}

#[test]
fn reviewer_off_goes_straight_to_owner_review() {
    let Some(e) = started(json!({})) else { return };
    to_review(&e, 1, "b.txt", "b\n");
    assert_eq!(state(&e, 1).sub_status, None);
    assert_eq!(reviewer_tabs(&e), 0);
}

#[test]
fn reviewer_respects_max_concurrent() {
    let Some(e) = env(reviewer_cfg()) else { return };
    e.eng.create(P, nt("one", false)).unwrap();
    e.eng.create(P, nt("two", false)).unwrap();
    e.eng.idle();
    to_review(&e, 1, "b.txt", "b\n");
    to_review(&e, 2, "c.txt", "c\n");
    assert_eq!(reviewer_tabs(&e), 1, "second waits for the slot");
    assert!(reviewer_of(&e, 1).is_some());
    assert_eq!(reviewer_of(&e, 2), None);
    assert_eq!(state(&e, 2).sub_status.as_deref(), Some("reviewing"));
    e.eng
        .input(
            P,
            1,
            Input::ReviewPass {
                summary: "ok".into(),
            },
        )
        .unwrap();
    e.eng.idle();
    assert_eq!(reviewer_tabs(&e), 2, "slot handed on");
    assert!(reviewer_of(&e, 2).is_some());
}

#[test]
fn verdict_archives_reviewer_tab() {
    let Some((e, agent)) = reviewing(reviewer_cfg()) else {
        return;
    };
    e.eng
        .input(
            P,
            1,
            Input::ReviewPass {
                summary: "ok".into(),
            },
        )
        .unwrap();
    e.eng.idle();
    let t = state(&e, 1);
    assert_eq!((t.state, t.sub_status), (TicketState::Review, None));
    assert!(e.host.calls().contains(&HostCall::Archive(agent.clone())));
    assert_eq!(reviewer_of(&e, 1), None);
    // The archived tab's exit is not a failure.
    e.eng
        .on_agent_event(&agent, AgentEvent::Exited { error: None });
    assert!(!has_event(&e, 1, "reviewer_failed"));
}

#[test]
fn reviewer_tab_exit_without_verdict_fails_review() {
    let Some((e, agent)) = reviewing(reviewer_cfg()) else {
        return;
    };
    e.eng.on_agent_event(
        &agent,
        AgentEvent::Exited {
            error: Some("crashed".into()),
        },
    );
    e.eng.idle();
    let t = state(&e, 1);
    assert_eq!((t.state, t.sub_status), (TicketState::Review, None));
    assert!(has_event(&e, 1, "reviewer_failed"));
    assert!(e.host.calls().contains(&HostCall::Archive(agent)));
    assert_eq!(reviewer_tabs(&e), 1, "no retry");
}

#[test]
fn reviewer_ending_its_turn_without_verdict_fails_review() {
    let Some((e, agent)) = reviewing(reviewer_cfg()) else {
        return;
    };
    e.eng.on_agent_event(&agent, AgentEvent::TurnEnded);
    e.eng.idle();
    assert_eq!(state(&e, 1).sub_status, None);
    assert!(has_event(&e, 1, "reviewer_failed"));
}

#[test]
fn reviewer_tab_that_cannot_start_fails_review() {
    let Some(e) = started(reviewer_cfg()) else {
        return;
    };
    e.host.fail_reviewer_tab.store(true, Ordering::SeqCst);
    to_review(&e, 1, "b.txt", "b\n");
    let t = state(&e, 1);
    assert_eq!((t.state, t.sub_status), (TicketState::Review, None));
    assert!(has_event(&e, 1, "reviewer_failed"));
    assert_eq!(reviewer_of(&e, 1), None, "slot released");
}

#[test]
fn owner_cannot_approve_reset_or_delete_while_reviewing() {
    let Some((e, _)) = reviewing(reviewer_cfg()) else {
        return;
    };
    assert!(e.eng.approve(P, 1).is_err());
    assert!(e.eng.input(P, 1, Input::ResetToBacklog).is_err());
    assert!(e.eng.delete(P, 1).is_err());
    assert_eq!(state(&e, 1).sub_status.as_deref(), Some("reviewing"));
}

#[test]
fn restart_with_reviewing_and_dead_tab_fails_review() {
    let Some((e, agent)) = reviewing(reviewer_cfg()) else {
        return;
    };
    e.host.mark_dead(&agent);
    e.eng.reconcile_all();
    e.eng.idle();
    let t = state(&e, 1);
    assert_eq!((t.state, t.sub_status), (TicketState::Review, None));
    assert!(has_event(&e, 1, "reviewer_failed"));
}

#[test]
fn restart_with_reviewing_and_live_tab_keeps_waiting() {
    let Some((e, _)) = reviewing(reviewer_cfg()) else {
        return;
    };
    e.eng.reconcile_all();
    e.eng.idle();
    assert_eq!(state(&e, 1).sub_status.as_deref(), Some("reviewing"));
    assert!(!has_event(&e, 1, "reviewer_failed"));
}

#[test]
fn restart_with_queued_review_fails_review() {
    let Some(e) = env(reviewer_cfg()) else { return };
    e.eng.create(P, nt("one", false)).unwrap();
    e.eng.create(P, nt("two", false)).unwrap();
    e.eng.idle();
    to_review(&e, 1, "b.txt", "b\n");
    to_review(&e, 2, "c.txt", "c\n");
    e.eng.reconcile_all();
    e.eng.idle();
    assert_eq!(state(&e, 2).sub_status, None, "queued review is not stuck");
    assert!(has_event(&e, 2, "reviewer_failed"));
}

#[test]
fn full_loop_send_back_then_pass_auto_merges() {
    let Some((e, first)) = reviewing(json!({
        "reviewer_enabled": true, "reviewer_auto_merge": true
    })) else {
        return;
    };
    e.eng
        .input(
            P,
            1,
            Input::ReviewSendBack {
                notes: "add a test".into(),
            },
        )
        .unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
    assert_eq!(reviewer_of(&e, 1), None);
    assert!(e.host.calls().contains(&HostCall::Archive(first.clone())));
    let worker = agent_of(&e, 1);
    assert!(
        agent_prompts(&e, &worker)
            .iter()
            .any(|p| p.contains("add a test")),
        "the agent got the reviewer's notes"
    );
    assert_eq!(e.eng.detail(P, 1).unwrap().run.unwrap().review_rounds, 1);
    // The agent resubmits: a new review starts on a new tab.
    work(&e, 1, "c.txt", "c\n");
    e.eng.input(P, 1, submit()).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).sub_status.as_deref(), Some("reviewing"));
    let second = reviewer_of(&e, 1).expect("second reviewer tab");
    assert_ne!(first, second);
    assert_eq!(reviewer_tabs(&e), 2);
    e.eng
        .input(
            P,
            1,
            Input::ReviewPass {
                summary: "good now".into(),
            },
        )
        .unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Done);
    assert!(e.repo_path.join("b.txt").exists() && e.repo_path.join("c.txt").exists());
    assert!(e.host.calls().contains(&HostCall::Archive(second)));
    let events: Vec<String> = e
        .eng
        .detail(P, 1)
        .unwrap()
        .events
        .into_iter()
        .map(|ev| ev.kind)
        .collect();
    for k in ["review_send_back", "review_pass"] {
        assert!(events.iter().any(|x| x == k), "{k} in {events:?}");
    }
}

#[test]
fn loop_stops_at_round_cap_and_leaves_ticket_for_owner() {
    let Some((e, _)) = reviewing(json!({
        "reviewer_enabled": true, "reviewer_max_rounds": 1
    })) else {
        return;
    };
    e.eng
        .input(
            P,
            1,
            Input::ReviewSendBack {
                notes: "first".into(),
            },
        )
        .unwrap();
    e.eng.idle();
    work(&e, 1, "c.txt", "c\n");
    e.eng.input(P, 1, submit()).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).sub_status.as_deref(), Some("reviewing"));
    e.eng
        .input(
            P,
            1,
            Input::ReviewSendBack {
                notes: "second".into(),
            },
        )
        .unwrap();
    e.eng.idle();
    let t = state(&e, 1);
    assert_eq!((t.state, t.sub_status), (TicketState::Review, None));
    assert!(has_event(&e, 1, "review_gave_up"));
    assert_eq!(reviewer_tabs(&e), 2, "no third review");
    assert_eq!(e.eng.detail(P, 1).unwrap().run.unwrap().review_rounds, 1);
    // The owner takes it from here.
    e.eng.approve(P, 1).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Done);
}

// ---- epics: sub-tasks need an open epic parent ----

#[test]
fn subtask_needs_open_epic_parent() {
    let Some(e) = env(json!({"auto_start": false})) else {
        return;
    };
    let child_of = |parent: u32| {
        let mut t = nt("child", false);
        t.parent_id = Some(parent);
        t
    };
    let err = |r: anyhow::Result<Ticket>| r.unwrap_err().to_string();

    // Missing parent.
    assert!(err(e.eng.create(P, child_of(9))).contains("open epic"));

    // Parent is a plain task.
    e.eng.create(P, nt("task", false)).unwrap();
    assert!(err(e.eng.create(P, child_of(1))).contains("open epic"));

    // An epic cannot have a parent.
    let mut epic = nt("epic", false);
    epic.kind = TicketKind::Epic;
    let epic_t = e.eng.create(P, epic.clone()).unwrap();
    assert_eq!(epic_t.kind, TicketKind::Epic);
    epic.parent_id = Some(2);
    assert!(err(e.eng.create(P, epic)).contains("open epic"));

    // Open epic parent is fine.
    let sub = e.eng.create(P, child_of(2)).unwrap();
    assert_eq!((sub.kind, sub.parent_id), (TicketKind::Task, Some(2)));

    // One level only: a sub-task cannot be a parent.
    assert!(err(e.eng.create(P, child_of(sub.id))).contains("open epic"));

    // A Done epic is closed.
    e.eng
        .with_db(|db| {
            db.transition(P, 2, |t| {
                t.state = TicketState::Done;
                Ok(vec![])
            })
        })
        .unwrap();
    assert!(err(e.eng.create(P, child_of(2))).contains("open epic"));
}

// ---- epics: scheduling and starting ----

fn nepic(title: &str, proposed: bool) -> NewTicket {
    let mut t = nt(title, proposed);
    t.kind = TicketKind::Epic;
    t
}

fn nsub(title: &str, parent: u32) -> NewTicket {
    let mut t = nt(title, false);
    t.parent_id = Some(parent);
    t
}

#[test]
fn epic_without_subtasks_does_not_start() {
    let Some(e) = env(json!({})) else { return };
    e.eng.create(P, nepic("Big", false)).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Backlog);
    let err = crate::tickets::commands::ticket_start(&e.eng, P, 1).unwrap_err();
    assert_eq!(err.to_string(), "Add sub-tasks first");
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Backlog);
}

#[test]
fn epic_starts_lead_with_epic_prompt() {
    let Some(e) = env(json!({})) else { return };
    e.eng.create(P, nepic("Big feature", true)).unwrap();
    e.eng.create(P, nsub("Part one", 1)).unwrap();
    e.eng.create(P, nsub("Part two", 1)).unwrap();
    crate::tickets::commands::ticket_start(&e.eng, P, 1).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
    let first = prompts(&e).into_iter().next().expect("lead prompt");
    assert!(first.contains("Big feature"), "{first}");
    assert!(first.contains("epic_merge"), "{first}");
    assert!(first.contains("T-1.1 Part one"), "{first}");
    assert!(first.contains("T-1.2 Part two"), "{first}");
}

#[test]
fn subtasks_wait_for_epic_in_progress() {
    let Some(e) = env(json!({"max_concurrent": 3})) else {
        return;
    };
    e.eng.create(P, nepic("Big", true)).unwrap();
    e.eng.create(P, nsub("Part", 1)).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Backlog);
    assert_eq!(state(&e, 2).state, TicketState::Backlog);
    crate::tickets::commands::ticket_start(&e.eng, P, 1).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
    assert_eq!(state(&e, 2).state, TicketState::InProgress);
}

#[test]
fn refused_start_on_a_waiting_subtask_changes_nothing() {
    let Some(e) = env(json!({"max_concurrent": 3})) else {
        return;
    };
    e.eng.create(P, nepic("Big", true)).unwrap();
    e.eng.create(P, nsub("A", 1)).unwrap();
    let mut b = nsub("B", 1);
    b.starts_after = vec![crate::tickets::Wait::Ticket(2)];
    e.eng.create(P, b).unwrap();
    e.eng.idle();
    let before = state(&e, 3);
    let events = e.eng.detail(P, 3).unwrap().events;

    let out = crate::tickets::commands::ticket_start(&e.eng, P, 3).unwrap();
    e.eng.idle();
    assert_eq!(
        out,
        StartOutcome::Held("Waiting for the epic to start".into())
    );
    let after = state(&e, 3);
    assert_eq!(after.starts_after, before.starts_after);
    assert_eq!(after.proposed, before.proposed);
    assert_eq!(after.updated_ms, before.updated_ms);
    assert_eq!(after.state, before.state);
    assert_eq!(e.eng.detail(P, 3).unwrap().events, events);

    crate::tickets::commands::ticket_start(&e.eng, P, 1).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 2).state, TicketState::InProgress);
    assert_eq!(state(&e, 3).state, TicketState::Backlog);
    assert_eq!(state(&e, 3).starts_after, [crate::tickets::Wait::Ticket(2)]);
}

#[test]
fn refused_start_keeps_a_parked_subtask_parked() {
    let Some(e) = env(json!({"max_concurrent": 3})) else {
        return;
    };
    e.eng.create(P, nepic("Big", true)).unwrap();
    let mut a = nsub("A", 1);
    a.proposed = true;
    e.eng.create(P, a).unwrap();
    e.eng.idle();
    crate::tickets::commands::ticket_start(&e.eng, P, 2).unwrap();
    e.eng.idle();
    assert!(state(&e, 2).proposed);
}

#[test]
fn subtask_worktree_cut_from_epic_branch() {
    let Some(e) = env(json!({"max_concurrent": 3})) else {
        return;
    };
    e.eng.create(P, nepic("Big", true)).unwrap();
    e.eng.create(P, nsub("Part", 1)).unwrap();
    // The epic starts alone first; the sub-task is held back by `proposed`-less
    // waiting until the lead exists, so commit on the epic branch, then check.
    crate::tickets::commands::ticket_start(&e.eng, P, 1).unwrap();
    e.eng.idle();
    let epic_run = e.eng.detail(P, 1).unwrap().run.unwrap();
    let sub = e.eng.detail(P, 2).unwrap();
    let sub_run = sub.run.expect("sub-task run");
    // Cut from the epic branch head: the lead's commit is visible once it
    // exists. Commit now and start a second sub-task to prove it.
    std::fs::write(epic_run.worktree_path.join("lead.txt"), "x\n").unwrap();
    run_git(&epic_run.worktree_path, &["add", "."]);
    run_git(&epic_run.worktree_path, &["commit", "-q", "-m", "lead"]);
    e.eng.create(P, nsub("Part B", 1)).unwrap();
    e.eng.idle();
    let b = e
        .eng
        .detail(P, 3)
        .unwrap()
        .run
        .expect("second sub-task run");
    assert!(b.worktree_path.join("lead.txt").exists());
    assert_eq!(
        crate::tickets::engine::snapshot(&b).unwrap().base_branch,
        Some(epic_run.branch.clone())
    );
    assert_eq!(
        crate::tickets::engine::snapshot(&sub_run)
            .unwrap()
            .base_branch,
        Some(epic_run.branch)
    );
}

#[test]
fn lead_does_not_count_against_max_concurrent() {
    let Some(e) = env(json!({"max_concurrent": 1})) else {
        return;
    };
    e.eng.create(P, nepic("Big", false)).unwrap();
    e.eng.create(P, nsub("A", 1)).unwrap();
    e.eng.create(P, nsub("B", 1)).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
    let running = [2, 3]
        .iter()
        .filter(|i| state(&e, **i).state == TicketState::InProgress)
        .count();
    assert_eq!(running, 1);
}

#[test]
fn epic_max_concurrent_caps_open_epics() {
    let Some(e) = env(json!({"max_concurrent": 5, "epic_max_concurrent": 1})) else {
        return;
    };
    e.eng.create(P, nepic("One", false)).unwrap();
    e.eng.create(P, nsub("A", 1)).unwrap();
    e.eng.create(P, nepic("Two", false)).unwrap();
    e.eng.create(P, nsub("B", 3)).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
    assert_eq!(state(&e, 3).state, TicketState::Backlog);
    assert_eq!(state(&e, 4).state, TicketState::Backlog);
    // Manual start of the capped epic queues instead of starting.
    let out = crate::tickets::commands::ticket_start(&e.eng, P, 3).unwrap();
    assert!(matches!(
        out,
        crate::tickets::engine::StartOutcome::Queued(_)
    ));
    assert_eq!(state(&e, 3).state, TicketState::Backlog);
}

#[test]
fn flat_tickets_schedule_unchanged_with_epic_open() {
    let Some(e) = env(json!({"max_concurrent": 2})) else {
        return;
    };
    e.eng.create(P, nepic("Big", false)).unwrap();
    e.eng.create(P, nsub("A", 1)).unwrap();
    e.eng.create(P, nt("flat 1", false)).unwrap();
    e.eng.create(P, nt("flat 2", false)).unwrap();
    e.eng.create(P, nt("flat 3", false)).unwrap();
    e.eng.idle();
    // The sub-task waits for its lead's run, so the two slots go to flat
    // tickets in board order, counted as before; the lead takes none.
    let in_progress: Vec<u32> = (2..=5)
        .filter(|i| state(&e, *i).state == TicketState::InProgress)
        .collect();
    assert_eq!(in_progress, vec![3, 4]);
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
}

// ---- epics: ready to merge and lead hand-offs ----

fn prompts_to(e: &Env, agent: &str) -> Vec<String> {
    e.host
        .calls()
        .into_iter()
        .filter_map(|c| match c {
            HostCall::Prompt { agent: a, text, .. } if a == agent => Some(text),
            _ => None,
        })
        .collect()
}

#[test]
fn approved_subtask_waits_for_the_lead_and_tells_it() {
    let Some(e) = env(json!({"max_concurrent": 3})) else {
        return;
    };
    e.eng.create(P, nepic("Big", true)).unwrap();
    e.eng.create(P, nsub("Part", 1)).unwrap();
    crate::tickets::commands::ticket_start(&e.eng, P, 1).unwrap();
    e.eng.idle();
    to_review(&e, 2, "sub.txt", "sub\n");
    e.eng.input(P, 2, Input::Approve).unwrap();
    e.eng.idle();
    let t = state(&e, 2);
    assert_eq!(t.state, TicketState::Review);
    assert_eq!(
        t.sub_status.as_deref(),
        Some(crate::tickets::machine::SUB_READY)
    );
    let lead = agent_of(&e, 1);
    let told = prompts_to(&e, &lead);
    assert!(
        told.iter()
            .any(|p| p.contains("T-1.1 Part") && p.contains("ready to merge")),
        "{told:?}"
    );
    // The lead idles with a sub-task ready: it is nudged with the same news.
    let before = prompts_to(&e, &lead).len();
    e.eng.on_agent_event(&lead, AgentEvent::TurnEnded);
    e.eng.idle();
    let after = prompts_to(&e, &lead);
    assert_eq!(after.len(), before + 1);
    assert!(after.last().unwrap().contains("T-1.1 Part"), "{after:?}");
    // The lead merges it.
    e.eng.input(P, 2, Input::LeadMerge).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 2).state, TicketState::Done);
}

#[test]
fn lead_idle_while_subtasks_work_is_left_alone() {
    let Some(e) = env(json!({"max_concurrent": 3})) else {
        return;
    };
    e.eng.create(P, nepic("Big", true)).unwrap();
    e.eng.create(P, nsub("Part", 1)).unwrap();
    crate::tickets::commands::ticket_start(&e.eng, P, 1).unwrap();
    e.eng.idle();
    let lead = agent_of(&e, 1);
    let before = prompts_to(&e, &lead).len();
    e.eng.on_agent_event(&lead, AgentEvent::TurnEnded);
    e.eng.idle();
    assert_eq!(prompts_to(&e, &lead).len(), before);
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
}

fn epic_with_sub_in_review() -> Option<(Env, String)> {
    let e = env(json!({"max_concurrent": 3}))?;
    e.eng.create(P, nepic("Big", true)).unwrap();
    e.eng.create(P, nsub("Part", 1)).unwrap();
    crate::tickets::commands::ticket_start(&e.eng, P, 1).unwrap();
    e.eng.idle();
    to_review(&e, 2, "sub.txt", "sub\n");
    let lead = agent_of(&e, 1);
    Some((e, lead))
}

#[test]
fn subtask_tab_and_reviewer_named_with_label() {
    let Some(e) = env(reviewer_cfg()) else {
        return;
    };
    e.eng.create(P, nepic("Big", true)).unwrap();
    e.eng.create(P, nsub("Part", 1)).unwrap();
    crate::tickets::commands::ticket_start(&e.eng, P, 1).unwrap();
    e.eng.idle();
    to_review(&e, 2, "sub.txt", "sub\n");
    let calls = e.host.calls();
    let tabs: Vec<String> = calls
        .iter()
        .filter_map(|c| match c {
            HostCall::CreateTab { name, .. } => Some(name.clone()),
            _ => None,
        })
        .collect();
    assert!(tabs.iter().any(|n| n == "T-1 Big"), "{tabs:?}");
    assert!(tabs.iter().any(|n| n == "T-1.1 Part"), "{tabs:?}");
    let reviewers: Vec<String> = calls
        .iter()
        .filter_map(|c| match c {
            HostCall::CreateReviewerTab { name, .. } => Some(name.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(reviewers, vec!["T-1.1 review".to_string()]);
}

#[test]
fn subtask_prompts_use_the_label() {
    let Some(e) = env(reviewer_cfg()) else {
        return;
    };
    e.eng.create(P, nepic("Big", true)).unwrap();
    e.eng.create(P, nsub("Part", 1)).unwrap();
    crate::tickets::commands::ticket_start(&e.eng, P, 1).unwrap();
    e.eng.idle();
    let sub_agent = agent_of(&e, 2);
    let first = agent_prompts(&e, &sub_agent).into_iter().next().unwrap();
    assert!(first.contains("ticket T-1.1:"), "{first}");
    to_review(&e, 2, "sub.txt", "sub\n");
    let rv = reviewer_of(&e, 2).expect("reviewer tab");
    let review = agent_prompts(&e, &rv).into_iter().next().unwrap();
    assert!(review.contains("ticket T-1.1:"), "{review}");
}

#[test]
fn reconcile_keeps_ready_and_retells_lead() {
    let Some((e, lead)) = epic_with_sub_in_review() else {
        return;
    };
    leave_sub_status(&e, 2, "ready to merge");
    let before = prompts_to(&e, &lead).len();
    e.eng.reconcile_all();
    e.eng.idle();
    let t = state(&e, 2);
    assert_eq!(t.state, TicketState::Review);
    assert_eq!(t.sub_status.as_deref(), Some("ready to merge"));
    let told = prompts_to(&e, &lead);
    assert_eq!(told.len(), before + 1, "{told:?}");
    assert!(told.last().unwrap().contains("T-1.1 Part"), "{told:?}");
}

#[test]
fn reconcile_reprompts_lead_for_open_conflict() {
    let Some((e, lead)) = epic_with_sub_in_review() else {
        return;
    };
    leave_sub_status(&e, 2, "conflict");
    let before = prompts_to(&e, &lead).len();
    e.eng.reconcile_all();
    e.eng.idle();
    assert_eq!(state(&e, 2).sub_status.as_deref(), Some("conflict"));
    let told = prompts_to(&e, &lead);
    assert_eq!(told.len(), before + 1, "{told:?}");
    assert!(told.last().unwrap().contains("conflicts"), "{told:?}");
    // A dead lead tab is not prompted, and the status still survives.
    e.host.mark_dead(&lead);
    e.eng.reconcile_all();
    e.eng.idle();
    assert_eq!(prompts_to(&e, &lead).len(), before + 1);
    assert_eq!(state(&e, 2).sub_status.as_deref(), Some("conflict"));
}

#[test]
fn telling_the_lead_refills_its_nudge_budget() {
    let Some((e, lead)) = epic_with_sub_in_review() else {
        return;
    };
    // A second sub-task keeps the epic open once the first is merged.
    e.eng.create(P, nsub("Part B", 1)).unwrap();
    e.eng.idle();
    e.eng.input(P, 2, Input::Approve).unwrap();
    e.eng.idle();
    // First ready sub-task: the lead idles and is nudged (budget 1 used).
    e.eng.on_agent_event(&lead, AgentEvent::TurnEnded);
    e.eng.idle();
    let nudges = |e: &Env| e.eng.detail(P, 1).unwrap().run.unwrap().nudges;
    assert_eq!(nudges(&e), 1);
    // Merge it, then a second sub-task becomes ready: the hand-off refills it.
    e.eng.input(P, 2, Input::LeadMerge).unwrap();
    e.eng.idle();
    to_review(&e, 3, "b.txt", "b\n");
    e.eng.input(P, 3, Input::Approve).unwrap();
    e.eng.idle();
    assert_eq!(nudges(&e), 0);
    e.eng.on_agent_event(&lead, AgentEvent::TurnEnded);
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::InProgress, "not blocked");
}

#[test]
fn idle_lead_with_a_conflict_waiting_is_nudged_then_blocked() {
    let Some((e, lead)) = epic_with_sub_in_review() else {
        return;
    };
    leave_sub_status(&e, 2, "conflict");
    let before = prompts_to(&e, &lead).len();
    e.eng.on_agent_event(&lead, AgentEvent::TurnEnded);
    e.eng.idle();
    let told = prompts_to(&e, &lead);
    assert_eq!(told.len(), before + 1, "{told:?}");
    let nudge = told.last().unwrap();
    assert!(
        nudge.contains("T-1.1 Part") && nudge.contains("conflicts"),
        "{nudge}"
    );
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
    // Ignoring it past the nudge budget blocks the epic, as for a ready merge.
    for _ in 0..10 {
        e.eng.on_agent_event(&lead, AgentEvent::TurnEnded);
        e.eng.idle();
    }
    let epic = state(&e, 1);
    assert_eq!(epic.state, TicketState::Blocked, "{epic:?}");
}

#[test]
fn idle_lead_with_a_question_waiting_is_nudged() {
    let Some(e) = epic_with_two_running_subs() else {
        return;
    };
    let lead = agent_of(&e, 1);
    e.eng.block_directly(P, 3, "ask: Which colour?", "asked");
    let before = prompts_to(&e, &lead).len();
    e.eng.on_agent_event(&lead, AgentEvent::TurnEnded);
    e.eng.idle();
    let told = prompts_to(&e, &lead);
    assert_eq!(told.len(), before + 1, "{told:?}");
    let nudge = told.last().unwrap();
    assert!(
        nudge.contains("T-1.2") && nudge.contains("Which colour?"),
        "{nudge}"
    );
}

#[test]
fn delete_and_reset_errors_name_the_subtask_by_label() {
    let Some((e, _lead)) = epic_with_sub_in_review() else {
        return;
    };
    leave_sub_status(&e, 2, "merging");
    let err = e.eng.delete(P, 2).unwrap_err().to_string();
    assert!(err.starts_with("T-1.1 is merging"), "{err}");
    let err = e
        .eng
        .input(P, 1, Input::ResetToBacklog)
        .unwrap_err()
        .to_string();
    assert!(err.contains("T-1.1 is merging"), "{err}");
}

#[test]
fn delete_refused_for_conflict_subtask() {
    let Some((e, _lead)) = epic_with_sub_in_review() else {
        return;
    };
    leave_sub_status(&e, 2, "conflict");
    let err = e.eng.delete(P, 2).unwrap_err().to_string();
    assert_eq!(
        err,
        "T-1.1 is waiting on the lead to resolve a merge; reset it first"
    );
    assert_eq!(state(&e, 2).sub_status.as_deref(), Some("conflict"));
    // A merely-ready sub-task can still be deleted.
    leave_sub_status(&e, 2, "ready to merge");
    e.eng.delete(P, 2).unwrap();
}

// ---- epics: merging sub-tasks into the epic branch ----

fn epic_run(e: &Env) -> crate::tickets::Run {
    e.eng.detail(P, 1).unwrap().run.unwrap()
}

/// Approve sub-task `id` (to ready) and have the lead merge it.
fn lead_merges(e: &Env, id: u32) {
    e.eng.input(P, id, Input::Approve).unwrap();
    e.eng.idle();
    e.eng.input(P, id, Input::LeadMerge).unwrap();
    e.eng.idle();
}

/// The lead finishes integrating and submits the epic.
fn lead_submits(e: &Env) {
    e.eng.input(P, 1, submit()).unwrap();
    e.eng.idle();
}

#[test]
fn subtask_merges_into_epic_branch_not_base() {
    let Some((e, _lead)) = epic_with_sub_in_review() else {
        return;
    };
    let epic = epic_run(&e);
    let sub = e.eng.detail(P, 2).unwrap().run.unwrap();
    let sub_tip = git::rev(&e.repo_path, &format!("refs/heads/{}", sub.branch)).unwrap();
    let main_before = base_sha(&e);
    lead_merges(&e, 2);
    assert_eq!(state(&e, 2).state, TicketState::Done);
    assert_eq!(base_sha(&e), main_before, "base untouched");
    assert!(!e.repo_path.join("sub.txt").exists());
    assert!(git::contains(
        &e.repo_path,
        &format!("refs/heads/{}", epic.branch),
        &sub_tip
    ));
    assert!(epic.worktree_path.join("sub.txt").exists());
}

#[test]
fn subtask_merge_with_dirty_epic_worktree_keeps_lead_edits() {
    let Some((e, lead)) = epic_with_sub_in_review() else {
        return;
    };
    let epic = epic_run(&e);
    let edited = epic.worktree_path.join("a.txt");
    std::fs::write(&edited, "lead edit, uncommitted\n").unwrap();
    let before = prompts_to(&e, &lead).len();
    e.eng.input(P, 2, Input::Approve).unwrap();
    e.eng.idle();
    e.eng.input(P, 2, Input::LeadMerge).unwrap();
    e.eng.idle();
    assert_eq!(
        std::fs::read(&edited).unwrap(),
        b"lead edit, uncommitted\n",
        "byte-identical"
    );
    let t = state(&e, 2);
    assert_eq!(t.state, TicketState::Review);
    assert_eq!(
        t.sub_status.as_deref(),
        Some(crate::tickets::machine::SUB_READY)
    );
    let told = prompts_to(&e, &lead);
    assert!(told.len() > before);
    assert!(
        told.iter()
            .any(|p| p.contains("commit your changes in the epic worktree first: a.txt")),
        "{told:?}"
    );
    // Once the lead commits, the same merge goes through.
    run_git(&epic.worktree_path, &["commit", "-q", "-am", "lead edit"]);
    e.eng.input(P, 2, Input::LeadMerge).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 2).state, TicketState::Done);
}

#[test]
fn subtask_merge_refused_while_the_epic_worktree_is_on_another_branch() {
    let Some((e, lead)) = epic_with_sub_in_review() else {
        return;
    };
    let epic = epic_run(&e);
    run_git(&epic.worktree_path, &["checkout", "-q", "-b", "scratch"]);
    let head = git::rev(&epic.worktree_path, "HEAD").unwrap();
    e.eng.input(P, 2, Input::Approve).unwrap();
    e.eng.idle();
    e.eng.input(P, 2, Input::LeadMerge).unwrap();
    e.eng.idle();
    // Nothing merged anywhere; the sub-task still waits for the lead.
    assert_eq!(git::rev(&epic.worktree_path, "HEAD").unwrap(), head);
    let t = state(&e, 2);
    assert_eq!(t.state, TicketState::Review);
    assert_eq!(
        t.sub_status.as_deref(),
        Some(crate::tickets::machine::SUB_READY)
    );
    let told = prompts_to(&e, &lead);
    assert!(
        told.iter().any(|p| p.contains(&format!(
            "switch your worktree back to {} first (it is on scratch)",
            epic.branch
        ))),
        "{told:?}"
    );
    // Back on the epic branch, the same merge goes through.
    run_git(&epic.worktree_path, &["checkout", "-q", &epic.branch]);
    e.eng.input(P, 2, Input::LeadMerge).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 2).state, TicketState::Done);
}

#[test]
fn sibling_flagged_behind_epic_not_top_level_tickets() {
    let Some(e) = env(json!({"max_concurrent": 4})) else {
        return;
    };
    e.eng.create(P, nepic("Big", true)).unwrap();
    e.eng.create(P, nsub("Part A", 1)).unwrap();
    e.eng.create(P, nsub("Part B", 1)).unwrap();
    crate::tickets::commands::ticket_start(&e.eng, P, 1).unwrap();
    e.eng.create(P, nt("flat", false)).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 4).state, TicketState::InProgress);
    to_review(&e, 2, "a.txt.new", "a\n");
    lead_merges(&e, 2);
    assert_eq!(state(&e, 2).state, TicketState::Done);
    assert!(
        state(&e, 3).behind_base,
        "sibling is behind the epic branch"
    );
    assert!(!state(&e, 4).behind_base, "flat ticket's base did not move");
}

#[test]
fn last_subtask_merged_prompts_lead_to_integrate() {
    let Some((e, lead)) = epic_with_sub_in_review() else {
        return;
    };
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
    lead_merges(&e, 2);
    assert_eq!(state(&e, 2).state, TicketState::Done);
    // No checks ran; the lead was told to integrate.
    let t = state(&e, 1);
    assert_eq!(t.state, TicketState::InProgress);
    assert_eq!(t.sub_status.as_deref(), Some("integrating"));
    assert!(e.eng.detail(P, 1).unwrap().checks.is_empty());
    let told = prompts_to(&e, &lead);
    assert!(
        told.iter().any(|p| p.contains("You own integration now")),
        "{told:?}"
    );
    let events = e.eng.detail(P, 1).unwrap().events;
    assert!(events.iter().any(|ev| ev.kind == "integrating"));
    assert!(!events.iter().any(|ev| ev.kind == "checks_passed"));
}

#[test]
fn reconcile_resends_integrate_prompt_and_keeps_state() {
    let Some((e, lead)) = epic_with_sub_in_review() else {
        return;
    };
    lead_merges(&e, 2);
    let before = prompts_to(&e, &lead).len();
    e.eng.reconcile_all();
    e.eng.idle();
    let t = state(&e, 1);
    assert_eq!(t.state, TicketState::InProgress);
    assert_eq!(t.sub_status.as_deref(), Some("integrating"));
    let told = prompts_to(&e, &lead);
    assert_eq!(told.len(), before + 1, "{told:?}");
    assert!(told.last().unwrap().contains("You own integration now"));
}

#[test]
fn integrate_prompt_without_check_command_reads_well() {
    let Some((e, lead)) = epic_with_sub_in_review() else {
        return;
    };
    lead_merges(&e, 2);
    let told = prompts_to(&e, &lead);
    let p = told
        .iter()
        .find(|p| p.contains("You own integration"))
        .unwrap();
    assert!(
        p.contains("(no check command is set; use the project's usual test command)"),
        "{p}"
    );
    assert!(!p.contains("{{"), "{p}");
}

#[test]
fn integrate_prompt_names_the_check_command() {
    let Some(e) = env(json!({"max_concurrent": 3, "check_command": "true"})) else {
        return;
    };
    e.eng.create(P, nepic("Big", true)).unwrap();
    e.eng.create(P, nsub("Part", 1)).unwrap();
    crate::tickets::commands::ticket_start(&e.eng, P, 1).unwrap();
    e.eng.idle();
    to_review(&e, 2, "sub.txt", "sub\n");
    lead_merges(&e, 2);
    let lead = epic_run(&e).agent_id;
    let told = prompts_to(&e, &lead);
    let p = told
        .iter()
        .find(|p| p.contains("You own integration"))
        .unwrap();
    assert!(
        p.contains("(only those for what you touched: submitting runs `true` in full)"),
        "{p}"
    );
}

#[test]
fn lead_submit_after_integration_runs_checks_then_review() {
    let Some(e) = env(json!({"max_concurrent": 3, "check_command": "true"})) else {
        return;
    };
    e.eng.create(P, nepic("Big", true)).unwrap();
    e.eng.create(P, nsub("Part", 1)).unwrap();
    crate::tickets::commands::ticket_start(&e.eng, P, 1).unwrap();
    e.eng.idle();
    to_review(&e, 2, "sub.txt", "sub\n");
    lead_merges(&e, 2);
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
    assert!(e.eng.detail(P, 1).unwrap().checks.is_empty());
    lead_submits(&e);
    assert_eq!(state(&e, 1).state, TicketState::Review);
    assert_eq!(e.eng.detail(P, 1).unwrap().checks.len(), 1);
}

#[test]
fn epic_waits_while_a_subtask_is_still_open() {
    let Some((e, _lead)) = epic_with_sub_in_review() else {
        return;
    };
    e.eng.create(P, nsub("Part B", 1)).unwrap();
    e.eng.idle();
    lead_merges(&e, 2);
    assert_eq!(state(&e, 2).state, TicketState::Done);
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
}

#[test]
fn epic_merge_to_base_after_review() {
    let Some(e) = env(json!({"max_concurrent": 3})) else {
        return;
    };
    e.eng.create(P, nepic("Big", true)).unwrap();
    e.eng.create(P, nsub("Part A", 1)).unwrap();
    e.eng.create(P, nsub("Part B", 1)).unwrap();
    crate::tickets::commands::ticket_start(&e.eng, P, 1).unwrap();
    e.eng.idle();
    to_review(&e, 2, "one.txt", "1\n");
    to_review(&e, 3, "two.txt", "2\n");
    lead_merges(&e, 2);
    lead_merges(&e, 3);
    lead_submits(&e);
    assert_eq!(state(&e, 1).state, TicketState::Review);
    assert!(!e.repo_path.join("one.txt").exists());
    e.eng.approve(P, 1).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Done);
    assert!(e.repo_path.join("one.txt").exists());
    assert!(e.repo_path.join("two.txt").exists());
}

// ---- epics: reset, delete, restart, unblock ----

fn epic_with_two_running_subs() -> Option<Env> {
    let e = env(json!({"max_concurrent": 3}))?;
    e.eng.create(P, nepic("Big", true)).unwrap();
    e.eng.create(P, nsub("Part A", 1)).unwrap();
    e.eng.create(P, nsub("Part B", 1)).unwrap();
    crate::tickets::commands::ticket_start(&e.eng, P, 1).unwrap();
    e.eng.idle();
    Some(e)
}

/// Stop the scheduler restarting what a reset sends back to Backlog.
fn park_board(e: &Env) {
    e.eng
        .with_db(|db| {
            config::save_override(
                db,
                Some(P),
                &json!({"max_concurrent": 3, "auto_start": false}),
            )
        })
        .unwrap();
}

#[test]
fn reset_epic_resets_running_subtasks() {
    let Some(e) = epic_with_two_running_subs() else {
        return;
    };
    // A is parked in a merge conflict, B is still running; the lead is up.
    to_review(&e, 2, "a.txt.new", "a\n");
    e.eng.input(P, 2, Input::Approve).unwrap();
    e.eng.idle();
    leave_sub_status(&e, 2, "conflict");
    let runs: Vec<_> = [1, 2, 3]
        .iter()
        .map(|id| e.eng.detail(P, *id).unwrap().run.unwrap())
        .collect();
    // Nothing may restart on its own after the reset.
    park_board(&e);
    crate::tickets::commands::ticket_reset(&e.eng, P, 1).unwrap();
    e.eng.idle();
    for id in [1, 2, 3] {
        let t = state(&e, id);
        assert_eq!(t.state, TicketState::Backlog, "T-{id}");
        assert_eq!(t.sub_status, None, "T-{id}");
        assert!(e.eng.detail(P, id).unwrap().run.is_none(), "T-{id}");
    }
    for r in &runs {
        assert!(!r.worktree_path.exists(), "{:?}", r.worktree_path);
        assert!(
            git::rev(&e.repo_path, &r.branch).is_err(),
            "{} exists",
            r.branch
        );
        assert!(
            e.host.calls().contains(&HostCall::Stop(r.agent_id.clone())),
            "{} stopped",
            r.agent_id
        );
    }
    // Nothing restarts on its own: the children wait for their epic.
    e.eng.idle();
    assert_eq!(state(&e, 2).state, TicketState::Backlog);
}

#[test]
fn reset_epic_refused_while_a_child_is_merging() {
    let Some(e) = epic_with_two_running_subs() else {
        return;
    };
    leave_sub_status(&e, 3, "merging");
    let err = e.eng.input(P, 1, Input::ResetToBacklog).unwrap_err();
    assert!(err.to_string().contains("T-1.2"), "{err}");
    // Nothing was touched.
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
    assert_eq!(state(&e, 2).state, TicketState::InProgress);
}

#[test]
fn delete_epic_deletes_children() {
    let Some(e) = epic_with_two_running_subs() else {
        return;
    };
    let runs: Vec<_> = [1, 2, 3]
        .iter()
        .map(|&id| e.eng.detail(P, id).unwrap().run.unwrap())
        .collect();
    // Running epic and sub-tasks: delete tears everything down.
    e.eng.delete(P, 1).unwrap();
    e.eng.idle();
    assert!(e.eng.tickets(P).unwrap().is_empty());
    for r in &runs {
        assert!(!r.worktree_path.exists(), "{:?}", r.worktree_path);
        assert!(
            e.host.calls().contains(&HostCall::Stop(r.agent_id.clone())),
            "{} stopped",
            r.agent_id
        );
    }
}

#[test]
fn delete_epic_refused_while_a_child_is_merging() {
    let Some(e) = epic_with_two_running_subs() else {
        return;
    };
    leave_sub_status(&e, 3, "merging");
    let err = e.eng.delete(P, 1).unwrap_err();
    assert!(err.to_string().contains("T-1.2"), "{err}");
    assert_eq!(e.eng.tickets(P).unwrap().len(), 3, "nothing deleted");
}

#[test]
fn reconcile_missing_lead_blocks_epic_only() {
    let Some((e, lead)) = epic_with_sub_in_review() else {
        return;
    };
    e.eng.create(P, nsub("Part B", 1)).unwrap();
    e.eng.idle();
    leave_sub_status(&e, 2, "conflict");
    e.host.mark_dead(&lead);
    e.eng.reconcile_all();
    e.eng.idle();
    let epic = state(&e, 1);
    assert_eq!(epic.state, TicketState::Blocked);
    assert!(
        epic.blocked_reason
            .as_deref()
            .unwrap_or("")
            .starts_with("stopped"),
        "{epic:?}"
    );
    let a = state(&e, 2);
    assert_eq!(a.state, TicketState::Review);
    assert_eq!(a.sub_status.as_deref(), Some("conflict"));
    assert_eq!(state(&e, 3).state, TicketState::InProgress, "untouched");
}

#[test]
fn epic_unblocked_after_last_merge_integrates() {
    let Some((e, _lead)) = epic_with_sub_in_review() else {
        return;
    };
    e.eng.input(P, 2, Input::Approve).unwrap();
    e.eng.idle();
    // The epic blocks while its last sub-task is ready.
    e.eng.block_directly(P, 1, "stopped: test", "test");
    assert_eq!(state(&e, 1).state, TicketState::Blocked);
    e.eng.input(P, 2, Input::LeadMerge).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 2).state, TicketState::Done);
    assert_eq!(state(&e, 1).state, TicketState::Blocked, "still blocked");
    // Resuming hands the lead its integration step.
    crate::tickets::commands::ticket_resume(&e.eng, P, 1, None).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
    lead_submits(&e);
    assert_eq!(state(&e, 1).state, TicketState::Review);
}

#[test]
fn reset_epic_stops_when_a_child_reset_fails() {
    let Some(e) = epic_with_two_running_subs() else {
        return;
    };
    // The pre-check skips a Backlog epic, so a child that is mid-merge (as if
    // it went busy after the check) is refused by its own reset: the cascade
    // must stop there and say which child, leaving the epic's run alone.
    leave_sub_status(&e, 3, "merging");
    e.eng
        .with_db(|db| {
            db.transition(P, 1, |t| {
                t.state = TicketState::Backlog;
                Ok(vec![])
            })
        })
        .unwrap();
    park_board(&e);
    let err = e.eng.input(P, 1, Input::ResetToBacklog).unwrap_err();
    let msg = err.to_string();
    assert!(
        msg.contains("T-1.2") && msg.contains("T-1 was not reset"),
        "{msg}"
    );
    // T-2 (before it) was reset, T-3 was not, and the epic kept its run.
    assert_eq!(state(&e, 2).state, TicketState::Backlog);
    assert_eq!(state(&e, 3).state, TicketState::InProgress);
    assert!(e.eng.detail(P, 1).unwrap().run.is_some());
}

#[test]
fn reset_epic_with_autostart_leaves_no_child_running() {
    // auto_start stays ON: nothing may restart a sub-task mid-cascade.
    let Some(e) = epic_with_two_running_subs() else {
        return;
    };
    let old: Vec<_> = [1, 2, 3]
        .iter()
        .map(|id| e.eng.detail(P, *id).unwrap().run.unwrap())
        .collect();
    // A scheduler hammering the board while the cascade runs.
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let hammer = {
        let (eng, stop) = (e.eng.clone(), stop.clone());
        std::thread::spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                eng.schedule(P);
            }
        })
    };
    e.eng.input(P, 1, Input::ResetToBacklog).unwrap();
    stop.store(true, Ordering::SeqCst);
    hammer.join().unwrap();
    e.eng.idle();
    // The epic restarts as any reset ticket does; its sub-tasks only after it,
    // each cut from the NEW epic branch and run, never the old.
    let epic = e.eng.detail(P, 1).unwrap().run.expect("epic restarted");
    assert!(epic.id > old[0].id, "fresh epic run");
    for (i, id) in [2u32, 3].into_iter().enumerate() {
        let r = e
            .eng
            .detail(P, id)
            .unwrap()
            .run
            .expect("sub-task restarted");
        assert!(r.id > epic.id, "T-{id} started after the new epic run");
        assert_ne!(r.agent_id, old[i + 1].agent_id);
    }
    // The stop of every old tab happened before any new tab was created.
    let calls = e.host.calls();
    let last_stop = calls
        .iter()
        .rposition(|c| matches!(c, HostCall::Stop(a) if old.iter().any(|r| &r.agent_id == a)))
        .expect("old tabs stopped");
    let first_new_tab = calls
        .iter()
        .enumerate()
        .skip(1)
        .filter(|(i, c)| *i > 0 && matches!(c, HostCall::CreateTab { .. }))
        .map(|(i, _)| i)
        .find(|i| *i > last_stop);
    assert!(first_new_tab.is_some(), "restarts come after the cascade");
}

#[test]
fn reset_epic_host_call_reentering_the_engine_does_not_deadlock() {
    // The real runtime can run another thread's queued ticket notes on the
    // thread that stops a tab, so a host call may re-enter the engine and
    // schedule. The cascade must not hold the scheduler lock across host IO,
    // and that re-entrant schedule must not restart a child mid-cascade.
    let Some(e) = epic_with_two_running_subs() else {
        return;
    };
    let eng = e.eng.clone();
    *e.host.on_stop.lock().unwrap() = Some(Box::new(move |_| eng.schedule(P)));
    let (tx, rx) = std::sync::mpsc::channel();
    let eng = e.eng.clone();
    std::thread::spawn(move || {
        let r = eng.input(P, 1, Input::ResetToBacklog).map(|_| ());
        let _ = tx.send(r);
    });
    let done = rx.recv_timeout(Duration::from_secs(20));
    *e.host.on_stop.lock().unwrap() = None;
    let r = done.expect("reset_epic deadlocked: a host call re-entered the scheduler");
    r.unwrap();
    e.eng.idle();
    // Nothing restarted before the epic's own new run.
    let epic = e.eng.detail(P, 1).unwrap().run.expect("epic restarted");
    for id in [2u32, 3] {
        if let Some(r) = e.eng.detail(P, id).unwrap().run {
            assert!(r.id > epic.id, "T-{id} restarted mid-cascade");
        }
    }
}

#[test]
fn reset_epic_brings_an_archived_done_subtask_back() {
    let Some((e, _lead)) = epic_with_sub_in_review() else {
        return;
    };
    lead_merges(&e, 2);
    assert_eq!(state(&e, 2).state, TicketState::Done);
    e.eng.with_db(|db| db.archive_done(P)).unwrap();
    assert!(e.eng.tickets(P).unwrap().iter().all(|t| t.id != 2));
    let old = e.eng.with_db(|db| db.last_run(P, 2)).unwrap().unwrap();
    e.eng.input(P, 1, Input::ResetToBacklog).unwrap();
    e.eng.idle();
    // Visible again, and started again once the epic restarted.
    let t = e
        .eng
        .tickets(P)
        .unwrap()
        .into_iter()
        .find(|t| t.id == 2)
        .expect("the reset sub-task is back on the board");
    assert_ne!(t.state, TicketState::Done);
    let run = e.eng.detail(P, 2).unwrap().run.expect("started again");
    assert!(run.id > old.id);
}

/// An epic in Review whose sub-task was merged, then a new proposed
/// sub-task appeared (as a reviewer raise or the owner adding one does).
fn epic_in_review_with_open_child(cfg: Value) -> Option<Env> {
    let e = env(cfg)?;
    e.eng.create(P, nepic("Big", true)).unwrap();
    e.eng.create(P, nsub("Part", 1)).unwrap();
    crate::tickets::commands::ticket_start(&e.eng, P, 1).unwrap();
    e.eng.idle();
    to_review(&e, 2, "sub.txt", "sub\n");
    lead_merges(&e, 2);
    lead_submits(&e);
    assert_eq!(state(&e, 1).state, TicketState::Review);
    let mut late = nsub("Late", 1);
    late.proposed = true;
    e.eng.create(P, late).unwrap();
    Some(e)
}

#[test]
fn epic_cannot_be_approved_past_an_unfinished_subtask() {
    let Some(e) = epic_in_review_with_open_child(json!({"max_concurrent": 3})) else {
        return;
    };
    let main = base_sha(&e);
    let err = e.eng.input(P, 1, Input::Approve).unwrap_err().to_string();
    assert!(err.contains("1 sub-tasks are not done"), "{err}");
    let err = e
        .eng
        .input(
            P,
            1,
            Input::ManualMove {
                to: TicketState::Done,
            },
        )
        .unwrap_err()
        .to_string();
    assert!(err.contains("1 sub-tasks are not done"), "{err}");
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Review);
    assert_eq!(base_sha(&e), main, "nothing merged to base");
}

#[test]
fn reviewer_auto_merge_waits_for_the_owner_on_an_unfinished_epic() {
    let Some(e) =
        epic_in_review_with_open_child(json!({"max_concurrent": 3, "reviewer_auto_merge": true}))
    else {
        return;
    };
    let main = base_sha(&e);
    leave_sub_status(&e, 1, "reviewing");
    e.eng
        .input(
            P,
            1,
            Input::ReviewPass {
                summary: "fine".into(),
            },
        )
        .unwrap();
    e.eng.idle();
    let epic = state(&e, 1);
    assert_eq!(epic.state, TicketState::Review);
    assert_eq!(epic.sub_status, None, "waits for the owner, not merging");
    assert_eq!(base_sha(&e), main, "nothing merged to base");
}

#[test]
fn blocked_lead_resumes_even_when_subtasks_fill_the_slots() {
    let Some(e) = env(json!({"max_concurrent": 2})) else {
        return;
    };
    e.eng.create(P, nepic("Big", true)).unwrap();
    e.eng.create(P, nsub("Part A", 1)).unwrap();
    e.eng.create(P, nsub("Part B", 1)).unwrap();
    crate::tickets::commands::ticket_start(&e.eng, P, 1).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 2).state, TicketState::InProgress);
    assert_eq!(state(&e, 3).state, TicketState::InProgress);
    e.eng.block_directly(P, 1, "stopped: test", "test");
    assert_eq!(state(&e, 1).state, TicketState::Blocked);
    crate::tickets::commands::ticket_resume(&e.eng, P, 1, None).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
}

#[test]
fn reset_epic_returns_done_children_to_backlog() {
    let Some((e, _lead)) = epic_with_sub_in_review() else {
        return;
    };
    e.eng.create(P, nsub("Part B", 1)).unwrap();
    e.eng.idle();
    lead_merges(&e, 2);
    assert_eq!(state(&e, 2).state, TicketState::Done);
    let prompt = e
        .eng
        .reset_prompt(P, 1, &e.eng.tickets(P).unwrap()[0].clone());
    assert!(prompt.contains("will be redone: T-1.1"), "{prompt}");
    park_board(&e);
    e.eng.input(P, 1, Input::ResetToBacklog).unwrap();
    e.eng.idle();
    for id in [1, 2, 3] {
        assert_eq!(state(&e, id).state, TicketState::Backlog, "T-{id}");
    }
    let ev = e.eng.detail(P, 2).unwrap().events;
    assert!(ev.iter().any(|x| x.kind == "reset_with_epic"), "{ev:?}");
}

// ---- Usage limit ----

fn limit(e: &Env, until: Option<u64>) {
    *e.host.limited_until.lock().unwrap() = until;
}

#[test]
fn limit_holds_auto_start() {
    let Some(e) = env(json!({})) else {
        return;
    };
    limit(&e, Some(2_000));
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.schedule(P);
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Backlog);
}

#[test]
fn limit_holds_reviewers() {
    let Some(e) = started(reviewer_cfg()) else {
        return;
    };
    limit(&e, Some(2_000));
    to_review(&e, 1, "b.txt", "b\n");
    let t = state(&e, 1);
    assert_eq!(t.state, TicketState::Review);
    assert_eq!(t.sub_status.as_deref(), Some("reviewing"));
    assert_eq!(reviewer_tabs(&e), 0);
}

#[test]
fn manual_start_works_while_limited() {
    let Some(e) = env(json!({})) else {
        return;
    };
    limit(&e, Some(2_000));
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.start_if_free(P, 1).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
}

#[test]
fn hold_ends_when_clock_passes_reset() {
    let Some(e) = started(reviewer_cfg()) else {
        return;
    };
    limit(&e, Some(2_000));
    to_review(&e, 1, "b.txt", "b\n");
    e.eng.create(P, nt("next", false)).unwrap();
    e.eng.limit_tick();
    e.eng.idle();
    assert_eq!(state(&e, 2).state, TicketState::Backlog);
    assert_eq!(reviewer_tabs(&e), 0);

    limit(&e, None);
    e.eng.limit_tick();
    e.eng.idle();
    assert_eq!(state(&e, 2).state, TicketState::InProgress);
    assert_eq!(reviewer_tabs(&e), 1);
}

/// The board shows held tickets, so it hears when the hold starts, once.
#[test]
fn limit_tick_tells_the_board_when_the_limit_is_hit() {
    let Some(e) = env(json!({})) else {
        return;
    };
    e.eng.create(P, nt("parked", true)).unwrap();
    e.eng.idle();
    let changes = || {
        let c = e.host.calls();
        c.iter()
            .filter(|c| matches!(c, HostCall::BoardChanged))
            .count()
    };
    let before = changes();
    limit(&e, Some(2_000));
    e.eng.limit_tick();
    e.eng.limit_tick();
    assert_eq!(changes(), before + 1);
}

#[test]
fn limit_tick_is_quiet_when_nothing_changed() {
    let Some(e) = env(json!({})) else {
        return;
    };
    e.eng.create(P, nt("parked", true)).unwrap();
    e.eng.idle();
    let before = e.host.calls().len();
    e.eng.limit_tick();
    e.eng.limit_tick();
    e.eng.idle();
    assert_eq!(e.host.calls().len(), before);
}

#[path = "disk_tests.rs"]
mod disk_tests;
#[path = "proof_agent_tests.rs"]
mod proof_agent_tests;
#[path = "trigger_tests.rs"]
mod trigger_tests;

#[test]
fn approve_records_the_merge_commit() {
    for style in ["no_ff", "squash", "ff_only"] {
        let Some(e) = env(json!({ "merge_style": style })) else {
            return;
        };
        e.eng.create(P, nt("Add widget", false)).unwrap();
        e.eng.idle();
        to_review(&e, 1, "b.txt", "b\n");
        e.eng.approve(P, 1).unwrap();
        e.eng.idle();
        let t = state(&e, 1);
        assert_eq!(t.state, TicketState::Done, "{style}");
        assert_eq!(t.merge_sha, Some(base_sha(&e)), "{style}");
    }
}

#[test]
fn a_sub_task_records_none() {
    let Some(e) = env(json!({"max_concurrent": 3})) else {
        return;
    };
    e.eng.create(P, nepic("Big", true)).unwrap();
    e.eng.create(P, nsub("Part", 1)).unwrap();
    crate::tickets::commands::ticket_start(&e.eng, P, 1).unwrap();
    e.eng.idle();
    to_review(&e, 2, "sub.txt", "sub\n");
    e.eng.input(P, 2, Input::Approve).unwrap();
    e.eng.idle();
    e.eng.input(P, 2, Input::LeadMerge).unwrap();
    e.eng.idle();
    let t = state(&e, 2);
    assert_eq!((t.state, t.merge_sha), (TicketState::Done, None));
}

/// Count the starts that asked for fresh code; each one commits `fresh.txt` to
/// the base, as a Mac's work arriving would.
fn count_fresh_base(e: &Env) -> Arc<std::sync::atomic::AtomicUsize> {
    let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (n, repo) = (asked.clone(), e.repo_path.clone());
    *e.host.on_fresh_base.lock().unwrap() = Some(Box::new(move |_| {
        n.fetch_add(1, Ordering::SeqCst);
        std::fs::write(repo.join("fresh.txt"), "mac\n").unwrap();
        run_git(&repo, &["add", "."]);
        run_git(
            &repo,
            &["commit", "-q", "--allow-empty", "-m", "from the mac"],
        );
    }));
    asked
}

#[test]
fn start_cuts_the_worktree_after_fresh_code_arrives() {
    let Some(e) = env(json!({})) else { return };
    let asked = count_fresh_base(&e);
    e.eng.create(P, nt("Add widget", false)).unwrap();
    e.eng.idle();
    let run = e.eng.detail(P, 1).unwrap().run.unwrap();
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    assert!(run.worktree_path.join("fresh.txt").exists());
    assert_eq!(run.base_sha, base_sha(&e));
}

#[test]
fn start_of_a_sub_task_does_not_ask() {
    let Some(e) = env(json!({"max_concurrent": 3})) else {
        return;
    };
    let asked = count_fresh_base(&e);
    e.eng.create(P, nepic("Big", true)).unwrap();
    e.eng.create(P, nsub("Part", 1)).unwrap();
    crate::tickets::commands::ticket_start(&e.eng, P, 1).unwrap();
    e.eng.idle();
    assert!(
        e.eng.detail(P, 2).unwrap().run.is_some(),
        "sub-task started"
    );
    assert_eq!(asked.load(Ordering::SeqCst), 1, "only the epic asked");
}

/// A commit on a side branch, standing for the remote's tip.
fn remote_tip(e: &Env) -> String {
    run_git(&e.repo_path, &["checkout", "-q", "-b", "theirs"]);
    std::fs::write(e.repo_path.join("theirs.txt"), "t\n").unwrap();
    run_git(&e.repo_path, &["add", "."]);
    run_git(&e.repo_path, &["commit", "-q", "-m", "theirs"]);
    let sha = git::rev(&e.repo_path, "HEAD").unwrap();
    run_git(&e.repo_path, &["checkout", "-q", "main"]);
    sha
}

fn fix_ticket(e: &Env) -> String {
    let sha = remote_tip(e);
    e.eng
        .create(P, nt("Bring in work from devbox", true))
        .unwrap();
    e.eng.with_db(|db| db.set_merge_in(P, 1, &sha)).unwrap();
    crate::tickets::commands::ticket_ready(&e.eng, P, 1).unwrap();
    e.eng.idle();
    sha
}

#[test]
fn a_fix_ticket_lands_as_a_merge_commit() {
    let Some(e) = env(json!({"merge_style": "squash"})) else {
        return;
    };
    let sha = fix_ticket(&e);
    let run = e.eng.detail(P, 1).unwrap().run.unwrap();
    run_git(
        &run.worktree_path,
        &["merge", "-q", "--no-ff", "--no-edit", &sha],
    );
    e.eng.input(P, 1, submit()).unwrap();
    e.eng.idle();
    e.eng.approve(P, 1).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Done);
    assert!(git::contains(&e.repo_path, "refs/heads/main", &sha));
}

#[test]
fn a_fix_ticket_that_did_not_merge_goes_back_on_submit() {
    let Some(e) = env(json!({})) else { return };
    let sha = fix_ticket(&e);
    work(&e, 1, "other.txt", "o\n");
    let agent = agent_of(&e, 1);
    let err = e
        .eng
        .call(
            &agent,
            "ticket_submit_for_review",
            &json!({"summary": "done"}),
        )
        .unwrap_err();
    assert!(err.contains(&sha), "{err}");
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
}

// The stop log.

/// A board whose base `c.txt` has six lines, and ticket 1 in Review having
/// changed the first.
fn merger_board(cfg: Value) -> Option<Env> {
    let mut all = json!({"merger_for": "all", "merger_quiet_mins": 0});
    for (k, v) in cfg.as_object().unwrap() {
        all[k] = v.clone();
    }
    let e = env(all)?;
    std::fs::write(e.repo_path.join("c.txt"), "one\n2\n3\n4\n5\nsix\n").unwrap();
    run_git(&e.repo_path, &["add", "c.txt"]);
    run_git(&e.repo_path, &["commit", "-q", "-m", "c"]);
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.idle();
    to_review(&e, 1, "c.txt", "TICKET\n2\n3\n4\n5\nsix\n");
    Some(e)
}

fn commit_on_base(e: &Env, text: &str) {
    std::fs::write(e.repo_path.join("c.txt"), text).unwrap();
    run_git(&e.repo_path, &["commit", "-q", "-a", "-m", "base side"]);
}

fn owner_edits(e: &Env) {
    std::fs::write(e.repo_path.join("c.txt"), "OWNER\n2\n3\n4\n5\nsix\n").unwrap();
}

fn file(e: &Env) -> String {
    std::fs::read_to_string(e.repo_path.join("c.txt")).unwrap()
}

/// Every merger tab created so far: `(agent id, folder)`.
fn mergers(e: &Env) -> Vec<(String, std::path::PathBuf)> {
    e.host
        .calls()
        .into_iter()
        .filter_map(|c| match c {
            HostCall::CreateMergerTab { agent, cwd, .. } => Some((agent, cwd)),
            _ => None,
        })
        .collect()
}

fn approve_and_wait_for_merger(e: &Env, nth: usize) -> (String, std::path::PathBuf) {
    if nth == 1 {
        e.eng.approve(P, 1).unwrap();
    }
    wait_until("a merger tab", || mergers(e).len() >= nth);
    e.eng.idle();
    mergers(e)[nth - 1].clone()
}

fn resolve(e: &Env, agent: &str, level: u32) -> Result<String, String> {
    let args = json!({"report": "What clashed: c.txt", "level": level});
    let out = e.eng.merge_call(agent, "merge_resolved", &args);
    e.eng.idle();
    out
}

#[test]
fn a_base_conflict_starts_the_merger_not_the_agent() {
    let Some(e) = merger_board(json!({})) else {
        return;
    };
    commit_on_base(&e, "BASE\n2\n3\n4\n5\nsix\n");
    let prompted = prompts(&e).len();
    let (agent, cwd) = approve_and_wait_for_merger(&e, 1);
    assert_eq!(
        state(&e, 1).sub_status.as_deref(),
        Some("resolving conflict")
    );
    assert!(std::fs::read_to_string(cwd.join("c.txt"))
        .unwrap()
        .contains("<<<<<<<"));
    // Only the merger was prompted: the ticket's agent gets no rebase prompt.
    assert_eq!(prompts(&e).len(), prompted + 1);
    let listed = e
        .eng
        .merge_call(&agent, "merge_context", &json!({}))
        .unwrap();
    assert!(
        listed.contains("ticket.md") && listed.contains("other-side.md"),
        "{listed}"
    );
}

#[test]
fn a_resolved_base_conflict_is_checked_and_reviewed_again() {
    let Some(e) = merger_board(json!({"check_command": "true"})) else {
        return;
    };
    commit_on_base(&e, "BASE\n2\n3\n4\n5\nsix\n");
    let (agent, cwd) = approve_and_wait_for_merger(&e, 1);
    let checks = |e: &Env| {
        let d = e.eng.detail(P, 1).unwrap();
        d.events
            .iter()
            .filter(|ev| ev.kind == "checks_passed")
            .count()
    };
    let before = checks(&e);
    std::fs::write(cwd.join("c.txt"), "BOTH\n2\n3\n4\n5\nsix\n").unwrap();
    resolve(&e, &agent, 3).unwrap();
    assert_eq!(checks(&e), before + 1);
    assert_eq!(state(&e, 1).state, TicketState::Review);
    assert_eq!(file(&e), "BASE\n2\n3\n4\n5\nsix\n");
    e.eng.approve(P, 1).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Done);
    assert_eq!(file(&e), "BOTH\n2\n3\n4\n5\nsix\n");
}

#[test]
fn a_local_clash_lands_the_reviewed_commit() {
    let Some(e) = merger_board(json!({})) else {
        return;
    };
    owner_edits(&e);
    let (agent, cwd) = approve_and_wait_for_merger(&e, 1);
    assert!(std::fs::read_to_string(cwd.join("c.txt"))
        .unwrap()
        .contains("<<<<<<<"));
    std::fs::write(cwd.join("c.txt"), "BOTH\n2\n3\n4\n5\nsix\n").unwrap();
    resolve(&e, &agent, 3).unwrap();
    assert_eq!(state(&e, 1).state, TicketState::Done);
    assert_eq!(file(&e), "BOTH\n2\n3\n4\n5\nsix\n");
    // The commit is the reviewed ticket; the owner's edit stays uncommitted.
    let committed = std::process::Command::new("git")
        .args(["show", "HEAD:c.txt"])
        .current_dir(&e.repo_path)
        .output()
        .unwrap();
    assert_eq!(committed.stdout, b"TICKET\n2\n3\n4\n5\nsix\n");
    assert!(!cwd.exists(), "the merger's worktree is removed");
}

#[test]
fn the_merger_may_only_change_the_clashing_files() {
    let Some(e) = merger_board(json!({})) else {
        return;
    };
    owner_edits(&e);
    let (agent, cwd) = approve_and_wait_for_merger(&e, 1);
    let err = resolve(&e, &agent, 3).unwrap_err();
    assert!(err.contains("markers") && err.contains("c.txt"), "{err}");
    std::fs::write(cwd.join("c.txt"), "BOTH\n2\n3\n4\n5\nsix\n").unwrap();
    std::fs::write(cwd.join("a.txt"), "extra\n").unwrap();
    let err = resolve(&e, &agent, 3).unwrap_err();
    assert!(err.contains("a.txt"), "{err}");
    assert_eq!(file(&e), "OWNER\n2\n3\n4\n5\nsix\n");
}

#[test]
fn it_waits_until_files_are_quiet() {
    let Some(e) = merger_board(json!({"merger_quiet_mins": 2})) else {
        return;
    };
    let real = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    e.host.set_now(real);
    owner_edits(&e);
    e.eng.approve(P, 1).unwrap();
    wait_for_merge_waiting(&e);
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert!(mergers(&e).is_empty());
    e.host.set_now(real + 3 * 60 * 1000);
    wait_until("a merger tab", || mergers(&e).len() == 1);
}

#[test]
fn edits_during_the_work_start_it_again() {
    let Some(e) = merger_board(json!({"merger_max_attempts": 1})) else {
        return;
    };
    owner_edits(&e);
    let (agent, cwd) = approve_and_wait_for_merger(&e, 1);
    std::fs::write(e.repo_path.join("c.txt"), "OWNER 2\n2\n3\n4\n5\nsix\n").unwrap();
    std::fs::write(cwd.join("c.txt"), "BOTH\n2\n3\n4\n5\nsix\n").unwrap();
    let said = resolve(&e, &agent, 3).unwrap();
    assert!(said.contains("changed"), "{said}");
    let (_, cwd) = approve_and_wait_for_merger(&e, 2);
    assert!(std::fs::read_to_string(cwd.join("c.txt"))
        .unwrap()
        .contains("OWNER 2"));
}

#[test]
fn two_failed_attempts_alert_once_with_the_report() {
    let Some(e) = merger_board(json!({})) else {
        return;
    };
    owner_edits(&e);
    for nth in 1..=2 {
        let (agent, _) = approve_and_wait_for_merger(&e, nth);
        let args = json!({"report": "Why: they disagree"});
        e.eng.merge_call(&agent, "merge_give_up", &args).unwrap();
    }
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert_eq!(mergers(&e).len(), 2);
    let alerts = waiting_alerts(&e);
    assert_eq!(alerts.len(), 1, "{alerts:?}");
    assert!(alerts[0].contains("they disagree"), "{alerts:?}");
    discard(&e, "c.txt");
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Done);
}

#[test]
fn a_level_above_the_limit_waits_for_the_owner() {
    for (cfg, level) in [
        (json!({"merger_decides_up_to": 4}), 8),
        (json!({"merger_show_first": true}), 2),
    ] {
        let Some(e) = merger_board(cfg) else { return };
        owner_edits(&e);
        let (agent, cwd) = approve_and_wait_for_merger(&e, 1);
        std::fs::write(cwd.join("c.txt"), "BOTH\n2\n3\n4\n5\nsix\n").unwrap();
        resolve(&e, &agent, level).unwrap();
        assert_eq!(state(&e, 1).state, TicketState::Review);
        assert_eq!(
            state(&e, 1).sub_status.as_deref(),
            Some("waiting for you to apply")
        );
        assert_eq!(file(&e), "OWNER\n2\n3\n4\n5\nsix\n");
        assert_eq!(waiting_alerts(&e).len(), 1);
    }
}

/// The merger's result on a board where agents decide up to 10 and the merger
/// is "Same as agents".
fn same_as_agents_at_10(level: u32) -> Option<Env> {
    let e = merger_board(json!({"agents_decide_up_to": 10}))?;
    owner_edits(&e);
    let (agent, cwd) = approve_and_wait_for_merger(&e, 1);
    std::fs::write(cwd.join("c.txt"), "BOTH\n2\n3\n4\n5\nsix\n").unwrap();
    resolve(&e, &agent, level).unwrap();
    Some(e)
}

#[test]
fn same_as_agents_at_10_still_holds_a_10() {
    let Some(e) = same_as_agents_at_10(10) else {
        return;
    };
    assert_eq!(
        state(&e, 1).sub_status.as_deref(),
        Some("waiting for you to apply")
    );
    let why = merger_stop(&e).reason;
    assert!(why.contains("above 9"), "{why}");
}

#[test]
fn same_as_agents_at_10_settles_a_9() {
    let Some(e) = same_as_agents_at_10(9) else {
        return;
    };
    assert_ne!(
        state(&e, 1).sub_status.as_deref(),
        Some("waiting for you to apply")
    );
    assert!(waiting_alerts(&e).is_empty());
}

#[test]
fn a_restart_starts_the_merger_again() {
    let Some(e) = merger_board(json!({"merger_max_attempts": 1})) else {
        return;
    };
    owner_edits(&e);
    let (agent, _) = approve_and_wait_for_merger(&e, 1);
    e.host.kill(&agent);
    e.eng.reconcile_all();
    wait_until("a second merger", || mergers(&e).len() == 2);
}

#[test]
fn a_private_chat_never_reaches_the_merger() {
    let Some(e) = merger_board(json!({})) else {
        return;
    };
    e.host.set_editors(vec![
        EditSession {
            agent_id: "secret-tab".into(),
            name: "diary".into(),
            private: true,
            last_ms: 1,
        },
        EditSession {
            agent_id: "open-tab".into(),
            name: "helper".into(),
            private: false,
            last_ms: 2,
        },
    ]);
    e.host.set_text("secret-tab", "MY PRIVATE WORDS");
    e.host.set_text("open-tab", "public words");
    owner_edits(&e);
    let (agent, _) = approve_and_wait_for_merger(&e, 1);
    let listed = e
        .eng
        .merge_call(&agent, "merge_context", &json!({}))
        .unwrap();
    let mut all = String::new();
    for path in listed.lines().filter_map(|l| l.strip_prefix("- ")) {
        all.push_str(&std::fs::read_to_string(path).unwrap());
    }
    assert!(
        !all.contains("MY PRIVATE WORDS") && !all.contains("diary"),
        "{all}"
    );
    assert!(all.contains("a private chat edited this"), "{all}");
    assert!(all.contains("public words"), "{all}");
    // Both sides can be asked; the private one can't.
    let asked: Vec<String> = e
        .host
        .calls()
        .into_iter()
        .find_map(|c| match c {
            HostCall::AllowAsks { asker, targets } if asker == agent => Some(targets),
            _ => None,
        })
        .unwrap();
    let ticket_agent = e.eng.detail(P, 1).unwrap().ticket;
    assert_eq!(asked.len(), 2, "{asked:?} {ticket_agent:?}");
    assert!(asked.contains(&"open-tab".to_string()));
    assert!(!asked.contains(&"secret-tab".to_string()));
}

#[test]
fn sessions_are_told_what_the_merger_changed() {
    let Some(e) = merger_board(json!({})) else {
        return;
    };
    e.host.set_editors(vec![EditSession {
        agent_id: "open-tab".into(),
        name: "helper".into(),
        private: false,
        last_ms: 2,
    }]);
    owner_edits(&e);
    let (agent, cwd) = approve_and_wait_for_merger(&e, 1);
    std::fs::write(cwd.join("c.txt"), "BOTH\n2\n3\n4\n5\nsix\n").unwrap();
    resolve(&e, &agent, 3).unwrap();
    let told = e.host.calls().into_iter().any(|c| {
        matches!(c, HostCall::Note { agent, text } if agent == "open-tab" && text.contains("c.txt"))
    });
    assert!(told);
}

/// A local clash the merger settled, held for the owner to apply.
fn held(cfg: Value) -> Option<(Env, std::path::PathBuf)> {
    let mut all = json!({"merger_show_first": true});
    for (k, v) in cfg.as_object().unwrap() {
        all[k] = v.clone();
    }
    let e = merger_board(all)?;
    owner_edits(&e);
    let (agent, cwd) = approve_and_wait_for_merger(&e, 1);
    std::fs::write(cwd.join("c.txt"), "BOTH\n2\n3\n4\n5\nsix\n").unwrap();
    resolve(&e, &agent, 3).unwrap();
    Some((e, cwd))
}

fn view(e: &Env) -> crate::tickets::merger::MergeView {
    e.eng.merge_view(P, 1).unwrap().expect("a merger result")
}

#[test]
fn accept_lands_what_was_shown() {
    let Some((e, _)) = held(json!({})) else {
        return;
    };
    let v = view(&e);
    assert!(v.waiting && !v.can_undo);
    assert_eq!(v.files.len(), 1);
    assert!(
        v.files[0].diff.contains("-OWNER") && v.files[0].diff.contains("+BOTH"),
        "{}",
        v.files[0].diff
    );
    assert_eq!(v.report, "What clashed: c.txt");
    e.eng.merge_accept(P, 1).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Done);
    assert_eq!(file(&e), "BOTH\n2\n3\n4\n5\nsix\n");
    let v = view(&e);
    assert!(!v.waiting && v.can_undo);
}

#[test]
fn accept_after_the_files_changed_works_again() {
    let Some((e, _)) = held(json!({})) else {
        return;
    };
    std::fs::write(e.repo_path.join("c.txt"), "OWNER 2\n2\n3\n4\n5\nsix\n").unwrap();
    e.eng.merge_accept(P, 1).unwrap();
    let (agent, cwd) = approve_and_wait_for_merger(&e, 2);
    assert!(std::fs::read_to_string(cwd.join("c.txt"))
        .unwrap()
        .contains("OWNER 2"));
    std::fs::write(cwd.join("c.txt"), "BOTH 2\n2\n3\n4\n5\nsix\n").unwrap();
    resolve(&e, &agent, 3).unwrap();
    assert!(view(&e).files[0].diff.contains("+BOTH 2"));
    assert_eq!(file(&e), "OWNER 2\n2\n3\n4\n5\nsix\n");
}

#[test]
fn send_back_gives_the_merger_the_notes() {
    let Some((e, _)) = held(json!({})) else {
        return;
    };
    e.eng.merge_send_back(P, 1, "keep my first line").unwrap();
    let (agent, _) = approve_and_wait_for_merger(&e, 2);
    let listed = e
        .eng
        .merge_call(&agent, "merge_context", &json!({}))
        .unwrap();
    let notes = listed
        .lines()
        .filter_map(|l| l.strip_prefix("- "))
        .find(|p| p.ends_with("owner-notes.md"))
        .expect("owner notes");
    assert!(std::fs::read_to_string(notes)
        .unwrap()
        .contains("keep my first line"));
    // It was one of the two attempts: giving up now is the last.
    e.eng
        .merge_call(&agent, "merge_give_up", &json!({"report": "no"}))
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert_eq!(mergers(&e).len(), 2);
}

#[test]
fn undo_restores_the_exact_bytes() {
    let Some((e, _)) = held(json!({})) else {
        return;
    };
    e.eng.merge_accept(P, 1).unwrap();
    e.eng.idle();
    let head = base_sha(&e);
    e.eng.merge_undo(P, view(&e).id).unwrap();
    assert_eq!(file(&e), "OWNER\n2\n3\n4\n5\nsix\n");
    assert_eq!(base_sha(&e), head);
    assert!(!view(&e).can_undo);
    assert!(has_event(&e, 1, "merger_undone"));
}

#[test]
fn undo_is_refused_when_the_file_changed_since() {
    let Some((e, _)) = held(json!({})) else {
        return;
    };
    e.eng.merge_accept(P, 1).unwrap();
    e.eng.idle();
    std::fs::write(e.repo_path.join("c.txt"), "later\n").unwrap();
    let err = e.eng.merge_undo(P, view(&e).id).unwrap_err().to_string();
    assert!(err.contains("c.txt") && err.contains("0.local"), "{err}");
    assert_eq!(file(&e), "later\n");
}

use crate::tickets::stops::{EndedBy, Stop, StopKind};

fn stops(e: &Env) -> Vec<Stop> {
    e.eng.with_db(|db| db.stops(P)).unwrap()
}

fn stop_of(e: &Env, id: u32) -> Stop {
    let mut all: Vec<Stop> = stops(e).into_iter().filter(|s| s.ticket_id == id).collect();
    assert_eq!(all.len(), 1, "{all:?}");
    all.remove(0)
}

fn ask(question: &str, level: Option<u32>) -> Input {
    Input::Ask {
        question: question.into(),
        detail: None,
        file: None,
        approval: false,
        level,
        must_ask_reason: None,
        options: Vec::new(),
    }
}

/// Started tickets 1..=n, all In Progress.
fn running(cfg: Value, n: u32) -> Option<Env> {
    let mut cfg = cfg;
    cfg["max_concurrent"] = json!(10);
    let e = env(cfg)?;
    for i in 1..=n {
        e.eng.create(P, nt(&format!("job {i}"), false)).unwrap();
    }
    e.eng.idle();
    Some(e)
}

fn force(e: &Env, id: u32, state: TicketState, sub: Option<&str>) {
    e.eng
        .with_db(|db| {
            db.transition(P, id, |t| {
                t.state = state;
                t.sub_status = sub.map(String::from);
                t.blocked_reason = None;
                Ok(vec![])
            })
        })
        .unwrap();
}

#[test]
fn asking_opens_a_stop_and_answering_closes_it() {
    let Some(e) = running(json!({}), 1) else {
        return;
    };
    e.host.set_now(5_000);
    e.eng.input(P, 1, ask("which way?", Some(8))).unwrap();
    let s = stop_of(&e, 1);
    assert_eq!(s.kind, StopKind::Question);
    assert_eq!(s.level, Some(8));
    assert_eq!(s.reason, "which way?");
    assert_eq!(s.title, "job 1");
    assert_eq!(s.opened_ms, 5_000);
    assert_eq!(s.agent_id.as_deref(), Some(agent_of(&e, 1).as_str()));
    assert!(s.run_id.is_some());
    assert_eq!((s.closed_ms, s.ended_by), (None, None));

    e.host.set_now(9_000);
    e.eng.answer(P, 1, "left").unwrap();
    let s = stop_of(&e, 1);
    assert_eq!(s.closed_ms, Some(9_000));
    assert_eq!(s.ended_by, Some(EndedBy::Owner));
    assert_eq!(s.outcome.as_deref(), Some("left"));
}

#[test]
fn each_block_kind_opens_its_stop() {
    let Some(e) = running(
        json!({"max_nudges": 0, "max_check_retries": 1, "auto_rebase_on_behind": false}),
        6,
    ) else {
        return;
    };
    e.eng.input(P, 1, ask("?", None)).unwrap();
    e.eng.input(P, 2, Input::PermissionStale).unwrap();
    e.eng.input(P, 3, Input::TurnEnded).unwrap();
    force(&e, 4, TicketState::InProgress, Some("running checks"));
    let output_tail = "boom".to_string();
    e.eng
        .input(P, 4, Input::ChecksFailed { output_tail })
        .unwrap();
    let error = Some("tab died".to_string());
    e.eng.input(P, 5, Input::TabExited { error }).unwrap();
    force(&e, 6, TicketState::Review, Some("merging"));
    let error = "conflict in a.txt".to_string();
    let conflict = true;
    e.eng
        .input(P, 6, Input::MergeFailed { error, conflict })
        .unwrap();
    let kinds: Vec<_> = (1..=6).map(|id| stop_of(&e, id).kind).collect();
    assert_eq!(
        kinds,
        [
            StopKind::Question,
            StopKind::Permission,
            StopKind::Stopped,
            StopKind::Checks,
            StopKind::TabExited,
            StopKind::MergeFailed
        ]
    );
    assert_eq!(stop_of(&e, 5).reason, "tab died");
}

#[test]
fn a_waiting_merge_is_one_stop() {
    let Some(e) = running(json!({}), 1) else {
        return;
    };
    force(&e, 1, TicketState::Review, Some("merging"));
    for _ in 0..3 {
        let error = "main checkout has edits".to_string();
        e.eng
            .input(
                P,
                1,
                Input::MergeWaiting {
                    error,
                    alert: false,
                },
            )
            .unwrap();
        e.eng.input(P, 1, Input::MergeResume).unwrap();
    }
    let s = stop_of(&e, 1);
    assert_eq!(s.kind, StopKind::MergeWaiting);
    assert_eq!(s.tries, 3);
    assert_eq!(s.closed_ms, None);
    let events = e.eng.detail(P, 1).unwrap().events;
    let waits = events
        .iter()
        .filter(|ev| ev.kind == "merge_waiting")
        .count();
    assert_eq!(waits, 1);
}

#[test]
fn review_gave_up_and_reviewer_failed_open_stops() {
    let Some(e) = running(json!({"reviewer_max_rounds": 0}), 2) else {
        return;
    };
    force(&e, 1, TicketState::Review, Some("reviewing"));
    let notes = "still wrong".to_string();
    e.eng.input(P, 1, Input::ReviewSendBack { notes }).unwrap();
    force(&e, 2, TicketState::Review, Some("reviewing"));
    let error = "reviewer died".to_string();
    e.eng.input(P, 2, Input::ReviewerFailed { error }).unwrap();
    assert_eq!(stop_of(&e, 1).kind, StopKind::ReviewRounds);
    assert_eq!(stop_of(&e, 1).reason, "still wrong");
    assert_eq!(stop_of(&e, 2).kind, StopKind::ReviewerFailed);
    assert_eq!(stop_of(&e, 2).reason, "reviewer died");

    let notes = "fix it".to_string();
    e.eng.input(P, 1, Input::SendBack { notes }).unwrap();
    assert_eq!(stop_of(&e, 1).ended_by, Some(EndedBy::Owner));
}

#[test]
fn a_stop_closed_by_a_merge_is_ended_by_hmux() {
    let Some(e) = running(json!({}), 1) else {
        return;
    };
    force(&e, 1, TicketState::Review, Some("merging"));
    let error = "edits".to_string();
    e.eng
        .input(
            P,
            1,
            Input::MergeWaiting {
                error,
                alert: false,
            },
        )
        .unwrap();
    e.eng.input(P, 1, Input::MergeResume).unwrap();
    e.eng.input(P, 1, Input::MergeOk).unwrap();
    let s = stop_of(&e, 1);
    assert_eq!(s.ended_by, Some(EndedBy::Hmux));
    assert_eq!(s.outcome.as_deref(), Some("merged"));
}

#[test]
fn an_agent_that_carries_on_closes_its_own_stop() {
    let Some(e) = running(json!({}), 1) else {
        return;
    };
    e.eng.input(P, 1, Input::PermissionStale).unwrap();
    e.eng.input(P, 1, submit()).unwrap();
    assert_eq!(stop_of(&e, 1).ended_by, Some(EndedBy::Agent));
}

#[test]
fn decided_events_keep_the_chat_mark() {
    let Some(e) = running(json!({}), 1) else {
        return;
    };
    let agent = agent_of(&e, 1);
    e.host.set_mark(&agent, "41");
    e.eng
        .input(
            P,
            1,
            Input::Decided {
                event: "decided",
                payload: json!({"question": "q", "decision": "d"}),
                step: None,
            },
        )
        .unwrap();
    e.eng.input(P, 1, ask("?", None)).unwrap();
    let events = e.eng.detail(P, 1).unwrap().events;
    for kind in ["decided", "ask"] {
        let ev = events.iter().find(|ev| ev.kind == kind).unwrap();
        assert_eq!(ev.payload["agent"], agent.as_str(), "{kind}");
        assert_eq!(ev.payload["mark"], "41", "{kind}");
    }
    assert_eq!(stop_of(&e, 1).chat_mark.as_deref(), Some("41"));
}

#[test]
fn deleting_a_ticket_keeps_its_history() {
    let Some(e) = running(json!({}), 1) else {
        return;
    };
    let run = e.eng.detail(P, 1).unwrap().run.unwrap();
    e.eng
        .with_db(|db| {
            db.add_check(&crate::tickets::CheckRecord {
                run_id: run.id,
                command: "true".into(),
                exit_code: Some(0),
                timed_out: false,
                output_tail: "ok".into(),
                started_ms: 1,
                ended_ms: 2,
            })
        })
        .unwrap();
    e.eng.input(P, 1, ask("?", None)).unwrap();
    e.eng.delete(P, 1).unwrap();
    e.eng.idle();
    e.eng
        .with_db(|db| {
            assert!(db.ticket(P, 1)?.is_none());
            let events = db.events(P, 1)?;
            assert_eq!(events.last().unwrap().kind, "deleted");
            assert!(events.iter().any(|ev| ev.kind == "ask"));
            assert_eq!(db.checks(run.id)?.len(), 1);
            let last = db.last_run(P, 1)?.unwrap();
            assert_eq!(last.outcome.as_deref(), Some("deleted"));
            assert!(last.ended_ms.is_some());
            assert!(db.active_run(P, 1)?.is_none());
            assert!(db.run_by_agent(&run.agent_id)?.is_none());
            assert!(db.reviewing_runs(P)?.is_empty());
            Ok::<_, anyhow::Error>(())
        })
        .unwrap();
    let s = stop_of(&e, 1);
    assert_eq!(s.ended_by, Some(EndedBy::Owner));
    assert_eq!(s.outcome.as_deref(), Some("deleted"));
    assert_eq!(s.title, "job 1");
    assert!(s.deleted);
    let report = crate::tickets::stops::debug_report(&e.eng, P, 1).unwrap();
    assert!(
        report.contains("job 1") && report.contains("deleted"),
        "{report}"
    );
}

#[test]
fn the_debug_report_has_everything_in_order() {
    let Some(e) = running(json!({}), 1) else {
        return;
    };
    let run = e.eng.detail(P, 1).unwrap().run.unwrap();
    e.eng
        .with_db(|db| {
            db.add_check(&crate::tickets::CheckRecord {
                run_id: run.id,
                command: "cargo test".into(),
                exit_code: Some(101),
                timed_out: false,
                output_tail: "test boom ... FAILED".into(),
                started_ms: 2_000,
                ended_ms: 3_000,
            })
        })
        .unwrap();
    e.host.set_now(86_400_000 + 3_600_000);
    e.eng.input(P, 1, ask("which way?", Some(8))).unwrap();
    e.eng.answer(P, 1, "left").unwrap();
    let report = crate::tickets::stops::debug_report(&e.eng, P, 1).unwrap();
    let at = |needle: &str| {
        report
            .find(needle)
            .unwrap_or_else(|| panic!("no {needle} in:\n{report}"))
    };
    assert!(at("T-1 job 1") < at("Runs"));
    assert!(at("Runs") < at("Events"));
    assert!(at("Events") < at("Checks"));
    assert!(at("Checks") < at("Stops"));
    at(&run.branch);
    at("1970-01-02 01:00:00");
    at(r#""question":"which way?""#);
    at("test boom ... FAILED");
    at("exit 101");
    at("ended by owner: left");
}

// Checks run one at a time.

#[test]
fn two_checks_never_overlap() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let cmd = format!(
        "echo start >> {0}; sleep 0.4; echo end >> {0}",
        log.display()
    );
    let Some(a) = running(json!({"check_command": cmd}), 1) else {
        return;
    };
    let Some(b) = running(json!({"check_command": cmd}), 1) else {
        return;
    };
    a.eng.input(P, 1, submit()).unwrap();
    b.eng.input(P, 1, submit()).unwrap();
    a.eng.idle();
    b.eng.idle();
    let lines = std::fs::read_to_string(&log).unwrap();
    assert_eq!(lines, "start\nend\nstart\nend\n");
}

#[test]
fn a_queued_check_says_so() {
    let Some(e) = running(json!({"check_command": "true"}), 1) else {
        return;
    };
    let slot = crate::tickets::checks::slot("a test", || true);
    e.eng.input(P, 1, submit()).unwrap();
    wait_until("queued", || e.eng.checks_queued(P, 1));
    drop(slot);
    e.eng.idle();
    assert!(!e.eng.checks_queued(P, 1));
    assert_eq!(state(&e, 1).state, TicketState::Review);
}

fn checks(e: &Env, id: u32) -> Option<ChecksDto> {
    e.eng.checks_of(P, id)
}

fn is(e: &Env, id: u32, state: ChecksState) -> bool {
    checks(e, id).is_some_and(|c| c.state == state)
}

#[test]
fn a_waiting_check_names_the_holder() {
    for (what, holder) in [
        (format!("hmux checks for T-7 of {P}"), Some("T-7")),
        ("a test".to_string(), None),
    ] {
        let Some(e) = running(json!({"check_command": "true"}), 1) else {
            return;
        };
        let slot = crate::tickets::checks::slot(&what, || true);
        e.eng.input(P, 1, submit()).unwrap();
        // The lock is shared by the tests of this process: another may hold it.
        wait_until("waiting", || is(&e, 1, ChecksState::Waiting));
        if slot.is_some() {
            wait_until("holder", || {
                checks(&e, 1).is_some_and(|c| c.holder.as_deref() == holder)
            });
        }
        drop(slot);
        e.eng.idle();
        assert_eq!(checks(&e, 1), None);
    }
}

#[test]
fn two_submitted_tickets_one_runs_one_waits() {
    let Some(e) = running(json!({"check_command": "sleep 1", "max_concurrent": 2}), 2) else {
        return;
    };
    e.eng.input(P, 1, submit()).unwrap();
    wait_until("running", || is(&e, 1, ChecksState::Running));
    e.eng.input(P, 2, submit()).unwrap();
    wait_until("second waits", || {
        checks(&e, 2).is_some_and(|c| c.holder.as_deref() == Some("T-1"))
    });
    assert!(is(&e, 1, ChecksState::Running));
    assert!(e.eng.checks_queued(P, 2));
    assert!(!e.eng.checks_queued(P, 1));
    e.eng.idle();
    assert!(e.eng.agent_checks().is_empty());
}

#[test]
fn a_reset_ticket_shows_no_checks() {
    // While it waits for its turn.
    let Some(e) = running(json!({"check_command": "true"}), 1) else {
        return;
    };
    let slot = crate::tickets::checks::slot("a test", || true);
    e.eng.input(P, 1, submit()).unwrap();
    wait_until("waiting", || is(&e, 1, ChecksState::Waiting));
    // Checks in flight refuse a reset: the owner stops the ticket first.
    e.eng.block_all_stopped();
    assert_eq!(checks(&e, 1), None);
    e.eng.input(P, 1, Input::ResetToBacklog).unwrap();
    assert_eq!(checks(&e, 1), None);
    assert!(e.eng.agent_checks().is_empty());
    drop(slot);
    e.eng.idle();
    // While the command runs.
    let Some(e) = running(json!({"check_command": "sleep 1"}), 1) else {
        return;
    };
    e.eng.input(P, 1, submit()).unwrap();
    wait_until("running", || is(&e, 1, ChecksState::Running));
    e.eng.block_all_stopped();
    assert_eq!(checks(&e, 1), None);
    assert!(e.eng.agent_checks().is_empty());
    e.eng.input(P, 1, Input::ResetToBacklog).unwrap();
    assert_eq!(checks(&e, 1), None);
    assert!(e.eng.agent_checks().is_empty());
    e.eng.idle();
}

/// A check command that waits for the gate: each release lets one command
/// through, with the exit code written.
fn gated_check(dir: &Path) -> (String, impl Fn(&str)) {
    let gate = dir.join("gate");
    let tmp = dir.join("tmp");
    let command = format!(
        "until [ -e '{g}' ]; do [ -d '{d}' ] || exit 1; sleep 0.02; done; r=$(cat '{g}'); rm '{g}'; exit $r",
        g = gate.display(),
        d = dir.display()
    );
    let release = move |code: &str| {
        std::fs::write(&tmp, code).unwrap();
        std::fs::rename(&tmp, &gate).unwrap();
    };
    (command, release)
}

#[test]
fn an_old_check_does_not_clear_a_new_one() {
    // The old command passes, then fails: neither result is the new run's.
    for old_exit in ["0", "1"] {
        let dir = tempfile::tempdir().unwrap();
        let (command, release) = gated_check(dir.path());
        let Some(e) = running(json!({"check_command": command}), 1) else {
            return;
        };
        e.eng.input(P, 1, submit()).unwrap();
        wait_until("running", || is(&e, 1, ChecksState::Running));
        e.eng.block_all_stopped();
        e.eng.input(P, 1, Input::ResetToBacklog).unwrap();
        // Auto-start picks it up again, as a new run.
        wait_until("started again", || {
            state(&e, 1).state == TicketState::InProgress
                && e.eng.with_db(|db| db.active_run(P, 1)).unwrap().is_some()
        });
        e.eng.input(P, 1, submit()).unwrap();
        wait_until("waits behind itself", || is(&e, 1, ChecksState::Waiting));
        assert_eq!(checks(&e, 1).unwrap().holder, None);
        release(old_exit);
        // The old check leaves the registry only once it is done with its result.
        wait_until("old check gone", || {
            e.eng.check_entries(Some((P, 1))).len() == 1
        });
        wait_until("new run runs", || is(&e, 1, ChecksState::Running));
        let t = state(&e, 1);
        assert_eq!(t.state, TicketState::InProgress, "old exit {old_exit}");
        assert_eq!(t.sub_status.as_deref(), Some("running checks"));
        release("0");
        e.eng.idle();
        assert_eq!(state(&e, 1).state, TicketState::Review);
    }
}

/// T-1 approved and running its gated check before the merge, with the
/// base's commit and the run from before. `late` commits after the submit, so
/// the check is the one before a changed branch is refused.
fn pre_merge_check(e: &Env, release: &impl Fn(&str), late: bool) -> (String, crate::tickets::Run) {
    release("0");
    to_review(e, 1, "b.txt", "b\n");
    if late {
        work(e, 1, "late.txt", "late\n");
    }
    let base = base_sha(e);
    let run = e.eng.with_db(|db| db.active_run(P, 1)).unwrap().unwrap();
    e.eng.approve(P, 1).unwrap();
    wait_until("running", || is(e, 1, ChecksState::Running));
    (base, run)
}

#[test]
fn a_stale_pre_merge_check_leaves_the_new_run_alone() {
    for late_commit in [false, true] {
        for old_exit in ["0", "1"] {
            let case = format!("late_commit={late_commit}, old_exit={old_exit}");
            let dir = tempfile::tempdir().unwrap();
            let (command, release) = gated_check(dir.path());
            let cfg = json!({"check_command": command, "rerun_checks_before_merge": "always"});
            let Some(e) = running(cfg, 1) else {
                return;
            };
            let (base, old) = pre_merge_check(&e, &release, late_commit);
            e.eng.block_stopped(P, 1, TicketState::Review);
            assert_eq!(state(&e, 1).state, TicketState::Blocked, "{case}");
            // A new title gives the new run's branch another name.
            e.eng
                .with_db(|db| {
                    db.transition(P, 1, |t| {
                        t.title = "renamed".to_string();
                        Ok(vec![])
                    })
                })
                .unwrap();
            e.eng.input(P, 1, Input::ResetToBacklog).unwrap();
            wait_until("started again", || {
                state(&e, 1).state == TicketState::InProgress
                    && e.eng
                        .with_db(|db| db.active_run(P, 1))
                        .unwrap()
                        .is_some_and(|r| r.id != old.id)
            });
            force(&e, 1, TicketState::Review, Some("merging"));
            let new = e.eng.with_db(|db| db.active_run(P, 1)).unwrap().unwrap();
            release(old_exit);
            e.eng.idle();
            let t = state(&e, 1);
            assert_eq!(t.state, TicketState::Review, "{case}");
            assert_eq!(t.sub_status.as_deref(), Some("merging"), "{case}");
            let after = e.eng.with_db(|db| db.active_run(P, 1)).unwrap().unwrap();
            assert_eq!(format!("{after:?}"), format!("{new:?}"), "{case}");
            let events = e.eng.with_db(|db| db.events(P, 1)).unwrap();
            for kind in ["checks_failed", "merge_error", "branch_changed"] {
                assert!(events.iter().all(|x| x.kind != kind), "{kind}, {case}");
            }
            assert_eq!(base_sha(&e), base, "{case}");
        }
    }
}

#[test]
fn a_ticket_blocked_during_its_pre_merge_check_is_not_merged() {
    let dir = tempfile::tempdir().unwrap();
    let (command, release) = gated_check(dir.path());
    let cfg = json!({"check_command": command, "rerun_checks_before_merge": "always"});
    let Some(e) = running(cfg, 1) else {
        return;
    };
    let (base, run) = pre_merge_check(&e, &release, false);
    e.eng.block_stopped(P, 1, TicketState::Review);
    release("0");
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Blocked);
    assert_eq!(base_sha(&e), base);
    assert!(e.eng.with_db(|db| db.active_run(P, 1)).unwrap().is_some());
    assert!(branch_exists(&e, &run.branch));
}

#[test]
fn checks_end_without_a_gap() {
    for (command, passes) in [("true", true), ("false", false)] {
        let Some(e) = running(json!({"check_command": command}), 1) else {
            return;
        };
        e.eng.input(P, 1, submit()).unwrap();
        e.eng.idle();
        let t = state(&e, 1);
        if passes {
            assert_eq!(t.state, TicketState::Review);
        } else {
            assert_eq!(t.state, TicketState::InProgress);
            assert_eq!(t.sub_status, None);
        }
        assert_eq!(checks(&e, 1), None);
        let calls = e.host.calls();
        let applied = calls
            .iter()
            .rposition(|c| match c {
                HostCall::Notify { .. } => passes,
                HostCall::Prompt { text, .. } => !passes && text.contains("checks"),
                _ => false,
            })
            .expect("the result was applied");
        let last = calls
            .iter()
            .rposition(|c| *c == HostCall::AgentsChanged)
            .expect("the app was told");
        assert!(last > applied, "{calls:?}");
    }
}

#[test]
fn the_timeout_starts_when_the_check_does() {
    let Some(e) = running(json!({"check_command": "true", "check_timeout_secs": 5}), 1) else {
        return;
    };
    let slot = crate::tickets::checks::slot("a test", || true);
    e.eng.input(P, 1, submit()).unwrap();
    wait_until("queued", || e.eng.checks_queued(P, 1));
    // Longer than the timeout, which leaves a loaded machine time to run it.
    std::thread::sleep(Duration::from_millis(5_300));
    drop(slot);
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Review);
}

#[test]
fn a_stopped_ticket_leaves_the_check_queue() {
    let Some(e) = running(json!({"check_command": "true"}), 1) else {
        return;
    };
    let slot = crate::tickets::checks::slot("a test", || true);
    e.eng.input(P, 1, submit()).unwrap();
    wait_until("queued", || e.eng.checks_queued(P, 1));
    e.eng.block_all_stopped();
    wait_until("left the queue", || !e.eng.checks_queued(P, 1));
    e.eng.idle();
    drop(slot);
    assert!(e.eng.detail(P, 1).unwrap().checks.is_empty());
    assert_eq!(state(&e, 1).state, TicketState::Blocked);
}

#[test]
fn an_unattended_retry_is_a_stop_hmux_settled_then_one_alert() {
    let cfg = json!({"unattended": true, "check_command": "true", "max_nudges": 0});
    let Some(e) = running(cfg, 1) else { return };
    e.eng.input(P, 1, Input::TurnEnded).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
    let s = stop_of(&e, 1);
    assert_eq!(
        (s.kind, s.tries, s.ended_by),
        (StopKind::Stopped, 1, Some(EndedBy::Hmux))
    );
    let run = e.eng.with_db(|db| db.active_run(P, 1)).unwrap().unwrap();
    assert_eq!(run.recoveries.stopped, 1);
    let notified = |e: &Env| {
        e.host
            .calls()
            .into_iter()
            .filter(|c| matches!(c, HostCall::Notify { .. }))
            .count()
    };
    let before = notified(&e);
    e.eng.input(P, 1, Input::TurnEnded).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Blocked);
    assert_eq!(notified(&e), before + 1);
}

#[test]
fn clearing_the_check_command_makes_a_running_ticket_attended() {
    let Some(e) = running(json!({"check_command": "true", "max_nudges": 0}), 1) else {
        return;
    };
    e.eng.with_db(|db| {
        config::save_override(db, None, &json!({"unattended": true})).unwrap();
        config::save_override(db, Some(P), &json!({"check_command": null})).unwrap();
    });
    e.eng.input(P, 1, Input::TurnEnded).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Blocked);
}

#[test]
fn unattended_commits_after_review_land_only_after_a_new_review() {
    let cfg = json!({"unattended": true, "check_command": "true"});
    let Some(e) = env(cfg) else { return };
    e.eng.create(P, nt("Add widget", false)).unwrap();
    e.eng.idle();
    let before = base_sha(&e);
    to_review(&e, 1, "b.txt", "b\n");
    assert_eq!(state(&e, 1).sub_status.as_deref(), Some("reviewing"));
    work(&e, 1, "late.txt", "unseen\n");
    let pass = || Input::ReviewPass {
        summary: "ok".into(),
    };
    e.eng.input(P, 1, pass()).unwrap();
    e.eng.idle();
    // Longer than a merge retry takes in tests: nothing lands meanwhile.
    std::thread::sleep(std::time::Duration::from_millis(200));
    e.eng.idle();
    let t = state(&e, 1);
    assert_eq!(
        (t.state, t.sub_status.as_deref()),
        (TicketState::Review, Some("reviewing"))
    );
    assert_eq!(base_sha(&e), before, "nothing merged before a new review");
    assert!(!e.repo_path.join("late.txt").exists());
    e.eng.input(P, 1, pass()).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Done);
    assert!(e.repo_path.join("late.txt").exists());
}

fn merger_stop(e: &Env) -> Stop {
    stops(e)
        .into_iter()
        .find(|s| s.kind == StopKind::MergerResult)
        .expect("a stop for the held result")
}

#[test]
fn a_held_merger_result_is_a_stop_the_owner_ends_by_accepting() {
    let Some((e, _)) = held(json!({})) else {
        return;
    };
    let s = merger_stop(&e);
    assert_eq!((s.closed_ms, s.ended_by), (None, None));
    assert!(!s.reason.is_empty());
    e.eng.merge_accept(P, 1).unwrap();
    e.eng.idle();
    let s = merger_stop(&e);
    assert!(s.closed_ms.is_some());
    assert_eq!(s.ended_by, Some(EndedBy::Owner));
    assert_eq!(s.outcome.as_deref(), Some("applied the merger's result"));
}

#[test]
fn a_held_merger_result_sent_back_is_ended_by_the_owner_and_its_worktree_goes() {
    let Some((e, cwd)) = held(json!({})) else {
        return;
    };
    assert!(cwd.exists());
    e.eng.merge_send_back(P, 1, "keep my first line").unwrap();
    let s = merger_stop(&e);
    assert!(s.closed_ms.is_some());
    assert_eq!(s.ended_by, Some(EndedBy::Owner));
    assert_eq!(s.outcome.as_deref(), Some("sent back: keep my first line"));
    assert!(!cwd.exists(), "the merger's worktree is removed");
}

#[test]
fn accepting_a_result_the_files_outran_removes_its_worktree() {
    let Some((e, cwd)) = held(json!({})) else {
        return;
    };
    std::fs::write(e.repo_path.join("c.txt"), "OWNER 2\n2\n3\n4\n5\nsix\n").unwrap();
    e.eng.merge_accept(P, 1).unwrap();
    assert!(!cwd.exists(), "the merger's worktree is removed");
    assert_eq!(merger_stop(&e).ended_by, Some(EndedBy::Owner));
}

// A ticket sent back from review on a full board waits for a slot.

fn reviewer_says_no(e: &Env, id: u32) {
    let input = Input::ReviewSendBack {
        notes: "FIX THE THING".into(),
    };
    e.eng.input(P, id, input).unwrap();
    e.eng.idle();
}

fn waits_for_slot(e: &Env, id: u32) -> bool {
    let t = state(e, id);
    t.state == TicketState::Review && t.sub_status.as_deref() == Some("waiting for slot")
}

fn slots_used(e: &Env) -> usize {
    let all = e.eng.tickets(P).unwrap();
    all.iter()
        .filter(|t| t.state == TicketState::InProgress)
        .count()
}

fn notes_sent(e: &Env, agent: &str) -> usize {
    agent_prompts(e, agent)
        .iter()
        .filter(|p| p.contains("FIX THE THING"))
        .count()
}

/// T-1 in review with its reviewer, T-2 and T-3 running (the limit), T-4 in
/// Backlog. Returns T-1's agent.
fn full_board_with_a_review(extra: Value) -> Option<(Env, String)> {
    let mut cfg = json!({"max_concurrent": 2, "reviewer_enabled": true});
    cfg.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    let e = env(cfg)?;
    for title in ["one", "two", "three", "four"] {
        e.eng.create(P, nt(title, false)).unwrap();
    }
    e.eng.idle();
    let agent = agent_of(&e, 1);
    to_review(&e, 1, "one.txt", "one\n");
    assert_eq!(slots_used(&e), 2);
    assert_eq!(state(&e, 4).state, TicketState::Backlog);
    Some((e, agent))
}

#[test]
fn a_reviewer_send_back_on_a_full_board_waits_and_goes_before_the_backlog() {
    let Some((e, a1)) = full_board_with_a_review(json!({})) else {
        return;
    };
    let branch = e.eng.detail(P, 1).unwrap().run.unwrap().branch;
    reviewer_says_no(&e, 1);
    assert!(waits_for_slot(&e, 1), "{:?}", state(&e, 1));
    assert_eq!(slots_used(&e), 2);
    assert_eq!(notes_sent(&e, &a1), 0, "nothing sent while it waits");
    let run = e.eng.detail(P, 1).unwrap().run.unwrap();
    assert_eq!(run.review_rounds, 1);
    assert_eq!((run.agent_id.as_str(), run.branch), (a1.as_str(), branch));

    to_review(&e, 2, "two.txt", "two\n");
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
    assert_eq!(state(&e, 4).state, TicketState::Backlog);
    assert_eq!(slots_used(&e), 2);
    assert_eq!(notes_sent(&e, &a1), 1);
    e.eng.schedule(P);
    e.eng.idle();
    assert_eq!(notes_sent(&e, &a1), 1, "the notes go once");
}

#[test]
fn waiting_tickets_start_oldest_wait_first() {
    let Some((e, _)) = full_board_with_a_review(json!({"reviewer_max_concurrent": 2})) else {
        return;
    };
    // T-2 goes to review, which lets T-4 start: the board is full again.
    to_review(&e, 2, "two.txt", "two\n");
    reviewer_says_no(&e, 2);
    e.host.set_now(e.eng.host().now_ms() + 1000);
    reviewer_says_no(&e, 1);
    assert!(waits_for_slot(&e, 1) && waits_for_slot(&e, 2));
    to_review(&e, 3, "three.txt", "three\n");
    assert_eq!(state(&e, 2).state, TicketState::InProgress);
    assert!(waits_for_slot(&e, 1));
}

#[test]
fn a_reviewer_send_back_with_a_free_slot_resumes_at_once() {
    let Some(e) = env(json!({"max_concurrent": 2, "reviewer_enabled": true})) else {
        return;
    };
    e.eng.create(P, nt("one", false)).unwrap();
    e.eng.idle();
    let a1 = agent_of(&e, 1);
    to_review(&e, 1, "one.txt", "one\n");
    reviewer_says_no(&e, 1);
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
    assert_eq!(notes_sent(&e, &a1), 1);
}

#[test]
fn a_failed_check_before_merging_on_a_full_board_waits() {
    let Some(e) = env(json!({
        "max_concurrent": 1,
        "check_command": "if [ -f x.txt ] && [ -f y.txt ]; then echo COMBINED-BROKE; exit 1; fi",
        "checks_failed_prompt": "FAILED {{output}}",
    })) else {
        return;
    };
    e.eng.create(P, nt("one", false)).unwrap();
    e.eng.create(P, nt("two", false)).unwrap();
    e.eng.idle();
    to_review(&e, 1, "x.txt", "x\n");
    let a2 = agent_of(&e, 2);
    to_review(&e, 2, "y.txt", "y\n");
    e.eng.create(P, nt("three", false)).unwrap();
    e.eng.create(P, nt("four", false)).unwrap();
    e.eng.idle();
    assert_eq!(slots_used(&e), 1);
    e.eng.approve(P, 1).unwrap();
    e.eng.idle();
    e.eng.approve(P, 2).unwrap();
    wait_until("T-2 to wait", || waits_for_slot(&e, 2));
    assert_eq!(slots_used(&e), 1);
    let failed = |e: &Env| {
        agent_prompts(e, &a2)
            .iter()
            .filter(|p| p.starts_with("FAILED "))
            .count()
    };
    assert_eq!(failed(&e), 0);
    to_review(&e, 3, "three.txt", "3\n");
    assert_eq!(state(&e, 2).state, TicketState::InProgress);
    assert_eq!(state(&e, 4).state, TicketState::Backlog);
    assert_eq!(failed(&e), 1);
    let sent = agent_prompts(&e, &a2);
    assert!(sent.last().unwrap().contains("COMBINED-BROKE"), "{sent:?}");
}

#[test]
fn a_waiting_ticket_survives_a_restart() {
    let Some((e, a1)) = full_board_with_a_review(json!({})) else {
        return;
    };
    reviewer_says_no(&e, 1);
    e.eng.reconcile_all();
    e.eng.idle();
    assert!(waits_for_slot(&e, 1), "{:?}", state(&e, 1));
    assert_eq!(notes_sent(&e, &a1), 0);
    to_review(&e, 2, "two.txt", "two\n");
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
    assert_eq!(notes_sent(&e, &a1), 1);
}

#[test]
fn a_usage_limit_holds_a_waiting_ticket() {
    let Some((e, _)) = full_board_with_a_review(json!({})) else {
        return;
    };
    reviewer_says_no(&e, 1);
    *e.host.limited_until.lock().unwrap() = Some(9_999_999_999);
    to_review(&e, 2, "two.txt", "two\n");
    assert!(waits_for_slot(&e, 1));
    *e.host.limited_until.lock().unwrap() = None;
    e.eng.limit_tick();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
}

#[test]
fn stop_all_holds_a_waiting_ticket() {
    let Some((e, _)) = full_board_with_a_review(json!({})) else {
        return;
    };
    reviewer_says_no(&e, 1);
    *e.host.held_since.lock().unwrap() = Some(e.eng.host().now_ms() + 1);
    to_review(&e, 2, "two.txt", "two\n");
    assert!(waits_for_slot(&e, 1));
}

#[test]
fn the_owners_send_back_waits_too_but_can_start_right_away() {
    let Some((e, a1)) = full_board_with_a_review(json!({"reviewer_enabled": false})) else {
        return;
    };
    let input = Input::SendBack {
        notes: "FIX THE THING".into(),
    };
    e.eng.input(P, 1, input).unwrap();
    e.eng.idle();
    assert!(waits_for_slot(&e, 1), "{:?}", state(&e, 1));
    assert_eq!(notes_sent(&e, &a1), 0);
    assert!(e.eng.approve(P, 1).is_err(), "sent back work is not merged");

    let started = crate::tickets::commands::ticket_start(&e.eng, P, 1).unwrap();
    e.eng.idle();
    assert_eq!(started, crate::tickets::engine::StartOutcome::Started);
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
    assert_eq!(notes_sent(&e, &a1), 1);
}

#[test]
fn a_base_conflict_does_not_bring_a_waiting_ticket_back() {
    let Some((e, a1)) = full_board_with_a_review(json!({"rebase_prompt": "REBASE {{notes}}"}))
    else {
        return;
    };
    reviewer_says_no(&e, 1);
    let moved = Input::BaseMoved {
        conflicts: vec!["one.txt".into()],
    };
    e.eng.input(P, 1, moved).unwrap();
    e.eng.idle();
    assert!(waits_for_slot(&e, 1), "{:?}", state(&e, 1));
    assert!(rebase_prompts(&e, &a1).is_empty());
    to_review(&e, 2, "two.txt", "two\n");
    wait_until("the rebase message", || !rebase_prompts(&e, &a1).is_empty());
    assert_eq!(notes_sent(&e, &a1), 1);
}

/// The count and the move of a send-back share the scheduler lock, so it
/// cannot slip in while the scheduler is starting tickets.
fn waits_for_the_scheduler(e: &Env, input: Input, before: &str) {
    let held = e.eng.inner.sched.lock().unwrap();
    let eng = e.eng.clone();
    let sender = std::thread::spawn(move || eng.input(P, 1, input).unwrap());
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(state(e, 1).sub_status.as_deref(), Some(before));
    drop(held);
    sender.join().unwrap();
    e.eng.idle();
    assert_ne!(state(e, 1).sub_status.as_deref(), Some(before));
}

#[test]
fn a_reviewer_send_back_waits_for_the_scheduler() {
    let Some((e, _)) = full_board_with_a_review(json!({})) else {
        return;
    };
    let input = Input::ReviewSendBack { notes: "n".into() };
    waits_for_the_scheduler(&e, input, "reviewing");
}

#[test]
fn a_failed_pre_merge_check_waits_for_the_scheduler() {
    let Some((e, _)) = full_board_with_a_review(json!({})) else {
        return;
    };
    leave_sub_status(&e, 1, "merging");
    let input = Input::ChecksFailed {
        output_tail: "no".into(),
    };
    waits_for_the_scheduler(&e, input, "merging");
}

mod unplanned_gate {
    use super::*;
    use crate::tickets::autoplan::{AutoPlan, Phase};

    fn by(created_by: CreatedBy, title: &str) -> NewTicket {
        NewTicket {
            created_by,
            ..nt(title, false)
        }
    }

    fn state(e: &Env, id: u32) -> TicketState {
        e.eng.detail(P, id).unwrap().ticket.state
    }

    #[test]
    fn auto_start_leaves_an_agents_unplanned_ticket_in_backlog() {
        let Some(e) = env(json!({"agent_ticket_mode": "auto", "max_concurrent": 5})) else {
            return;
        };
        for c in [
            CreatedBy::Chat,
            CreatedBy::Ticket(9),
            CreatedBy::User,
            CreatedBy::Trigger(1),
        ] {
            e.eng.create(P, by(c, "t")).unwrap();
        }
        e.eng.idle();
        assert_eq!(state(&e, 1), TicketState::Backlog);
        assert_eq!(state(&e, 2), TicketState::Backlog);
        assert_eq!(state(&e, 3), TicketState::InProgress);
        assert_eq!(state(&e, 4), TicketState::InProgress);
    }

    #[test]
    fn owner_start_on_a_full_board_starts_once_a_slot_frees() {
        let Some(e) = env(json!({"max_concurrent": 1})) else {
            return;
        };
        let first = e.eng.create(P, nt("first", false)).unwrap().id;
        let t = e.eng.create(P, by(CreatedBy::Chat, "chat")).unwrap().id;
        e.eng.idle();
        e.eng
            .with_db(|db| {
                db.set_plan_agent(P, t, "planner-9")?;
                db.set_auto_plan(P, t, &AutoPlan::new(Phase::Running))
            })
            .unwrap();
        let out = crate::tickets::commands::ticket_start(&e.eng, P, t).unwrap();
        assert!(matches!(out, StartOutcome::Queued(_)), "{out:?}");
        let phase = e
            .eng
            .with_db(|db| db.auto_plan(P, t))
            .unwrap()
            .unwrap()
            .phase;
        assert_eq!(phase, Phase::Skipped);
        assert!(e.host.calls().contains(&HostCall::Stop("planner-9".into())));
        e.eng.delete(P, first).unwrap();
        e.eng.idle();
        assert_eq!(state(&e, t), TicketState::InProgress);
    }
}

/// The first prompt of a fresh ticket on a board with this config.
fn first_prompt(cfg: Value) -> Option<String> {
    let e = env(cfg)?;
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.idle();
    Some(prompts(&e).remove(0))
}

#[test]
fn first_prompt_asks_for_progress() {
    for cfg in [json!({}), json!({"prompt_template": "Do {{label}}."})] {
        let Some(text) = first_prompt(cfg) else {
            return;
        };
        assert!(
            text.contains(crate::tickets::prompt::PROGRESS_NOTE),
            "{text}"
        );
    }
}

#[test]
fn the_agent_leaves_the_full_run_to_the_submit() {
    let Some(text) = first_prompt(json!({"check_command": "true"})) else {
        return;
    };
    assert!(
        text.contains("Submitting runs the full checks (`true`)"),
        "{text}"
    );
}

#[test]
fn without_a_check_command_the_agent_runs_the_suite_once() {
    let Some(text) = first_prompt(json!({})) else {
        return;
    };
    assert!(
        text.contains("the full suite once before you submit"),
        "{text}"
    );
}

#[test]
fn the_reviewer_is_not_told_the_checks_passed() {
    let mut cfg = reviewer_cfg();
    cfg["check_command"] = json!("true");
    let Some((e, reviewer)) = reviewing(cfg) else {
        return;
    };
    let text = prompts_to(&e, &reviewer).remove(0);
    assert!(!text.contains("already passed on this commit"), "{text}");
    assert!(text.contains("are running on this commit now"), "{text}");
}

#[test]
fn the_merger_is_told_what_is_checked_after_it() {
    let told = |base_clash: bool| {
        let e = merger_board(json!({"check_command": "true"}))?;
        if base_clash {
            commit_on_base(&e, "BASE\n2\n3\n4\n5\nsix\n");
        } else {
            owner_edits(&e);
        }
        let (agent, _) = approve_and_wait_for_merger(&e, 1);
        Some(prompts_to(&e, &agent).remove(0))
    };
    let Some(base) = told(true) else { return };
    assert!(
        base.contains("the board runs the full checks (`true`) on the merged branch"),
        "{base}"
    );
    let Some(local) = told(false) else { return };
    assert!(local.contains("don't cover the combined files"), "{local}");
}

#[test]
fn checks_get_the_boards_base_branch() {
    let cfg = json!({"check_command": "test \"$HMUX_BASE_BRANCH\" = main"});
    let Some(e) = env(cfg) else { return };
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.idle();
    to_review(&e, 1, "b.txt", "b\n");
}

// ---- T-46: a moved base is rechecked only when it could matter ----

/// A ticket in Review on a repo whose `.hmux/recheck-needed` runs `script`,
/// with checks that always pass. Returns the run id.
fn recheck_board(script: Option<&str>, rerun: &str) -> Option<(Env, i64)> {
    let e = env(json!({"check_command": "true", "rerun_checks_before_merge": rerun}))?;
    if let Some(script) = script {
        use std::os::unix::fs::PermissionsExt;
        let path = e.repo_path.join(".hmux/recheck-needed");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        run_git(&e.repo_path, &["add", "."]);
        run_git(&e.repo_path, &["commit", "-q", "-m", "recheck script"]);
    }
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.idle();
    to_review(&e, 1, "b.txt", "b\n");
    let run = e.eng.detail(P, 1).unwrap().run.unwrap().id;
    Some((e, run))
}

fn move_base(e: &Env) {
    std::fs::write(e.repo_path.join("base.txt"), "base\n").unwrap();
    run_git(&e.repo_path, &["add", "base.txt"]);
    run_git(&e.repo_path, &["commit", "-q", "-m", "base side"]);
}

fn approve_to_done(e: &Env) {
    e.eng.approve(P, 1).unwrap();
    e.eng.idle();
    assert_eq!(state(e, 1).state, TicketState::Done);
}

fn check_count(e: &Env, run: i64) -> usize {
    e.eng.with_db(|db| db.checks(run)).unwrap().len()
}

fn skip_reasons(e: &Env) -> Vec<String> {
    e.eng
        .detail(P, 1)
        .unwrap()
        .events
        .iter()
        .filter(|ev| ev.kind == "checks_skipped")
        .map(|ev| {
            ev.payload["reason"]
                .as_str()
                .unwrap_or_default()
                .to_string()
        })
        .collect()
}

#[test]
fn a_harmless_base_move_skips_the_recheck() {
    let Some((e, run)) = recheck_board(Some("echo 'skip: docs only'"), "when_base_moved") else {
        return;
    };
    move_base(&e);
    approve_to_done(&e);
    assert_eq!(check_count(&e, run), 1);
    assert_eq!(skip_reasons(&e), ["docs only"]);
}

#[test]
fn a_base_move_that_matters_rechecks() {
    let Some((e, run)) = recheck_board(Some("echo 'run: x'"), "when_base_moved") else {
        return;
    };
    move_base(&e);
    approve_to_done(&e);
    assert_eq!(check_count(&e, run), 2);
    assert!(skip_reasons(&e).is_empty());
}

#[test]
fn a_recheck_script_that_fails_or_is_missing_rechecks() {
    for script in [Some("echo 'skip: x'; exit 1"), None] {
        let Some((e, run)) = recheck_board(script, "when_base_moved") else {
            return;
        };
        move_base(&e);
        approve_to_done(&e);
        assert_eq!(check_count(&e, run), 2, "{script:?}");
    }
}

#[test]
fn an_unmoved_base_is_not_rechecked() {
    let Some((e, run)) = recheck_board(Some("echo 'run: x'"), "when_base_moved") else {
        return;
    };
    approve_to_done(&e);
    assert_eq!(check_count(&e, run), 1);
    assert!(skip_reasons(&e).is_empty());
}

#[test]
fn a_base_merged_in_before_submit_is_not_rechecked() {
    let Some(e) = started(json!({"check_command": "true"})) else {
        return;
    };
    move_base(&e);
    let run = e.eng.detail(P, 1).unwrap().run.unwrap();
    run_git(&run.worktree_path, &["merge", "-q", "--no-edit", "main"]);
    to_review(&e, 1, "b.txt", "b\n");
    approve_to_done(&e);
    assert_eq!(check_count(&e, run.id), 1);
}

#[test]
fn always_rechecks_and_never_does_not() {
    for (mode, checks) in [("always", 2), ("never", 1)] {
        let Some((e, run)) = recheck_board(Some("echo 'skip: x'"), mode) else {
            return;
        };
        move_base(&e);
        approve_to_done(&e);
        assert_eq!(check_count(&e, run), checks, "{mode}");
        assert!(skip_reasons(&e).is_empty(), "{mode}");
    }
}

#[test]
fn an_unchecked_catch_up_is_rechecked() {
    let Some((e, run)) = recheck_board(Some("echo 'skip: x'"), "when_base_moved") else {
        return;
    };
    e.eng.with_db(|db| db.clear_checked_sha(run)).unwrap();
    move_base(&e);
    approve_to_done(&e);
    assert_eq!(check_count(&e, run), 2);
}

// ---- cancelling checks ----

fn stop_checks(e: &Env, id: u32) {
    let t = state(e, id);
    let run = e.eng.detail(P, id).unwrap().run;
    e.eng
        .exec(P, &t, run.as_ref(), vec![Effect::StopChecks])
        .unwrap();
}

/// T-1 running its gated check and T-2 waiting behind it.
fn two_at_checks(command: &str) -> Option<Env> {
    let e = running(json!({"check_command": command}), 2)?;
    e.eng.input(P, 1, submit()).unwrap();
    wait_until("running", || is(&e, 1, ChecksState::Running));
    e.eng.input(P, 2, submit()).unwrap();
    wait_until("waiting", || is(&e, 2, ChecksState::Waiting));
    Some(e)
}

fn run_of(e: &Env, id: u32) -> i64 {
    e.eng.detail(P, id).unwrap().run.unwrap().id
}

fn checked_of(e: &Env, run: i64) -> Option<String> {
    e.eng.with_db(|db| db.checked_sha(run)).unwrap()
}

#[test]
fn stopping_checks_frees_the_queue() {
    let dir = tempfile::tempdir().unwrap();
    let (command, release) = gated_check(dir.path());
    let Some(e) = two_at_checks(&command) else {
        return;
    };
    stop_checks(&e, 1);
    wait_until("second runs", || is(&e, 2, ChecksState::Running));
    wait_until("first gone", || checks(&e, 1).is_none());
    let run = run_of(&e, 1);
    assert_eq!(check_count(&e, run), 0);
    assert_eq!(checked_of(&e, run), None);
    release("0");
    e.eng.idle();
}

#[test]
fn stopping_a_waiting_check_leaves_the_queue() {
    let dir = tempfile::tempdir().unwrap();
    let (command, release) = gated_check(dir.path());
    let Some(e) = two_at_checks(&command) else {
        return;
    };
    stop_checks(&e, 2);
    wait_until("second left", || checks(&e, 2).is_none());
    assert!(is(&e, 1, ChecksState::Running));
    release("0");
    e.eng.idle();
}

#[test]
fn a_new_submit_forgets_the_last_checked_commit() {
    let dir = tempfile::tempdir().unwrap();
    let (command, release) = gated_check(dir.path());
    let Some(e) = running(json!({"check_command": command}), 1) else {
        return;
    };
    let run = run_of(&e, 1);
    e.eng.with_db(|db| db.set_checked_sha(run, "old")).unwrap();
    e.eng.input(P, 1, submit()).unwrap();
    wait_until("running", || is(&e, 1, ChecksState::Running));
    assert_eq!(checked_of(&e, run), None);
    release("0");
    e.eng.idle();
}

#[test]
fn never_still_checks_a_commit_nothing_checked() {
    let Some((e, run)) = recheck_board(None, "never") else {
        return;
    };
    e.eng.with_db(|db| db.clear_checked_sha(run)).unwrap();
    approve_to_done(&e);
    assert_eq!(check_count(&e, run), 2);
}

// ---- checks and review at the same time ----

/// A reviewer and a gated check command that says BOOM; `extra` config on top.
fn both_env(extra: Value) -> Option<(Env, tempfile::TempDir, impl Fn(&str))> {
    let dir = tempfile::tempdir().unwrap();
    let (command, release) = gated_check(dir.path());
    let pids = dir.path().join("pids");
    let mut cfg = reviewer_cfg();
    cfg["check_command"] = json!(format!(
        "echo BOOM; echo $$ >> '{}'; {command}",
        pids.display()
    ));
    cfg.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    let e = env(cfg)?;
    Some((e, dir, release))
}

/// Submit T-`id` and wait for its reviewer to have its prompt; returns its tab.
fn send_in(e: &Env, id: u32, file: &str) -> String {
    work(e, id, file, "x\n");
    e.eng.input(P, id, submit()).unwrap();
    wait_until("reviewer", || {
        reviewer_of(e, id).is_some_and(|a| !agent_prompts(e, &a).is_empty())
    });
    reviewer_of(e, id).unwrap()
}

/// [`both_env`] with T-1 submitted: (env, gate, release, agent, reviewer).
#[allow(clippy::type_complexity)]
fn both_going(extra: Value) -> Option<(Env, tempfile::TempDir, impl Fn(&str), String, String)> {
    let (e, dir, release) = both_env(extra)?;
    e.eng.create(P, nt("Add widget", false)).unwrap();
    e.eng.idle();
    let agent = agent_of(&e, 1);
    let reviewer = send_in(&e, 1, "b.txt");
    wait_until("running", || is(&e, 1, ChecksState::Running));
    Some((e, dir, release, agent, reviewer))
}

fn review_passes(e: &Env, id: u32) {
    let summary = "ok".into();
    e.eng.input(P, id, Input::ReviewPass { summary }).unwrap();
}

fn review_sends_back(e: &Env, id: u32) {
    let notes = "FIX THE THING".into();
    e.eng.input(P, id, Input::ReviewSendBack { notes }).unwrap();
}

fn sub_is(e: &Env, id: u32, sub: &str) -> bool {
    state(e, id).sub_status.as_deref() == Some(sub)
}

fn rounds(e: &Env, id: u32) -> (u32, u32) {
    let run = e.eng.detail(P, id).unwrap().run.unwrap();
    (run.review_rounds, run.check_failures)
}

#[test]
fn both_start_on_submit() {
    let Some((e, _dir, release, _, _)) = both_going(json!({})) else {
        return;
    };
    assert_eq!(state(&e, 1).state, TicketState::Review);
    assert!(sub_is(&e, 1, "checking and reviewing"));
    assert!(is(&e, 1, ChecksState::Running));
    release("0");
    e.eng.idle();
    assert!(sub_is(&e, 1, "reviewing"));
}

#[test]
fn it_merges_only_after_both() {
    for checks_first in [true, false] {
        let Some((e, _dir, release, _, _)) = both_going(json!({"reviewer_auto_merge": true}))
        else {
            return;
        };
        let base = base_sha(&e);
        let run = e.eng.detail(P, 1).unwrap().run.unwrap();
        if checks_first {
            release("0");
            wait_until("checked", || sub_is(&e, 1, "reviewing"));
        } else {
            review_passes(&e, 1);
            wait_until("reviewed", || sub_is(&e, 1, "running checks"));
        }
        assert_eq!(base_sha(&e), base, "checks_first={checks_first}");
        if checks_first {
            review_passes(&e, 1);
        } else {
            release("0");
        }
        e.eng.idle();
        assert_eq!(state(&e, 1).state, TicketState::Done);
        assert_ne!(base_sha(&e), base);
        let events = e.eng.with_db(|db| db.events(P, 1)).unwrap();
        let pass = events.iter().find(|x| x.kind == "review_pass").unwrap();
        assert_eq!(checked_of(&e, run.id), run.submitted_sha);
        assert_eq!(pass.payload["sha"].as_str(), run.submitted_sha.as_deref());
    }
}

#[test]
fn failed_checks_send_one_message() {
    let Some((e, _dir, release, agent, reviewer)) = both_going(json!({})) else {
        return;
    };
    let before = agent_prompts(&e, &agent).len();
    release("1");
    e.eng.idle();
    let texts = agent_prompts(&e, &agent);
    assert_eq!(texts.len(), before + 1, "{texts:?}");
    assert!(texts[before].contains("BOOM"), "{}", texts[before]);
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
    assert!(e
        .host
        .calls()
        .contains(&HostCall::Archive(reviewer.clone())));
    assert_eq!(rounds(&e, 1), (0, 1));
    let verdict = json!({"summary": "ok"});
    assert!(e
        .eng
        .review_call(&reviewer, "review_pass", &verdict)
        .is_err());
}

#[test]
fn a_send_back_kills_the_checks() {
    let cfg = json!({"reviewer_max_concurrent": 2});
    let Some((e, dir, release, agent, _)) = both_going(cfg) else {
        return;
    };
    e.eng.create(P, nt("other", false)).unwrap();
    wait_until("second starts", || {
        e.eng.with_db(|db| db.active_run(P, 2)).unwrap().is_some()
    });
    send_in(&e, 2, "c.txt");
    wait_until("second waits", || is(&e, 2, ChecksState::Waiting));
    // "Running" is said before the check's shell has written its pid.
    let pids = || std::fs::read_to_string(dir.path().join("pids")).unwrap_or_default();
    wait_until("first pid", || pids().contains('\n'));
    let pid: i32 = pids().lines().next().unwrap().parse().unwrap();
    let before = agent_prompts(&e, &agent).len();
    review_sends_back(&e, 1);
    wait_until("second runs", || is(&e, 2, ChecksState::Running));
    // SAFETY: signal 0 only asks whether the process exists.
    wait_until("first killed", || unsafe { libc::kill(pid, 0) } != 0);
    let texts = agent_prompts(&e, &agent);
    assert_eq!(texts.len(), before + 1, "{texts:?}");
    assert!(texts[before].contains("FIX THE THING"));
    assert!(!texts[before].contains("BOOM"));
    release("0");
    e.eng.idle();
}

#[test]
fn both_failing_sends_one_message() {
    let Some((e, _dir, release, agent, _)) = both_going(json!({})) else {
        return;
    };
    let before = agent_prompts(&e, &agent).len();
    review_sends_back(&e, 1);
    wait_until("checks gone", || checks(&e, 1).is_none());
    release("1");
    e.eng.idle();
    assert_eq!(agent_prompts(&e, &agent).len(), before + 1);
    assert_eq!(rounds(&e, 1), (1, 0));
}

#[test]
fn a_resubmit_is_not_judged_by_the_old_checks() {
    let Some((e, _dir, release, _, _)) = both_going(json!({})) else {
        return;
    };
    let run = run_of(&e, 1);
    review_sends_back(&e, 1);
    send_in(&e, 1, "c.txt");
    wait_until("new check runs", || {
        e.eng.check_entries(Some((P, 1))).len() == 1 && is(&e, 1, ChecksState::Running)
    });
    assert_eq!(check_count(&e, run), 0);
    release("0");
    e.eng.idle();
    assert_eq!(check_count(&e, run), 1);
    assert!(sub_is(&e, 1, "reviewing"));
}

#[test]
fn failed_checks_go_back_on_a_full_board() {
    let Some((e, _dir, release)) = both_env(json!({"max_concurrent": 1})) else {
        return;
    };
    e.eng.create(P, nt("one", false)).unwrap();
    e.eng.create(P, nt("two", false)).unwrap();
    e.eng.idle();
    send_in(&e, 1, "b.txt");
    assert_eq!(state(&e, 2).state, TicketState::Backlog);
    release("1");
    e.eng.idle();
    let t = state(&e, 1);
    assert_eq!((t.state, t.sub_status), (TicketState::InProgress, None));
    assert_eq!(state(&e, 2).state, TicketState::Backlog);

    send_in(&e, 1, "c.txt");
    release("0");
    wait_until("second starts", || {
        state(&e, 2).state == TicketState::InProgress
    });
    e.eng.idle();
    review_sends_back(&e, 1);
    e.eng.idle();
    assert!(waits_for_slot(&e, 1), "{:?}", state(&e, 1));
}

#[test]
fn reviewers_still_wait_for_a_free_reviewer() {
    let Some((e, _dir, release, _, _)) = both_going(json!({"reviewer_max_concurrent": 1})) else {
        return;
    };
    e.eng.create(P, nt("other", false)).unwrap();
    wait_until("second starts", || {
        e.eng.with_db(|db| db.active_run(P, 2)).unwrap().is_some()
    });
    work(&e, 2, "c.txt", "x\n");
    e.eng.input(P, 2, submit()).unwrap();
    wait_until("second waits", || is(&e, 2, ChecksState::Waiting));
    assert_eq!(reviewer_tabs(&e), 1);
    assert_eq!(reviewer_of(&e, 2), None);
    release("0");
    wait_until("second runs", || is(&e, 2, ChecksState::Running));
    release("0");
    e.eng.idle();
}

#[test]
fn a_subtask_is_ready_only_after_both() {
    let Some((e, _dir, release)) = both_env(json!({"max_concurrent": 3})) else {
        return;
    };
    e.eng.create(P, nepic("Big", true)).unwrap();
    e.eng.create(P, nsub("Part", 1)).unwrap();
    crate::tickets::commands::ticket_start(&e.eng, P, 1).unwrap();
    e.eng.idle();
    let lead = agent_of(&e, 1);
    let before = agent_prompts(&e, &lead).len();
    send_in(&e, 2, "sub.txt");
    review_passes(&e, 2);
    wait_until("reviewed", || sub_is(&e, 2, "running checks"));
    assert_eq!(agent_prompts(&e, &lead).len(), before);
    release("0");
    e.eng.idle();
    assert!(sub_is(&e, 2, "ready to merge"));
    assert_eq!(agent_prompts(&e, &lead).len(), before + 1);
}

/// The two ways a review gives up: its round limit, and a failed reviewer.
fn gives_up() -> [(Input, &'static str); 2] {
    let notes = "FIX THE THING".into();
    let error = "crashed".into();
    [
        (Input::ReviewSendBack { notes }, "review_gave_up"),
        (Input::ReviewerFailed { error }, "reviewer_failed"),
    ]
}

/// [`both_env`] with sub-task 2 submitted under epic T-1, its check running.
fn sub_at_both() -> Option<(Env, tempfile::TempDir, impl Fn(&str))> {
    let (e, dir, release) = both_env(json!({"max_concurrent": 3, "reviewer_max_rounds": 0}))?;
    e.eng.create(P, nepic("Big", true)).unwrap();
    e.eng.create(P, nsub("Part", 1)).unwrap();
    crate::tickets::commands::ticket_start(&e.eng, P, 1).unwrap();
    e.eng.idle();
    send_in(&e, 2, "sub.txt");
    wait_until("running", || is(&e, 2, ChecksState::Running));
    Some((e, dir, release))
}

fn epic_tip(e: &Env) -> String {
    let branch = e.eng.detail(P, 1).unwrap().run.unwrap().branch;
    git::rev(&e.repo_path, &format!("refs/heads/{branch}")).unwrap()
}

/// [`sub_at_both`] after the review gave up and the lead asked for the merge:
/// the missing check is running.
fn unchecked_sub_merging(
    input: Input,
    event: &str,
) -> Option<(Env, tempfile::TempDir, impl Fn(&str))> {
    let (e, dir, release) = sub_at_both()?;
    e.eng.input(P, 2, input).unwrap();
    // The cancelled check must be gone, or it could take the next gate.
    wait_until("checks gone", || checks(&e, 2).is_none());
    let t = state(&e, 2);
    assert_eq!((t.state, t.sub_status), (TicketState::Review, None));
    assert!(has_event(&e, 2, event));
    assert_eq!(checked_of(&e, run_of(&e, 2)), None);
    e.eng.input(P, 2, Input::Approve).unwrap();
    e.eng.idle();
    assert!(sub_is(&e, 2, "ready to merge"));
    e.eng.input(P, 2, Input::LeadMerge).unwrap();
    wait_until("checks before the merge", || {
        is(&e, 2, ChecksState::Running)
    });
    Some((e, dir, release))
}

#[test]
fn an_unchecked_subtask_merges_only_after_its_checks() {
    for (input, event) in gives_up() {
        let Some((e, _dir, release)) = unchecked_sub_merging(input, event) else {
            return;
        };
        let before = epic_tip(&e);
        let run = e.eng.detail(P, 2).unwrap().run.unwrap();
        release("0");
        e.eng.idle();
        assert_eq!(state(&e, 2).state, TicketState::Done, "{event}");
        assert_eq!(checked_of(&e, run.id), run.submitted_sha);
        assert_ne!(epic_tip(&e), before);
        let branch = e.eng.detail(P, 1).unwrap().run.unwrap().branch;
        assert!(git::contains(
            &e.repo_path,
            &format!("refs/heads/{branch}"),
            run.submitted_sha.as_deref().unwrap()
        ));
    }
}

#[test]
fn an_unchecked_subtask_with_failing_checks_goes_back() {
    for (input, event) in gives_up() {
        let Some((e, _dir, release)) = unchecked_sub_merging(input, event) else {
            return;
        };
        let before = epic_tip(&e);
        let agent = agent_of(&e, 2);
        let sent = agent_prompts(&e, &agent).len();
        release("1");
        e.eng.idle();
        assert_eq!(state(&e, 2).state, TicketState::InProgress, "{event}");
        let texts = agent_prompts(&e, &agent);
        assert_eq!(texts.len(), sent + 1, "{texts:?}");
        assert!(texts[sent].contains("BOOM"), "{}", texts[sent]);
        assert_eq!(epic_tip(&e), before);
    }
}

#[test]
fn a_checked_subtask_is_not_checked_again() {
    let Some((e, _dir, release)) = sub_at_both() else {
        return;
    };
    release("0");
    wait_until("checked", || sub_is(&e, 2, "reviewing"));
    review_passes(&e, 2);
    e.eng.idle();
    let run = run_of(&e, 2);
    e.eng.input(P, 2, Input::LeadMerge).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 2).state, TicketState::Done);
    assert_eq!(check_count(&e, run), 1);
}

// ---- restart with checks and review going ----

#[test]
fn restart_during_both_keeps_a_live_reviewer() {
    let cfg = json!({"reviewer_auto_merge": true, "on_restart": "auto_resume"});
    let Some((e, _dir, release, _, reviewer)) = both_going(cfg) else {
        return;
    };
    e.eng.reconcile_all();
    wait_until("checks again", || {
        e.eng.check_entries(Some((P, 1))).len() == 1 && is(&e, 1, ChecksState::Running)
    });
    assert!(sub_is(&e, 1, "checking and reviewing"));
    assert_eq!(reviewer_of(&e, 1), Some(reviewer));
    assert_eq!(reviewer_tabs(&e), 1);
    release("0");
    wait_until("checked", || sub_is(&e, 1, "reviewing"));
    review_passes(&e, 1);
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Done);
}

#[test]
fn restart_during_both_with_a_dead_reviewer() {
    let cfg = json!({"on_restart": "auto_resume"});
    let Some((e, _dir, _release, _, reviewer)) = both_going(cfg) else {
        return;
    };
    e.host.mark_dead(&reviewer);
    e.eng.reconcile_all();
    e.eng.idle();
    let t = state(&e, 1);
    assert_eq!((t.state, t.sub_status), (TicketState::Review, None));
    assert_eq!(checks(&e, 1), None);

    let cfg = json!({"unattended": true, "on_restart": "auto_resume"});
    let Some((e, _dir, release, _, reviewer)) = both_going(cfg) else {
        return;
    };
    e.host.mark_dead(&reviewer);
    e.eng.reconcile_all();
    wait_until("new reviewer", || {
        reviewer_of(&e, 1).is_some_and(|a| a != reviewer && !agent_prompts(&e, &a).is_empty())
    });
    wait_until("checks again", || {
        e.eng.check_entries(Some((P, 1))).len() == 1 && is(&e, 1, ChecksState::Running)
    });
    release("0");
    e.eng.idle();
    assert!(sub_is(&e, 1, "reviewing"));
}

#[test]
fn restart_after_the_review_passed_only_checks_again() {
    let cfg = json!({"reviewer_auto_merge": true, "on_restart": "auto_resume"});
    let Some((e, _dir, release, _, _)) = both_going(cfg) else {
        return;
    };
    review_passes(&e, 1);
    wait_until("reviewed", || sub_is(&e, 1, "running checks"));
    e.eng.reconcile_all();
    wait_until("checks again", || {
        e.eng.check_entries(Some((P, 1))).len() == 1 && is(&e, 1, ChecksState::Running)
    });
    assert_eq!(reviewer_tabs(&e), 1);
    release("0");
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Done);
}

#[test]
fn restart_during_both_can_block() {
    for reviewed in [false, true] {
        let cfg = json!({"on_restart": "block"});
        let Some((e, _dir, _release, _, reviewer)) = both_going(cfg) else {
            return;
        };
        if reviewed {
            review_passes(&e, 1);
            wait_until("reviewed", || sub_is(&e, 1, "running checks"));
        }
        e.eng.reconcile_all();
        let t = state(&e, 1);
        assert_eq!(t.state, TicketState::Blocked, "reviewed={reviewed}");
        let reason = t.blocked_reason.unwrap();
        assert!(reason.contains("hmux restarted during checks"), "{reason}");
        assert_eq!(reviewer_of(&e, 1), None);
        wait_until("reviewer released", || {
            e.host
                .calls()
                .contains(&HostCall::Archive(reviewer.clone()))
        });
    }
}

#[test]
fn restart_during_both_without_its_worktree() {
    let cfg = json!({"on_restart": "auto_resume"});
    let Some((e, _dir, _release, _, _)) = both_going(cfg) else {
        return;
    };
    let run = e.eng.detail(P, 1).unwrap().run.unwrap();
    std::fs::remove_dir_all(&run.worktree_path).unwrap();
    e.eng.reconcile_all();
    let t = state(&e, 1);
    assert_eq!(t.state, TicketState::Blocked);
    let reason = t.blocked_reason.unwrap();
    assert!(reason.contains("worktree"), "{reason}");
}

#[test]
fn agents_at_work_counts_the_reviewer_during_both() {
    let Some((e, _dir, release, _, reviewer)) = both_going(json!({})) else {
        return;
    };
    assert_eq!(e.eng.agents_at_work(), std::slice::from_ref(&reviewer));
    review_passes(&e, 1);
    wait_until("reviewed", || sub_is(&e, 1, "running checks"));
    assert!(e.eng.agents_at_work().is_empty());
    release("0");
    e.eng.idle();
}

#[test]
fn an_old_snapshot_has_no_send_back_trigger() {
    let run_with = |json: serde_json::Value| crate::tickets::Run {
        id: 0,
        ticket_id: 1,
        project_id: "p".into(),
        agent_id: "agent-x".into(),
        branch: "hmux/t-1-racing".into(),
        worktree_path: "/w".into(),
        base_sha: "s".into(),
        config_json: json.to_string(),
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
    let mut json = serde_json::to_value(config::BoardConfig::default()).unwrap();
    assert!(
        snapshot(&run_with(json.clone()))
            .unwrap()
            .advisor_escalate_on_send_back
    );
    json.as_object_mut()
        .unwrap()
        .remove("advisor_escalate_on_send_back");
    assert!(
        !snapshot(&run_with(json))
            .unwrap()
            .advisor_escalate_on_send_back
    );
}

// ---- T-82: the board's own work keeps the computer awake ----

#[test]
fn a_check_waiting_or_running_is_board_work() {
    let Some(e) = running(json!({"check_command": "true"}), 1) else {
        return;
    };
    assert!(!e.eng.at_work(), "started and idle");
    let slot = crate::tickets::checks::slot("a test", || true);
    e.eng.input(P, 1, submit()).unwrap();
    wait_until("queued", || e.eng.checks_queued(P, 1));
    assert!(e.eng.at_work(), "waiting its turn");
    e.host.set_now(e.host.now_ms() + 8 * 60 * 60 * 1000);
    assert!(!e.eng.at_work(), "waited 8 hours");
    drop(slot);
    e.eng.idle();
    assert!(!e.eng.at_work());

    let Some(e) = running(json!({"check_command": "sleep 1"}), 1) else {
        return;
    };
    e.eng.input(P, 1, submit()).unwrap();
    wait_until("running", || is(&e, 1, ChecksState::Running));
    assert!(e.eng.at_work(), "running");
    e.eng.idle();
    assert!(!e.eng.at_work());
}

#[test]
fn a_ticket_being_set_up_is_board_work() {
    let Some(e) = env(json!({"setup_command": "sleep 1"})) else {
        return;
    };
    e.eng.create(P, nt("x", false)).unwrap();
    assert!(e.eng.at_work(), "setting up");
    assert!(
        !e.host
            .calls()
            .iter()
            .any(|c| matches!(c, HostCall::CreateTab { .. })),
        "no agent yet"
    );
    e.eng.idle();
    assert!(!e.eng.at_work());
}

#[test]
fn a_merge_is_board_work() {
    let Some(e) = env(json!({})) else { return };
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.idle();
    to_review(&e, 1, "b.txt", "b\n");
    let repo = crate::tickets::merge::repo_lock(&e.eng.repo_of(P).unwrap());
    let held = repo.lock().unwrap();
    e.eng.approve(P, 1).unwrap();
    wait_until("merging", || {
        state(&e, 1).sub_status.as_deref() == Some(machine::SUB_MERGING)
    });
    assert!(e.eng.at_work(), "merging");
    drop(held);
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Done);
    assert!(!e.eng.at_work());
}

#[test]
fn waiting_for_the_owner_is_not_board_work() {
    let Some(e) = running(json!({}), 2) else {
        return;
    };
    to_review(&e, 1, "b.txt", "b\n");
    assert!(!e.eng.at_work(), "in review, awaiting approval");
    let t = e
        .eng
        .input(
            P,
            2,
            Input::Ask {
                question: "q".into(),
                detail: None,
                file: None,
                approval: false,
                level: None,
                must_ask_reason: None,
                options: vec![],
            },
        )
        .unwrap();
    assert_eq!(t.state, TicketState::Blocked);
    e.eng.idle();
    assert!(!e.eng.at_work(), "blocked by a question");
    e.eng.create(P, nt("proposed", true)).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 3).state, TicketState::Backlog);
    assert!(!e.eng.at_work(), "a proposed ticket");
}

/// Samples `at_work` while the merge of T-1 waits five more times: never work.
fn rests_while_the_merge_waits(e: &Env) {
    wait_until("merge_waiting", || has_event(e, 1, "merge_waiting"));
    wait_until("resting", || !e.eng.at_work());
    let seen = merge_waits(e);
    while merge_waits(e) < seen + 5 {
        assert!(!e.eng.at_work(), "a waiting merge counted as work");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn a_merge_waiting_for_local_edits_is_not_board_work() {
    let Some(e) = env(json!({})) else { return };
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.idle();
    to_review(&e, 1, "a.txt", "ticket\n");
    std::fs::write(e.repo_path.join("a.txt"), "dirty\n").unwrap();
    e.eng.approve(P, 1).unwrap();
    rests_while_the_merge_waits(&e);
    run_git(&e.repo_path, &["checkout", "--", "a.txt"]);
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Done);
    assert!(!e.eng.at_work());
}

#[test]
fn a_merge_waiting_for_a_lock_is_not_board_work() {
    let Some(e) = env(json!({})) else { return };
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.idle();
    to_review(&e, 1, "b.txt", "b\n");
    let lock = hold_lock(&e, "refs/heads/main.lock");
    e.eng.approve(P, 1).unwrap();
    rests_while_the_merge_waits(&e);
    std::fs::remove_file(&lock).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Done);
    assert!(!e.eng.at_work());
}

#[test]
fn a_waiting_merge_that_checks_again_is_board_work() {
    let marker = tempfile::tempdir().unwrap();
    let marker = marker.path().join("slow");
    let cmd = format!("if [ -e '{}' ]; then sleep 1; fi", marker.display());
    let Some(e) = env(json!({
        "check_command": cmd,
        "rerun_checks_before_merge": "when_base_moved",
    })) else {
        return;
    };
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.idle();
    to_review(&e, 1, "a.txt", "ticket\n");
    std::fs::write(e.repo_path.join("a.txt"), "dirty\n").unwrap();
    e.eng.approve(P, 1).unwrap();
    wait_until("merge_waiting", || has_event(&e, 1, "merge_waiting"));
    wait_until("resting", || !e.eng.at_work());
    std::fs::write(&marker, "").unwrap();
    // The base moves; the local edits stay uncommitted.
    std::fs::write(e.repo_path.join("other.txt"), "o\n").unwrap();
    run_git(&e.repo_path, &["add", "other.txt"]);
    run_git(&e.repo_path, &["commit", "-q", "-m", "other"]);
    wait_until("checks again", || is(&e, 1, ChecksState::Running));
    assert!(e.eng.at_work(), "checking again");
    run_git(&e.repo_path, &["checkout", "--", "a.txt"]);
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Done);
}

#[test]
fn a_start_held_by_a_short_limit_is_board_work() {
    let Some(e) = env(json!({})) else { return };
    limit(&e, Some(2_000));
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Backlog);
    assert!(e.eng.at_work(), "held by a short limit");
    limit(&e, Some(20_000));
    assert!(!e.eng.at_work(), "a limit over 5 hours away");
    limit(&e, Some(2_000));
    *e.host.quiet.lock().unwrap() = true;
    assert!(!e.eng.at_work(), "everything stopped");
    *e.host.quiet.lock().unwrap() = false;
    *e.host.held_since.lock().unwrap() = Some(e.host.now_ms() + 1);
    assert!(!e.eng.at_work(), "made before the stop");
    *e.host.held_since.lock().unwrap() = None;
    assert!(e.eng.at_work());
    limit(&e, None);
    e.eng.limit_tick();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
    assert!(!e.eng.at_work());
}

#[test]
fn a_start_held_in_another_workspace_is_board_work() {
    let Some(e) = env(json!({})) else { return };
    limit(&e, Some(2_000));
    e.eng.create("q", nt("x", false)).unwrap();
    e.eng.idle();
    assert_eq!(
        e.eng.detail("q", 1).unwrap().ticket.state,
        TicketState::Backlog
    );
    assert!(e.eng.at_work());
}

#[test]
fn tickets_that_cannot_start_are_not_board_work() {
    let Some(e) = env(json!({})) else { return };
    limit(&e, Some(2_000));
    e.eng.create(P, nt("proposed", true)).unwrap();
    e.eng.idle();
    assert!(!e.eng.at_work(), "a proposed ticket");

    let Some(e) = env(json!({})) else { return };
    limit(&e, Some(2_000));
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.idle();
    planned(&e);
    e.eng
        .with_db(|db| {
            db.transition(P, 1, |t| {
                t.plan_approved_ms = None;
                Ok(Vec::new())
            })
        })
        .unwrap();
    assert!(!e.eng.at_work(), "a plan without approval");

    let Some(e) = env(json!({"auto_start": false})) else {
        return;
    };
    limit(&e, Some(2_000));
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.idle();
    assert!(!e.eng.at_work(), "auto_start off");

    let Some(e) = env(json!({"max_concurrent": 1})) else {
        return;
    };
    e.eng.create(P, nt("one", false)).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
    limit(&e, Some(2_000));
    e.eng.create(P, nt("two", false)).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 2).state, TicketState::Backlog);
    assert!(!e.eng.at_work(), "no free slot");
}

#[test]
fn a_sent_back_ticket_held_by_a_limit_is_board_work() {
    let Some((e, _)) = full_board_with_a_review(json!({})) else {
        return;
    };
    force(&e, 4, TicketState::Done, None);
    reviewer_says_no(&e, 1);
    limit(&e, Some((e.host.now_ms() + 60 * 60 * 1000) / 1000));
    assert!(waits_for_slot(&e, 1));
    assert!(!e.eng.at_work(), "the board is full");
    to_review(&e, 2, "two.txt", "two\n");
    assert!(waits_for_slot(&e, 1));
    assert!(e.eng.at_work(), "a slot is free");
}

/// A board on `trunk` whose check command moves the base under it `races`
/// times, so a merge loses until then.
fn racing(races: u32, mut cfg: Value) -> Option<(Env, tempfile::TempDir)> {
    let dir = tempfile::tempdir().unwrap();
    let count = dir.path().join("count");
    cfg["rerun_checks_before_merge"] = json!("always");
    cfg["max_concurrent"] = json!(2);
    let e = env(cfg)?;
    run_git(&e.repo_path, &["branch", "-m", "trunk"]);
    let command = format!(
        "n=$(cat '{count}' 2>/dev/null || echo 0); if [ $n -lt {races} ]; then \
         echo $((n+1)) > '{count}'; git -C '{repo}' commit -q --allow-empty -m race; fi",
        count = count.display(),
        repo = e.repo_path.display(),
    );
    e.eng
        .with_db(|db| config::save_override(db, Some(P), &json!({"check_command": command})))
        .unwrap();
    e.eng.create(P, nt("Add widget", false)).unwrap();
    e.eng.idle();
    Some((e, dir))
}

fn review_pass(e: &Env, id: u32) {
    let pass = Input::ReviewPass {
        summary: "ok".into(),
    };
    e.eng.input(P, id, pass).unwrap();
}

fn lost(e: &Env, id: u32) -> usize {
    let events = e.eng.detail(P, id).unwrap().events;
    events.iter().filter(|x| x.kind == "merge_raced").count()
}

#[test]
fn unattended_merge_that_keeps_losing_the_race_lands() {
    let Some((e, _dir)) = racing(6, json!({"unattended": true})) else {
        return;
    };
    to_review(&e, 1, "b.txt", "b\n");
    review_pass(&e, 1);
    e.eng.idle();
    wait_until("the merge lands", || {
        state(&e, 1).state == TicketState::Done
    });
    assert!(lost(&e, 1) > 3, "{}", lost(&e, 1));
    assert!(!has_event(&e, 1, "merge_error"));
}

#[test]
fn attended_merge_that_loses_three_races_still_stops() {
    let Some((e, _dir)) = racing(100, json!({})) else {
        return;
    };
    to_review(&e, 1, "b.txt", "b\n");
    e.eng.approve(P, 1).unwrap();
    e.eng.idle();
    let t = state(&e, 1);
    assert_eq!((t.state, t.sub_status), (TicketState::Review, None));
    assert_eq!(lost(&e, 1), 3);
    let events = e.eng.detail(P, 1).unwrap().events;
    let err = events.iter().find(|x| x.kind == "merge_error").unwrap();
    assert!(err
        .payload
        .to_string()
        .contains("kept moving while catching up"));
}

#[test]
fn right_of_way_holds_back_automatic_merges_but_not_the_owners() {
    let cfg = json!({"reviewer_enabled": true, "reviewer_auto_merge": true});
    let Some((e, _dir)) = racing(0, cfg) else {
        return;
    };
    // T-2 runs without the reviewer, so the owner approves it.
    e.eng
        .with_db(|db| config::save_override(db, Some(P), &json!({"reviewer_enabled": false})))
        .unwrap();
    e.eng.create(P, nt("Other", false)).unwrap();
    e.eng.idle();
    to_review(&e, 1, "b.txt", "b\n");
    let held = merge_turn::take(&e.repo_path, "trunk", P, 99);
    review_pass(&e, 1);
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert_eq!(state(&e, 1).sub_status.as_deref(), Some("merging"));

    work(&e, 2, "c.txt", "c\n");
    e.eng.input(P, 2, submit()).unwrap();
    wait_until("T-2 in review", || {
        let t = state(&e, 2);
        t.state == TicketState::Review && t.sub_status.is_none()
    });
    e.eng.approve(P, 2).unwrap();
    wait_until("T-2 lands", || state(&e, 2).state == TicketState::Done);
    assert_eq!(state(&e, 1).state, TicketState::Review);

    drop(held);
    wait_until("T-1 lands", || state(&e, 1).state == TicketState::Done);
}

#[test]
fn turning_unattended_off_ends_the_retries() {
    let Some((e, _dir)) = racing(100_000, json!({"unattended": true})) else {
        return;
    };
    to_review(&e, 1, "b.txt", "b\n");
    review_pass(&e, 1);
    wait_until("it keeps trying", || lost(&e, 1) > 3);
    e.eng
        .with_db(|db| config::save_override(db, Some(P), &json!({"unattended": false})))
        .unwrap();
    wait_until("it gives up", || has_event(&e, 1, "merge_error"));
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Review);
}

// ---- An answer on a full board waits for a slot ----

/// Tickets holding a running slot (a waiting one does not).
fn holding(e: &Env) -> usize {
    running_tasks(&e.eng.tickets(P).unwrap())
}

fn answered_waits(e: &Env, id: u32) -> bool {
    let t = state(e, id);
    t.state == TicketState::InProgress && t.sub_status.as_deref() == Some("waiting for slot")
}

fn answers_sent(e: &Env, agent: &str) -> Vec<String> {
    agent_prompts(e, agent)
        .into_iter()
        .filter(|p| p.starts_with("Answer to your question"))
        .collect()
}

/// A board of 3: T-1..T-3 blocked on questions, T-4..T-6 running, and
/// `backlog` more waiting in Backlog.
fn full_board_of_questions(backlog: u32) -> Option<Env> {
    let e = env(json!({"max_concurrent": 3}))?;
    for i in 1..=6 + backlog {
        e.eng.create(P, nt(&format!("job {i}"), false)).unwrap();
        e.eng.idle();
        if i <= 3 {
            e.eng.input(P, i, ask("which db?", None)).unwrap();
            e.eng.idle();
        }
    }
    for id in 1..=3 {
        assert_eq!(state(&e, id).state, TicketState::Blocked);
    }
    for id in 4..=6 {
        assert_eq!(state(&e, id).state, TicketState::InProgress);
    }
    assert_eq!(holding(&e), 3);
    Some(e)
}

#[test]
fn an_answer_on_a_full_board_waits() {
    let Some(e) = full_board_of_questions(0) else {
        return;
    };
    for id in 1..=3 {
        e.eng.answer(P, id, "postgres").unwrap();
        e.eng.idle();
        assert!(answered_waits(&e, id), "{:?}", state(&e, id));
        assert!(answers_sent(&e, &agent_of(&e, id)).is_empty());
    }
    assert_eq!(holding(&e), 3, "three answers keep 3 of 3");
    let board = crate::tickets::commands::board_state(&e.eng, P).unwrap();
    assert_eq!(board.running, 3);
    // The answer is kept, with the wait.
    let evs = e.eng.detail(P, 1).unwrap().events;
    let wait = evs.iter().rev().find(|ev| ev.kind == "slot_wait").unwrap();
    assert_eq!(wait.payload["answer"], json!("postgres"));
    assert!(evs.iter().any(|ev| ev.kind == "answer"));
}

#[test]
fn it_resumes_with_the_answer_when_a_slot_frees_ahead_of_backlog() {
    let Some(e) = full_board_of_questions(1) else {
        return;
    };
    let a1 = agent_of(&e, 1);
    e.eng.answer(P, 1, "postgres").unwrap();
    e.eng.idle();
    assert!(answered_waits(&e, 1));
    assert_eq!(state(&e, 7).state, TicketState::Backlog);
    to_review(&e, 4, "four.txt", "four\n");
    let t = state(&e, 1);
    assert_eq!(t.state, TicketState::InProgress);
    assert_eq!(t.sub_status, None);
    assert_eq!(
        answers_sent(&e, &a1),
        vec!["Answer to your question: postgres".to_string()]
    );
    assert_eq!(
        state(&e, 7).state,
        TicketState::Backlog,
        "the answer went first"
    );
    assert_eq!(holding(&e), 3);
    e.eng.schedule(P);
    e.eng.idle();
    assert_eq!(answers_sent(&e, &a1).len(), 1, "the answer goes once");
}

#[test]
fn after_a_restart_the_answer_goes_as_a_message() {
    let Some(e) = full_board_of_questions(0) else {
        return;
    };
    let a1 = agent_of(&e, 1);
    e.eng.answer(P, 1, "postgres").unwrap();
    e.eng.idle();
    e.eng.reconcile_all();
    e.eng.idle();
    assert!(answered_waits(&e, 1), "still waiting after the restart");
    to_review(&e, 4, "four.txt", "four\n");
    assert_eq!(
        answers_sent(&e, &a1),
        vec!["Answer to your question: postgres".to_string()]
    );
}

#[test]
fn start_takes_it_over_the_limit() {
    let Some(e) = full_board_of_questions(0) else {
        return;
    };
    let a1 = agent_of(&e, 1);
    e.eng.answer(P, 1, "postgres").unwrap();
    e.eng.idle();
    let out = crate::tickets::commands::ticket_start(&e.eng, P, 1).unwrap();
    assert_eq!(out, StartOutcome::Started);
    e.eng.idle();
    assert_eq!(state(&e, 1).sub_status, None);
    assert_eq!(holding(&e), 4);
    assert_eq!(answers_sent(&e, &a1).len(), 1);
}

#[test]
fn a_waiting_ticket_is_not_nudged() {
    let Some(e) = full_board_of_questions(0) else {
        return;
    };
    let a1 = agent_of(&e, 1);
    e.eng.answer(P, 1, "postgres").unwrap();
    e.eng.idle();
    let before = agent_prompts(&e, &a1).len();
    for ev in [AgentEvent::TurnEnded, AgentEvent::WorkLost] {
        e.eng.on_agent_event(&a1, ev);
        e.eng.idle();
    }
    assert!(answered_waits(&e, 1), "{:?}", state(&e, 1));
    assert_eq!(agent_prompts(&e, &a1).len(), before, "no nudge");
    assert!(!e.eng.agents_at_work().contains(&a1));
    e.eng.deliver_rebase(P, 1, true, false, false).unwrap();
    assert_eq!(agent_prompts(&e, &a1).len(), before, "no rebase either");

    // Stopped while it waits: the owner's Resume carries the answer.
    e.eng.on_agent_event(&a1, AgentEvent::OwnerStopped);
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Blocked);
    to_review(&e, 4, "four.txt", "four\n");
    e.eng.input(P, 1, Input::Resume { note: None }).unwrap();
    e.eng.idle();
    let last = agent_prompts(&e, &a1).pop().unwrap();
    assert!(last.contains("Answer to your question: postgres"), "{last}");
}

#[test]
fn typed_in_its_tab_after_a_stop_the_answer_goes_too() {
    let Some(e) = full_board_of_questions(0) else {
        return;
    };
    let a1 = agent_of(&e, 1);
    e.eng.answer(P, 1, "postgres").unwrap();
    e.eng.idle();
    e.eng.on_agent_event(&a1, AgentEvent::OwnerStopped);
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Blocked);
    // The owner goes on by typing in the tab, not with Resume.
    e.eng.on_owner_message(&a1, "go on");
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
    assert_eq!(
        answers_sent(&e, &a1),
        vec!["Answer to your question: postgres".to_string()]
    );
    // Once only: it is not kept any more.
    e.eng.on_agent_event(&a1, AgentEvent::OwnerStopped);
    e.eng.idle();
    to_review(&e, 4, "four.txt", "four\n");
    e.eng.input(P, 1, Input::Resume { note: None }).unwrap();
    e.eng.idle();
    assert_eq!(answers_sent(&e, &a1).len(), 1);
    assert!(!agent_prompts(&e, &a1)
        .iter()
        .any(|p| p.contains("Answer to your question") && !p.starts_with("Answer")));
}

#[test]
fn a_reset_forgets_the_kept_answer() {
    let Some(e) = full_board_of_questions(0) else {
        return;
    };
    e.eng.answer(P, 1, "postgres").unwrap();
    e.eng.idle();
    assert!(answered_waits(&e, 1));
    e.eng.input(P, 1, Input::ResetToBacklog).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Backlog);
    // Started again when a slot frees, then stopped and resumed by the owner.
    to_review(&e, 4, "four.txt", "four\n");
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
    let a1 = agent_of(&e, 1);
    e.eng.on_agent_event(&a1, AgentEvent::OwnerStopped);
    e.eng.idle();
    e.eng.input(P, 1, Input::Resume { note: None }).unwrap();
    e.eng.idle();
    e.eng.on_agent_event(&a1, AgentEvent::OwnerStopped);
    e.eng.idle();
    e.eng.on_owner_message(&a1, "go on");
    e.eng.idle();
    let told = agent_prompts(&e, &a1);
    assert!(
        !told.iter().any(|p| p.contains("postgres")),
        "the new run never asked: {told:?}"
    );
}

#[test]
fn an_owner_message_in_its_tab_takes_the_slot_at_once() {
    let Some(e) = full_board_of_questions(0) else {
        return;
    };
    let a1 = agent_of(&e, 1);
    e.eng.answer(P, 1, "postgres").unwrap();
    e.eng.idle();
    e.eng.on_owner_message(&a1, "go on now please");
    e.eng.idle();
    assert_eq!(state(&e, 1).sub_status, None);
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
    assert_eq!(answers_sent(&e, &a1).len(), 1);
}

#[test]
fn a_lead_never_waits() {
    let Some(e) = full_board_of_questions(0) else {
        return;
    };
    let mut t = state(&e, 1);
    t.kind = TicketKind::Epic;
    let run = e.eng.detail(P, 1).unwrap().run;
    let cfg = e.eng.with_db(|db| config::load(db, P)).unwrap();
    let input = Input::Answered {
        answer: "pg".into(),
        in_tab: false,
    };
    let s = machine::step_on(&t, run.as_ref(), &cfg, input, true).unwrap();
    assert_eq!(s.to, TicketState::InProgress);
    assert_eq!(s.sub_status, None);
}
