//! The live picture of an epic, for every agent working on it: the epic, and
//! each sub-task with its state. Read-only; nothing here changes a ticket.

use anyhow::{anyhow, Result};

use super::engine::TicketEngine;
use super::{Ticket, TicketState};

pub(super) fn state_word(s: TicketState) -> &'static str {
    match s {
        TicketState::Backlog => "Backlog",
        TicketState::InProgress => "In progress",
        TicketState::Blocked => "Blocked",
        TicketState::Review => "Review",
        TicketState::Done => "Done",
    }
}

/// The epic and its sub-tasks as text. `you` is the id of the sub-task the
/// reader works on, marked "← you".
pub fn render_overview(epic: &Ticket, kids: &[Ticket], you: Option<u32>) -> String {
    let merged = kids.iter().filter(|k| k.state == TicketState::Done).count();
    let mut out = format!(
        "Epic {} \"{}\" · {merged}/{} merged · {}\n",
        epic.label(),
        epic.title,
        kids.len(),
        state_word(epic.state)
    );
    if !epic.description.trim().is_empty() {
        out.push_str(epic.description.trim());
        out.push('\n');
    }
    if !epic.acceptance.trim().is_empty() {
        out.push_str(&format!("Done when: {}\n", epic.acceptance.trim()));
    }
    out.push('\n');
    let labels: Vec<String> = kids.iter().map(Ticket::label).collect();
    let label_w = labels.iter().map(|l| l.chars().count()).max().unwrap_or(0);
    let title_w = kids
        .iter()
        .map(|k| k.title.chars().count())
        .max()
        .unwrap_or(0);
    for (k, label) in kids.iter().zip(&labels) {
        let status = if k.state == TicketState::Done {
            "Done (merged into the epic branch)".to_string()
        } else {
            let extra = if k.proposed && k.state == TicketState::Backlog {
                Some("proposed")
            } else {
                k.sub_status.as_deref()
            };
            match extra {
                Some(x) => format!("{} · {x}", state_word(k.state)),
                None => state_word(k.state).to_string(),
            }
        };
        let mark = if you == Some(k.id) { "   ← you" } else { "" };
        out.push_str(&format!(
            "{label:<label_w$}  {:<title_w$}   {status}{mark}\n",
            k.title
        ));
        if !k.acceptance.trim().is_empty() {
            out.push_str(&format!("  Done when: {}\n", k.acceptance.trim()));
        }
    }
    out
}

impl TicketEngine {
    /// Live overview of epic `epic_id`, read from the board now.
    pub fn epic_overview(&self, project: &str, epic_id: u32, you: Option<u32>) -> Result<String> {
        let (epic, kids) = self.with_db(|db| {
            Ok::<_, anyhow::Error>((db.ticket(project, epic_id)?, db.children(project, epic_id)?))
        })?;
        let epic = epic.ok_or_else(|| anyhow!("no ticket T-{epic_id}"))?;
        Ok(render_overview(&epic, &kids, you))
    }

    /// The scope block for a sub-task's prompts (`{{epic_scope}}`): empty for
    /// anything that is not a sub-task.
    pub(super) fn epic_scope(&self, t: &Ticket) -> String {
        let Some(p) = t.parent_id else {
            return String::new();
        };
        let Ok(Some(parent)) = self.with_db(|db| db.ticket(&t.project_id, p)) else {
            return String::new();
        };
        let overview = self
            .epic_overview(&t.project_id, p, Some(t.id))
            .unwrap_or_default();
        format!(
            "This is {}, a sub-task of epic T-{p} \"{}\". Its sibling sub-tasks are other agents' work and may not be in this worktree yet: call `epic_overview` to see who owns what and how far each has got before treating anything as missing. Never redo, send back or raise tickets for a sibling's work. Whether the pieces work together is checked when the whole epic is reviewed.\n\n{overview}",
            t.label(),
            parent.title
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tickets::{CreatedBy, TicketKind};

    fn t(id: u32, title: &str, state: TicketState) -> Ticket {
        Ticket {
            id,
            project_id: "p".into(),
            title: title.into(),
            description: String::new(),
            acceptance: String::new(),
            state,
            sub_status: None,
            position: 0,
            blocked_reason: None,
            created_by: CreatedBy::User,
            proposed: false,
            progress: None,
            progress_ms: None,
            progress_tip: None,
            progress_commit: None,
            behind_base: false,
            created_ms: 0,
            updated_ms: 0,
            screenshots: Vec::new(),
            base_conflicts: Vec::new(),
            starts_after: Vec::new(),
            rebase_status: None,
            rebase_at: None,
            kind: TicketKind::Task,
            parent_id: None,
            sub_no: None,
            design: String::new(),
            plan: Vec::new(),
            plan_approved_ms: None,
            plan_change: None,
            merge_sha: None,
            merge_in: None,
            model_pick: None,
        }
    }

    fn kid(id: u32, no: u32, title: &str, state: TicketState, acc: &str) -> Ticket {
        let mut k = t(id, title, state);
        k.parent_id = Some(18);
        k.sub_no = Some(no);
        k.acceptance = acc.into();
        k
    }

    #[test]
    fn epic_overview_lists_children_with_state_and_you() {
        let mut epic = t(18, "Newsletter signup", TicketState::InProgress);
        epic.kind = TicketKind::Epic;
        epic.description = "Let visitors subscribe.".into();
        epic.acceptance = "A visitor can sign up and be counted.".into();
        let a = kid(
            19,
            1,
            "POST /api/subscribe",
            TicketState::Done,
            "Stores the email",
        );
        let mut b = kid(
            20,
            2,
            "GET /api/subscribers/count",
            TicketState::Review,
            "Returns the count",
        );
        b.sub_status = Some("reviewing".into());
        let c = kid(
            21,
            3,
            "Site: newsletter signup form",
            TicketState::InProgress,
            "Form posts to the API",
        );
        let mut d = kid(22, 4, "Unsubscribe link", TicketState::Backlog, "");
        d.proposed = true;
        let out = render_overview(&epic, &[a, b, c, d], Some(21));
        let want = "\
Epic T-18 \"Newsletter signup\" · 1/4 merged · In progress
Let visitors subscribe.
Done when: A visitor can sign up and be counted.

T-18.1  POST /api/subscribe            Done (merged into the epic branch)
  Done when: Stores the email
T-18.2  GET /api/subscribers/count     Review · reviewing
  Done when: Returns the count
T-18.3  Site: newsletter signup form   In progress   ← you
  Done when: Form posts to the API
T-18.4  Unsubscribe link               Backlog · proposed
";
        assert_eq!(out, want);
    }
}
