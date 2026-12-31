//! Backlog tickets whose planning waits on the owner: a planner's question, or
//! a finished plan to approve. For answering them away from the ticket page.

use anyhow::{bail, Result};
use hmux_core::must_ask::MustAsk;
use serde_json::json;

use super::autoplan::{self, Phase, PlanQuestion};
use super::engine::TicketEngine;
use super::{EventRow, Ticket};

/// What the owner is asked about one ticket.
pub(crate) struct PlanWait {
    pub ticket: u32,
    pub title: String,
    /// The planning chat.
    pub planner: Option<String>,
    pub asked_ms: u64,
    pub what: Wait,
}

pub(crate) enum Wait {
    Asking {
        /// The newest question's event: no two asks share one.
        ask_id: i64,
        questions: Vec<PlanQuestion>,
        must_ask: Option<String>,
    },
    Ready {
        /// Changes when what is being approved does.
        revision: String,
        why: String,
        /// The title, the design and the step titles.
        detail: String,
    },
}

/// The label of why one of `questions` had to reach the owner.
pub(super) fn must_ask_of(events: &[EventRow], questions: &[PlanQuestion]) -> Option<String> {
    events
        .iter()
        .filter(|e| e.kind == autoplan::QUESTION_EVENT)
        .filter(|e| {
            questions
                .iter()
                .any(|q| e.payload["question"] == q.question)
        })
        .find_map(|e| e.payload["must_ask_reason"].as_str())
        .and_then(MustAsk::parse)
        .map(|r| r.label().to_string())
}

/// Everything approving `t` approves; `kids`: an epic's sub-tasks. Nothing
/// that changes without the plan being revised. The same after a restart.
fn revision(t: &Ticket, kids: &[Ticket]) -> String {
    let steps: Vec<_> = t
        .plan
        .iter()
        .map(|s| {
            (
                s.n,
                &s.title,
                &s.change,
                &s.check,
                &s.files,
                &s.new_files,
                s.sub,
            )
        })
        .collect();
    let kids: Vec<_> = kids
        .iter()
        .map(|k| (k.id, &k.title, &k.description, &k.acceptance))
        .collect();
    // JSON keeps fields and lists apart.
    let all = json!([t.title, t.description, t.acceptance, t.design, steps, kids]);
    // FNV-1a.
    let h = all
        .to_string()
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
        });
    format!("{h:016x}")
}

fn plan_text(t: &Ticket) -> String {
    let steps: Vec<String> = t
        .plan
        .iter()
        .map(|s| format!("{}. {}", s.n, s.title))
        .collect();
    format!(
        "{}\n\n{}\n\nSteps\n{}",
        t.title,
        t.design.trim(),
        steps.join("\n")
    )
}

/// Every ticket of `project` whose planning waits on the owner.
pub(crate) fn plan_waits(eng: &TicketEngine, project: &str) -> Result<Vec<PlanWait>> {
    let found = eng.with_db(|db| {
        let mode = super::config::load(db, project)?
            .resolved()
            .agent_ticket_mode;
        let mut out = vec![];
        for (id, a) in db.auto_plans(project)? {
            if !matches!(a.phase, Phase::Asking | Phase::Ready) {
                continue;
            }
            let Some(t) = db.ticket(project, id)? else {
                continue;
            };
            if t.state != super::TicketState::Backlog || t.plan_approved_ms.is_some() {
                continue;
            }
            let events = db.events(project, id)?;
            let last_ms = events.iter().map(|e| e.ms).max().unwrap_or(t.updated_ms);
            let (asked_ms, what) = if a.phase == Phase::Asking {
                let questions = a.open_questions();
                if questions.is_empty() {
                    continue;
                }
                let ask = events
                    .iter()
                    .rev()
                    .find(|e| e.kind == autoplan::QUESTION_EVENT);
                (
                    ask.map_or(last_ms, |e| e.ms),
                    Wait::Asking {
                        ask_id: ask.map_or(0, |e| e.id),
                        must_ask: must_ask_of(&events, &questions),
                        questions,
                    },
                )
            } else {
                let Some(why) = autoplan::ready_why(&t, Some(&a), &events, mode) else {
                    continue;
                };
                (
                    last_ms,
                    Wait::Ready {
                        revision: revision(&t, &db.children(project, id)?),
                        why,
                        detail: plan_text(&t),
                    },
                )
            };
            out.push(PlanWait {
                ticket: id,
                title: t.title,
                planner: db.plan_agent(project, id)?,
                asked_ms,
                what,
            });
        }
        Ok::<_, anyhow::Error>(out)
    })?;
    // A planner revising its plan, or with what to revise still on its way:
    // there is nothing to approve yet.
    Ok(found
        .into_iter()
        .filter(|w| {
            !matches!(w.what, Wait::Ready { .. })
                || !w
                    .planner
                    .as_ref()
                    .is_some_and(|p| eng.host().agent_busy(p) || eng.host().message_waits(p))
        })
        .collect())
}

/// The planning chat of T-`ticket`, when the owner's message can be sent to it
/// now. Ask before changing anything on the strength of sending one.
pub(crate) fn reachable_planner<'a>(
    eng: &TicketEngine,
    ticket: u32,
    planner: Option<&'a str>,
) -> Result<&'a str> {
    let Some(agent) = planner else {
        bail!("T-{ticket} has no planning chat. Open it on your Mac.");
    };
    eng.host().may_tell(agent)?;
    Ok(agent)
}

/// Send `text` to a planning chat as the owner's message, as the ticket page
/// does.
pub(crate) fn tell_planner(eng: &TicketEngine, agent: &str, text: &str) -> Result<()> {
    eng.on_owner_message(agent, text);
    eng.host().tell(agent, text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tickets::{CreatedBy, PlanStep, StepStatus, TicketKind, TicketState};

    fn ticket() -> Ticket {
        let mut db = super::super::db::Db::open_in_memory().unwrap();
        let new = super::super::NewTicket {
            title: "t".into(),
            description: "d".into(),
            acceptance: "a".into(),
            created_by: CreatedBy::Chat,
            proposed: false,
            screenshots: Vec::new(),
            starts_after: Vec::new(),
            kind: TicketKind::Task,
            parent_id: None,
        };
        let mut t = db.create_ticket("p", new, 1).unwrap();
        t.plan = vec![PlanStep {
            n: 1,
            title: "s".into(),
            files: vec!["a.rs".into()],
            new_files: Vec::new(),
            change: "c".into(),
            check: "k".into(),
            sub: None,
            status: StepStatus::Todo,
            note: String::new(),
        }];
        t
    }

    fn changed(f: impl FnOnce(&mut Ticket)) -> bool {
        let mut t = ticket();
        f(&mut t);
        revision(&t, &[]) != revision(&ticket(), &[])
    }

    #[test]
    fn the_revision_changes_with_the_plan_and_with_nothing_else() {
        assert!(changed(|t| t.description.push('x')));
        assert!(changed(|t| t.plan[0].sub = Some(2)));
        assert!(changed(|t| {
            t.plan[0].new_files = std::mem::take(&mut t.plan[0].files);
        }));
        assert!(changed(|t| {
            t.description = String::new();
            t.acceptance = "da".into();
        }));
        assert!(!changed(|t| {
            t.updated_ms += 1;
            t.position += 1;
            t.state = TicketState::Backlog;
            t.plan[0].status = StepStatus::Done;
            t.plan[0].note = "n".into();
        }));
    }
}
