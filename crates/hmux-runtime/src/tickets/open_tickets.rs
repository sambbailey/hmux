//! The tickets at work, waiting or just merged: what Overview lists. Read-only.

use anyhow::Result;
use serde::Serialize;

use super::commands::{
    active_ms, effective_base, last_merge_error, last_review_verdict, project_repo,
};
use super::engine::{snapshot, TicketEngine};
use super::live_checks::ChecksDto;
use super::{git, EventRow, Run, Ticket, TicketKind, TicketState};

/// How long a finished ticket stays listed.
const DONE_FOR_MS: u64 = 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenTicket {
    pub workspace_id: String,
    pub id: u32,
    /// `T-90`, or `T-90.1` for a sub-task.
    pub label: String,
    pub title: String,
    /// `task` or `epic`.
    pub kind: String,
    pub parent_id: Option<u32>,
    /// `in_progress`, `blocked`, `review` or `done`.
    pub state: String,
    pub sub_status: Option<String>,
    /// Its checks, while they wait for a turn or run.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checks: Option<ChecksDto>,
    pub progress: Option<String>,
    pub review_verdict: Option<String>,
    /// Why the last approve's merge failed.
    pub last_error: Option<String>,
    /// In Review with nothing left to happen but the owner's approve.
    pub waits_for_owner: bool,
    /// Done without a merge.
    pub nothing_to_do: bool,
    pub agent_id: Option<String>,
    pub reviewer_id: Option<String>,
    pub branch: Option<String>,
    pub base_branch: Option<String>,
    /// `[files, additions, deletions]`, only while it waits for the owner.
    pub diff_stat: Option<[u32; 3]>,
    pub subtasks: u32,
    pub subtasks_merged: u32,
    /// When it entered this state.
    pub since_ms: u64,
    /// Done only: the time spent working on it.
    pub active_ms: Option<u64>,
}

pub fn open_tickets(eng: &TicketEngine, project: &str, now_ms: u64) -> Result<Vec<OpenTicket>> {
    let from = now_ms.saturating_sub(DONE_FOR_MS);
    let rows = eng.with_db(|db| -> Result<_> {
        let mut rows = Vec::new();
        for t in db.tickets(project)? {
            // The last update is never older than the change of state.
            if t.state == TicketState::Backlog
                || (t.state == TicketState::Done && t.updated_ms < from)
            {
                continue;
            }
            let events = db.events(project, t.id)?;
            let since = events.iter().rev().find(|e| e.kind == "state");
            let since_ms = since.map_or(t.updated_ms, |e| e.ms);
            if t.state == TicketState::Done && since_ms < from {
                continue;
            }
            let run = db.last_run(project, t.id)?;
            let kids = match t.kind {
                TicketKind::Epic => db.children(project, t.id)?,
                TicketKind::Task => Vec::new(),
            };
            let merged = kids.iter().filter(|k| k.state == TicketState::Done).count();
            let kids = (kids.len() as u32, merged as u32);
            rows.push((open_ticket(&t, run.as_ref(), &events, since_ms, kids), run));
        }
        Ok(rows)
    })?;
    // Git runs outside the db lock.
    let waits = rows.iter().any(|(t, _)| t.waits_for_owner);
    let repo = waits.then(|| project_repo(eng, project)).flatten();
    Ok(rows
        .into_iter()
        .map(|(mut t, run)| {
            t.checks = eng.checks_of(project, t.id);
            if let (true, Some(repo), Some(r)) = (t.waits_for_owner, &repo, &run) {
                t.diff_stat = git::diff_stat(repo, &effective_base(repo, r), &r.branch)
                    .ok()
                    .map(|(f, a, d)| [f, a, d]);
            }
            t
        })
        .collect())
}

fn open_ticket(
    t: &Ticket,
    run: Option<&Run>,
    events: &[EventRow],
    since_ms: u64,
    (subtasks, subtasks_merged): (u32, u32),
) -> OpenTicket {
    let review = t.state == TicketState::Review;
    let done = t.state == TicketState::Done;
    OpenTicket {
        workspace_id: t.project_id.clone(),
        id: t.id,
        label: t.label(),
        title: t.title.clone(),
        kind: t.kind.as_str().to_string(),
        parent_id: t.parent_id,
        state: t.state.as_str().to_string(),
        sub_status: t.sub_status.clone(),
        checks: None,
        progress: t.progress.clone(),
        review_verdict: last_review_verdict(events).filter(|_| review),
        last_error: last_merge_error(events).filter(|_| review),
        // A sub-status names what it waits for instead; a sub-task is its lead's.
        waits_for_owner: review && t.parent_id.is_none() && t.sub_status.is_none(),
        nothing_to_do: done && run.and_then(|r| r.outcome.as_deref()) == Some("nothing_to_do"),
        agent_id: run.map(|r| r.agent_id.clone()),
        reviewer_id: run.and_then(|r| r.review_agent_id.clone()),
        branch: run.map(|r| r.branch.clone()),
        base_branch: run.and_then(snapshot).and_then(|c| c.base_branch),
        diff_stat: None,
        subtasks,
        subtasks_merged,
        since_ms,
        active_ms: active_ms(events).filter(|_| done),
    }
}
