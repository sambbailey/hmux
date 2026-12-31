//! The second agent that checks a plan before it approves itself.

use std::path::Path;
use std::sync::atomic::Ordering;

use serde_json::{json, Value};

use super::*;
use crate::acp_runtime::TicketTools;
use crate::tickets::autoplan::engine_tests::{env, Env};
use crate::tickets::engine::AgentEvent;
use crate::tickets::fake_host::HostCall;
use crate::tickets::plan::ticket_plan_approve;
use crate::tickets::{CreatedBy, TicketState};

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

/// The owner answers in the planner's chat and the planner ends its turn:
/// the next check's agent.
fn answer(e: &Env, t: u32, text: &str) -> String {
    e.eng.on_owner_message(&e.planner(t).unwrap(), text);
    e.end_turn(t);
    e.plan(t).checker.expect("no checker")
}

fn card(e: &Env, t: u32) -> Value {
    let planner = e.planner(t).unwrap();
    let card = crate::tickets::commands::ticket_open_ask(&e.eng, &planner)
        .unwrap()
        .expect("no card");
    serde_json::to_value(&card.plan).unwrap()
}

#[test]
fn plan_check_every_find_is_asked_until_a_check_is_clean() {
    let (e, t, mut checker) = checking(json!({}));
    let planner = e.planner(t).unwrap();
    for round in 1..=4 {
        done(&e, &checker, find()).unwrap();
        let a = e.plan(t);
        assert_eq!(
            (a.phase, a.checks, a.question.as_deref()),
            (
                Phase::Asking,
                round,
                Some("Start containers without asking?")
            )
        );
        assert_eq!(
            card(&e, t)[0]["question"],
            "Start containers without asking?"
        );
        assert_eq!(e.planning_alerts().len(), round as usize);
        assert_eq!(e.ticket(t).plan_approved_ms, None);
        e.eng.after(P);
        e.eng.idle();
        assert_eq!(
            checkers(&e),
            round as usize,
            "no check before the owner answers"
        );
        checker = answer(&e, t, "no");
    }
    assert!(e.host.calls().contains(&HostCall::NeedsYou {
        agent: planner.clone(),
        on: true
    }));
    assert!(e.host.calls().iter().any(|c| matches!(c,
        HostCall::Note { agent, text } if *agent == planner
            && text.contains("Start containers without asking?")
            && text.contains("call plan_ask for it"))));
    done(&e, &checker, json!([])).unwrap();
    assert_eq!(e.phase(t), Phase::Done);
    assert!(e.ticket(t).plan_approved_ms.is_some());
}

#[test]
fn plan_check_finds_on_a_later_check_keep_all_their_choices() {
    let (e, t, checker) = checking(json!({}));
    done(&e, &checker, find()).unwrap();
    let second = answer(&e, t, "no");
    let missed = json!([
        {"question": "Which layout?", "why": "w",
         "choices": [{"name": "A section"}, {"name": "A line"}]},
        {"question": "Which port?", "why": "",
         "choices": [{"name": "80"}, {"name": "8080"}]}
    ]);
    done(&e, &second, missed).unwrap();
    assert_eq!(e.phase(t), Phase::Asking);
    assert_eq!(
        card(&e, t),
        json!([
            {"question": "Which layout?", "detail": "w", "choices": [
                {"name": "A section", "line": ""}, {"name": "A line", "line": ""}]},
            {"question": "Which port?", "detail": "", "choices": [
                {"name": "80", "line": ""}, {"name": "8080", "line": ""}]}
        ])
    );
    let stored: Vec<Value> = e
        .eng
        .with_db(|db| db.events(P, t))
        .unwrap()
        .into_iter()
        .filter(|ev| ev.kind == "plan_question")
        .map(|ev| ev.payload["choices"].clone())
        .collect();
    assert_eq!(stored[1][1]["name"], "A line");
}

#[test]
fn plan_check_question_survives_a_restart() {
    let (e, t, checker) = checking(json!({}));
    let planner = e.planner(t).unwrap();
    done(&e, &checker, find()).unwrap();
    let second = answer(&e, t, "no");
    done(&e, &second, find()).unwrap();
    let asks = e.plan(t).asks;
    let before = e.host.calls().len();
    e.eng.reconcile_all();
    e.eng.idle();
    assert_eq!((e.phase(t), e.plan(t).asks), (Phase::Asking, asks));
    assert!(e.host.calls()[before..].contains(&HostCall::NeedsYou {
        agent: planner,
        on: true
    }));
}

#[test]
fn plan_check_approved_plan_follows_auto_start() {
    for auto_start in [true, false] {
        let cfg = if auto_start {
            json!({})
        } else {
            json!({"auto_start": false})
        };
        let (e, t, checker) = checking(cfg);
        done(&e, &checker, find()).unwrap();
        let second = answer(&e, t, "no");
        done(&e, &second, find()).unwrap();
        let third = answer(&e, t, "no");
        done(&e, &third, json!([])).unwrap();
        let ticket = e.ticket(t);
        assert!(ticket.plan_approved_ms.is_some());
        let state = if auto_start {
            TicketState::InProgress
        } else {
            TicketState::Backlog
        };
        assert_eq!(ticket.state, state, "auto_start {auto_start}");
    }
}

#[test]
fn plan_check_every_check_reads_the_whole_plan() {
    let e = env(json!({}));
    let t = e.chat();
    e.save_plan(t, &[None, None]);
    e.end_turn(t);
    let first = e.plan(t).checker.unwrap();
    done(&e, &first, find()).unwrap();
    let second = answer(&e, t, "answer one");
    done(&e, &second, find()).unwrap();
    let third = answer(&e, t, "answer two");
    let (one, three) = (e.prompts(&first).remove(0), e.prompts(&third).remove(0));
    let instructions = |s: &str| s.split("\n# Ticket ").next().unwrap().to_string();
    assert_eq!(instructions(&one), instructions(&three));
    for s in [
        "# Design\n\ndesign",
        "1. s\n",
        "2. s\n",
        "answer one",
        "answer two",
    ] {
        assert!(three.contains(s), "{s} in {three}");
    }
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

fn unattended() -> Value {
    json!({"unattended": true, "check_command": "true"})
}

/// A find that is not on the must-ask list.
fn small(level: u32) -> Value {
    json!([{"question": "Which layout?", "why": "w", "level": level,
            "decision": "a single line", "effects": "nothing"}])
}

fn fix() -> Value {
    json!([{"problem": "The check quits hmux.", "change": "Use a separate build."}])
}

fn kinds(e: &Env, t: u32, kind: &str) -> Vec<Value> {
    e.eng
        .with_db(|db| db.events(P, t))
        .unwrap()
        .into_iter()
        .filter(|x| x.kind == kind)
        .map(|x| x.payload)
        .collect()
}

/// The planner revises and ends its turn: the next check's agent.
fn revised(e: &Env, t: u32) -> String {
    assert_eq!(e.phase(t), Phase::Running);
    e.end_turn(t);
    e.plan(t).checker.expect("no checker")
}

#[test]
fn plan_check_unattended_decides_within_the_level() {
    let (e, t, checker) = checking(unattended());
    let planner = e.planner(t).unwrap();
    done(&e, &checker, small(8)).unwrap();
    assert_eq!(e.planning_alerts().len(), 0);
    assert_eq!(e.plan(t).question, None);
    assert_eq!(kinds(&e, t, "plan_decided").len(), 1);
    assert_eq!(kinds(&e, t, "plan_question").len(), 0);
    let told = e.prompts(&planner).pop().unwrap();
    assert!(told.contains("Which layout? -> a single line"), "{told}");
    let second = revised(&e, t);
    let text = e.prompts(&second).remove(0);
    assert!(
        text.contains("# What was decided without the owner"),
        "{text}"
    );
    done(&e, &second, json!([])).unwrap();
    assert!(e.ticket(t).plan_approved_ms.is_some());
}

#[test]
fn plan_check_attended_still_asks() {
    for cfg in [json!({}), json!({"unattended": true})] {
        let (e, t, checker) = checking(cfg);
        done(&e, &checker, small(3)).unwrap();
        assert_eq!(e.phase(t), Phase::Asking);
        assert_eq!(e.planning_alerts().len(), 1);
        let q = kinds(&e, t, "plan_question").remove(0);
        assert_eq!(
            (&q["level"], &q["decision"], &q["from"]),
            (&json!(3), &json!("a single line"), &json!("check"))
        );
    }
}

#[test]
fn plan_check_must_ask_and_above_the_level_still_ask() {
    let mut reasoned = small(5);
    reasoned[0]["must_ask_reason"] = json!("interrupt");
    let mut eleven = small(11);
    eleven[0]["must_ask_reason"] = json!("interrupt");
    let mut none = small(5);
    none[0].as_object_mut().unwrap().remove("level");
    for find in [eleven, reasoned, small(10), none] {
        let (e, t, checker) = checking(unattended());
        done(&e, &checker, find.clone()).unwrap();
        assert_eq!(e.phase(t), Phase::Asking, "{find}");
        assert_eq!(e.planning_alerts().len(), 1, "{find}");
    }
    let (e, t, checker) = checking(unattended());
    assert!(done(&e, &checker, small(11)).is_err(), "11 needs a reason");
    assert_eq!(e.phase(t), Phase::Checking);
}

#[test]
fn plan_check_mixed_finds_ask_only_the_owners() {
    let (e, t, checker) = checking(unattended());
    let mixed = json!([small(5)[0], find()[0]]);
    done(&e, &checker, mixed).unwrap();
    assert_eq!(e.phase(t), Phase::Asking);
    assert_eq!(card(&e, t).as_array().unwrap().len(), 1);
    assert_eq!(kinds(&e, t, "plan_decided").len(), 1);
    assert!(e.host.calls().iter().any(|c| matches!(c,
        HostCall::Note { text, .. } if text.contains("Which layout? -> a single line"))));
}

#[test]
fn plan_check_decidable_find_needs_a_decision() {
    let (e, t, checker) = checking(unattended());
    let mut bare = small(5);
    bare[0]["decision"] = json!(" ");
    assert!(done(&e, &checker, bare).is_err());
    assert_eq!((e.phase(t), e.plan(t).checks), (Phase::Checking, 0));
    assert_eq!(kinds(&e, t, "plan_decided").len(), 0);
}

#[test]
fn plan_check_fix_is_applied_without_asking() {
    for cfg in [json!({}), unattended()] {
        let (e, t, checker) = checking(cfg);
        let planner = e.planner(t).unwrap();
        e.eng
            .plan_check_call(
                &checker,
                "plan_check_done",
                &json!({"missed": [], "fixes": fix()}),
            )
            .unwrap();
        e.eng.idle();
        assert_eq!(e.planning_alerts().len(), 0);
        assert_eq!(kinds(&e, t, "plan_decided")[0]["fix"], true);
        let told = e.prompts(&planner).pop().unwrap();
        assert!(told.contains("Use a separate build."), "{told}");
        let second = revised(&e, t);
        assert!(e.prompts(&second)[0].contains("(correction;"));
    }
}

#[test]
fn plan_check_cycle_always_ends() {
    for must_ask_last in [false, true] {
        let (e, t, mut checker) = checking(unattended());
        for _ in 0..3 {
            done(&e, &checker, small(5)).unwrap();
            checker = revised(&e, t);
        }
        let last = if must_ask_last { find() } else { small(5) };
        done(&e, &checker, last).unwrap();
        if must_ask_last {
            assert_eq!(e.phase(t), Phase::Asking);
            continue;
        }
        assert!(e.ticket(t).plan_approved_ms.is_some());
        let design = e.ticket(t).design;
        assert!(
            design.contains("## Settled by the last check\n\n- Which layout?: a single line"),
            "{design}"
        );
        assert_eq!(e.planning_alerts().len(), 0);
    }
}

#[test]
fn plan_check_decided_round_survives_a_restart() {
    let (e, t, checker) = checking(unattended());
    let planner = e.planner(t).unwrap();
    *e.host.quiet.lock().unwrap() = true;
    done(&e, &checker, small(5)).unwrap();
    assert_eq!(e.phase(t), Phase::Queued);
    *e.host.quiet.lock().unwrap() = false;
    e.eng.reconcile_all();
    e.eng.idle();
    let told = e.prompts(&planner).pop().unwrap();
    assert!(told.contains("Which layout? -> a single line"), "{told}");
}

/// An answer on another ticket, in workspace `project`.
fn answered_elsewhere(e: &Env, project: &str, question: &str, answer: &str) {
    e.eng
        .with_db(|db| {
            let asked = json!({"question": question, "level": 11, "must_ask_reason": "interrupt"});
            db.add_event(project, 77, "plan_question", &asked, 1)?;
            let reply = json!({"question": question, "answer": answer});
            db.add_event(project, 77, "plan_answer", &reply, 2)
        })
        .unwrap();
}

#[test]
fn plan_check_prompt_carries_earlier_answers() {
    let e = env(json!({}));
    answered_elsewhere(&e, P, "Quit your hmux?", "never quit it");
    answered_elsewhere(&e, "q", "Restart the other?", "restart nothing");
    answered_elsewhere(&e, P, "Start containers?", "yes");
    let t = e.chat();
    e.save_plan(t, &[None]);
    e.end_turn(t);
    let text = e.prompts(&e.plan(t).checker.unwrap()).remove(0);
    assert!(
        text.contains("# The owner's earlier answers on other tickets"),
        "{text}"
    );
    assert!(text.contains("never quit it"), "{text}");
    assert!(!text.contains("restart nothing"), "{text}");
    assert!(!text.contains("Start containers?"), "{text}");
}

#[test]
fn plan_check_prompt_prefers_the_safe_way() {
    for s in [
        "`fixes`",
        "never the app the owner is running",
        "Never recommend interrupting the owner",
        "An earlier \"yes\"",
        "What was decided without the owner",
        "{{level_scale}}",
    ] {
        assert!(CHECK_PROMPT.contains(s), "{s}");
    }
}

/// Writes what `run_checker` would send for one ticket of a copied database,
/// to try the prompt on a real checker (docs/qa/unattended-board.md).
#[test]
#[ignore]
fn plan_check_trial_text() {
    let var = |k: &str| std::env::var(k).unwrap_or_else(|_| panic!("set {k}"));
    let db = Db::open(Path::new(&var("HMUX_TRIAL_DB"))).unwrap();
    let project = var("HMUX_TRIAL_PROJECT");
    let id: u32 = var("HMUX_TRIAL_TICKET").parse().unwrap();
    let t = db.ticket(&project, id).unwrap().expect("no such ticket");
    let text = checker_text(&db, &t, &project).unwrap();
    std::fs::write(var("HMUX_TRIAL_OUT"), text).unwrap();
}

#[test]
fn plan_check_lost_work_is_told_once_per_restart() {
    let (e, t, checker) = checking(json!({}));
    e.lose(&checker);
    assert_eq!(e.told(&checker), 1);
    let a = e.plan(t);
    assert_eq!(a.checker.as_deref(), Some(checker.as_str()));
    assert_eq!((a.phase, a.check_failures), (Phase::Checking, 0));
    assert_eq!(checkers(&e), 1);
    e.lose(&checker);
    assert_eq!(e.told(&checker), 2);
    let last = e.prompts(&checker).pop().unwrap();
    assert!(
        last.ends_with("Finish the check and call plan_check_done."),
        "{last}"
    );
    done(&e, &checker, json!([])).unwrap();
    assert_eq!(e.phase(t), Phase::Done);
}

#[test]
fn plan_check_lost_work_does_not_wake_for_ever() {
    let (e, t, first) = checking(json!({}));
    for _ in 0..3 {
        e.lose(&first);
    }
    assert_eq!(e.told(&first), 3);
    e.lose(&first);
    assert_eq!(e.told(&first), 3);
    assert!(e.host.calls().contains(&HostCall::Archive(first.clone())));
    assert_eq!(checkers(&e), 2);
    let a = e.plan(t);
    assert_eq!((a.phase, a.check_failures), (Phase::Checking, 1));
    let second = a.checker.expect("no second checker");
    for _ in 0..4 {
        e.lose(&second);
    }
    assert_eq!(e.told(&second), 3);
    assert_eq!(e.phase(t), Phase::Ready);
    assert_eq!(e.planning_alerts().len(), 1);
    assert_eq!(checkers(&e), 2);
    assert_eq!(e.ticket(t).plan_approved_ms, None);
}

#[test]
fn plan_check_lost_work_leaves_a_stopped_checker_alone() {
    let (e, _, checker) = checking(json!({}));
    e.event(&checker, AgentEvent::OwnerStopped);
    assert!(e.host.calls().contains(&HostCall::Archive(checker.clone())));
    assert_eq!(checkers(&e), 2);
    e.lose(&checker);
    assert_eq!(e.told(&checker), 0);
    assert_eq!(checkers(&e), 2);
}

#[test]
fn plan_check_lost_work_under_the_usage_limit_runs_again_when_it_lifts() {
    let (e, t, checker) = checking(json!({}));
    *e.host.limited_until.lock().unwrap() = Some(u64::MAX);
    e.lose(&checker);
    let a = e.plan(t);
    assert_eq!(a.checker, None);
    assert_eq!((a.phase, a.check_failures), (Phase::Checking, 0));
    assert_eq!(e.told(&checker), 0);
    *e.host.limited_until.lock().unwrap() = None;
    e.eng.after(P);
    e.eng.idle();
    assert_eq!(checkers(&e), 2);
}

#[test]
fn plan_check_lost_work_that_cannot_be_told_never_approves() {
    let (e, t, checker) = checking(json!({}));
    e.host.fail_prompts.store(true, Ordering::SeqCst);
    e.lose(&checker);
    assert_eq!(e.phase(t), Phase::Ready);
    assert_eq!(e.planning_alerts().len(), 1);
    assert_eq!(e.ticket(t).plan_approved_ms, None);
}
