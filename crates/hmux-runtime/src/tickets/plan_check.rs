//! A second, cheap agent checks a plan before it approves itself: it looks only
//! for something the owner should have been asked. A plan is never approved
//! unchecked when the check gives no verdict. Every find is asked on the ticket,
//! and after the owner's answers the plan is checked again: hmux never starts a
//! round by itself, and never approves a plan whose last check found something.

use anyhow::{anyhow, Result};
use hmux_core::must_ask::{self, MustAsk};
use serde_json::{json, Value};

use super::autoplan::{
    choices_arg, unplanned, Phase, PlanQuestion, ANSWER_EVENT, DECIDED_EVENT, QUESTION_EVENT,
};
use super::engine::{AgentEvent, TicketEngine};
use super::Ticket;
use crate::eventlog;

pub const PLAN_CHECK_MODEL: &str = "claude-haiku-5-5";

const CHECK_PROMPT: &str = include_str!("prompts/check_plan.md");

/// A checker whose tab is being made.
const STARTING: &str = "starting";

const RECORDED: &str = "Recorded. End your turn.";
const OVER: &str = "This check is over.";

impl TicketEngine {
    pub(super) fn start_plan_check(&self, project: &str, id: u32) {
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
            let text = check_text(&t, &db.events(project, id)?);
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
            // Not told yet: a checker's lost work is not acted on (planners too).
            AgentEvent::PermissionClosed | AgentEvent::WorkLost => {}
            AgentEvent::TurnEnded | AgentEvent::Exited { .. } if self.held_by_limit() => {
                self.drop_check(&project, id)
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
                let asked = |m: &Missed| m.0.question.clone();
                let questions: Vec<String> = missed.iter().map(asked).collect();
                if !missed.is_empty() {
                    for (q, reason) in &missed {
                        let payload = json!({"question": q.question, "detail": q.detail,
                                             "must_ask_reason": reason,
                                             "choices": q.choices});
                        db.add_event(&project, id, QUESTION_EVENT, &payload, now)?;
                    }
                    a.phase = Phase::Asking;
                    a.question = Some(questions.join("\n"));
                    a.asks = missed.iter().map(|m| m.0.clone()).collect();
                }
                db.set_auto_plan(&project, id, &a)?;
                Ok::<_, anyhow::Error>(Some((t, a.phase, db.plan_agent(&project, id)?)))
            })
            .map_err(e)?;
        let Some((ticket, phase, planner)) = done else {
            return Err(OVER.into());
        };
        let found = missed
            .iter()
            .map(|m| m.0.question.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        // Off the checker's own tool call: what follows closes its tab.
        let checker = agent_id.to_string();
        let p = project.clone();
        self.spawn_worker(&project, id, move |eng| {
            eng.close_checker(Some(checker));
            match (phase, planner) {
                (Phase::Checking, _) => eng.finish_auto_plan(&p, id),
                (Phase::Asking, Some(planner)) => {
                    eng.host().note_agent(
                        &planner,
                        &format!(
                            "A check of your plan found what the owner should have been asked: \
                             {found} They are asked now. When they answer, revise the design and \
                             steps to match, then end your turn. If an answer leaves a \
                             question open, call plan_ask for it."
                        ),
                    );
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

/// One thing the check says the owner should have been asked: the question,
/// why in its detail, and its must-ask reason if any.
type Missed = (PlanQuestion, Option<&'static str>);

fn missed_arg(args: &Value) -> Result<Vec<Missed>, String> {
    let list = args
        .get("missed")
        .and_then(Value::as_array)
        .ok_or("plan_check_done needs missed: a list, empty when nothing was missed")?;
    list.iter()
        .map(|m| {
            let text = |k: &str| m.get(k).and_then(Value::as_str).unwrap_or("").trim();
            let question = text("question");
            if question.is_empty() {
                return Err("each missed item needs a question".to_string());
            }
            let reason = match text("must_ask_reason") {
                "" => None,
                r => Some(MustAsk::parse(r).ok_or_else(must_ask::refusal)?.key()),
            };
            let q = PlanQuestion {
                question: question.to_string(),
                detail: text("why").to_string(),
                choices: choices_arg(m)?,
            };
            Ok((q, reason))
        })
        .collect()
}

/// The checker's instructions, then everything it judges.
fn check_text(t: &Ticket, events: &[super::EventRow]) -> String {
    let mut out = CHECK_PROMPT.replace("{{must_ask}}", &must_ask::must_ask_text());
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
    out.push_str("\n# What the planner decided itself\n");
    for p in events.iter().filter(|e| e.kind == DECIDED_EVENT) {
        let p = &p.payload;
        out.push_str(&format!(
            "- {} -> {} (level {}; effects: {})\n",
            s(&p["question"]),
            s(&p["decision"]),
            p["level"],
            s(&p["effects"])
        ));
    }
    out.push_str("\n# The owner's answers\n");
    for p in events.iter().filter(|e| e.kind == ANSWER_EVENT) {
        let p = &p.payload;
        out.push_str(&format!("- {} -> {}\n", s(&p["question"]), s(&p["answer"])));
    }
    out
}

#[cfg(test)]
#[path = "tests/plan_check_tests.rs"]
mod tests;
