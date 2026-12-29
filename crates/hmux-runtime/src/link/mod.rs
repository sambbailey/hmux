//! A Mac workspace linked to the same project on a remote. The Mac's server
//! does all the git work and keeps the link; the remote answers a few small
//! calls ([`remote_side`]); the page, connected to both, passes what one side
//! needs from the other.

use std::path::{Path, PathBuf};

use hmux_core::ids::WorkspaceId;
use serde::{Deserialize, Serialize};

use crate::acp_runtime::worktree;
use crate::app_state::lock;
use crate::hooks_runtime::AppSink;
use crate::host::Host;
use crate::tickets::config::{self, BoardConfig};
use crate::tickets::git;

pub mod remote_side;

#[cfg(test)]
mod tests;

/// How the Mac reaches the linked folder, as the page knows it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteEnd {
    pub remote_id: String,
    pub name: String,
    pub ssh_host: String,
    #[serde(default)]
    pub ssh_user: Option<String>,
    pub path: String,
    pub base: String,
}

/// A name that is safe as part of an ssh argument or a ref (`ssh_tunnel.rs`).
fn name_ok(s: &str, max: usize) -> bool {
    !s.is_empty()
        && s.len() <= max
        && !s.starts_with('-')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

impl RemoteEnd {
    /// `user@host:/abs/path` for git. No part of it can become an option.
    pub fn url(&self) -> Result<String, String> {
        if !name_ok(&self.ssh_host, 253) {
            return Err(format!("not a valid ssh host: {:?}", self.ssh_host));
        }
        if !self.path.starts_with('/') || self.path.chars().any(char::is_control) {
            return Err(format!("not an absolute path: {:?}", self.path));
        }
        match &self.ssh_user {
            Some(u) if !name_ok(u, 64) => Err(format!("not a valid ssh user: {u:?}")),
            Some(u) => Ok(format!("{u}@{}:{}", self.ssh_host, self.path)),
            None => Ok(format!("{}:{}", self.ssh_host, self.path)),
        }
    }
}

/// What a machine says about one of its workspaces.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkInfo {
    pub path: String,
    pub base: Option<String>,
    pub is_repo: bool,
    pub trusted: bool,
}

/// The workspace's folder and whether hmux may run git there.
fn folder<H: Host>(host: &H, workspace_id: &str) -> Result<(PathBuf, bool), String> {
    let store = lock(&host.state().store);
    store
        .workspace(&WorkspaceId(workspace_id.to_string()))
        .map(|w| (w.path.clone(), hmux_core::trust::workspace_trusted(w)))
        .ok_or_else(|| format!("unknown workspace {workspace_id}"))
}

/// The workspace's repo root. Refused until the folder is trusted.
pub(crate) fn repo_of<H: Host>(host: &H, workspace_id: &str) -> Result<PathBuf, String> {
    let (path, trusted) = folder(host, workspace_id)?;
    if !trusted {
        return Err("Trust this folder first.".into());
    }
    worktree::repo_root(&path).ok_or_else(|| format!("{} is not a git repo.", path.display()))
}

/// The workspace's board settings (the defaults without a board).
pub(crate) fn board_config<H: Host>(host: &H, workspace_id: &str) -> Result<BoardConfig, String> {
    match host.ticket_engine() {
        Some(e) => e
            .with_db(|db| config::load(db, workspace_id))
            .map_err(|e| format!("{e:#}")),
        None => Ok(BoardConfig::default()),
    }
}

/// The repo root and the base branch ("master" in the copy): the board's
/// setting, else the checked-out branch.
pub fn base_of<H: Host>(host: &H, workspace_id: &str) -> Result<(PathBuf, String), String> {
    let repo = repo_of(host, workspace_id)?;
    let base = board_config(host, workspace_id)?
        .base_branch
        .or_else(|| git::current_branch(&repo))
        .ok_or_else(|| "cannot pick a base branch (detached HEAD)".to_string())?;
    Ok((repo, base))
}

/// The private refs the Mac keeps for a remote.
fn private_refs(remote_id: &str) -> [String; 3] {
    [
        format!("refs/hmux/from/{remote_id}"),
        format!("refs/hmux/sent/{remote_id}"),
        "refs/hmux/incoming".to_string(),
    ]
}

/// Drop the link and the private refs of its remote.
pub fn remove<H: Host>(host: &H, workspace_id: &str) -> Result<(), String> {
    let mut remote = None;
    host.state()
        .update_link(
            workspace_id,
            |l| {
                remote = l.take().map(|l| l.remote_id);
                Ok(())
            },
            &mut AppSink(host.clone()),
        )
        .map_err(|e| format!("{e:#}"))?;
    if let (Some(id), Ok(repo)) = (remote, repo_of(host, workspace_id)) {
        if name_ok(&id, 64) {
            for r in private_refs(&id) {
                delete_ref(&repo, &r);
            }
        }
    }
    Ok(())
}

fn delete_ref(repo: &Path, name: &str) {
    let _ = std::process::Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["update-ref", "-d", name])
        .output();
}

pub fn set_options<H: Host>(
    host: &H,
    workspace_id: &str,
    auto_bring_in: bool,
    push_after: bool,
) -> Result<(), String> {
    host.state()
        .update_link(
            workspace_id,
            |l| {
                let l = l
                    .as_mut()
                    .ok_or_else(|| anyhow::anyhow!("this workspace is not linked"))?;
                l.auto_bring_in = auto_bring_in;
                l.push_after = push_after;
                Ok(())
            },
            &mut AppSink(host.clone()),
        )
        .map_err(|e| format!("{e:#}"))
}
