//! Backlog tickets whose planning waits on the owner: a planner's question, or
//! a finished plan to approve. For answering them away from the ticket page.

use anyhow::{anyhow, bail, Result};
use hmux_core::must_ask::MustAsk;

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

/// FNV-1a: the same after a restart.
fn revision(t: &Ticket) -> String {
    let steps = t
        .plan
        .iter()
        .flat_map(|s| [&s.title, &s.change, &s.check].into_iter().chain(&s.files));
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for text in [&t.title, &t.design].into_iter().chain(steps) {
        for b in text.bytes().chain([0]) {
            h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
    }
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
                        revision: revision(&t),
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
    // A planner revising its plan: there is nothing to approve yet.
    Ok(found
        .into_iter()
        .filter(|w| {
            !matches!(w.what, Wait::Ready { .. })
                || !w.planner.as_ref().is_some_and(|p| eng.host().agent_busy(p))
        })
        .collect())
}

/// Send `text` to a planning chat as the owner's message, as the ticket page
/// does. Returns the chat.
pub(crate) fn tell_planner(
    eng: &TicketEngine,
    ticket: u32,
    planner: Option<&str>,
    text: &str,
) -> Result<()> {
    let label = format!("T-{ticket}");
    let Some(agent) = planner else {
        bail!("{label} has no planning chat. Open it on your Mac.");
    };
    // Checked first: the answer is recorded before it is sent.
    if !eng.host().tab_alive(agent) && !eng.host().resume(agent) {
        return Err(anyhow!(
            "{label}'s planning chat could not be started. Open it on your Mac."
        ));
    }
    eng.on_owner_message(agent, text);
    eng.host().prompt(agent, text, &[])
}
