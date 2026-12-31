//! hmux planning agent tickets by itself (see `autoplan.rs`).

use std::path::Path;
use std::process::Command;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use serde_json::{json, Value};

use super::*;
use crate::tickets::commands;
use crate::tickets::db::Db;
use crate::tickets::engine::AgentEvent;
use crate::tickets::fake_host::{FakeHost, HostCall};
use crate::tickets::plan::{ticket_plan_open, PlanOpen};
use crate::tickets::{config, NewTicket, PlanStep, StepStatus, TicketKind};

const P: &str = "p";

pub(crate) struct Env {
    _repo: tempfile::TempDir,
    _wt: tempfile::TempDir,
    pub(crate) host: Arc<FakeHost>,
    pub(crate) eng: TicketEngine,
}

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

pub(crate) fn env(cfg: Value) -> Env {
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
    Env {
        _repo: repo,
        _wt: wt,
        host,
        eng,
    }
}

impl Env {
    pub(crate) fn add(&self, created_by: CreatedBy, f: impl FnOnce(&mut NewTicket)) -> u32 {
        let mut n = NewTicket {
            title: "t".into(),
            description: "d".into(),
            acceptance: String::new(),
            created_by,
            proposed: false,
            screenshots: Vec::new(),
            starts_after: Vec::new(),
            kind: TicketKind::Task,
            parent_id: None,
        };
        f(&mut n);
        let id = self.eng.create(P, n).unwrap().id;
        self.eng.idle();
        id
    }

    pub(crate) fn chat(&self) -> u32 {
        self.add(CreatedBy::Chat, |_| {})
    }

    pub(crate) fn plan(&self, id: u32) -> AutoPlan {
        self.eng
            .with_db(|db| db.auto_plan(P, id))
            .unwrap()
            .expect("no auto plan")
    }

    pub(crate) fn phase(&self, id: u32) -> Phase {
        self.plan(id).phase
    }

    pub(crate) fn planner(&self, id: u32) -> Option<String> {
        self.eng.with_db(|db| db.plan_agent(P, id)).unwrap()
    }

    pub(crate) fn ticket(&self, id: u32) -> Ticket {
        self.eng.with_db(|db| db.ticket(P, id)).unwrap().unwrap()
    }

    /// Save a full plan for `id`, one step per entry of `subs`.
    pub(crate) fn save_plan(&self, id: u32, subs: &[Option<u32>]) {
        let steps: Vec<PlanStep> = subs
            .iter()
            .enumerate()
            .map(|(i, sub)| PlanStep {
                n: i as u32 + 1,
                title: "s".into(),
                files: Vec::new(),
                new_files: Vec::new(),
                change: "c".into(),
                check: "k".into(),
                sub: *sub,
                status: StepStatus::Todo,
                note: String::new(),
            })
            .collect();
        self.eng
            .with_db(|db| {
                db.set_design(P, id, "design")?;
                db.set_plan(P, id, &steps)
            })
            .unwrap();
    }

    pub(crate) fn event(&self, agent: &str, ev: AgentEvent) {
        self.eng.on_agent_event(agent, ev);
        self.eng.idle();
    }

    pub(crate) fn end_turn(&self, id: u32) {
        let agent = self.planner(id).expect("no planner");
        self.event(&agent, AgentEvent::TurnEnded);
    }

    /// A restart cut off `agent`'s work.
    pub(crate) fn lose(&self, agent: &str) {
        self.host
            .lost
            .lock()
            .unwrap()
            .insert(agent.to_string(), "LOST `make`".to_string());
        self.event(agent, AgentEvent::WorkLost);
    }

    /// How often `agent` was told what it lost.
    pub(crate) fn told(&self, agent: &str) -> usize {
        self.prompts(agent)
            .iter()
            .filter(|p| p.contains("LOST `make`"))
            .count()
    }

    /// The plan check finds nothing.
    pub(crate) fn pass_check(&self, id: u32) {
        use crate::acp_runtime::TicketTools;
        let checker = self.plan(id).checker.expect("no checker");
        self.eng
            .plan_check_call(&checker, "plan_check_done", &json!({"missed": []}))
            .unwrap();
        self.eng.idle();
    }

    pub(crate) fn set_phase(&self, id: u32, phase: Phase) {
        self.eng
            .with_db(|db| {
                let mut a = db.auto_plan(P, id)?.unwrap();
                a.phase = phase;
                db.set_auto_plan(P, id, &a)
            })
            .unwrap();
    }

    pub(crate) fn planners_opened(&self) -> usize {
        self.host
            .calls()
            .iter()
            .filter(|c| matches!(c, HostCall::CreatePlannerTab { .. }))
            .count()
    }

    pub(crate) fn prompts(&self, agent: &str) -> Vec<String> {
        self.host
            .calls()
            .into_iter()
            .filter_map(|c| match c {
                HostCall::Prompt { agent: a, text, .. } if a == agent => Some(text),
                _ => None,
            })
            .collect()
    }

    pub(crate) fn planning_alerts(&self) -> Vec<(u32, String, String)> {
        self.host
            .calls()
            .into_iter()
            .filter_map(|c| match c {
                HostCall::NotifyPlanning {
                    id, title, body, ..
                } => Some((id, title, body)),
                _ => None,
            })
            .collect()
    }
}

#[test]
fn autoplan_opens_one_planner_at_a_time() {
    for p in [Phase::Ready, Phase::Asking, Phase::Failed, Phase::Done] {
        let e = env(json!({}));
        let a = e.chat();
        let b = e.add(CreatedBy::Ticket(9), |_| {});
        assert_eq!(e.planners_opened(), 1);
        assert_eq!(e.phase(a), Phase::Running);
        assert!(e.eng.with_db(|db| db.auto_plan(P, b)).unwrap().is_none());
        assert_eq!(e.prompts(&e.planner(a).unwrap()).len(), 1);
        e.set_phase(a, p);
        e.eng.after(P);
        e.eng.idle();
        assert_eq!(e.phase(b), Phase::Running, "after {p:?}");
        assert_eq!(e.planners_opened(), 2);
    }
}

#[test]
fn autoplan_ignores_owner_scheduled_and_sub_tickets() {
    let e = env(json!({"auto_start": false}));
    e.add(CreatedBy::User, |_| {});
    e.add(CreatedBy::Trigger(1), |_| {});
    let epic = e.add(CreatedBy::User, |n| n.kind = TicketKind::Epic);
    e.add(CreatedBy::Ticket(1), |n| n.parent_id = Some(epic));
    assert_eq!(e.planners_opened(), 0);
}

#[test]
fn autoplan_does_not_start_when_quiet_limited_or_held() {
    let e = env(json!({}));
    *e.host.limited_until.lock().unwrap() = Some(u64::MAX);
    let a = e.chat();
    assert_eq!(e.planners_opened(), 0);
    *e.host.limited_until.lock().unwrap() = None;
    *e.host.held_since.lock().unwrap() = Some(u64::MAX);
    e.eng.schedule(P);
    e.eng.idle();
    assert_eq!(e.planners_opened(), 0, "made before the stop");
    *e.host.held_since.lock().unwrap() = None;
    e.eng.schedule(P);
    e.eng.idle();
    assert_eq!(e.phase(a), Phase::Running);
}

#[test]
fn autoplan_waits_for_the_ticket_it_starts_after() {
    let e = env(json!({}));
    let first = e.add(CreatedBy::User, |n| n.proposed = true);
    let t = e.add(CreatedBy::Chat, |n| {
        n.starts_after = vec![crate::tickets::Wait::Ticket(first)]
    });
    assert_eq!(e.planners_opened(), 0);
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
    assert_eq!(e.phase(t), Phase::Running);
}

#[test]
fn autoplan_resumes_an_existing_planner_with_carry_on() {
    let e = env(json!({}));
    let t = e.chat();
    let agent = e.planner(t).unwrap();
    e.set_phase(t, Phase::Queued);
    e.eng.after(P);
    e.eng.idle();
    assert_eq!(e.planners_opened(), 1);
    assert_eq!(
        e.prompts(&agent).last().unwrap(),
        "Carry on planning this ticket."
    );
}

#[test]
fn autoplan_full_plan_approves_itself_and_queues() {
    let e = env(json!({}));
    let t = e.chat();
    let agent = e.planner(t).unwrap();
    e.save_plan(t, &[None]);
    e.end_turn(t);
    e.pass_check(t);
    assert_eq!(e.phase(t), Phase::Done);
    assert!(e.ticket(t).plan_approved_ms.is_some());
    assert_eq!(e.ticket(t).state, TicketState::InProgress);
    assert!(e.host.calls().contains(&HostCall::Stop(agent)));
}

#[test]
fn autoplan_approved_with_auto_start_off_stays_in_backlog() {
    let e = env(json!({"auto_start": false}));
    let t = e.chat();
    e.save_plan(t, &[None]);
    e.end_turn(t);
    e.pass_check(t);
    assert!(e.ticket(t).plan_approved_ms.is_some());
    assert_eq!(e.ticket(t).state, TicketState::Backlog);
}

#[test]
fn autoplan_hold_reviewer_and_parked_tickets_wait_for_approve() {
    for (mode, by, park) in [
        ("hold", CreatedBy::Chat, false),
        ("auto", CreatedBy::Reviewer(9), false),
        ("auto", CreatedBy::Chat, true),
    ] {
        let e = env(json!({"agent_ticket_mode": mode}));
        let t = e.add(by, |n| n.proposed = true);
        if park {
            e.eng
                .with_db(|db| db.add_event(P, t, "parked", &json!({}), 1))
                .unwrap();
        }
        e.save_plan(t, &[None]);
        e.end_turn(t);
        assert_eq!(e.phase(t), Phase::Ready, "{mode} {by:?} {park}");
        assert_eq!(e.ticket(t).state, TicketState::Backlog);
        assert_eq!(e.ticket(t).plan_approved_ms, None);
    }
}

fn unattended() -> Value {
    json!({"unattended": true, "check_command": "true"})
}

/// A reviewer's ticket whose planner has finished its plan.
fn reviewer_planned(e: &Env) -> u32 {
    let t = e.add(CreatedBy::Reviewer(9), |n| n.proposed = true);
    e.save_plan(t, &[None]);
    e.end_turn(t);
    t
}

#[test]
fn autoplan_reviewer_ticket_approves_itself_when_unattended() {
    let e = env(unattended());
    let t = reviewer_planned(&e);
    assert_eq!(e.phase(t), Phase::Checking);
    e.pass_check(t);
    assert_eq!(e.ticket(t).state, TicketState::InProgress);

    let mut cfg = unattended();
    cfg["max_concurrent"] = json!(1);
    let e = env(cfg);
    let first = e.add(CreatedBy::User, |_| {});
    let t = reviewer_planned(&e);
    e.pass_check(t);
    let waiting = e.ticket(t);
    assert!(waiting.plan_approved_ms.is_some());
    assert_eq!(waiting.state, TicketState::Backlog);
    e.eng.delete(P, first).unwrap();
    e.eng.idle();
    assert_eq!(e.ticket(t).state, TicketState::InProgress);
}

#[test]
fn autoplan_reviewer_plan_waits_when_its_check_passes_attended() {
    for off in [
        json!({"unattended": false}),
        json!({"check_command": ""}),
        json!({"agent_ticket_mode": "hold"}),
    ] {
        let e = env(unattended());
        let t = reviewer_planned(&e);
        assert_eq!(e.phase(t), Phase::Checking);
        commands::board_config_set(&e.eng, Some(P), &off).unwrap();
        e.eng.idle();
        e.pass_check(t);
        let waits = e.ticket(t);
        assert_eq!(e.phase(t), Phase::Ready, "{off}");
        assert_eq!(waits.plan_approved_ms, None, "{off}");
        assert!(waits.proposed, "{off}");
        assert_eq!(waits.state, TicketState::Backlog, "{off}");

        let on = json!({"unattended": true, "check_command": "true",
                        "agent_ticket_mode": "auto"});
        commands::board_config_set(&e.eng, Some(P), &on).unwrap();
        e.eng.idle();
        assert_eq!(e.phase(t), Phase::Checking, "{off}");
    }
}

#[test]
fn autoplan_reviewer_check_cut_off_is_not_run_again_attended() {
    let e = env(unattended());
    let t = reviewer_planned(&e);
    let mut a = e.plan(t);
    a.checker = None;
    e.eng.with_db(|db| db.set_auto_plan(P, t, &a)).unwrap();
    e.eng
        .with_db(|db| config::save_override(db, Some(P), &json!({"unattended": false})))
        .unwrap();
    e.eng.reconcile_all();
    e.eng.idle();
    assert_eq!(e.phase(t), Phase::Ready);
    assert_eq!(e.plan(t).checker, None);
    assert_eq!(e.ticket(t).plan_approved_ms, None);
}

#[test]
fn autoplan_held_and_dequeued_reviewer_tickets_wait_when_unattended() {
    for (hold, park) in [(true, false), (false, true)] {
        let mut cfg = unattended();
        if hold {
            cfg["agent_ticket_mode"] = json!("hold");
        }
        let e = env(cfg);
        let t = e.add(CreatedBy::Reviewer(9), |n| n.proposed = true);
        if park {
            log(&e, t, "parked", json!({}));
        }
        e.save_plan(t, &[None]);
        e.end_turn(t);
        e.eng.after(P);
        e.eng.idle();
        assert_eq!(e.phase(t), Phase::Ready, "{hold} {park}");
        assert_eq!(e.ticket(t).plan_approved_ms, None);
    }
}

#[test]
fn autoplan_waiting_reviewer_plan_is_checked_once_unattended_is_on() {
    for restart in [false, true] {
        let e = env(json!({"check_command": "true"}));
        let t = reviewer_planned(&e);
        assert_eq!(e.phase(t), Phase::Ready);
        if restart {
            e.eng
                .with_db(|db| config::save_override(db, None, &json!({"unattended": true})))
                .unwrap();
            e.eng.reconcile_all();
        } else {
            commands::board_config_set(&e.eng, None, &json!({"unattended": true})).unwrap();
        }
        e.eng.idle();
        assert_eq!(e.phase(t), Phase::Checking, "{restart}");
    }
    // A plan the check failed on twice stays with the owner.
    let e = env(json!({"check_command": "true"}));
    let t = reviewer_planned(&e);
    let mut a = e.plan(t);
    a.check_failures = 2;
    e.eng.with_db(|db| db.set_auto_plan(P, t, &a)).unwrap();
    commands::board_config_set(&e.eng, None, &json!({"unattended": true})).unwrap();
    e.eng.idle();
    assert_eq!(e.phase(t), Phase::Ready);
}

#[test]
fn autoplan_reviewer_ticket_waits_without_a_check_command() {
    let e = env(json!({"unattended": true}));
    let t = reviewer_planned(&e);
    e.eng.after(P);
    e.eng.idle();
    assert_eq!(e.phase(t), Phase::Ready);
}

#[test]
fn autoplan_a_chat_approves_a_waiting_plan_unless_the_board_holds() {
    for mode in ["auto", "hold"] {
        let e = env(json!({"agent_ticket_mode": mode}));
        let t = e.add(CreatedBy::Reviewer(9), |n| n.proposed = true);
        let board = |tool: &str| e.eng.board_call("chat-1", P, tool, &json!({"id": t}));
        let early = board("board_approve_plan").unwrap_err();
        e.save_plan(t, &[None]);
        e.end_turn(t);
        assert_eq!(e.phase(t), Phase::Ready);
        let shown = board("board_get").unwrap();
        assert!(
            shown.contains("waits for the user's approval") && shown.contains("Steps:\n1. "),
            "{shown}"
        );
        let done = board("board_approve_plan");
        if mode == "hold" {
            assert!(done.unwrap_err().contains("they approve the plan"));
            assert_eq!(e.ticket(t).plan_approved_ms, None);
            continue;
        }
        assert!(early.contains("still being planned"), "{early}");
        assert!(done.unwrap().contains("It started"));
        assert_eq!(e.ticket(t).state, TicketState::InProgress);
    }
}

#[test]
fn autoplan_retries_once_then_alerts() {
    let e = env(json!({}));
    let t = e.chat();
    let agent = e.planner(t).unwrap();
    e.end_turn(t);
    assert_eq!((e.phase(t), e.plan(t).attempts), (Phase::Running, 1));
    let last = e.prompts(&agent).pop().unwrap();
    assert!(
        last.starts_with("Planning is not finished: ")
            && last.ends_with("Finish it, or call plan_ask if the owner must decide."),
        "{last}"
    );
    assert!(e.planning_alerts().is_empty());
    e.end_turn(t);
    assert_eq!(e.phase(t), Phase::Failed);
    let alerts = e.planning_alerts();
    assert_eq!(alerts.len(), 1);
    assert_eq!(alerts[0].1, format!("T-{t} couldn't be planned"));
}

#[test]
fn autoplan_epic_step_gap_names_the_sub_task() {
    let e = env(json!({}));
    let epic = e.add(CreatedBy::Chat, |n| n.kind = TicketKind::Epic);
    let sub = e.add(CreatedBy::Ticket(1), |n| n.parent_id = Some(epic));
    e.save_plan(epic, &[None]);
    let agent = e.planner(epic).unwrap();
    e.end_turn(epic);
    let last = e.prompts(&agent).pop().unwrap();
    assert!(
        last.contains(&format!("step plan has nothing for T-{sub}")),
        "{last}"
    );
}

#[test]
fn autoplan_exit_fails_and_a_gone_tab_is_reopened() {
    let e = env(json!({}));
    let t = e.chat();
    let agent = e.planner(t).unwrap();
    e.host.mark_dead(&agent);
    e.host.gone(&agent);
    e.event(&agent, AgentEvent::Exited { error: None });
    assert_eq!(e.planners_opened(), 2);
    assert_eq!((e.phase(t), e.plan(t).attempts), (Phase::Running, 1));
}

#[test]
fn autoplan_planner_that_cannot_open_fails() {
    let e = env(json!({}));
    e.host.fail_prompts.store(true, Ordering::SeqCst);
    let t = e.chat();
    assert_eq!(e.phase(t), Phase::Failed);
    assert_eq!(e.planning_alerts().len(), 1);
}

#[test]
fn autoplan_limit_cuts_are_not_failures() {
    for exit in [false, true] {
        let e = env(json!({}));
        let t = e.chat();
        let agent = e.planner(t).unwrap();
        *e.host.limited_until.lock().unwrap() = Some(u64::MAX);
        let ev = if exit {
            AgentEvent::Exited { error: None }
        } else {
            AgentEvent::TurnEnded
        };
        e.event(&agent, ev);
        assert_eq!((e.phase(t), e.plan(t).attempts), (Phase::Queued, 0));
    }
}

#[test]
fn autoplan_stop_all_cut_requeues_instead_of_taking_over() {
    let e = env(json!({}));
    let t = e.chat();
    let agent = e.planner(t).unwrap();
    *e.host.quiet.lock().unwrap() = true;
    e.eng.on_planner_cancelled(&agent);
    e.eng.idle();
    assert_eq!(e.phase(t), Phase::Queued);
}

#[test]
fn autoplan_owner_stopping_or_typing_takes_over() {
    for how in ["cancel", "stop", "type"] {
        let e = env(json!({}));
        let t = e.chat();
        let agent = e.planner(t).unwrap();
        match how {
            "cancel" => e.eng.on_planner_cancelled(&agent),
            "stop" => e.event(&agent, AgentEvent::OwnerStopped),
            _ => e.eng.on_owner_message(&agent, "hi"),
        }
        e.eng.idle();
        assert_eq!(e.phase(t), Phase::Manual, "{how}");
        assert!(e.host.calls().contains(&HostCall::Note {
            agent: agent.clone(),
            text: "The owner joined. Plan with them in the chat from here and wait for them to \
                   approve."
                .into()
        }));
        e.save_plan(t, &[None]);
        e.end_turn(t);
        assert_eq!(e.ticket(t).plan_approved_ms, None);
    }
}

#[test]
fn autoplan_answer_continues_and_gets_one_more_prompt() {
    let e = env(json!({}));
    let t = e.chat();
    let agent = e.planner(t).unwrap();
    e.eng
        .with_db(|db| {
            let mut a = db.auto_plan(P, t)?.unwrap();
            a.phase = Phase::Asking;
            a.question = Some("q?".into());
            a.attempts = 1;
            db.set_auto_plan(P, t, &a)
        })
        .unwrap();
    // A turn that ends with the question open is fine.
    e.end_turn(t);
    assert_eq!(e.phase(t), Phase::Asking);
    e.eng.on_owner_message(&agent, "what do you mean?");
    let a = e.plan(t);
    assert_eq!((a.phase, a.attempts, a.question), (Phase::Running, 0, None));
    assert!(e.host.calls().contains(&HostCall::NeedsYou {
        agent: agent.clone(),
        on: false
    }));
    e.end_turn(t);
    assert_eq!((e.phase(t), e.plan(t).attempts), (Phase::Running, 1));
}

#[test]
fn autoplan_park_changes_nothing_while_planning() {
    let e = env(json!({}));
    let t = e.chat();
    // So a queued one is not picked up meanwhile.
    *e.host.limited_until.lock().unwrap() = Some(u64::MAX);
    for p in [
        Phase::Queued,
        Phase::Running,
        Phase::Checking,
        Phase::Asking,
    ] {
        e.set_phase(t, p);
        commands::ticket_park(&e.eng, P, t).unwrap();
        assert!(!e.ticket(t).proposed, "{p:?}");
        assert_eq!(e.phase(t), p);
    }
}

#[test]
fn autoplan_permission_prompts_are_denied() {
    let e = env(json!({}));
    let t = e.chat();
    let agent = e.planner(t).unwrap();
    e.event(&agent, AgentEvent::PermissionOpened);
    assert!(e.host.calls().contains(&HostCall::Deny {
        agent,
        why: "Planning is read-only. Use another way, or plan_ask.".into()
    }));
}

#[test]
fn autoplan_survives_a_restart() {
    let e = env(json!({}));
    let asking = e.chat();
    let asker = e.planner(asking).unwrap();
    e.set_phase(asking, Phase::Asking);
    let running = e.chat();
    assert_eq!(e.phase(running), Phase::Running);
    e.eng
        .with_db(|db| {
            let mut a = db.auto_plan(P, running)?.unwrap();
            a.chat = Some("c".into());
            db.set_auto_plan(P, running, &a)
        })
        .unwrap();
    e.save_plan(running, &[None]);
    e.eng.reconcile_all();
    e.eng.idle();
    assert_eq!(e.phase(asking), Phase::Asking);
    assert!(e.host.calls().contains(&HostCall::NeedsYou {
        agent: asker,
        on: true
    }));
    // Queued again, its chat forgotten, and picked up although steps were saved.
    let a = e.plan(running);
    assert_eq!((a.phase, a.chat), (Phase::Running, None));
}

#[test]
fn autoplan_epic_waits_for_its_chats_turn_to_end() {
    for ev in [Some(AgentEvent::TurnEnded), None] {
        let e = env(json!({"agent_ticket_mode": "auto"}));
        e.eng
            .board_call(
                "chat-1",
                P,
                "board_create",
                &json!({"title": "Big", "kind": "epic"}),
            )
            .unwrap();
        e.eng.idle();
        assert_eq!(e.phase(1), Phase::Queued);
        assert_eq!(e.plan(1).chat.as_deref(), Some("chat-1"));
        assert_eq!(e.planners_opened(), 0);
        match ev {
            Some(ev) => e.event("chat-1", ev),
            None => {
                e.eng.on_planner_cancelled("chat-1");
                e.eng.idle();
            }
        }
        assert_eq!(e.phase(1), Phase::Running);
    }
}

#[test]
fn autoplan_owner_opening_the_planner_makes_it_manual() {
    for from in [Phase::Queued, Phase::Failed] {
        let e = env(json!({}));
        let t = e.chat();
        e.set_phase(t, from);
        ticket_plan_open(&e.eng, P, t, PlanOpen::default()).unwrap();
        assert_eq!(e.phase(t), Phase::Manual, "{from:?}");
        e.save_plan(t, &[None]);
        e.end_turn(t);
        assert_eq!(e.ticket(t).plan_approved_ms, None);
    }
}

mod plan_ask {
    use super::*;
    use crate::acp_runtime::TicketTools;

    fn ask(e: &Env, agent: &str, args: Value) -> Result<String, String> {
        e.eng.plan_call(agent, "plan_ask", &args)
    }

    fn args(level: u32) -> Value {
        json!({
            "question": "Which port?",
            "detail": "d",
            "level": level,
            "decision": "8080",
            "effects": "nothing"
        })
    }

    fn planning(cfg: Value) -> (Env, u32, String) {
        let e = env(cfg);
        let t = e.chat();
        let agent = e.planner(t).unwrap();
        (e, t, agent)
    }

    fn events(e: &Env, t: u32, kind: &str) -> Vec<Value> {
        e.eng
            .with_db(|db| db.events(P, t))
            .unwrap()
            .into_iter()
            .filter(|x| x.kind == kind)
            .map(|x| x.payload)
            .collect()
    }

    #[test]
    fn plan_ask_within_the_level_is_the_planners_and_recorded() {
        let (e, t, agent) = planning(json!({"agents_decide_up_to": 6}));
        let out = ask(&e, &agent, args(6)).unwrap();
        assert!(out.contains("yours to decide"), "{out}");
        assert_eq!(
            events(&e, t, "plan_decided"),
            [
                json!({"question": "Which port?", "detail": "d", "decision": "8080",
                    "effects": "nothing", "level": 6})
            ]
        );
        assert_eq!(e.phase(t), Phase::Running);
        assert!(e.planning_alerts().is_empty());
    }

    #[test]
    fn plan_ask_needs_effects_and_a_decision() {
        let (e, _, agent) = planning(json!({"agents_decide_up_to": 6}));
        let mut a = args(3);
        a["effects"] = json!("  ");
        assert!(ask(&e, &agent, a).unwrap_err().contains("effects"));
        let mut a = args(3);
        a["decision"] = json!("");
        assert_eq!(
            ask(&e, &agent, a).unwrap_err(),
            "This one is yours to decide. Call again with decision: what you will do and why."
        );
    }

    #[test]
    fn plan_ask_above_the_level_waits_for_the_owner() {
        let (e, t, agent) = planning(json!({"agents_decide_up_to": 6}));
        let out = ask(&e, &agent, args(7)).unwrap();
        assert!(
            out.contains("on a card in the chat") && out.contains("end your turn"),
            "{out}"
        );
        let a = e.plan(t);
        assert_eq!(
            (a.phase, a.question.as_deref()),
            (Phase::Asking, Some("Which port?"))
        );
        assert!(e.host.calls().contains(&HostCall::NeedsYou {
            agent: agent.clone(),
            on: true
        }));
        assert_eq!(e.planning_alerts().len(), 1);
        assert_eq!(
            ask(&e, &agent, args(7)).unwrap_err(),
            "You already have a question open."
        );
        e.eng.on_owner_message(&agent, "80, please");
        assert_eq!(
            events(&e, t, "plan_answer"),
            [json!({"question": "Which port?", "answer": "80, please"})]
        );
    }

    #[test]
    fn plan_ask_can_be_answered_from_a_chat_with_the_board() {
        let (e, t, agent) = planning(json!({"agents_decide_up_to": 6}));
        let board = |tool: &str, a: Value| e.eng.board_call("chat-1", P, tool, &a);
        let answer = || board("board_answer", json!({"id": t, "text": "80"}));
        assert!(answer().unwrap_err().contains("not waiting"));
        ask(&e, &agent, args(7)).unwrap();
        let shown = board("board_get", json!({"id": t})).unwrap();
        assert!(shown.contains("The planner asks: Which port?"), "{shown}");
        let approve = board("board_approve_plan", json!({"id": t})).unwrap_err();
        assert!(approve.contains("question open"), "{approve}");
        assert!(answer().unwrap().contains("Answered the planner"));
        assert_eq!(e.phase(t), Phase::Running);
        assert_eq!(events(&e, t, "plan_answer")[0]["answer"], "80");
        assert!(e.host.calls().iter().any(|c| matches!(c,
            HostCall::Prompt { agent: a, text, .. } if *a == agent && text == "80")));
        assert!(answer().unwrap_err().contains("not waiting"));
    }

    #[test]
    fn plan_ask_puts_its_choices_on_the_planners_card() {
        let (e, t, agent) = planning(json!({}));
        let open = |a: &str| commands::ticket_open_ask(&e.eng, a).unwrap();
        assert_eq!(open(&agent), None);
        let mut a = args(11);
        a["must_ask_reason"] = json!("interrupt");
        a["choices"] = json!([
            {"name": "8080 (Recommended)", "line": "Free on every Mac here"},
            {"name": "80"}
        ]);
        ask(&e, &agent, a).unwrap();
        let card = open(&agent).unwrap();
        assert_eq!((card.workspace_id.as_str(), card.id), (P, t));
        assert_eq!(card.question, "Which port?");
        assert!(card.must_ask.is_some());
        assert_eq!(
            serde_json::to_value(&card.plan).unwrap(),
            json!([{"question": "Which port?", "detail": "d", "choices": [
                {"name": "8080 (Recommended)", "line": "Free on every Mac here"},
                {"name": "80", "line": ""}
            ]}])
        );
        e.eng.on_owner_message(&agent, "80");
        assert_eq!(open(&agent), None);
    }

    #[test]
    fn plan_ask_refuses_a_choice_without_a_name_or_only_one() {
        let (e, t, agent) = planning(json!({"agents_decide_up_to": 6}));
        for bad in [
            json!([{"name": "a"}, {"line": "b"}]),
            json!([{"name": "a"}]),
            json!("a"),
        ] {
            let mut a = args(7);
            a["choices"] = bad;
            assert!(ask(&e, &agent, a).unwrap_err().contains("choices"));
        }
        assert_eq!(e.phase(t), Phase::Running);
    }

    #[test]
    fn plan_ask_a_question_from_before_choices_still_gets_its_card() {
        let (e, t, agent) = planning(json!({}));
        let mut a = e.plan(t);
        a.phase = Phase::Asking;
        a.question = Some("Which layout?\nMay it run?".into());
        e.eng.with_db(|db| db.set_auto_plan(P, t, &a)).unwrap();
        let card = commands::ticket_open_ask(&e.eng, &agent).unwrap().unwrap();
        let asked: Vec<_> = card.plan.iter().map(|q| q.question.as_str()).collect();
        assert_eq!(asked, ["Which layout?", "May it run?"]);
    }

    #[test]
    fn plan_ask_level_11_always_asks_and_keeps_its_reason() {
        let (e, t, agent) = planning(json!({"unattended": true, "check_command": "true"}));
        let err = ask(&e, &agent, args(11)).unwrap_err();
        assert_eq!(err, hmux_core::must_ask::refusal());
        assert_eq!(e.phase(t), Phase::Running);
        let mut a = args(11);
        a["must_ask_reason"] = json!("interrupt");
        ask(&e, &agent, a).unwrap();
        assert_eq!(e.phase(t), Phase::Asking);
        assert_eq!(
            events(&e, t, "plan_question")[0]["must_ask_reason"],
            "interrupt"
        );
    }

    #[test]
    fn plan_ask_unattended_decides_a_9() {
        let (e, t, agent) = planning(json!({"unattended": true, "check_command": "true"}));
        assert!(ask(&e, &agent, args(9))
            .unwrap()
            .contains("yours to decide"));
        assert_eq!(e.phase(t), Phase::Running);
    }

    fn save(e: &Env, project: Option<&str>, v: Value) {
        commands::board_config_set(&e.eng, project, &v).unwrap();
        e.eng.idle();
    }

    /// A planner's level 8 question, waiting at limit 6.
    fn waiting(cfg: Value, level: u32) -> (Env, u32, String) {
        let (e, t, agent) = planning(cfg);
        ask(&e, &agent, args(level)).unwrap();
        assert_eq!(e.phase(t), Phase::Asking);
        (e, t, agent)
    }

    #[test]
    fn plan_ask_raising_the_level_settles_open_questions() {
        let (e, t, agent) = waiting(json!({}), 8);
        save(&e, Some(P), json!({"agents_decide_up_to": 7}));
        assert_eq!(e.phase(t), Phase::Asking);
        save(&e, Some(P), json!({"agents_decide_up_to": 8}));
        assert_eq!(e.phase(t), Phase::Running);
        assert_eq!(events(&e, t, "plan_decided").len(), 1);
        assert!(e.host.calls().contains(&HostCall::NeedsYou {
            agent: agent.clone(),
            on: false
        }));
        let told = e.prompts(&agent).pop().unwrap();
        assert!(told.contains("Which port? -> 8080"), "{told}");
    }

    #[test]
    fn plan_ask_turning_unattended_on_in_the_defaults_settles_inheriting_workspaces() {
        let (e, t, _) = waiting(json!({"check_command": "true"}), 9);
        // Workspace "q" has no check command, "r" says off.
        let other = |p: &str, cfg: Value| {
            e.eng
                .with_db(|db| config::save_override(db, Some(p), &cfg))
                .unwrap();
            let id = e
                .eng
                .create(
                    p,
                    NewTicket {
                        title: "t".into(),
                        description: "d".into(),
                        acceptance: String::new(),
                        created_by: CreatedBy::Chat,
                        proposed: false,
                        screenshots: Vec::new(),
                        starts_after: Vec::new(),
                        kind: TicketKind::Task,
                        parent_id: None,
                    },
                )
                .unwrap()
                .id;
            e.eng.idle();
            let agent = e.eng.with_db(|db| db.plan_agent(p, id)).unwrap().unwrap();
            ask(&e, &agent, args(9)).unwrap();
            (p.to_string(), id)
        };
        let q = other("q", json!({}));
        let r = other("r", json!({"check_command": "true", "unattended": false}));
        save(&e, None, json!({"unattended": true}));
        assert_ne!(e.phase(t), Phase::Asking);
        for (p, id) in [q, r] {
            let a = e.eng.with_db(|db| db.auto_plan(&p, id)).unwrap().unwrap();
            assert_eq!(a.phase, Phase::Asking, "{p}");
        }
    }

    #[test]
    fn plan_ask_must_ask_stays_open_when_the_level_is_raised() {
        let (e, t, agent) = planning(json!({}));
        let mut must = args(11);
        must["must_ask_reason"] = json!("interrupt");
        ask(&e, &agent, must).unwrap();
        // A question from before levels were stored.
        log(
            &e,
            t,
            "plan_question",
            json!({"question": "Old?", "decision": "d"}),
        );
        save(&e, Some(P), json!({"agents_decide_up_to": 10}));
        assert_eq!(e.phase(t), Phase::Asking);
        assert_eq!(events(&e, t, "plan_decided").len(), 0);
    }

    #[test]
    fn plan_ask_open_question_survives_a_restart() {
        for (limit, settled) in [(7, false), (8, true)] {
            let (e, t, _) = waiting(json!({}), 8);
            e.eng
                .with_db(|db| {
                    config::save_override(db, Some(P), &json!({"agents_decide_up_to": limit}))
                })
                .unwrap();
            e.eng.reconcile_all();
            e.eng.idle();
            assert_eq!(e.phase(t) != Phase::Asking, settled, "{limit}");
            assert_eq!(e.plan(t).question.is_none(), settled, "{limit}");
        }
    }

    /// A plan whose check asked `missed`.
    fn check_asked(cfg: Value, missed: Value) -> (Env, u32) {
        let (e, t, _) = planning(cfg);
        e.save_plan(t, &[None]);
        e.end_turn(t);
        let checker = e.plan(t).checker.expect("no checker");
        e.eng
            .plan_check_call(&checker, "plan_check_done", &json!({"missed": missed}))
            .unwrap();
        e.eng.idle();
        assert_eq!(e.phase(t), Phase::Asking);
        (e, t)
    }

    fn found(question: &str, level: u32) -> Value {
        json!({"question": question, "why": "w", "level": level, "decision": "yes",
               "effects": "nothing"})
    }

    #[test]
    fn plan_ask_settles_only_some_of_a_checks_finds() {
        let mut must = found("Quit it?", 11);
        must["must_ask_reason"] = json!("interrupt");
        let (e, t) = check_asked(json!({}), json!([found("Layout?", 8), must]));
        save(&e, Some(P), json!({"agents_decide_up_to": 10}));
        assert_eq!(e.phase(t), Phase::Asking);
        assert_eq!(e.plan(t).question.as_deref(), Some("Quit it?"));
        assert_eq!(e.plan(t).asks.len(), 1);
        // The planner hears what was settled: its owner's answer won't say.
        let agent = e.planner(t).unwrap();
        let note = e
            .host
            .calls()
            .into_iter()
            .rev()
            .find_map(|c| match c {
                HostCall::Note { agent: a, text } if a == agent => Some(text),
                _ => None,
            })
            .expect("no note");
        let (settled, waiting) = note.split_once("still wait for the owner:").unwrap();
        assert!(settled.contains("Layout? -> yes"), "{note}");
        assert!(!settled.contains("Quit it?"), "{note}");
        assert!(waiting.contains("Quit it?"), "{note}");
    }

    #[test]
    fn plan_ask_attended_level_raise_settles_the_checkers_finds() {
        // Already within the level, and asked because nobody runs unattended.
        let (e, t) = check_asked(json!({}), json!([found("Layout?", 3)]));
        save(&e, Some(P), json!({"max_concurrent": 2}));
        e.eng.reconcile_all();
        e.eng.idle();
        assert_eq!(e.phase(t), Phase::Asking, "nothing was raised");
        save(&e, Some(P), json!({"agents_decide_up_to": 7}));
        assert_ne!(e.phase(t), Phase::Asking);
    }

    #[test]
    fn plan_ask_is_refused_in_the_owners_planning() {
        let (e, t, agent) = planning(json!({}));
        e.set_phase(t, Phase::Manual);
        assert_eq!(
            ask(&e, &agent, args(3)).unwrap_err(),
            "Ask the owner in the chat."
        );
        let own = e.add(CreatedBy::User, |n| n.proposed = true);
        let agent = ticket_plan_open(&e.eng, P, own, PlanOpen::default()).unwrap();
        assert_eq!(
            ask(&e, &agent, args(3)).unwrap_err(),
            "Ask the owner in the chat."
        );
    }

    #[test]
    fn plan_ask_brief_is_sent_to_a_new_auto_planner() {
        let (e, t, agent) = planning(json!({}));
        let brief = e.prompts(&agent).remove(0);
        assert!(brief.contains(&format!("T-{t}")), "{brief}");
        assert!(brief.contains("plan_ask"), "{brief}");
        assert!(brief.contains(&hmux_core::must_ask::must_ask_text()));
    }

    #[test]
    fn autoplan_planner_is_given_earlier_answers() {
        let e = env(json!({}));
        e.eng
            .with_db(|db| {
                for (p, said) in [(P, "never quit it"), ("q", "restart nothing")] {
                    let q = format!("Quit {p}?");
                    let asked = json!({"question": q, "level": 11, "must_ask_reason": "interrupt"});
                    db.add_event(p, 77, "plan_question", &asked, 1)?;
                    let reply = json!({"question": q, "answer": said});
                    db.add_event(p, 77, "plan_answer", &reply, 2)?;
                }
                Ok::<_, anyhow::Error>(())
            })
            .unwrap();
        let t = e.chat();
        let brief = e.prompts(&e.planner(t).unwrap()).remove(0);
        assert!(brief.contains("never quit it"), "{brief}");
        assert!(!brief.contains("restart nothing"), "{brief}");
    }

    #[test]
    fn plan_ask_prompt_says_what_an_auto_planner_needs() {
        use crate::tickets::prompt::AUTO_PLAN_PROMPT;
        for s in [
            "plan_ask",
            "plan_save_design",
            "plan_save_steps",
            "plan_save_mock",
            "## Decided",
            "Do not use AskUserQuestion",
            "without opening or launching any app",
            "never the app the owner is running",
            "{{earlier_answers}}",
            "{{level_scale}}",
        ] {
            assert!(AUTO_PLAN_PROMPT.contains(s), "{s}");
        }
        assert!(!AUTO_PLAN_PROMPT.contains("press Approve"));
        for r in &hmux_core::must_ask::REASONS {
            assert!(!AUTO_PLAN_PROMPT.contains(r.covers), "{}", r.key);
        }
    }

    #[test]
    fn plan_ask_creating_agents_hear_the_ticket_is_planned_first() {
        for (mode, says) in [
            ("auto", "It is planned first, then starts on its own."),
            (
                "hold",
                "It is planned first, then waits for the user to approve the plan.",
            ),
        ] {
            let e = env(json!({"agent_ticket_mode": mode}));
            let out = e
                .eng
                .board_call("chat-1", P, "board_create", &json!({"title": "x"}))
                .unwrap();
            assert!(out.contains(says), "{out}");
        }
    }
}

#[test]
fn auto_plan_reads_on_the_ticket_for_each_phase() {
    let e = env(json!({}));
    let id = e.chat();
    let read = |e: &Env| {
        let board = commands::board_state(&e.eng, P).unwrap();
        let row = board.tickets.into_iter().find(|t| t.id == id).unwrap();
        let detail = commands::ticket_detail(&e.eng, P, id).unwrap().ticket;
        assert_eq!(row.auto_plan, detail.auto_plan);
        assert_eq!(row.auto_plan_question, detail.auto_plan_question);
        (row.auto_plan, row.auto_plan_question)
    };
    for (phase, want) in [
        (Phase::Queued, Some("queued")),
        (Phase::Running, Some("planning")),
        (Phase::Checking, Some("planning")),
        (Phase::Asking, Some("asking")),
        (Phase::Ready, Some("ready")),
        (Phase::Failed, Some("failed")),
        (Phase::Manual, None),
        (Phase::Skipped, None),
        (Phase::Done, None),
    ] {
        let mut a = AutoPlan::new(phase);
        a.question = Some("Which one?".into());
        e.eng.with_db(|db| db.set_auto_plan(P, id, &a)).unwrap();
        let question = (phase == Phase::Asking).then(|| "Which one?".to_string());
        assert_eq!(
            read(&e),
            (want.map(String::from), question),
            "{}",
            phase.as_str()
        );
    }
    let ready = AutoPlan::new(Phase::Ready);
    e.eng.with_db(|db| db.set_auto_plan(P, id, &ready)).unwrap();
    e.save_plan(id, &[None]);
    e.eng
        .with_db(|db| {
            db.transition(P, id, |t| {
                t.plan_approved_ms = Some(1);
                Ok(Vec::new())
            })
        })
        .unwrap();
    assert_eq!(read(&e).0, None);
}

fn quiet(e: &Env, on: bool) {
    *e.host.quiet.lock().unwrap() = on;
}

#[test]
fn autoplan_stop_all_event_requeues_a_running_planner() {
    for exit in [false, true] {
        let e = env(json!({}));
        let t = e.chat();
        let agent = e.planner(t).unwrap();
        quiet(&e, true);
        let ev = if exit {
            AgentEvent::Exited { error: None }
        } else {
            AgentEvent::OwnerStopped
        };
        e.event(&agent, ev);
        assert_eq!((e.phase(t), e.plan(t).attempts), (Phase::Queued, 0));
    }
}

#[test]
fn autoplan_typing_takes_over_a_queued_or_failed_plan() {
    for phase in [Phase::Queued, Phase::Failed] {
        let e = env(json!({}));
        let t = e.chat();
        let agent = e.planner(t).unwrap();
        e.eng
            .with_db(|db| {
                let mut a = db.auto_plan(P, t)?.unwrap();
                a.phase = phase;
                db.set_auto_plan(P, t, &a)
            })
            .unwrap();
        e.eng.on_owner_message(&agent, "let me help");
        e.eng.idle();
        assert_eq!(e.phase(t), Phase::Manual, "{}", phase.as_str());
        assert!(e
            .host
            .calls()
            .iter()
            .any(|c| matches!(c, HostCall::Note { agent: a, text }
                if *a == agent && text.starts_with("The owner joined."))));
    }
}

fn board(e: &Env, tool: &str, args: Value) -> Result<String, String> {
    let out = e.eng.board_call("chat-1", P, tool, &args);
    e.eng.idle();
    out
}

fn says_who(e: &Env, id: u32) -> bool {
    e.eng
        .with_db(|db| db.events(P, id))
        .unwrap()
        .iter()
        .any(|ev| ev.kind == "planned_with_user" && ev.payload["agent"] == "chat-1")
}

#[test]
fn planned_with_user_ticket_starts_without_a_planner() {
    let e = env(json!({"agent_ticket_mode": "auto"}));
    let args = json!({"title": "x", "description": "d", "planned_with_user": true});
    let out = board(&e, "board_create", args).unwrap();
    assert!(!out.contains("planned first"), "{out}");
    assert_eq!(e.ticket(1).state, TicketState::InProgress);
    assert_eq!(e.planner(1), None);
    assert!(says_who(&e, 1));
}

#[test]
fn planned_with_user_ticket_still_waits_for_its_order_and_parking() {
    let e = env(json!({"agent_ticket_mode": "auto"}));
    let first = e.add(CreatedBy::User, |_| {});
    let args = json!({"title": "x", "description": "d", "after": "T-1", "planned_with_user": true});
    board(&e, "board_create", args).unwrap();
    let t = e.ticket(2);
    assert_eq!(
        (t.state, t.starts_after),
        (
            TicketState::Backlog,
            vec![crate::tickets::Wait::Ticket(first)]
        )
    );

    let e = env(json!({"agent_ticket_mode": "hold"}));
    let args = json!({"title": "x", "description": "d", "planned_with_user": true});
    let out = board(&e, "board_create", args).unwrap();
    assert!(out.contains("parked"), "{out}");
    assert_eq!(e.ticket(1).state, TicketState::Backlog);
    assert_eq!(e.planner(1), None);
}

#[test]
fn planned_with_user_on_an_edit_stops_the_planner_and_keeps_the_order() {
    let e = env(json!({"agent_ticket_mode": "auto"}));
    let id = e.chat();
    let planner = e.planner(id).unwrap();
    let blocker = e.add(CreatedBy::User, |_| {});
    let args = json!({"id": id, "after": format!("T-{blocker}"), "planned_with_user": true});
    let out = board(&e, "board_update", args).unwrap();
    assert!(out.contains("will not plan it again"), "{out}");
    let t = e.ticket(id);
    assert_eq!(
        (t.state, t.starts_after),
        (
            TicketState::Backlog,
            vec![crate::tickets::Wait::Ticket(blocker)]
        )
    );
    assert_eq!(e.phase(id), Phase::Skipped);
    assert!(says_who(&e, id));
    // The stopped planner's last events do not bring the planning back.
    e.event(&planner, AgentEvent::TurnEnded);
    assert_eq!(e.phase(id), Phase::Skipped);

    board(&e, "board_update", json!({"id": id, "after": "none"})).unwrap();
    assert_eq!(e.ticket(id).state, TicketState::InProgress);
}

#[test]
fn planned_with_user_is_refused_when_it_cannot_be_true() {
    let e = env(json!({"agent_ticket_mode": "auto"}));
    let yes = |id: u32| json!({"id": id, "title": "new", "planned_with_user": true});
    let err = board(
        &e,
        "board_create",
        json!({"title": "x", "planned_with_user": true}),
    );
    assert!(err.unwrap_err().contains("description"));
    let epic = json!({"title": "x", "description": "d", "kind": "epic"});
    let mut planned = epic.clone();
    planned["planned_with_user"] = json!(true);
    assert!(board(&e, "board_create", planned).is_err());
    board(&e, "board_create", epic).unwrap();
    let err = board(&e, "board_update", yes(1)).unwrap_err();
    assert!(err.contains("sub-tasks first"), "{err}");

    let id = e.chat();
    let manual = AutoPlan::new(Phase::Manual);
    e.eng
        .with_db(|db| db.set_auto_plan(P, id, &manual))
        .unwrap();
    let err = board(&e, "board_update", yes(id)).unwrap_err();
    assert!(err.contains("on its page"), "{err}");
    let ready = AutoPlan::new(Phase::Ready);
    e.eng.with_db(|db| db.set_auto_plan(P, id, &ready)).unwrap();
    e.save_plan(id, &[None]);
    let err = board(&e, "board_update", yes(id)).unwrap_err();
    assert!(err.contains("already has a plan"), "{err}");
    // A refusal changes nothing.
    assert_eq!(e.ticket(id).title, "t");
}

#[test]
fn planned_with_user_epic_starts_once_its_sub_tasks_exist() {
    let e = env(json!({"agent_ticket_mode": "auto"}));
    let args = json!({"title": "x", "description": "d", "kind": "epic"});
    board(&e, "board_create", args).unwrap();
    board(&e, "board_create", json!({"title": "s", "parent_id": 1})).unwrap();
    assert_eq!(e.ticket(1).state, TicketState::Backlog);
    board(
        &e,
        "board_update",
        json!({"id": 1, "planned_with_user": true}),
    )
    .unwrap();
    assert_eq!(e.ticket(1).state, TicketState::InProgress);
}

#[test]
fn planner_is_told_to_pick_a_model() {
    for (advisor, picks) in [(true, true), (false, true), (true, false)] {
        let e = env(json!({"advisor_enabled": advisor, "advisor_planner_picks": picks}));
        let auto = e.chat();
        let auto = e.planner(auto).unwrap();
        let own = e.add(CreatedBy::User, |n| n.proposed = true);
        let chat = ticket_plan_open(&e.eng, P, own, PlanOpen::default()).unwrap();
        for agent in [auto, chat] {
            let brief = e.prompts(&agent).remove(0);
            assert_eq!(
                brief.contains("plan_pick_model"),
                advisor && picks,
                "{brief}"
            );
            assert!(!brief.contains("{{model_pick}}"), "{brief}");
        }
    }
}

fn log(e: &Env, id: u32, kind: &str, payload: Value) {
    e.eng
        .with_db(|db| db.add_event(P, id, kind, &payload, 1))
        .unwrap();
}

/// A chat ticket whose full plan waits for Approve, as the old second check
/// left it, with `events` in its history.
fn stuck(e: &Env, events: &[(&str, Value)]) -> u32 {
    let t = e.chat();
    e.save_plan(t, &[None]);
    for (kind, payload) in events {
        log(e, t, kind, payload.clone());
    }
    e.eng
        .with_db(|db| {
            let mut a = db.auto_plan(P, t)?.unwrap();
            a.phase = Phase::Ready;
            a.checks = 2;
            db.set_auto_plan(P, t, &a)
        })
        .unwrap();
    t
}

fn asked(q: &str) -> (&'static str, Value) {
    ("plan_question", json!({"question": q, "detail": "why"}))
}

#[test]
fn autoplan_restart_reopens_questions_a_ready_plan_never_showed() {
    let e = env(json!({}));
    let t = stuck(
        &e,
        &[
            asked("Old one?"),
            (
                "plan_answer",
                json!({"question": "Old one?", "answer": "yes"}),
            ),
            ("plan_steps", json!({})),
            (
                "plan_question",
                json!({"question": "Which port?", "detail": "why",
                       "choices": [{"name": "80"}, {"name": "8080"}]}),
            ),
            asked("May the full check run?"),
        ],
    );
    let planner = e.planner(t).unwrap();
    let before = e.host.calls().len();
    e.eng.reconcile_all();
    e.eng.idle();
    let a = e.plan(t);
    assert_eq!((a.phase, a.checks), (Phase::Asking, 2));
    let names: Vec<(&str, usize)> = a
        .asks
        .iter()
        .map(|q| (q.question.as_str(), q.choices.len()))
        .collect();
    assert_eq!(names, [("Which port?", 2), ("May the full check run?", 0)]);
    assert_eq!(
        a.question.as_deref(),
        Some("Which port?\nMay the full check run?")
    );
    assert!(e.host.calls()[before..].contains(&HostCall::NeedsYou {
        agent: planner.clone(),
        on: true
    }));
    // It never heard them: a bare answer must mean something to it.
    assert!(e.host.calls()[before..].iter().any(|c| matches!(c,
        HostCall::Note { agent, text } if *agent == planner
            && text.contains("Which port? May the full check run?"))));
    let events = e.eng.with_db(|db| db.events(P, t)).unwrap().len();
    e.eng.reconcile_all();
    e.eng.idle();
    assert_eq!(e.plan(t), a);
    assert_eq!(e.eng.with_db(|db| db.events(P, t)).unwrap().len(), events);
    e.eng.on_owner_message(&planner, "80, and yes");
    e.end_turn(t);
    e.pass_check(t);
    assert!(e.ticket(t).plan_approved_ms.is_some());
}

#[test]
fn autoplan_restart_leaves_answered_edited_or_approved_plans() {
    for how in ["answered", "edited", "approved"] {
        let e = env(json!({}));
        let t = match how {
            "answered" => stuck(&e, &[asked("q?"), ("plan_answer", json!({"answer": "a"}))]),
            "edited" => stuck(&e, &[asked("q?"), ("plan_steps", json!({}))]),
            _ => stuck(&e, &[asked("q?")]),
        };
        if how == "approved" {
            e.eng
                .with_db(|db| {
                    db.transition(P, t, |t| {
                        t.plan_approved_ms = Some(1);
                        Ok(Vec::new())
                    })
                })
                .unwrap();
        }
        e.eng.reconcile_all();
        e.eng.idle();
        assert_ne!(e.phase(t), Phase::Asking, "{how}");
    }
}

#[test]
fn autoplan_ready_says_why_it_waits() {
    use crate::acp_runtime::TicketTools;
    let whys = |e: &Env, t: u32| {
        let board = commands::board_state(&e.eng, P).unwrap();
        let row = board.tickets.into_iter().find(|x| x.id == t).unwrap();
        let detail = commands::ticket_detail(&e.eng, P, t).unwrap();
        assert_eq!(row.auto_plan_why, detail.ticket.auto_plan_why);
        row.auto_plan_why
    };
    let says = |e: &Env, t: u32, why: &str| {
        assert_eq!(e.phase(t), Phase::Ready, "{why}");
        assert_eq!(whys(e, t).as_deref(), Some(why));
    };
    // The planner's turn ends with a plan that may not approve itself.
    let planned = |cfg: Value, by: CreatedBy, parked: bool| {
        let e = env(cfg);
        let t = e.add(by, |n| n.proposed = by != CreatedBy::Chat);
        if parked {
            log(&e, t, "parked", json!({}));
        }
        e.save_plan(t, &[None]);
        e.end_turn(t);
        (e, t)
    };

    let e = env(json!({}));
    let t = stuck(&e, &[asked("One?"), asked("Two?")]);
    says(
        &e,
        t,
        "The last check asked: One? Two? Read the plan before you approve.",
    );

    let e = env(json!({}));
    let t = e.chat();
    e.save_plan(t, &[None]);
    e.end_turn(t);
    for _ in 0..2 {
        e.event(&e.plan(t).checker.unwrap(), AgentEvent::TurnEnded);
    }
    says(
        &e,
        t,
        "hmux could not check this plan: the check failed twice. Read it before you approve.",
    );

    let (e, t) = planned(json!({}), CreatedBy::Reviewer(9), false);
    says(&e, t, "A reviewer raised this ticket, so it waits for you.");

    let (e, t) = planned(json!({}), CreatedBy::Chat, true);
    says(
        &e,
        t,
        "You took this ticket out of the queue, so it waits for you.",
    );

    let hold = json!({"agent_ticket_mode": "hold"});
    let (e, t) = planned(hold, CreatedBy::Chat, false);
    says(&e, t, "Agents' tickets are set to wait for you.");

    let e = env(json!({}));
    let t = stuck(&e, &[]);
    says(&e, t, "This plan waits for you.");

    crate::tickets::plan::ticket_plan_approve(&e.eng, P, t).unwrap();
    e.eng.idle();
    assert_eq!(whys(&e, t), None);

    let e = env(json!({}));
    let t = e.chat();
    e.save_plan(t, &[None]);
    e.end_turn(t);
    let checker = e.plan(t).checker.unwrap();
    e.eng
        .plan_check_call(
            &checker,
            "plan_check_done",
            &json!({"missed": [{"question": "q?"}]}),
        )
        .unwrap();
    e.eng.idle();
    assert_eq!((e.phase(t), whys(&e, t)), (Phase::Asking, None));
}

/// A chat ticket whose planner is at work.
fn planning() -> (Env, u32, String) {
    let e = env(json!({}));
    let t = e.chat();
    let planner = e.planner(t).expect("no planner");
    (e, t, planner)
}

#[test]
fn autoplan_lost_work_is_told_once_per_restart() {
    let (e, t, planner) = planning();
    e.lose(&planner);
    assert_eq!(e.told(&planner), 1);
    assert_eq!((e.phase(t), e.plan(t).attempts), (Phase::Running, 0));
    assert!(e.planning_alerts().is_empty());
    assert_eq!(e.planners_opened(), 1);
    e.lose(&planner);
    assert_eq!(e.told(&planner), 2);
    let last = e.prompts(&planner).pop().unwrap();
    assert!(
        last.ends_with("Finish planning this ticket, or call plan_ask if the owner must decide."),
        "{last}"
    );
}

#[test]
fn autoplan_lost_work_does_not_wake_for_ever() {
    let (e, t, planner) = planning();
    for _ in 0..3 {
        e.lose(&planner);
    }
    assert_eq!((e.told(&planner), e.plan(t).attempts), (3, 0));
    e.lose(&planner);
    assert_eq!((e.told(&planner), e.plan(t).attempts), (3, 1));
    assert_eq!(e.phase(t), Phase::Running);
    e.lose(&planner);
    assert_eq!(e.phase(t), Phase::Failed);
    assert_eq!(e.planning_alerts().len(), 1);
}

#[test]
fn autoplan_lost_work_counts_anew_after_a_turn_ends() {
    let (e, t, planner) = planning();
    for _ in 0..3 {
        e.lose(&planner);
    }
    e.end_turn(t);
    assert_eq!(e.plan(t).attempts, 1);
    e.lose(&planner);
    assert_eq!((e.told(&planner), e.plan(t).attempts), (4, 1));
    assert_eq!(e.phase(t), Phase::Running);
}

#[test]
fn autoplan_lost_work_leaves_a_stopped_planner_alone() {
    for how in ["stop", "cancel"] {
        let (e, t, planner) = planning();
        if how == "stop" {
            e.event(&planner, AgentEvent::OwnerStopped);
        } else {
            e.eng.on_planner_cancelled(&planner);
            e.eng.idle();
        }
        let before = e.prompts(&planner).len();
        e.lose(&planner);
        assert_eq!(e.prompts(&planner).len(), before, "{how}");
        assert_eq!(e.phase(t), Phase::Manual, "{how}");
    }
}

#[test]
fn autoplan_lost_work_is_ignored_when_the_planner_owes_nothing() {
    for p in [Phase::Checking, Phase::Asking, Phase::Ready, Phase::Done] {
        let (e, t, planner) = planning();
        e.set_phase(t, p);
        let before = e.prompts(&planner).len();
        e.lose(&planner);
        assert_eq!(e.prompts(&planner).len(), before, "{p:?}");
        assert_eq!(e.phase(t), p);
    }
}

#[test]
fn autoplan_lost_work_under_the_usage_limit_waits_its_turn() {
    let (e, t, planner) = planning();
    *e.host.limited_until.lock().unwrap() = Some(u64::MAX);
    e.lose(&planner);
    assert_eq!((e.phase(t), e.plan(t).attempts), (Phase::Queued, 0));
    assert_eq!(e.told(&planner), 0);
    *e.host.limited_until.lock().unwrap() = None;
    e.eng.after(P);
    e.eng.idle();
    assert_eq!(e.phase(t), Phase::Running);
    assert_eq!(
        e.prompts(&planner).pop().unwrap(),
        "Carry on planning this ticket."
    );
}

#[test]
fn autoplan_lost_work_that_cannot_be_told_fails() {
    let (e, t, planner) = planning();
    e.host.fail_prompts.store(true, Ordering::SeqCst);
    e.lose(&planner);
    assert_eq!(e.phase(t), Phase::Failed);
    assert_eq!(e.planning_alerts().len(), 1);
}
