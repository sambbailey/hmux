//! A second, cheap agent checks a plan before it approves itself: it looks only
//! for something the owner should have been asked. A plan is never approved
//! unchecked when the check gives no verdict.
//!
//! A find within the decide level of an unattended workspace is decided and
//! logged, as is a `fix` (a safe way round a must-ask action) anywhere; every
//! other find is asked on the ticket. With nothing to ask, the planner revises
//! and the plan is checked again, at most `MAX_DECIDED_ROUNDS` times without
//! the owner: a check after that which still finds only decidable things writes
//! them into the design and the plan approves itself. After the owner's answers
//! the plan is checked again, however often that takes.

use std::collections::HashSet;

use anyhow::{anyhow, Result};
use hmux_core::must_ask::{self, MustAsk, LEVEL_SCALE};
use serde_json::{json, Value};

use super::autoplan::{
    choices_arg, unplanned, Phase, PlanQuestion, ANSWER_EVENT, DECIDED_EVENT, QUESTION_EVENT,
};
use super::config;
use super::db::Db;
use super::earlier_answers::earlier_answers;
use super::engine::{AgentEvent, TicketEngine};
use super::tools::{level_arg, within_limit, NEEDS_DECISION_TEXT};
use super::{EventRow, Ticket};
use crate::eventlog;

pub const PLAN_CHECK_MODEL: &str = "claude-haiku-5-5";

/// Check-and-revise rounds that may pass without the owner.
const MAX_DECIDED_ROUNDS: u32 = 3;

const CHECK_PROMPT: &str = include_str!("prompts/check_plan.md");

/// A checker whose tab is being made.
const STARTING: &str = "starting";

const RECORDED: &str = "Recorded. End your turn.";
const OVER: &str = "This check is over.";
const FINISH_CHECK: &str = "Finish the check and call plan_check_done.";

impl TicketEngine {
    pub(super) fn start_plan_check(&self, project: &str, id: u32) {
        // No check is spent on a plan that will wait anyway.
        if self.set_reviewer_plan_aside(project, id) {
            return;
        }
        let done = self.with_db(|db| {
            let (Some(mut a), Some(t)) = (db.auto_plan(project, id)?, db.ticket(project, id)?)
            else {
                return Ok(false);
            };
            if !unplanned(&t, Some(&a)) {
                return Ok(false);
            }
            a.phase = Phase::Checking;
            a.checker = Some(STARTING.to_string());
            db.set_auto_plan(project, id, &a)?;
            Ok::<_, anyhow::Error>(true)
        });
        match done {
            Ok(true) => {}
            Ok(false) => return,
            Err(e) => return eventlog::log(format!("plan check {project}/T-{id} failed: {e:#}")),
        }
        let p = project.to_string();
        let spawned = self.spawn_worker(project, id, move |eng| {
            if let Err(e) = eng.run_checker(&p, id) {
                eng.check_failed(&p, id, &format!("{e:#}"));
            }
            Ok(())
        });
        if let Err(e) = spawned {
            self.check_failed(project, id, &format!("{e:#}"));
        }
    }

    fn run_checker(&self, project: &str, id: u32) -> Result<()> {
        let (t, planner, text) = self.with_db(|db| {
            let t = db
                .ticket(project, id)?
                .ok_or_else(|| anyhow!("no ticket T-{id}"))?;
            let planner = db
                .plan_agent(project, id)?
                .ok_or_else(|| anyhow!("the plan has no planner"))?;
            let text = checker_text(db, &t, project)?;
            Ok::<_, anyhow::Error>((t, planner, text))
        })?;
        let cwd = self
            .host()
            .project_dir(project)
            .ok_or_else(|| anyhow!("no folder for this workspace"))?;
        let agent = self.host().create_plan_checker_tab(
            project,
            &format!("Check {}", t.label()),
            &cwd,
            PLAN_CHECK_MODEL,
            &planner,
        )?;
        // Recorded before the first prompt: the session's tools follow it.
        let wanted = self.with_db(|db| {
            let a = db.auto_plan(project, id)?;
            let Some(mut a) = a.filter(|a| a.checker.as_deref() == Some(STARTING)) else {
                return Ok(false);
            };
            a.checker = Some(agent.clone());
            db.set_auto_plan(project, id, &a)?;
            Ok::<_, anyhow::Error>(true)
        })?;
        if !wanted {
            self.host().archive_tab(&agent);
            return Ok(());
        }
        self.host().prompt(&agent, &text, &[])
    }

    /// The check gave no verdict: once more, then the plan waits for Approve.
    fn check_failed(&self, project: &str, id: u32, why: &str) {
        eventlog::log(format!("plan check {project}/T-{id}: {why}"));
        let done = self.with_db(|db| {
            let Some(mut a) = db.auto_plan(project, id)? else {
                return Ok(None);
            };
            let Some(t) = db.ticket(project, id)? else {
                return Ok(None);
            };
            if a.phase != Phase::Checking {
                return Ok(None);
            }
            let old = a.checker.take();
            // Approved or started since: nothing is left to check.
            if !unplanned(&t, Some(&a)) {
                db.set_auto_plan(project, id, &a)?;
                return Ok(Some((t, Phase::Done, old, None)));
            }
            a.check_failures += 1;
            if a.check_failures > 1 {
                a.phase = Phase::Ready;
            }
            db.set_auto_plan(project, id, &a)?;
            Ok::<_, anyhow::Error>(Some((t, a.phase, old, db.plan_agent(project, id)?)))
        });
        match done {
            Ok(Some((t, phase, old, planner))) => {
                self.close_checker(old);
                if phase == Phase::Done {
                    return;
                }
                if phase == Phase::Ready {
                    self.host().notify_planning(
                        project,
                        &t,
                        planner.as_deref(),
                        format!("{}'s plan could not be checked", t.label()),
                        "It waits for you to approve it.".to_string(),
                    );
                    self.after(project);
                } else {
                    self.start_plan_check(project, id);
                }
            }
            Ok(None) => {}
            Err(e) => eventlog::log(format!("plan check {project}/T-{id} failed: {e:#}")),
        }
    }

    /// Stop a checker's tab and take it away.
    pub(super) fn close_checker(&self, checker: Option<String>) {
        if let Some(c) = checker.filter(|c| c != STARTING) {
            self.host().archive_tab(&c);
        }
    }

    /// Cut off by the usage limit or a stop of everything: `autoplan_next`
    /// runs the check again.
    pub(super) fn drop_check(&self, project: &str, id: u32) {
        let done = self.with_db(|db| {
            let Some(mut a) = db.auto_plan(project, id)? else {
                return Ok(None);
            };
            let old = a.checker.take();
            db.set_auto_plan(project, id, &a)?;
            Ok::<_, anyhow::Error>(old)
        });
        match done {
            Ok(old) => self.close_checker(old),
            Err(e) => eventlog::log(format!("plan check {project}/T-{id} failed: {e:#}")),
        }
        self.after(project);
    }

    /// A tab event of a checker's; false when `agent_id` is no checker.
    pub(super) fn on_checker_event(&self, agent_id: &str, ev: AgentEvent) -> bool {
        let Ok(Some((project, id))) = self.with_db(|db| db.auto_plan_by_checker(agent_id)) else {
            return false;
        };
        match ev {
            AgentEvent::PermissionOpened => {
                self.host()
                    .deny_permission(agent_id, "This check is read-only. Use another way.");
            }
            AgentEvent::PermissionClosed => {}
            AgentEvent::TurnEnded | AgentEvent::Exited { .. } | AgentEvent::WorkLost
                if self.held_by_limit() =>
            {
                self.drop_check(&project, id)
            }
            AgentEvent::WorkLost => {
                if let Err(e) = self.try_tell_lost(agent_id, FINISH_CHECK) {
                    self.check_failed(&project, id, &format!("{e:#}"));
                }
            }
            AgentEvent::OwnerStopped | AgentEvent::Exited { .. } if self.cut_by_hmux(agent_id) => {
                self.drop_check(&project, id)
            }
            AgentEvent::TurnEnded => self.check_failed(&project, id, "the checker gave no verdict"),
            AgentEvent::OwnerStopped => self.check_failed(&project, id, "the checker was stopped"),
            AgentEvent::Exited { error } => {
                let why = error.unwrap_or_else(|| "the checker stopped".to_string());
                self.check_failed(&project, id, &why);
            }
        }
        true
    }

    /// A checker's turn was stopped; false when `agent_id` is no checker.
    pub(super) fn on_checker_cancelled(&self, agent_id: &str) -> bool {
        let Ok(Some((project, id))) = self.with_db(|db| db.auto_plan_by_checker(agent_id)) else {
            return false;
        };
        if self.cut_by_hmux(agent_id) {
            self.drop_check(&project, id);
        } else {
            self.check_failed(&project, id, "the checker was stopped");
        }
        true
    }

    /// `plan_check_done`, from the checker's own tab.
    pub(super) fn check_done(&self, agent_id: &str, args: &Value) -> Result<String, String> {
        let e = |e: anyhow::Error| e.to_string();
        let (project, id) = self
            .with_db(|db| db.auto_plan_by_checker(agent_id))
            .map_err(e)?
            .ok_or(OVER)?;
        let missed = missed_arg(args)?;
        let fixes = fixes_arg(args)?;
        let cfg = self
            .with_db(|db| config::in_force(db, &project))
            .map_err(e)?;
        let (decided, owners): (Vec<Missed>, Vec<Missed>) = missed.into_iter().partition(|m| {
            cfg.unattended
                && m.level
                    .is_some_and(|l| within_limit(l, cfg.agents_decide_up_to, LEVEL_SCALE))
        });
        if decided.iter().any(|m| m.decision.is_empty()) {
            return Err(NEEDS_DECISION_TEXT.into());
        }
        // What the planner is to do without the owner: decisions, then fixes.
        let settled: Vec<(&str, &str)> = decided
            .iter()
            .map(|m| (m.q.question.as_str(), m.decision.as_str()))
            .chain(fixes.iter().map(|(p, c)| (p.as_str(), c.as_str())))
            .collect();
        let now = self.host().now_ms();
        let done = self
            .with_db(|db| {
                let (Some(mut a), Some(t)) =
                    (db.auto_plan(&project, id)?, db.ticket(&project, id)?)
                else {
                    return Ok(None);
                };
                if a.phase != Phase::Checking || !unplanned(&t, Some(&a)) {
                    return Ok(None);
                }
                a.checker = None;
                a.checks += 1;
                a.check_failures = 0;
                // Before this check's own are added.
                let rounds = decided_rounds(&db.events(&project, id)?);
                for m in &decided {
                    let payload = json!({"question": m.q.question, "detail": m.q.detail,
                                         "decision": m.decision, "effects": m.effects,
                                         "level": m.level, "from": "check", "check": a.checks});
                    db.add_event(&project, id, DECIDED_EVENT, &payload, now)?;
                }
                for (problem, change) in &fixes {
                    let payload = json!({"question": problem, "detail": "", "decision": change,
                                         "effects": "nothing", "level": 1, "fix": true,
                                         "from": "check", "check": a.checks});
                    db.add_event(&project, id, DECIDED_EVENT, &payload, now)?;
                }
                if !owners.is_empty() {
                    for m in &owners {
                        let payload = json!({"question": m.q.question, "detail": m.q.detail,
                                             "must_ask_reason": m.reason,
                                             "choices": m.q.choices, "level": m.level,
                                             "decision": m.decision, "effects": m.effects,
                                             "from": "check",
                                             "limit": cfg.agents_decide_up_to,
                                             "unattended": cfg.unattended});
                        db.add_event(&project, id, QUESTION_EVENT, &payload, now)?;
                    }
                    a.phase = Phase::Asking;
                    let lines: Vec<&str> = owners.iter().map(|m| m.q.question.as_str()).collect();
                    a.question = Some(lines.join("\n"));
                    a.asks = owners.iter().map(|m| m.q.clone()).collect();
                } else if !settled.is_empty() {
                    if rounds < MAX_DECIDED_ROUNDS {
                        a.phase = Phase::Queued;
                        a.attempts = 0;
                    } else {
                        let lines: String = settled
                            .iter()
                            .map(|(q, d)| format!("- {q}: {d}\n"))
                            .collect();
                        let design =
                            format!("{}\n\n## Settled by the last check\n\n{lines}", t.design);
                        db.set_design(&project, id, &design)?;
                    }
                }
                db.set_auto_plan(&project, id, &a)?;
                Ok::<_, anyhow::Error>(Some((t, a.phase, db.plan_agent(&project, id)?)))
            })
            .map_err(e)?;
        let Some((ticket, phase, planner)) = done else {
            return Err(OVER.into());
        };
        let found = owners
            .iter()
            .map(|m| m.q.question.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let settled: Vec<String> = settled.iter().map(|(q, d)| format!("{q} -> {d}")).collect();
        // Off the checker's own tool call: what follows closes its tab.
        let checker = agent_id.to_string();
        let p = project.clone();
        self.spawn_worker(&project, id, move |eng| {
            eng.close_checker(Some(checker));
            match (phase, planner) {
                (Phase::Checking, _) => eng.finish_auto_plan(&p, id),
                // The planner revises when it is its turn.
                (Phase::Queued, _) => eng.after(&p),
                (Phase::Asking, Some(planner)) => {
                    eng.host()
                        .note_agent(&planner, &find_note(&found, &settled));
                    eng.ask_owner(&p, &ticket, &planner, &found);
                    eng.after(&p);
                }
                // No planner to ask through.
                (_, planner) => {
                    eng.host().notify_planning(
                        &p,
                        &ticket,
                        planner.as_deref(),
                        format!("{} needs your answer", ticket.label()),
                        found,
                    );
                    eng.after(&p);
                }
            }
            Ok(())
        })
        .map_err(e)?;
        Ok(RECORDED.into())
    }
}

/// How many checks since the owner's last answer were settled without them.
fn decided_rounds(events: &[EventRow]) -> u32 {
    let from = events.iter().rposition(|e| e.kind == ANSWER_EVENT);
    events[from.map_or(0, |i| i + 1)..]
        .iter()
        .filter(|e| e.kind == DECIDED_EVENT && e.payload["from"] == "check")
        .filter_map(|e| e.payload["check"].as_u64())
        .collect::<HashSet<_>>()
        .len() as u32
}

/// What the planner is told of questions the check put to the owner, and of
/// what was settled along with them.
pub(super) fn find_note(asked: &str, decided: &[String]) -> String {
    let mut note = format!(
        "A check of your plan found what the owner should have been asked: {asked} They are \
         asked now. When they answer, revise the design and steps to match, then end your turn. \
         If an answer leaves a question open, call plan_ask for it."
    );
    if !decided.is_empty() {
        note.push_str(&format!(
            " These were settled without the owner; revise for them too: {}",
            decided.join("; ")
        ));
    }
    note
}

/// One thing the check says the owner should have been asked: the question,
/// why in its detail, and what may be done instead of asking.
struct Missed {
    q: PlanQuestion,
    level: Option<u32>,
    /// The must-ask reason, which makes the level 11.
    reason: Option<&'static str>,
    decision: String,
    effects: String,
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("").trim()
}

fn missed_arg(args: &Value) -> Result<Vec<Missed>, String> {
    let list = args
        .get("missed")
        .and_then(Value::as_array)
        .ok_or("plan_check_done needs missed: a list, empty when nothing was missed")?;
    list.iter()
        .map(|m| {
            let question = text(m, "question");
            if question.is_empty() {
                return Err("each missed item needs a question".to_string());
            }
            let reason = match text(m, "must_ask_reason") {
                "" => None,
                r => Some(MustAsk::parse(r).ok_or_else(must_ask::refusal)?.key()),
            };
            let level = match (reason, level_arg(m)?) {
                (Some(_), _) => Some(LEVEL_SCALE),
                (None, Some(LEVEL_SCALE)) => return Err(must_ask::refusal()),
                (None, level) => level,
            };
            let q = PlanQuestion {
                question: question.to_string(),
                detail: text(m, "why").to_string(),
                choices: choices_arg(m)?,
            };
            Ok(Missed {
                q,
                level,
                reason,
                decision: text(m, "decision").to_string(),
                effects: text(m, "effects").to_string(),
            })
        })
        .collect()
}

/// `(problem, change)` pairs; absent from an older hmux-hook.
fn fixes_arg(args: &Value) -> Result<Vec<(String, String)>, String> {
    let Some(list) = args.get("fixes").filter(|v| !v.is_null()) else {
        return Ok(Vec::new());
    };
    let list = list.as_array().ok_or("fixes is a list")?;
    list.iter()
        .map(|f| {
            let (problem, change) = (text(f, "problem"), text(f, "change"));
            if problem.is_empty() || change.is_empty() {
                return Err("each fix needs a problem and a change".to_string());
            }
            Ok((problem.to_string(), change.to_string()))
        })
        .collect()
}

/// What a plan's checker is sent.
fn checker_text(db: &Db, t: &Ticket, project: &str) -> Result<String> {
    let steps: Vec<String> = t
        .plan
        .iter()
        .map(|s| format!("{}\n{}\n{}", s.title, s.change, s.check))
        .collect();
    let about = [
        &t.title,
        &t.description,
        &t.acceptance,
        &t.design,
        &steps.join("\n"),
    ]
    .map(String::as_str)
    .join("\n");
    let earlier = earlier_answers(db, project, t.id, &about)?;
    Ok(check_text(t, &db.events(project, t.id)?, &earlier))
}

/// The checker's instructions, then everything it judges.
fn check_text(t: &Ticket, events: &[EventRow], earlier: &str) -> String {
    let mut out = CHECK_PROMPT.replace("{{level_scale}}", &must_ask::scale_text());
    out.push_str(&format!(
        "\n# Ticket {}: {}\n\nDescription:\n{}\n\nAcceptance criteria:\n{}\n\n# Design\n\n{}\n\n# Steps\n",
        t.label(),
        t.title,
        t.description,
        t.acceptance,
        t.design
    ));
    for s in &t.plan {
        out.push_str(&format!(
            "{}. {}\n   Change: {}\n   Check: {}\n",
            s.n, s.title, s.change, s.check
        ));
    }
    let s = |v: &Value| v.as_str().unwrap_or_default().to_string();
    out.push_str("\n# What was decided without the owner\n");
    for p in events.iter().filter(|e| e.kind == DECIDED_EVENT) {
        let p = &p.payload;
        let level = if p["fix"] == true {
            "correction".to_string()
        } else {
            format!("level {}", p["level"])
        };
        out.push_str(&format!(
            "- {} -> {} ({level}; effects: {})\n",
            s(&p["question"]),
            s(&p["decision"]),
            s(&p["effects"])
        ));
    }
    out.push_str("\n# The owner's answers\n");
    for p in events.iter().filter(|e| e.kind == ANSWER_EVENT) {
        let p = &p.payload;
        out.push_str(&format!("- {} -> {}\n", s(&p["question"]), s(&p["answer"])));
    }
    out.push_str(&format!(
        "\n# The owner's earlier answers on other tickets\n{earlier}\n"
    ));
    out
}

#[cfg(test)]
#[path = "tests/plan_check_tests.rs"]
mod tests;
