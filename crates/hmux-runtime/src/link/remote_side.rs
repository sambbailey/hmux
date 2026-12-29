//! What the remote runs for a linked Mac.

use std::path::Path;

use serde::{Deserialize, Serialize};

use super::state::LinkTicket;
use super::{base_of, folder, repo_of, LinkInfo};
use crate::host::Host;
use crate::tickets::config::MergeStyle;
use crate::tickets::git::{self, MergeError};
use crate::tickets::merge::repo_lock;

/// What this machine knows about the workspace. No git runs until it is
/// trusted.
pub fn info<H: Host>(host: &H, workspace_id: &str) -> Result<LinkInfo, String> {
    let (path, trusted) = folder(host, workspace_id)?;
    let is_repo = crate::dto::is_repo(&path);
    let base = (trusted && is_repo)
        .then(|| base_of(host, workspace_id).ok().map(|(_, b)| b))
        .flatten();
    Ok(LinkInfo {
        path: path.to_string_lossy().into_owned(),
        base,
        is_repo,
        trusted,
    })
}

/// How many merged tickets a Mac is told about.
const TICKETS: u32 = 200;

/// The workspace's merged tickets, newest first, with each one's diff size.
pub fn tickets<H: Host>(host: &H, workspace_id: &str) -> Result<Vec<LinkTicket>, String> {
    let repo = repo_of(host, workspace_id)?;
    let Some(engine) = host.ticket_engine() else {
        return Ok(Vec::new());
    };
    let all = engine
        .with_db(|db| db.merged_tickets(workspace_id, TICKETS))
        .map_err(|e| format!("{e:#}"))?;
    Ok(all
        .into_iter()
        .filter_map(|t| {
            let merge_sha = t.merge_sha?;
            let (_, additions, deletions) =
                git::diff_stat(&repo, &format!("{merge_sha}^1"), &merge_sha).unwrap_or_default();
            Some(LinkTicket {
                id: t.id,
                label: format!("T-{}", t.id),
                title: t.title,
                merge_sha,
                additions,
                deletions,
            })
        })
        .collect())
}

/// What became of the commits the Mac sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Received {
    UpToDate,
    Merged { tip: String },
    Clash { paths: Vec<String> },
    Dirty { paths: Vec<String> },
}

/// Merge the commit the Mac sent (`refs/hmux/incoming`, which must be `sha`)
/// into `base`: a fast-forward or a merge commit, whatever the board's merge
/// style, so the same work never looks new again.
pub fn receive(repo: &Path, base: &str, sha: &str) -> Result<Received, String> {
    let lock = repo_lock(repo);
    let _merging = lock.lock().unwrap_or_else(|e| e.into_inner());
    let rev = |r: &str| git::rev(repo, r).map_err(|e| format!("{e:#}"));
    if rev("refs/hmux/incoming")? != sha {
        return Err("that commit was not sent here".into());
    }
    let base_ref = format!("refs/heads/{base}");
    if git::contains(repo, &base_ref, sha) {
        return Ok(Received::UpToDate);
    }
    let style = if git::contains(repo, sha, &rev(&base_ref)?) {
        MergeStyle::FfOnly
    } else {
        MergeStyle::NoFf
    };
    match git::merge(
        repo,
        base,
        sha,
        style,
        &format!("Merge {base} from the Mac"),
    ) {
        Ok(tip) => Ok(Received::Merged { tip }),
        Err(MergeError::Conflict(paths)) => Ok(Received::Clash { paths }),
        Err(MergeError::Dirty(_, paths)) => Ok(Received::Dirty { paths }),
        Err(MergeError::Other(m)) => Err(m),
    }
}
