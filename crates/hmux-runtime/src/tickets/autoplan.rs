//! Tickets agents make are planned before they start. This holds where each
//! one stands and drives the planner chat.

use anyhow::Result;

use super::engine::TicketEngine;
use super::{CreatedBy, Ticket, TicketState};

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoPlan {
    pub phase: Phase,
    /// Planner failures since the start or the last answer.
    pub attempts: u32,
    /// The chat still making this epic.
    pub chat: Option<String>,
    pub question: Option<String>,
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
            checker: None,
            checks: 0,
            check_failures: 0,
        }
    }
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

impl TicketEngine {
    /// The owner started the ticket: its planning stops.
    pub(super) fn skip_auto_plan(&self, project: &str, id: u32) -> Result<()> {
        let planner = self.with_db(|db| {
            let mut a = db
                .auto_plan(project, id)?
                .unwrap_or_else(|| AutoPlan::new(Phase::Skipped));
            a.phase = Phase::Skipped;
            a.question = None;
            db.set_auto_plan(project, id, &a)?;
            db.plan_agent(project, id)
        })?;
        if let Some(p) = planner {
            self.host().set_needs_you(&p, false);
            self.host().stop_agent(&p);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tickets::db::Db;
    use crate::tickets::{NewTicket, TicketKind};

    fn ticket(by: CreatedBy, parent: Option<u32>) -> Ticket {
        let mut db = Db::open_in_memory().unwrap();
        let nt = |kind, parent_id, created_by| NewTicket {
            title: "t".into(),
            description: String::new(),
            acceptance: String::new(),
            created_by,
            proposed: false,
            screenshots: Vec::new(),
            starts_after: None,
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
