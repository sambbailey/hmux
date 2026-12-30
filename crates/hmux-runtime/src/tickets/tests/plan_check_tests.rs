//! The second agent that checks a plan before it approves itself.

use std::sync::atomic::Ordering;

use serde_json::{json, Value};

use super::*;
use crate::acp_runtime::TicketTools;
use crate::tickets::autoplan::engine_tests::{env, Env};
use crate::tickets::engine::AgentEvent;
use crate::tickets::fake_host::HostCall;
use crate::tickets::plan::ticket_plan_approve;
use crate::tickets::CreatedBy;

const P: &str = "p";

/// A chat ticket whose full plan is being checked.
fn checking(cfg: Value) -> (Env, u32, String) {
    let e = env(cfg);
    let t = e.chat();
    e.save_plan(t, &[None]);
    e.end_turn(t);
    assert_eq!(e.phase(t), Phase::Checking);
    let checker = e.plan(t).checker.expect("no checker");
    (e, t, checker)
}

fn done(e: &Env, checker: &str, missed: Value) -> Result<String, String> {
    let r = e
        .eng
        .plan_check_call(checker, "plan_check_done", &json!({"missed": missed}));
    e.eng.idle();
    r
}

fn find() -> Value {
    json!([{"question": "Start containers without asking?", "must_ask_reason": "interrupt",
            "why": "w"}])
}

fn checkers(e: &Env) -> usize {
    e.host
        .calls()
        .iter()
        .filter(|c| matches!(c, HostCall::CreatePlanCheckerTab { .. }))
        .count()
}

#[test]
fn plan_check_runs_a_cheap_child_of_the_planner() {
    let (e, t, checker) = checking(json!({}));
    let planner = e.planner(t).unwrap();
    assert!(e.host.calls().iter().any(|c| matches!(c,
        HostCall::CreatePlanCheckerTab { agent, model, parent, .. }
            if *agent == checker && model == PLAN_CHECK_MODEL && *parent == planner)));
    assert!(e.eng.is_plan_checker(&checker));
    assert!(!e.eng.is_plan_checker(&planner));
    assert_eq!(e.ticket(t).plan_approved_ms, None);
}

#[test]
fn plan_check_prompt_holds_the_plan_decisions_answers_and_list() {
    let e = env(json!({}));
    let t = e.chat();
    let planner = e.planner(t).unwrap();
    e.eng
        .plan_call(
            &planner,
            "plan_ask",
            &json!({"question": "Which port?", "level": 3, "decision": "8080",
                    "effects": "a new port is open"}),
        )
        .unwrap();
    e.eng
        .with_db(|db| {
            db.add_event(
                P,
                t,
                "plan_answer",
                &json!({"question": "Name?", "answer": "call it zed"}),
                1,
            )
        })
        .unwrap();
    e.save_plan(t, &[None]);
    e.end_turn(t);
    let text = e.prompts(&e.plan(t).checker.unwrap()).remove(0);
    for s in [
        "design",
        "Which port?",
        "8080",
        "a new port is open",
        "call it zed",
        "plan_check_done",
        &hmux_core::must_ask::must_ask_text(),
    ] {
        assert!(text.contains(s), "{s} in {text}");
    }
}

#[test]
fn plan_check_nothing_missed_approves_and_closes_the_checker() {
    let (e, t, checker) = checking(json!({}));
    done(&e, &checker, json!([])).unwrap();
    assert_eq!((e.phase(t), e.plan(t).checks), (Phase::Done, 1));
    assert!(e.ticket(t).plan_approved_ms.is_some());
    assert!(e.host.calls().contains(&HostCall::Archive(checker.clone())));
    assert!(done(&e, &checker, json!([])).is_err(), "too late");
}

#[test]
fn plan_check_a_find_asks_the_owner_and_a_second_waits_for_approve() {
    let (e, t, checker) = checking(json!({}));
    let planner = e.planner(t).unwrap();
    done(&e, &checker, find()).unwrap();
    let a = e.plan(t);
    assert_eq!(
        (a.phase, a.checks, a.question.as_deref()),
        (Phase::Asking, 1, Some("Start containers without asking?"))
    );
    assert!(e.host.calls().contains(&HostCall::NeedsYou {
        agent: planner.clone(),
        on: true
    }));
    assert!(e.host.calls().iter().any(|c| matches!(c,
        HostCall::Note { agent, text } if *agent == planner
            && text.contains("Start containers without asking?"))));
    assert_eq!(e.planning_alerts().len(), 1);
    assert_eq!(e.ticket(t).plan_approved_ms, None);
    e.eng.on_owner_message(&planner, "no");
    e.end_turn(t);
    let second = e.plan(t).checker.unwrap();
    assert_ne!(second, checker);
    done(&e, &second, find()).unwrap();
    assert_eq!((e.phase(t), e.plan(t).checks), (Phase::Ready, 2));
    assert_eq!(e.ticket(t).plan_approved_ms, None);
    assert!(e.planning_alerts()[1]
        .2
        .contains("Start containers without asking?"));
}

#[test]
fn plan_check_finds_are_questions_with_choices() {
    let (e, t, checker) = checking(json!({}));
    let planner = e.planner(t).unwrap();
    let missed = json!([
        {"question": "Which layout?", "why": "You will see it.",
         "choices": [{"name": "A section", "line": "Its own place"}, {"name": "A line"}]},
        {"question": "May the full check run?", "why": ""}
    ]);
    done(&e, &checker, missed).unwrap();
    let card = crate::tickets::commands::ticket_open_ask(&e.eng, &planner)
        .unwrap()
        .unwrap();
    assert_eq!(
        serde_json::to_value(&card.plan).unwrap(),
        json!([
            {"question": "Which layout?", "detail": "You will see it.", "choices": [
                {"name": "A section", "line": "Its own place"}, {"name": "A line", "line": ""}]},
            {"question": "May the full check run?", "detail": "", "choices": []}
        ])
    );
}

#[test]
fn plan_check_refuses_a_bad_reason_or_no_question() {
    let (e, t, checker) = checking(json!({}));
    let bad = json!([{"question": "q", "must_ask_reason": "because", "why": "w"}]);
    assert_eq!(
        done(&e, &checker, bad).unwrap_err(),
        hmux_core::must_ask::refusal()
    );
    assert!(done(&e, &checker, json!([{"why": "w"}])).is_err());
    assert!(done(&e, &checker, Value::Null).is_err());
    assert_eq!(e.phase(t), Phase::Checking);
}

#[test]
fn plan_check_tools_are_not_each_others() {
    let (e, t, checker) = checking(json!({}));
    let planner = e.planner(t).unwrap();
    assert!(done(&e, &planner, json!([])).is_err());
    assert!(e
        .eng
        .plan_call(&checker, "plan_ask", &json!({"question": "q"}))
        .is_err());
}

#[test]
fn plan_check_that_gives_no_verdict_runs_once_more_then_waits() {
    for how in ["turn", "exit"] {
        let (e, t, checker) = checking(json!({}));
        let end = |agent: &str| {
            let ev = match how {
                "turn" => AgentEvent::TurnEnded,
                _ => AgentEvent::Exited { error: None },
            };
            e.event(agent, ev);
        };
        end(&checker);
        assert_eq!(e.phase(t), Phase::Checking, "{how}");
        assert_eq!(checkers(&e), 2);
        end(&e.plan(t).checker.unwrap());
        assert_eq!(e.phase(t), Phase::Ready);
        assert_eq!(e.ticket(t).plan_approved_ms, None);
        assert_eq!(e.planning_alerts().len(), 1);
    }
}

#[test]
fn plan_check_that_cannot_open_never_approves() {
    let e = env(json!({}));
    let t = e.chat();
    e.host.fail_reviewer_tab.store(true, Ordering::SeqCst);
    e.save_plan(t, &[None]);
    e.end_turn(t);
    assert_eq!(e.phase(t), Phase::Ready);
    assert_eq!(e.ticket(t).plan_approved_ms, None);
    assert_eq!(e.planning_alerts().len(), 1);
}

#[test]
fn plan_check_cut_by_the_usage_limit_runs_again_when_it_lifts() {
    let (e, t, checker) = checking(json!({}));
    *e.host.limited_until.lock().unwrap() = Some(u64::MAX);
    e.event(&checker, AgentEvent::TurnEnded);
    assert_eq!((e.phase(t), e.plan(t).check_failures), (Phase::Checking, 0));
    assert_eq!(checkers(&e), 1);
    *e.host.limited_until.lock().unwrap() = None;
    e.eng.after(P);
    e.eng.idle();
    assert_eq!(checkers(&e), 2);
}

#[test]
fn plan_check_starts_again_after_a_restart() {
    let (e, t, checker) = checking(json!({}));
    e.eng.reconcile_all();
    e.eng.idle();
    assert_eq!(e.phase(t), Phase::Checking);
    assert_ne!(e.plan(t).checker.unwrap(), checker);
}

#[test]
fn plan_check_stops_when_the_ticket_is_deleted_started_or_taken_over() {
    for how in ["delete", "start", "type"] {
        let (e, t, checker) = checking(json!({}));
        match how {
            "delete" => e.eng.delete(P, t).unwrap(),
            "start" => e.eng.skip_auto_plan(P, t).unwrap(),
            _ => e.eng.on_owner_message(&e.planner(t).unwrap(), "hi"),
        }
        e.eng.idle();
        assert!(
            e.host.calls().contains(&HostCall::Archive(checker.clone())),
            "{how}"
        );
        assert!(done(&e, &checker, json!([])).is_err(), "{how}");
    }
}

#[test]
fn plan_check_is_not_run_for_plans_that_wait_anyway() {
    for (mode, by) in [("hold", CreatedBy::Chat), ("auto", CreatedBy::Reviewer(9))] {
        let e = env(json!({"agent_ticket_mode": mode}));
        let t = e.add(by, |n| n.proposed = true);
        e.save_plan(t, &[None]);
        e.end_turn(t);
        assert_eq!(e.phase(t), Phase::Ready);
        assert_eq!(checkers(&e), 0);
    }
}

fn archived(e: &Env, agent: &str) -> bool {
    e.host
        .calls()
        .iter()
        .any(|c| matches!(c, HostCall::Archive(a) if a == agent))
}

#[test]
fn plan_check_stop_all_events_leave_it_to_run_again() {
    for on_checker in [false, true] {
        let (e, t, checker) = checking(json!({}));
        let agent = if on_checker {
            checker.clone()
        } else {
            e.planner(t).unwrap()
        };
        *e.host.quiet.lock().unwrap() = true;
        e.event(&agent, AgentEvent::OwnerStopped);
        let a = e.plan(t);
        assert_eq!(
            (a.phase, a.checker, a.check_failures),
            (Phase::Checking, None, 0),
            "checker event: {on_checker}"
        );
        assert!(archived(&e, &checker));
        assert_eq!(checkers(&e), 1);
        *e.host.quiet.lock().unwrap() = false;
        e.eng.after(P);
        e.eng.idle();
        assert_eq!(checkers(&e), 2);
    }
}

#[test]
fn plan_check_owner_approving_ends_the_check_or_the_question() {
    for asking in [false, true] {
        let (e, t, checker) = checking(json!({}));
        let planner = e.planner(t).unwrap();
        if asking {
            done(&e, &checker, find()).unwrap();
            assert_eq!(e.phase(t), Phase::Asking);
        }
        ticket_plan_approve(&e.eng, P, t).unwrap();
        e.eng.idle();
        let a = e.plan(t);
        assert_eq!(
            (a.phase, a.checker, a.question),
            (Phase::Done, None, None),
            "asking: {asking}"
        );
        assert!(archived(&e, &checker));
        assert!(e.host.calls().contains(&HostCall::NeedsYou {
            agent: planner,
            on: false
        }));
        let alerts = e.planning_alerts().len();
        e.event(&checker, AgentEvent::TurnEnded);
        assert_eq!((checkers(&e), e.planning_alerts().len()), (1, alerts));
    }
}

#[test]
fn plan_check_stops_quietly_once_the_plan_is_approved() {
    let (e, t, checker) = checking(json!({}));
    e.eng
        .with_db(|db| {
            db.transition(P, t, |t| {
                t.plan_approved_ms = Some(1);
                Ok(Vec::new())
            })
        })
        .unwrap();
    e.event(&checker, AgentEvent::TurnEnded);
    assert!(archived(&e, &checker));
    assert_eq!((checkers(&e), e.planning_alerts().len()), (1, 0));
}
