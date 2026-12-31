//! The ticket on the Mac whose branch merges the remote's work, through checks
//! and review like any other. A Bring in that stops makes it by itself; "Let
//! Claude fix it" makes it when that failed or the ticket was deleted.

use super::state::Outcome;
use super::{base_of, git, link_of};
use crate::app_state::lock;
use crate::host::Host;
use crate::tickets::commands;
use crate::tickets::git as tgit;
use crate::tickets::{CreatedBy, NewTicket, TicketKind};

/// The ticket that brings the fetched tip in: the open one, else a new one.
pub fn fix<H: Host>(host: &H, workspace_id: &str, accept_rewritten: bool) -> Result<u32, String> {
    let outcome = lock(&host.state().links)
        .get(workspace_id)
        .and_then(|r| r.outcome.clone());
    fix_outcome(host, workspace_id, accept_rewritten, outcome.as_ref())
}

/// [`fix`] for a Bring in that ended in `outcome`.
pub(super) fn fix_outcome<H: Host>(
    host: &H,
    workspace_id: &str,
    accept_rewritten: bool,
    outcome: Option<&Outcome>,
) -> Result<u32, String> {
    let link = link_of(host, workspace_id).ok_or("this workspace is not linked")?;
    let (repo, base) = base_of(host, workspace_id)?;
    let engine = host.ticket_engine().ok_or("the board is not available")?;
    let msg = |e: anyhow::Error| format!("{e:#}");
    if let Some(id) = engine
        .with_db(|db| db.open_merge_in_ticket(workspace_id))
        .map_err(msg)?
    {
        return Ok(id);
    }
    let base_ref = format!("refs/heads/{base}");
    let sent_gone = tgit::rev(&repo, &git::sent_ref(&link.remote_id))
        .is_ok_and(|sent| !tgit::contains(&repo, &base_ref, &sent));
    if sent_gone && !accept_rewritten {
        return Err(format!(
            "Commits you sent to {} are gone from {base}. Bringing work in returns them.",
            link.remote_name
        ));
    }
    let sha = tgit::rev(&repo, &git::from_ref(&link.remote_id)).map_err(msg)?;
    if tgit::contains(&repo, &base_ref, &sha) {
        return Err("there is nothing to bring in".into());
    }
    let mut description = format!(
        "Run git merge {sha}. Resolve the conflicts so both sides' changes keep working, \
         commit the merge, and don't squash or rebase it."
    );
    match outcome {
        Some(Outcome::Clash { paths }) => {
            description.push_str("\n\nFiles that clash:\n");
            for p in paths {
                description.push_str(&format!("- {p}\n"));
            }
        }
        Some(Outcome::ChecksFailed { output_tail }) => {
            description.push_str(&format!(
                "\n\nThe checks failed on the combined code:\n\n```\n{output_tail}\n```\n"
            ));
        }
        _ => {}
    }
    let new = NewTicket {
        title: format!("Bring in work from {}", link.remote_name),
        description,
        acceptance: String::new(),
        created_by: CreatedBy::User,
        // A draft until the commit is recorded, so it can't start without it.
        proposed: true,
        screenshots: Vec::new(),
        starts_after: Vec::new(),
        kind: TicketKind::Task,
        parent_id: None,
    };
    let ticket = engine.create(workspace_id, new).map_err(msg)?;
    engine
        .with_db(|db| db.set_merge_in(workspace_id, ticket.id, &sha))
        .map_err(msg)?;
    commands::ticket_ready(engine, workspace_id, ticket.id).map_err(msg)?;
    Ok(ticket.id)
}
