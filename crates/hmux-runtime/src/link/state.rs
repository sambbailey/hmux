//! What is waiting on the remote, as the Mac sees it.

use std::collections::HashSet;
use std::path::Path;
use std::process::Command;

use hmux_core::store::LinkUndo;
use serde::{Deserialize, Serialize};

use super::{base_of, git, link_of};
use crate::app_state::lock;
use crate::host::Host;
use crate::tickets::commands::FileChangeDto;
use crate::tickets::git as tgit;
use crate::tickets::TicketState;

/// A ticket the remote has merged.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkTicket {
    pub id: u32,
    pub label: String,
    pub title: String,
    pub merge_sha: String,
    pub additions: u32,
    pub deletions: u32,
}

/// The open ticket that brings the remote's work in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Fixing {
    pub id: u32,
    pub label: String,
    pub state: TicketState,
}

/// What a Bring in is doing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    #[default]
    Idle,
    BringingIn,
    Checking,
    Pushing,
}

/// How the last Bring in or push ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Outcome {
    Done { tickets: u32, pushed: bool },
    Clash { paths: Vec<String> },
    Dirty { paths: Vec<String> },
    ChecksFailed { output_tail: String },
    PushFailed { message: String },
    Failed { message: String },
}

/// A workspace's Bring in, while the server runs. Not persisted.
#[derive(Debug, Clone, Default)]
pub struct LinkRuntime {
    pub phase: Phase,
    pub outcome: Option<Outcome>,
    /// The fetched tip when `outcome` was reached.
    pub outcome_tip: Option<String>,
    /// The remote's merged tickets, as the page last listed them.
    pub tickets: Vec<LinkTicket>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkState {
    pub phase: Phase,
    /// The base branch: "master" in the copy.
    pub base: String,
    /// The fetched tip.
    pub tip: Option<String>,
    /// On the fetched tip, not on the base.
    pub tickets: Vec<LinkTicket>,
    /// Waiting commits made by no ticket (merge commits not counted).
    pub other_commits: u32,
    pub additions: u32,
    pub deletions: u32,
    /// The sent commit is no longer on the base.
    pub rewritten: bool,
    /// The fetched tip is work the owner undid: not brought in by itself.
    pub skipped: bool,
    pub outcome: Option<Outcome>,
    #[serde(default)]
    pub fixing: Option<Fixing>,
    pub undo: Option<LinkUndo>,
    pub ahead_of_origin: Option<u32>,
}

fn lines(repo: &Path, args: &[&str]) -> Vec<String> {
    let out = Command::new("git").arg("-C").arg(repo).args(args).output();
    match out {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout)
            .lines()
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    }
}

/// Commits on `base` that its upstream (else `origin/<base>`) doesn't have.
fn ahead_of_origin(repo: &Path, base: &str) -> Option<u32> {
    let upstream = format!("{base}@{{upstream}}..refs/heads/{base}");
    let origin = format!("refs/remotes/origin/{base}..refs/heads/{base}");
    [upstream, origin].iter().find_map(|range| {
        lines(repo, &["rev-list", "--count", range, "--"])
            .first()?
            .parse()
            .ok()
    })
}

/// A push went out with `sha` in it.
fn on_remote(repo: &Path, sha: &str) -> bool {
    !lines(repo, &["branch", "-r", "--contains", sha]).is_empty()
}

fn fixing<H: Host>(host: &H, workspace_id: &str) -> Option<Fixing> {
    let t = host.ticket_engine()?.with_db(|db| {
        let id = db.open_merge_in_ticket(workspace_id)?;
        id.map_or(Ok(None), |id| db.ticket(workspace_id, id))
    });
    t.ok()?.map(|t| Fixing {
        id: t.id,
        label: t.label(),
        state: t.state,
    })
}

/// The state of the workspace's link, given the remote's merged `tickets`.
/// `None` when the workspace isn't linked.
pub fn of<H: Host>(
    host: &H,
    workspace_id: &str,
    tickets: Vec<LinkTicket>,
) -> Result<Option<LinkState>, String> {
    let Some(link) = link_of(host, workspace_id) else {
        return Ok(None);
    };
    let (repo, base) = base_of(host, workspace_id)?;
    let runtime = {
        let mut links = lock(&host.state().links);
        let r = links.entry(workspace_id.to_string()).or_default();
        r.tickets = tickets.clone();
        r.clone()
    };
    let base_ref = format!("refs/heads/{base}");
    let tip = tgit::rev(&repo, &git::from_ref(&link.remote_id)).ok();
    let rewritten = tgit::rev(&repo, &git::sent_ref(&link.remote_id))
        .is_ok_and(|sent| !tgit::contains(&repo, &base_ref, &sent));
    let mut outcome = runtime.outcome;
    // What stopped a Bring in says nothing once that work has landed, or the
    // remote has moved on to other work.
    let stopped = matches!(
        outcome,
        Some(
            Outcome::Clash { .. }
                | Outcome::Dirty { .. }
                | Outcome::ChecksFailed { .. }
                | Outcome::Failed { .. }
        )
    );
    let landed = tip
        .as_ref()
        .is_some_and(|t| tgit::contains(&repo, &base_ref, t));
    if stopped && (landed || tip != runtime.outcome_tip) {
        outcome = None;
        if let Some(r) = lock(&host.state().links).get_mut(workspace_id) {
            r.outcome = None;
        }
    }
    // Undo only while the base is still exactly its result, unpushed.
    let at_base = tgit::rev(&repo, &base_ref).ok();
    let pushed_since = link
        .undo
        .as_ref()
        .is_some_and(|u| on_remote(&repo, &u.after));
    if let (true, Some(Outcome::Done { pushed, .. })) = (pushed_since, outcome.as_mut()) {
        *pushed = true;
    }
    let undo = link
        .undo
        .filter(|u| !pushed_since && at_base.as_ref() == Some(&u.after));
    let skipped = match (&tip, &link.skip_tip) {
        (Some(tip), Some(undone)) => tgit::contains(&repo, undone, tip),
        _ => false,
    };
    let mut state = LinkState {
        phase: runtime.phase,
        outcome,
        fixing: fixing(host, workspace_id),
        base: base.clone(),
        undo,
        ahead_of_origin: ahead_of_origin(&repo, &base),
        rewritten,
        skipped,
        tip: tip.clone(),
        tickets: Vec::new(),
        other_commits: 0,
        additions: 0,
        deletions: 0,
    };
    let Some(tip) = tip.filter(|t| !tgit::contains(&repo, &base_ref, t)) else {
        return Ok(Some(state));
    };
    let range = format!("{base_ref}..{tip}");
    let mut waiting: HashSet<String> = lines(&repo, &["rev-list", "--no-merges", &range, "--"])
        .into_iter()
        .collect();
    state.tickets = tickets
        .into_iter()
        .filter(|t| {
            // A sha the remote sent: never let it look like an option.
            t.merge_sha.bytes().all(|b| b.is_ascii_hexdigit())
                && tgit::contains(&repo, &tip, &t.merge_sha)
                && !tgit::contains(&repo, &base_ref, &t.merge_sha)
        })
        .collect();
    for t in &state.tickets {
        let own = format!("{0}^1..{0}", t.merge_sha);
        for sha in lines(&repo, &["rev-list", &own, "--"]) {
            waiting.remove(&sha);
        }
    }
    state.other_commits = waiting.len() as u32;
    if let Some(from) = tgit::merge_base(&repo, &base_ref, &tip) {
        if let Ok((_, add, del)) = tgit::diff_stat(&repo, &from, &tip) {
            (state.additions, state.deletions) = (add, del);
        }
    }
    Ok(Some(state))
}

/// The files the remote's base changes since it and the Mac's parted.
pub fn changes<H: Host>(host: &H, workspace_id: &str) -> Result<Vec<FileChangeDto>, String> {
    let link = link_of(host, workspace_id).ok_or("this workspace is not linked")?;
    let (repo, base) = base_of(host, workspace_id)?;
    let tip = git::from_ref(&link.remote_id);
    let from = tgit::merge_base(&repo, &format!("refs/heads/{base}"), &tip)
        .ok_or("there is nothing fetched to compare")?;
    Ok(tgit::changes(&repo, &from, &tip)
        .map_err(|e| format!("{e:#}"))?
        .into_iter()
        .map(|c| FileChangeDto {
            path: c.path,
            status: c.status.to_string(),
            old: c.old,
            new: c.new,
        })
        .collect())
}
