//! Tickets agents make are planned before they start. This holds where each
//! one stands and drives the planner chat.

use std::collections::HashSet;

use anyhow::{anyhow, Result};
use hmux_core::must_ask::LEVEL_SCALE;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::config::{self, AgentTicketMode, BoardConfig};
use super::earlier_answers::earlier_answers;
use super::engine::{AgentEvent, TicketEngine};
use super::plan::{auto_approve, check_plan, open_planner};
use super::plan_check::find_note;
use super::tools::{level_arg, must_ask_arg, within_limit, NEEDS_DECISION_TEXT};
use super::{is_waiting, CreatedBy, EventRow, Ticket, TicketKind, TicketState};
use crate::acp_runtime::subagents::StartPicks;
use crate::eventlog;

/// A chat said the owner had already settled the ticket's plan with it.
pub(super) const PLANNED_WITH_USER_EVENT: &str = "planned_with_user";
/// A decision the planner took itself.
pub(super) const DECIDED_EVENT: &str = "plan_decided";
/// A question it put to the owner, and the owner's reply.
pub(super) const QUESTION_EVENT: &str = "plan_question";
pub(super) const ANSWER_EVENT: &str = "plan_answer";

pub(super) const NEEDS_DESCRIPTION: &str = "Put what you and the user settled, or the path to the plan file, in the description: the agent builds from it.";
const CARRY_ON: &str = "Carry on planning this ticket.";
const FINISH_PLANNING: &str =
    "Finish planning this ticket, or call plan_ask if the owner must decide.";
const SETTLED: &str =
    "These were settled without the owner. Revise the design and steps to match, then end your turn:";
const OWNER_JOINED: &str =
    "The owner joined. Plan with them in the chat from here and wait for them to approve.";
const DENIED: &str = "Planning is read-only. Use another way, or plan_ask.";

/// A planner is at work on it, or its plan is being checked.
fn at_work(phase: Phase) -> bool {
    matches!(phase, Phase::Running | Phase::Checking)
}

/// Planning is under way or waits on the owner: parking changes nothing.
pub(super) fn in_hand(a: Option<&AutoPlan>) -> bool {
    a.is_some_and(|a| {
        matches!(
            a.phase,
            Phase::Queued | Phase::Running | Phase::Checking | Phase::Asking
        )
    })
}

/// Where a ticket's auto plan stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Queued,
    Running,
    /// The plan check is reading the finished plan.
    Checking,
    /// A question waits for the owner.
    Asking,
    /// The plan waits for the owner to approve it.
    Ready,
    Failed,
    /// The owner took the planning over.
    Manual,
    /// The owner started the ticket without a plan.
    Skipped,
    Done,
}

impl Phase {
    pub const ALL: [Phase; 9] = [
        Phase::Queued,
        Phase::Running,
        Phase::Checking,
        Phase::Asking,
        Phase::Ready,
        Phase::Failed,
        Phase::Manual,
        Phase::Skipped,
        Phase::Done,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Phase::Queued => "queued",
            Phase::Running => "running",
            Phase::Checking => "checking",
            Phase::Asking => "asking",
            Phase::Ready => "ready",
            Phase::Failed => "failed",
            Phase::Manual => "manual",
            Phase::Skipped => "skipped",
            Phase::Done => "done",
        }
    }

    /// Unknown values read as `Manual`: hmux leaves the planning to the owner.
    pub fn parse(s: &str) -> Phase {
        Phase::ALL
            .into_iter()
            .find(|p| p.as_str() == s)
            .unwrap_or(Phase::Manual)
    }
}

/// One answer the owner can pick.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanChoice {
    pub name: String,
    /// What it trades off, in one line.
    #[serde(default)]
    pub line: String,
}

/// A question on the planner's card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanQuestion {
    pub question: String,
    #[serde(default)]
    pub detail: String,
    /// Empty: the owner answers in their own words.
    #[serde(default)]
    pub choices: Vec<PlanChoice>,
}

/// The `choices` of a question: none, or at least two, each with a name.
pub(super) fn choices_arg(args: &Value) -> Result<Vec<PlanChoice>, String> {
    let Some(v) = args.get("choices").filter(|v| !v.is_null()) else {
        return Ok(Vec::new());
    };
    let bad = "choices is a list of at least two answers, each with a name";
    let list: Vec<PlanChoice> = serde_json::from_value(v.clone()).map_err(|_| bad)?;
    if list.len() == 1 || list.iter().any(|c| c.name.trim().is_empty()) {
        return Err(bad.into());
    }
    Ok(list)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoPlan {
    pub phase: Phase,
    /// Planner failures since the start or the last answer.
    pub attempts: u32,
    /// The chat still making this epic.
    pub chat: Option<String>,
    pub question: Option<String>,
    /// `question` as the card shows it. Empty for one asked before cards.
    pub asks: Vec<PlanQuestion>,
    /// The plan checker's agent.
    pub checker: Option<String>,
    /// Checks finished for this plan.
    pub checks: u32,
    /// Times the running check gave no verdict.
    pub check_failures: u32,
}

impl AutoPlan {
    pub fn new(phase: Phase) -> AutoPlan {
        AutoPlan {
            phase,
            attempts: 0,
            chat: None,
            question: None,
            asks: Vec::new(),
            checker: None,
            checks: 0,
            check_failures: 0,
        }
    }

    /// The open question, one item for each thing asked.
    pub(super) fn open_questions(&self) -> Vec<PlanQuestion> {
        if self.phase != Phase::Asking {
            return Vec::new();
        }
        if !self.asks.is_empty() {
            return self.asks.clone();
        }
        let lines = self.question.iter().flat_map(|q| q.lines());
        lines
            .filter(|l| !l.trim().is_empty())
            .map(|l| PlanQuestion {
                question: l.trim().to_string(),
                detail: String::new(),
                choices: Vec::new(),
            })
            .collect()
    }
}

/// A planner's writes to the plan.
const PLAN_EDITS: [&str; 6] = [
    "plan_edit",
    "plan_design",
    "plan_steps",
    "plan_mock",
    "plan_subtask",
    "plan_undone",
];

/// The events after the owner's last answer: every answer covers all that was
/// open.
fn since_answer(events: &[EventRow]) -> &[EventRow] {
    let from = events.iter().rposition(|e| e.kind == ANSWER_EVENT);
    &events[from.map_or(0, |i| i + 1)..]
}

/// What a queued planner is told: with what was settled without the owner
/// since their last answer.
fn carry_on_text(events: &[EventRow]) -> String {
    let lines: Vec<String> = since_answer(events)
        .iter()
        .filter(|e| {
            e.kind == DECIDED_EVENT
                && (e.payload["from"] == "check" || e.payload.get("settles").is_some())
        })
        .map(|e| {
            let text = |k: &str| e.payload[k].as_str().unwrap_or_default();
            format!("- {} -> {}", text("question"), text("decision"))
        })
        .collect();
    if lines.is_empty() {
        CARRY_ON.to_string()
    } else {
        format!("{CARRY_ON} {SETTLED}\n{}", lines.join("\n"))
    }
}

/// The question events nothing has answered or settled.
fn open_asks(events: &[EventRow]) -> Vec<&EventRow> {
    let since = since_answer(events);
    let settled: HashSet<i64> = since
        .iter()
        .filter(|e| e.kind == DECIDED_EVENT)
        .filter_map(|e| e.payload["settles"].as_i64())
        .collect();
    since
        .iter()
        .filter(|e| e.kind == QUESTION_EVENT && !settled.contains(&e.id))
        .collect()
}

fn asked_question(e: &EventRow) -> PlanQuestion {
    let text = |k: &str| e.payload[k].as_str().unwrap_or_default().to_string();
    PlanQuestion {
        question: text("question"),
        detail: text("detail"),
        choices: serde_json::from_value(e.payload["choices"].clone()).unwrap_or_default(),
    }
}

/// What a planner still waiting for the owner is told of the questions settled
/// off its card.
fn settled_note(decided: &[String], waiting: &str) -> String {
    format!(
        "{SETTLED} {}. Only these still wait for the owner: {waiting}",
        decided.join("; ")
    )
}

/// The questions put to the owner that have no answer.
pub(super) fn unanswered(events: &[EventRow]) -> Vec<PlanQuestion> {
    open_asks(events).into_iter().map(asked_question).collect()
}

/// Whether an open question is now one agents decide. A checker's find also
/// records what was in force when it was asked, since one already within the
/// level is asked while attended: only a higher level or Unattended coming on
/// settles that, not a restart or an unrelated change.
fn now_decidable(payload: &Value, cfg: &BoardConfig) -> bool {
    let level = payload["level"]
        .as_u64()
        .and_then(|l| u32::try_from(l).ok());
    let within = level.is_some_and(|l| within_limit(l, cfg.agents_decide_up_to, LEVEL_SCALE));
    let loosened = match payload["limit"].as_u64() {
        Some(then) => {
            u64::from(cfg.agents_decide_up_to) > then
                || (cfg.unattended && payload["unattended"] == false)
        }
        None => true,
    };
    within
        && loosened
        && payload["must_ask_reason"].is_null()
        && payload["decision"]
            .as_str()
            .is_some_and(|d| !d.trim().is_empty())
}

/// The planner changed the plan after the first unanswered question, so the
/// owner may have settled it in the chat.
fn edited_since_asked(events: &[EventRow]) -> bool {
    since_answer(events)
        .iter()
        .skip_while(|e| e.kind != QUESTION_EVENT)
        .any(|e| PLAN_EDITS.contains(&e.kind.as_str()))
}

/// Made by a chat, a ticket agent or a reviewer. An epic's sub-tasks are
/// planned with the epic, so they do not count.
pub(crate) fn agent_made(t: &Ticket) -> bool {
    t.parent_id.is_none()
        && matches!(
            t.created_by,
            CreatedBy::Chat | CreatedBy::Ticket(_) | CreatedBy::Reviewer(_)
        )
}

/// An agent's ticket that may not start: nothing approved its plan yet.
pub(crate) fn unplanned(t: &Ticket, a: Option<&AutoPlan>) -> bool {
    t.state == TicketState::Backlog
        && agent_made(t)
        && t.plan_approved_ms.is_none()
        && a.is_none_or(|a| a.phase != Phase::Skipped)
}

/// Where planning stands, as the card says it: `queued`, `planning`, `asking`,
/// `ready` or `failed`. None once there is nothing to say.
pub(super) fn shown(t: &Ticket, a: Option<&AutoPlan>) -> Option<&'static str> {
    if t.state != TicketState::Backlog || t.plan_approved_ms.is_some() {
        return None;
    }
    match a.map(|a| a.phase) {
        Some(Phase::Queued) => Some("queued"),
        Some(Phase::Running | Phase::Checking) => Some("planning"),
        Some(Phase::Asking) => Some("asking"),
        Some(Phase::Ready) => Some("ready"),
        Some(Phase::Failed) => Some("failed"),
        Some(Phase::Manual | Phase::Skipped | Phase::Done) => None,
        None => (unplanned(t, None) && t.plan.is_empty()).then_some("queued"),
    }
}

/// Why a plan shown as `ready` waits for the owner. Worked out from what is
/// stored, so it needs nothing of its own.
pub(super) fn ready_why(
    t: &Ticket,
    a: Option<&AutoPlan>,
    events: &[EventRow],
    mode: AgentTicketMode,
) -> Option<String> {
    if shown(t, a) != Some("ready") {
        return None;
    }
    let asked: Vec<String> = unanswered(events).into_iter().map(|q| q.question).collect();
    let why = if !asked.is_empty() {
        return Some(format!(
            "The last check asked: {} Read the plan before you approve.",
            asked.join(" ")
        ));
    } else if a.is_some_and(|a| a.check_failures > 1) {
        "hmux could not check this plan: the check failed twice. Read it before you approve."
    } else if matches!(t.created_by, CreatedBy::Reviewer(_)) {
        "A reviewer raised this ticket, so it waits for you."
    } else if events
        .iter()
        .any(|e| e.kind == super::commands::PARKED_EVENT)
    {
        "You took this ticket out of the queue, so it waits for you."
    } else if mode == AgentTicketMode::Hold {
        "Agents' tickets are set to wait for you."
    } else {
        "This plan waits for you."
    };
    Some(why.to_string())
}

/// A finished plan goes to the check, not to the owner. `cfg` is the settings
/// in force; a reviewer's ticket only qualifies when unattended.
fn approves_itself(t: &Ticket, cfg: &BoardConfig, parked: bool) -> bool {
    cfg.agent_ticket_mode == AgentTicketMode::Auto
        && !parked
        && match t.created_by {
            CreatedBy::Chat | CreatedBy::Ticket(_) => true,
            CreatedBy::Reviewer(_) => cfg.unattended,
            _ => false,
        }
}

fn parked(events: &[EventRow]) -> bool {
    events
        .iter()
        .any(|e| e.kind == super::commands::PARKED_EVENT)
}

impl TicketEngine {
    /// Why a chat may not say the owner planned this ticket with it, if so.
    /// `description` is the one the ticket will have. `Ok(false)`: the ticket
    /// needs no plan, so there is nothing to skip.
    pub(super) fn check_planned_with_user(
        &self,
        project: &str,
        id: u32,
        description: Option<&str>,
    ) -> Result<bool, String> {
        let (t, a, bare_epic) = self
            .with_db(|db| {
                let t = db
                    .ticket(project, id)?
                    .ok_or_else(|| anyhow!("no ticket T-{id}"))?;
                let bare = t.kind == TicketKind::Epic && db.children(project, id)?.is_empty();
                Ok::<_, anyhow::Error>((t, db.auto_plan(project, id)?, bare))
            })
            .map_err(|e| format!("{e:#}"))?;
        if !unplanned(&t, a.as_ref()) {
            return Ok(false);
        }
        let lbl = t.label();
        if !t.plan.is_empty() {
            return Err(format!(
                "{lbl} already has a plan; the user approves it on the ticket's page."
            ));
        }
        if a.is_some_and(|a| a.phase == Phase::Manual) {
            return Err(format!(
                "The user is planning {lbl} on its page; leave it to them."
            ));
        }
        if bare_epic {
            return Err(format!(
                "Add {lbl}'s sub-tasks first, then set planned_with_user."
            ));
        }
        if description.unwrap_or(&t.description).trim().is_empty() {
            return Err(NEEDS_DESCRIPTION.into());
        }
        Ok(true)
    }

    /// The owner settled this ticket's plan in the chat `agent_id`: hmux does
    /// not plan it again. Its order and parking stay as they are.
    pub(super) fn planned_with_user(&self, agent_id: &str, project: &str, id: u32) -> Result<()> {
        self.skip_auto_plan(project, id)?;
        let now = self.host().now_ms();
        self.with_db(|db| {
            db.add_event(
                project,
                id,
                PLANNED_WITH_USER_EVENT,
                &json!({"agent": agent_id}),
                now,
            )
        })?;
        self.after(project);
        Ok(())
    }

    /// The owner started the ticket: its planning stops.
    pub(super) fn skip_auto_plan(&self, project: &str, id: u32) -> Result<()> {
        let (checker, planner) = self.with_db(|db| {
            let mut a = db
                .auto_plan(project, id)?
                .unwrap_or_else(|| AutoPlan::new(Phase::Skipped));
            a.phase = Phase::Skipped;
            a.question = None;
            a.asks.clear();
            let checker = a.checker.take();
            db.set_auto_plan(project, id, &a)?;
            Ok::<_, anyhow::Error>((checker, db.plan_agent(project, id)?))
        })?;
        self.close_checker(checker);
        if let Some(p) = planner {
            self.host().set_needs_you(&p, false);
            self.host().stop_agent(&p);
        }
        Ok(())
    }
}

impl TicketEngine {
    /// Plan the top ticket that waits for it, unless one is being planned:
    /// one at a time per workspace.
    pub(super) fn autoplan_next(&self, project: &str) {
        if self.host().quiet()
            || self.held_by_limit()
            || self.host().project_dir(project).is_none()
            || self.disk_low(project)
        {
            return;
        }
        let held = self.host().holds_project(project);
        // A check cut off by the limit, a stop or a restart runs again.
        let unchecked = self.with_db(|db| {
            let tickets = db.tickets(project)?;
            let plans = db.auto_plans(project)?;
            let moving = super::moves::held_ids(db, project, &tickets)?;
            Ok::<_, anyhow::Error>(tickets.into_iter().find(|t| {
                let a = plans.get(&t.id);
                unplanned(t, a)
                    && !moving.contains(&t.id)
                    && held.is_none_or(|at| t.created_ms > at)
                    && a.is_some_and(|a| a.phase == Phase::Checking && a.checker.is_none())
            }))
        });
        if let Ok(Some(t)) = unchecked {
            self.start_plan_check(project, t.id);
        }
        self.check_waiting_reviewer_plan(project, held);
        let next = self.with_db(|db| {
            let tickets = db.tickets(project)?;
            let mut plans = db.auto_plans(project)?;
            let busy = tickets.iter().any(|t| {
                let a = plans.get(&t.id);
                unplanned(t, a) && a.is_some_and(|a| at_work(a.phase))
            });
            let moving = super::moves::held_ids(db, project, &tickets)?;
            let next = tickets.iter().find(|t| {
                let a = plans.get(&t.id);
                // A queued one may hold part of a plan: its planner goes on.
                let waits_for_us = match a {
                    None => t.plan.is_empty(),
                    Some(a) => a.phase == Phase::Queued && a.chat.is_none(),
                };
                unplanned(t, a)
                    && waits_for_us
                    && !moving.contains(&t.id)
                    && held.is_none_or(|at| t.created_ms > at)
                    && !is_waiting(t, &tickets)
            });
            let Some(t) = next.filter(|_| !busy) else {
                return Ok::<_, anyhow::Error>(None);
            };
            let mut a = plans
                .remove(&t.id)
                .unwrap_or_else(|| AutoPlan::new(Phase::Queued));
            a.phase = Phase::Running;
            db.set_auto_plan(project, t.id, &a)?;
            Ok(Some((t.id, carry_on_text(&db.events(project, t.id)?))))
        });
        match next {
            Ok(Some((id, again))) => self.planner_worker(project, id, again),
            Ok(None) => {}
            Err(e) => eventlog::log(format!("auto plan {project} failed: {e:#}")),
        }
    }

    /// A reviewer's plan already waiting for the owner when unattended came
    /// into force goes to the check: one at a time, like planners.
    fn check_waiting_reviewer_plan(&self, project: &str, held: Option<u64>) {
        let found = self.with_db(|db| {
            let cfg = config::in_force(db, project)?;
            if !cfg.unattended {
                return Ok(None);
            }
            let tickets = db.tickets(project)?;
            let plans = db.auto_plans(project)?;
            let busy = tickets.iter().any(|t| {
                let a = plans.get(&t.id);
                unplanned(t, a) && a.is_some_and(|a| at_work(a.phase))
            });
            if busy {
                return Ok(None);
            }
            for t in &tickets {
                let a = plans.get(&t.id);
                let waits = unplanned(t, a)
                    && matches!(t.created_by, CreatedBy::Reviewer(_))
                    && held.is_none_or(|at| t.created_ms > at)
                    && a.is_some_and(|a| a.phase == Phase::Ready && a.check_failures <= 1);
                if !waits {
                    continue;
                }
                let events = db.events(project, t.id)?;
                if unanswered(&events).is_empty() && approves_itself(t, &cfg, parked(&events)) {
                    return Ok::<_, anyhow::Error>(Some(t.id));
                }
            }
            Ok(None)
        });
        match found {
            Ok(Some(id)) => self.start_plan_check(project, id),
            Ok(None) => {}
            Err(e) => eventlog::log(format!("auto plan {project} failed: {e:#}")),
        }
    }

    /// Settle the open planning questions that are now within the level: the
    /// planner is queued once none is left, else its card keeps the rest.
    pub(super) fn settle_open_asks(&self, project: &str) {
        let now = self.host().now_ms();
        let done = self.with_db(|db| {
            let cfg = config::in_force(db, project)?;
            let mut changed = false;
            let mut freed = Vec::new();
            let mut told = Vec::new();
            for (id, mut a) in db.auto_plans(project)? {
                if a.phase != Phase::Asking
                    || !db
                        .ticket(project, id)?
                        .is_some_and(|t| unplanned(&t, Some(&a)))
                {
                    continue;
                }
                let events = db.events(project, id)?;
                let (settled, left): (Vec<&EventRow>, Vec<&EventRow>) = open_asks(&events)
                    .into_iter()
                    .partition(|e| now_decidable(&e.payload, &cfg));
                if settled.is_empty() {
                    continue;
                }
                let mut decided = Vec::new();
                for e in settled {
                    let p = &e.payload;
                    let text = |k: &str| p[k].as_str().unwrap_or_default();
                    decided.push(format!("{} -> {}", text("question"), text("decision")));
                    let payload = json!({"question": p["question"], "detail": p["detail"],
                                         "decision": p["decision"], "effects": p["effects"],
                                         "level": p["level"], "settles": e.id});
                    db.add_event(project, id, DECIDED_EVENT, &payload, now)?;
                }
                a.asks = left.into_iter().map(asked_question).collect();
                if a.asks.is_empty() {
                    a.phase = Phase::Queued;
                    a.question = None;
                    a.attempts = 0;
                    freed.extend(db.plan_agent(project, id)?);
                } else {
                    let lines: Vec<&str> = a.asks.iter().map(|q| q.question.as_str()).collect();
                    a.question = Some(lines.join("\n"));
                    // Not resumed yet, and the owner's answer brings only their
                    // own words: tell the planner now.
                    if let Some(planner) = db.plan_agent(project, id)? {
                        told.push((planner, settled_note(&decided, &lines.join(" "))));
                    }
                }
                db.set_auto_plan(project, id, &a)?;
                changed = true;
            }
            Ok::<_, anyhow::Error>((changed, freed, told))
        });
        match done {
            Ok((changed, freed, told)) => {
                for (planner, note) in told {
                    self.host().note_agent(&planner, &note);
                }
                freed
                    .iter()
                    .for_each(|a| self.host().set_needs_you(a, false));
                if changed {
                    self.host().board_changed(project);
                }
            }
            Err(e) => eventlog::log(format!("settle questions {project} failed: {e:#}")),
        }
    }

    /// Open or resume the planner off this thread. `again` is what a planner
    /// that already exists is told.
    fn planner_worker(&self, project: &str, id: u32, again: String) {
        let p = project.to_string();
        let spawned = self.spawn_worker(project, id, move |eng| {
            if let Err(e) = eng.run_planner(&p, id, &again) {
                eng.planner_failed(&p, id, &format!("{e:#}"));
            }
            Ok(())
        });
        if let Err(e) = spawned {
            eventlog::log(format!("auto plan {project}/T-{id} failed: {e:#}"));
        }
    }

    fn auto_phase(&self, project: &str, id: u32) -> Option<Phase> {
        self.with_db(|db| db.auto_plan(project, id))
            .ok()
            .flatten()
            .map(|a| a.phase)
    }

    fn run_planner(&self, project: &str, id: u32, again: &str) -> Result<()> {
        // Taken over or started by hand since.
        if self.auto_phase(project, id) != Some(Phase::Running) {
            return Ok(());
        }
        let earlier = self.with_db(|db| {
            let t = db
                .ticket(project, id)?
                .ok_or_else(|| anyhow!("no ticket T-{id}"))?;
            let about = format!("{}\n{}\n{}", t.title, t.description, t.acceptance);
            earlier_answers(db, project, id, &about)
        })?;
        let brief = super::prompt::auto_plan_prompt(&earlier);
        let (agent, new) = open_planner(self, project, id, StartPicks::default(), &brief, &[])?;
        if self.auto_phase(project, id) != Some(Phase::Running) {
            self.host().stop_agent(&agent);
        } else if !new {
            self.host().prompt(&agent, again, &[])?;
        }
        Ok(())
    }

    /// A planner that gave neither a plan nor a question: once more, then the
    /// owner hears.
    fn planner_failed(&self, project: &str, id: u32, reason: &str) {
        eventlog::log(format!("auto plan {project}/T-{id}: {reason}"));
        let done = self.with_db(|db| {
            let Some(mut a) = db.auto_plan(project, id)? else {
                return Ok(None);
            };
            let Some(t) = db.ticket(project, id)? else {
                return Ok(None);
            };
            if a.phase != Phase::Running {
                return Ok(None);
            }
            a.attempts += 1;
            if a.attempts > 1 {
                a.phase = Phase::Failed;
            }
            db.set_auto_plan(project, id, &a)?;
            Ok::<_, anyhow::Error>(Some((t, a.phase, db.plan_agent(project, id)?)))
        });
        match done {
            Ok(Some((t, Phase::Failed, agent))) => {
                self.host().notify_planning(
                    project,
                    &t,
                    agent.as_deref(),
                    format!("{} couldn't be planned", t.label()),
                    reason.to_string(),
                );
                self.after(project);
            }
            Ok(Some(_)) => self.planner_worker(
                project,
                id,
                format!(
                    "Planning is not finished: {reason}. Finish it, or call plan_ask if the \
                     owner must decide."
                ),
            ),
            Ok(None) => {}
            Err(e) => eventlog::log(format!("auto plan {project}/T-{id} failed: {e:#}")),
        }
    }

    /// Cut off by something that is not the planner's doing: it waits its turn
    /// again.
    fn requeue_planner(&self, project: &str, id: u32) {
        let done = self.with_db(|db| {
            if let Some(mut a) = db.auto_plan(project, id)? {
                a.phase = Phase::Queued;
                db.set_auto_plan(project, id, &a)?;
            }
            Ok::<_, anyhow::Error>(())
        });
        if let Err(e) = done {
            eventlog::log(format!("auto plan {project}/T-{id} failed: {e:#}"));
        }
        self.after(project);
    }

    /// hmux's stop of everything ended the agent's turn, not the owner.
    pub(super) fn cut_by_hmux(&self, agent: &str) -> bool {
        self.host().quiet() || self.host().holds_agent(agent)
    }

    /// Planning cut short: the planner waits its turn again, a check runs again.
    fn cut_planning(&self, project: &str, id: u32, phase: Phase) {
        match phase {
            Phase::Checking => self.drop_check(project, id),
            _ => self.requeue_planner(project, id),
        }
    }

    /// The owner approved the plan: there is nothing left to plan, check or ask.
    pub(super) fn end_auto_plan(&self, project: &str, id: u32) -> Result<()> {
        let (checker, planner) = self.with_db(|db| {
            let Some(mut a) = db.auto_plan(project, id)? else {
                return Ok((None, None));
            };
            a.phase = Phase::Done;
            a.question = None;
            a.asks.clear();
            let checker = a.checker.take();
            db.set_auto_plan(project, id, &a)?;
            Ok::<_, anyhow::Error>((checker, db.plan_agent(project, id)?))
        })?;
        self.close_checker(checker);
        if let Some(p) = planner {
            self.host().set_needs_you(&p, false);
        }
        Ok(())
    }

    /// The owner joined the chat: from here the planning is theirs.
    fn take_over_planner(&self, agent: &str, project: &str, id: u32) {
        let done = self.with_db(|db| {
            let Some(mut a) = db.auto_plan(project, id)? else {
                return Ok(None);
            };
            a.phase = Phase::Manual;
            a.question = None;
            a.asks.clear();
            let checker = a.checker.take();
            db.set_auto_plan(project, id, &a)?;
            Ok::<_, anyhow::Error>(checker)
        });
        match done {
            Ok(checker) => self.close_checker(checker),
            Err(e) => return eventlog::log(format!("auto plan {project}/T-{id} failed: {e:#}")),
        }
        self.host().note_agent(agent, OWNER_JOINED);
        self.after(project);
    }

    /// The auto plan `agent` is the planner of.
    fn planner_of(&self, agent: &str) -> Option<(String, u32, Option<Phase>)> {
        let (project, id) = self.with_db(|db| db.plan_by_agent(agent)).ok().flatten()?;
        let phase = self.auto_phase(&project, id);
        Some((project, id, phase))
    }

    /// A tab event of a planner's; false when `agent_id` is no planner.
    pub(super) fn on_planner_event(&self, agent_id: &str, ev: AgentEvent) -> bool {
        let Some((project, id, phase)) = self.planner_of(agent_id) else {
            return false;
        };
        let Some(phase) = phase else {
            return true;
        };
        let running = phase == Phase::Running;
        // A stop of everything ends the tab without a cancelled turn.
        let ends = matches!(ev, AgentEvent::OwnerStopped | AgentEvent::Exited { .. });
        if ends && at_work(phase) && self.cut_by_hmux(agent_id) {
            self.cut_planning(&project, id, phase);
            return true;
        }
        match ev {
            AgentEvent::PermissionOpened if at_work(phase) || phase == Phase::Asking => {
                self.host().deny_permission(agent_id, DENIED);
            }
            AgentEvent::TurnEnded | AgentEvent::Exited { .. } | AgentEvent::WorkLost
                if running && self.held_by_limit() =>
            {
                self.requeue_planner(&project, id)
            }
            AgentEvent::WorkLost if running => {
                if let Err(e) = self.try_tell_lost(agent_id, FINISH_PLANNING) {
                    self.planner_failed(&project, id, &format!("{e:#}"));
                }
            }
            AgentEvent::TurnEnded if running => self.plan_turn_ended(&project, id),
            AgentEvent::Exited { error } if running => {
                let why = error.unwrap_or_else(|| "the planner stopped".to_string());
                self.planner_failed(&project, id, &why);
            }
            AgentEvent::OwnerStopped if at_work(phase) => {
                self.take_over_planner(agent_id, &project, id)
            }
            _ => {}
        }
        true
    }

    /// A turn was stopped: the owner's stop takes the planning over, hmux's
    /// stop of everything does not. A chat's stop ends its epics' wait.
    pub fn on_planner_cancelled(&self, agent_id: &str) {
        self.release_planning_chat(agent_id);
        if self.on_checker_cancelled(agent_id) {
            return;
        }
        let Some((project, id, Some(phase))) = self.planner_of(agent_id) else {
            return;
        };
        if !at_work(phase) {
            return;
        }
        if self.cut_by_hmux(agent_id) {
            self.cut_planning(&project, id, phase);
        } else {
            self.take_over_planner(agent_id, &project, id);
        }
    }

    /// The chat that was making an epic is done with its turn.
    pub(super) fn release_planning_chat(&self, chat: &str) {
        match self.with_db(|db| db.release_auto_plan_chat(chat)) {
            Ok(projects) => projects.iter().for_each(|p| self.after(p)),
            Err(e) => eventlog::log(format!("auto plan release {chat} failed: {e:#}")),
        }
    }

    /// The owner typed in a planner's chat; false when `agent_id` is no planner.
    pub(super) fn on_planner_message(&self, agent_id: &str, text: &str) -> bool {
        let Some((project, id, phase)) = self.planner_of(agent_id) else {
            return false;
        };
        match phase {
            Some(Phase::Asking) => {
                let now = self.host().now_ms();
                let done = self.with_db(|db| {
                    if let Some(mut a) = db.auto_plan(&project, id)? {
                        let said = json!({"question": a.question, "answer": text});
                        db.add_event(&project, id, ANSWER_EVENT, &said, now)?;
                        a.phase = Phase::Running;
                        a.question = None;
                        a.asks.clear();
                        a.attempts = 0;
                        db.set_auto_plan(&project, id, &a)?;
                    }
                    Ok::<_, anyhow::Error>(())
                });
                if let Err(e) = done {
                    eventlog::log(format!("auto plan {project}/T-{id} failed: {e:#}"));
                }
                self.host().set_needs_you(agent_id, false);
                self.host().board_changed(&project);
            }
            // Waiting its turn or given up: the owner is in the chat all the same.
            Some(p) if at_work(p) || matches!(p, Phase::Queued | Phase::Failed) => {
                self.take_over_planner(agent_id, &project, id)
            }
            _ => {}
        }
        true
    }

    fn plan_turn_ended(&self, project: &str, id: u32) {
        let looked = self.with_db(|db| {
            let t = db
                .ticket(project, id)?
                .ok_or_else(|| anyhow!("no ticket T-{id}"))?;
            let kids = db.children(project, id)?;
            let parked = parked(&db.events(project, id)?);
            Ok::<_, anyhow::Error>((t, kids, config::in_force(db, project)?, parked))
        });
        let (t, kids, cfg, parked) = match looked {
            Ok(x) => x,
            Err(e) => return self.planner_failed(project, id, &format!("{e:#}")),
        };
        if let Err(e) = check_plan(&t, &kids) {
            return self.planner_failed(project, id, &format!("{e:#}"));
        }
        if approves_itself(&t, &cfg, parked) {
            self.start_plan_check(project, id);
            return;
        }
        let done = self.with_db(|db| {
            if let Some(mut a) = db.auto_plan(project, id)? {
                a.phase = Phase::Ready;
                db.set_auto_plan(project, id, &a)?;
            }
            Ok::<_, anyhow::Error>(())
        });
        if let Err(e) = done {
            eventlog::log(format!("auto plan {project}/T-{id} failed: {e:#}"));
        }
        self.after(project);
    }

    /// The planner's `plan_ask`: decided here when the board lets agents
    /// decide it, else put to the owner.
    pub(super) fn plan_ask(
        &self,
        agent_id: &str,
        project: &str,
        id: u32,
        args: &Value,
    ) -> Result<String, String> {
        let text = |k: &str| args.get(k).and_then(Value::as_str).unwrap_or("").trim();
        let asked = match self.auto_phase(project, id) {
            Some(Phase::Running) => false,
            Some(Phase::Asking) => true,
            _ => return Err("Ask the owner in the chat.".into()),
        };
        if asked {
            return Err("You already have a question open.".into());
        }
        let (question, effects) = (text("question"), text("effects"));
        if question.is_empty() {
            return Err("plan_ask needs a question".into());
        }
        if effects.is_empty() {
            return Err(
                "plan_ask needs effects: what the owner would notice if it goes ahead, or \
                 nothing."
                    .into(),
            );
        }
        let Some(level) = level_arg(args)? else {
            return Err("plan_ask needs a level".into());
        };
        let reason = must_ask_arg(args, Some(level))?;
        let choices = choices_arg(args)?;
        let e = |e: anyhow::Error| e.to_string();
        let limit = self
            .with_db(|db| config::load(db, project))
            .map_err(e)?
            .resolved()
            .agents_decide_up_to;
        let now = self.host().now_ms();
        let (detail, decision) = (text("detail"), text("decision"));
        // `plan_ask` is new: its levels are always today's.
        if within_limit(level, limit, LEVEL_SCALE) {
            if decision.is_empty() {
                return Err(NEEDS_DECISION_TEXT.into());
            }
            let payload = json!({"question": question, "detail": detail, "decision": decision,
                                 "effects": effects, "level": level});
            self.with_db(|db| db.add_event(project, id, DECIDED_EVENT, &payload, now))
                .map_err(e)?;
            return Ok(format!(
                "This one is yours to decide. Go with your decision and carry on: {decision}"
            ));
        }
        let payload = json!({"question": question, "detail": detail, "decision": decision,
                             "effects": effects, "level": level,
                             "must_ask_reason": reason.map(|r| r.key())});
        let ticket = self
            .with_db(|db| {
                db.add_event(project, id, QUESTION_EVENT, &payload, now)?;
                if let Some(mut a) = db.auto_plan(project, id)? {
                    a.phase = Phase::Asking;
                    a.question = Some(question.to_string());
                    a.asks = vec![PlanQuestion {
                        question: question.to_string(),
                        detail: detail.to_string(),
                        choices,
                    }];
                    db.set_auto_plan(project, id, &a)?;
                }
                db.ticket(project, id)
            })
            .map_err(e)?
            .ok_or("no such ticket")?;
        self.ask_owner(project, &ticket, agent_id, question);
        self.after(project);
        Ok(
            "This is the owner's to decide. They see it on a card in the chat, with your choices. \
             Say in the chat, in plain words, what you found that led to it, without repeating \
             the question, then end your turn. The answer arrives as a message."
                .into(),
        )
    }

    /// Mark the planner's tab as waiting on the owner, and alert them.
    pub(super) fn ask_owner(&self, project: &str, ticket: &Ticket, agent: &str, body: &str) {
        self.host().set_needs_you(agent, true);
        self.host().notify_planning(
            project,
            ticket,
            Some(agent),
            format!("{} needs your answer", ticket.label()),
            body.to_string(),
        );
    }

    /// A reviewer's plan that may no longer approve itself (unattended went
    /// off, or agent tickets are held) waits for the owner. True when it does.
    pub(super) fn set_reviewer_plan_aside(&self, project: &str, id: u32) -> bool {
        let done = self.with_db(|db| {
            let (Some(mut a), Some(t)) = (db.auto_plan(project, id)?, db.ticket(project, id)?)
            else {
                return Ok(None);
            };
            if !matches!(t.created_by, CreatedBy::Reviewer(_)) || !unplanned(&t, Some(&a)) {
                return Ok(None);
            }
            let cfg = config::in_force(db, project)?;
            if approves_itself(&t, &cfg, parked(&db.events(project, id)?)) {
                return Ok(None);
            }
            a.phase = Phase::Ready;
            let checker = a.checker.take();
            db.set_auto_plan(project, id, &a)?;
            Ok::<_, anyhow::Error>(Some(checker))
        });
        match done {
            Ok(Some(checker)) => {
                self.close_checker(checker);
                self.after(project);
                true
            }
            Ok(None) => false,
            Err(e) => {
                eventlog::log(format!("auto plan {project}/T-{id} failed: {e:#}"));
                false
            }
        }
    }

    pub(super) fn finish_auto_plan(&self, project: &str, id: u32) {
        if self.set_reviewer_plan_aside(project, id) {
            return;
        }
        if let Err(e) = auto_approve(self, project, id) {
            // Refused: the planner's to put right, as a failed turn is.
            let back = self.with_db(|db| {
                if let Some(mut a) = db.auto_plan(project, id)? {
                    a.phase = Phase::Running;
                    db.set_auto_plan(project, id, &a)?;
                }
                Ok::<_, anyhow::Error>(())
            });
            if let Err(x) = back {
                eventlog::log(format!("auto plan {project}/T-{id} failed: {x:#}"));
            }
            self.planner_failed(project, id, &format!("{e:#}"));
        }
    }

    /// Restart: no planner is mid-turn any more, and no chat is making an epic.
    pub(super) fn reconcile_auto_plans(&self, project: &str) {
        let asking = self.with_db(|db| {
            let mut asking = Vec::new();
            let mut checkers = Vec::new();
            let mut reopened = Vec::new();
            for (id, mut a) in db.auto_plans(project)? {
                if a.phase == Phase::Running {
                    a.phase = Phase::Queued;
                }
                checkers.extend(a.checker.take());
                a.chat = None;
                // A find of the last check used to be only alerted, never asked.
                if a.phase == Phase::Ready
                    && db
                        .ticket(project, id)?
                        .is_some_and(|t| unplanned(&t, Some(&a)))
                {
                    let events = db.events(project, id)?;
                    let asks = unanswered(&events);
                    let planner = db.plan_agent(project, id)?;
                    let open = !asks.is_empty() && !edited_since_asked(&events);
                    if let Some(planner) = planner.filter(|_| open) {
                        let lines: Vec<&str> = asks.iter().map(|q| q.question.as_str()).collect();
                        a.phase = Phase::Asking;
                        a.question = Some(lines.join("\n"));
                        reopened.push((planner, lines.join(" ")));
                        a.asks = asks;
                    }
                }
                db.set_auto_plan(project, id, &a)?;
                if a.phase == Phase::Asking {
                    asking.extend(db.plan_agent(project, id)?);
                }
            }
            Ok::<_, anyhow::Error>((asking, checkers, reopened))
        });
        match asking {
            Ok((agents, checkers, reopened)) => {
                // Unlike a live find, nothing has told these planners yet.
                for (planner, found) in reopened {
                    self.host().note_agent(&planner, &find_note(&found, &[]));
                }
                agents
                    .iter()
                    .for_each(|a| self.host().set_needs_you(a, true));
                checkers
                    .into_iter()
                    .for_each(|c| self.close_checker(Some(c)));
            }
            Err(e) => eventlog::log(format!("reconcile auto plans {project} failed: {e:#}")),
        }
        self.settle_open_asks(project);
    }

    /// The owner opened the planner: the planning is theirs.
    pub(super) fn set_plan_manual(&self, project: &str, id: u32) -> Result<()> {
        let (asking, checker) = self.with_db(|db| {
            super::moves::not_moving(db, project, id)?;
            let Some(t) = db.ticket(project, id)? else {
                return Ok((None, None));
            };
            let old = db.auto_plan(project, id)?;
            if old.is_none() && !unplanned(&t, None) {
                return Ok((None, None));
            }
            let mut a = old.unwrap_or_else(|| AutoPlan::new(Phase::Manual));
            let asked = a.phase == Phase::Asking;
            a.phase = Phase::Manual;
            a.question = None;
            a.asks.clear();
            let checker = a.checker.take();
            db.set_auto_plan(project, id, &a)?;
            let asking = if asked {
                db.plan_agent(project, id)?
            } else {
                None
            };
            Ok::<_, anyhow::Error>((asking, checker))
        })?;
        self.close_checker(checker);
        if let Some(agent) = asking {
            self.host().set_needs_you(&agent, false);
        }
        self.host().board_changed(project);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tickets::db::Db;
    use crate::tickets::{NewTicket, PlanStep, StepStatus, TicketKind};

    fn ticket(by: CreatedBy, parent: Option<u32>) -> Ticket {
        let mut db = Db::open_in_memory().unwrap();
        let nt = |kind, parent_id, created_by| NewTicket {
            title: "t".into(),
            description: String::new(),
            acceptance: String::new(),
            created_by,
            proposed: false,
            screenshots: Vec::new(),
            starts_after: Vec::new(),
            kind,
            parent_id,
        };
        if parent.is_some() {
            db.create_ticket("A", nt(TicketKind::Epic, None, CreatedBy::User), 1)
                .unwrap();
        }
        db.create_ticket("A", nt(TicketKind::Task, parent, by), 1)
            .unwrap()
    }

    #[test]
    fn auto_plan_with_nothing_stored_reads_queued() {
        let mut t = ticket(CreatedBy::Chat, None);
        assert_eq!(shown(&t, None), Some("queued"));
        assert_eq!(shown(&ticket(CreatedBy::User, None), None), None);
        // A plan already saved is not waiting for one.
        t.plan.push(PlanStep {
            n: 1,
            title: "s".into(),
            files: Vec::new(),
            new_files: Vec::new(),
            change: "c".into(),
            check: "k".into(),
            sub: None,
            status: StepStatus::Todo,
            note: String::new(),
        });
        assert_eq!(shown(&t, None), None);
    }

    #[test]
    fn auto_plan_is_for_agent_made_backlog_tickets() {
        for by in [
            CreatedBy::Chat,
            CreatedBy::Ticket(1),
            CreatedBy::Reviewer(1),
        ] {
            assert!(unplanned(&ticket(by, None), None), "{by:?}");
        }
        for by in [CreatedBy::User, CreatedBy::Trigger(1)] {
            assert!(!unplanned(&ticket(by, None), None), "{by:?}");
        }
        assert!(!unplanned(&ticket(CreatedBy::Chat, Some(1)), None));
        let mut t = ticket(CreatedBy::Chat, None);
        assert!(unplanned(&t, Some(&AutoPlan::new(Phase::Queued))));
        assert!(!unplanned(&t, Some(&AutoPlan::new(Phase::Skipped))));
        t.plan_approved_ms = Some(1);
        assert!(!unplanned(&t, None));
        t.plan_approved_ms = None;
        for state in [
            TicketState::InProgress,
            TicketState::Blocked,
            TicketState::Review,
            TicketState::Done,
        ] {
            t.state = state;
            assert!(!unplanned(&t, None), "{state:?}");
        }
    }
}

#[cfg(test)]
#[path = "tests/autoplan_tests.rs"]
pub(crate) mod engine_tests;
