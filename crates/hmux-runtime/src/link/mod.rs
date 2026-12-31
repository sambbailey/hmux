//! A Mac workspace linked to the same project on a remote. The Mac's server
//! does all the git work and keeps the link; the remote answers a few small
//! calls ([`remote_side`]); the page, connected to both, passes what one side
//! needs from the other.

use std::path::{Path, PathBuf};
use std::process::Command;

use hmux_core::ids::WorkspaceId;
use hmux_core::store::WorkspaceLink;
use serde::{Deserialize, Serialize};

use crate::acp_runtime::worktree;
use crate::app_state::lock;
use crate::hooks_runtime::AppSink;
use crate::host::Host;
use crate::tickets::config::{self, BoardConfig};
use crate::tickets::git as tgit;

pub mod board;
pub mod bring;
pub mod fix;
pub mod git;
pub mod identity;
pub mod remote_side;
pub mod state;

#[cfg(test)]
mod board_tests;
#[cfg(test)]
mod identity_tests;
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
    #[serde(default)]
    pub base: String,
    /// What the remote's `link_info` said, checked when linking.
    #[serde(default)]
    pub is_repo: bool,
    #[serde(default)]
    pub trusted: bool,
}

/// The longest Mac name a remote is given.
const NAME_MAX: usize = 64;

/// This machine's name, as its user knows it.
pub fn computer_name() -> String {
    #[cfg(target_os = "macos")]
    let out = Command::new("/usr/sbin/scutil")
        .args(["--get", "ComputerName"])
        .output();
    #[cfg(not(target_os = "macos"))]
    let out = Command::new("hostname").output();
    let said = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
    let name: String = said
        .unwrap_or_default()
        .trim()
        .chars()
        .take(NAME_MAX)
        .collect();
    match name.trim() {
        "" => "This Mac".into(),
        name => name.into(),
    }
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
        .or_else(|| tgit::current_branch(&repo))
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
    // The Mac's held tickets stay where they are. The store remembers the
    // pair, and the page finishes the remote's side when that remote next
    // connects (then calls [`forget`]).
    if let Some(engine) = host.ticket_engine() {
        crate::tickets::moves::keep_all(engine, workspace_id).map_err(|e| format!("{e:#}"))?;
    }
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
    lock(&host.state().links).remove(workspace_id);
    if let (Some(id), Ok(repo)) = (remote, repo_of(host, workspace_id)) {
        if name_ok(&id, 64) {
            for r in private_refs(&id) {
                delete_ref(&repo, &r);
            }
        }
    }
    Ok(())
}

/// Forget an unlinked remote once the page has finished its moves.
pub fn forget<H: Host>(
    host: &H,
    workspace_id: &str,
    remote_id: &str,
    remote_workspace_id: &str,
) -> Result<(), String> {
    host.state()
        .forget_unlinked(
            workspace_id,
            remote_id,
            remote_workspace_id,
            &mut AppSink(host.clone()),
        )
        .map_err(|e| format!("{e:#}"))
}

fn delete_ref(repo: &Path, name: &str) {
    let _ = std::process::Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["update-ref", "-d", name])
        .output();
}

/// The link's settings; `None` keeps what it is.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LinkOptions {
    pub auto_bring_in: Option<bool>,
    pub push_after: Option<bool>,
    pub new_on_remote: Option<bool>,
    pub share_settings: Option<bool>,
    pub numbered: Option<bool>,
}

pub fn set_options<H: Host>(host: &H, workspace_id: &str, o: &LinkOptions) -> Result<(), String> {
    host.state()
        .update_link(
            workspace_id,
            |l| {
                let l = l
                    .as_mut()
                    .ok_or_else(|| anyhow::anyhow!("this workspace is not linked"))?;
                for (field, value) in [
                    (&mut l.auto_bring_in, o.auto_bring_in),
                    (&mut l.push_after, o.push_after),
                    (&mut l.new_on_remote, o.new_on_remote),
                    (&mut l.share_settings, o.share_settings),
                    (&mut l.numbered, o.numbered),
                ] {
                    if let Some(v) = value {
                        *field = v;
                    }
                }
                Ok(())
            },
            &mut AppSink(host.clone()),
        )
        .map_err(|e| format!("{e:#}"))
}

/// The workspace's link, if it has one.
pub fn link_of<H: Host>(host: &H, workspace_id: &str) -> Option<WorkspaceLink> {
    lock(&host.state().store)
        .workspace(&WorkspaceId(workspace_id.to_string()))
        .and_then(|w| w.link.clone())
}

/// The link `end` belongs to.
fn linked<H: Host>(host: &H, workspace_id: &str, end: &RemoteEnd) -> Result<WorkspaceLink, String> {
    link_of(host, workspace_id)
        .filter(|l| l.remote_id == end.remote_id)
        .ok_or_else(|| format!("this workspace is not linked to {}", end.name))
}

fn unreachable(end: &RemoteEnd, e: String) -> String {
    format!(
        "The Mac can't reach {} on {} with git: {e}",
        end.path, end.name
    )
}

/// Link the workspace to `end`: both sides trusted git repos that share
/// history, and the Mac can fetch from the folder.
pub fn set<H: Host>(
    host: &H,
    workspace_id: &str,
    end: &RemoteEnd,
    remote_workspace_id: &str,
) -> Result<(), String> {
    set_at(host, workspace_id, end, remote_workspace_id, &end.url()?)
}

fn set_at<H: Host>(
    host: &H,
    workspace_id: &str,
    end: &RemoteEnd,
    remote_workspace_id: &str,
    url: &str,
) -> Result<(), String> {
    if !name_ok(&end.remote_id, 64) {
        return Err(format!("not a valid remote id: {:?}", end.remote_id));
    }
    let (repo, base) = base_of(host, workspace_id)?;
    if !end.trusted {
        return Err(format!("Trust this folder on {} first.", end.name));
    }
    if !end.is_repo {
        return Err(format!("{} on {} is not a git repo.", end.path, end.name));
    }
    let tip = git::fetch(&repo, url, &end.remote_id, &end.base).map_err(|e| unreachable(end, e))?;
    if tgit::merge_base(&repo, &format!("refs/heads/{base}"), &tip).is_none() {
        delete_ref(&repo, &git::from_ref(&end.remote_id));
        return Err(
            "These two folders are different projects: their histories share no commit.".into(),
        );
    }
    let link = WorkspaceLink {
        remote_id: end.remote_id.clone(),
        remote_name: end.name.clone(),
        remote_workspace_id: remote_workspace_id.to_string(),
        remote_path: end.path.clone(),
        auto_bring_in: false,
        push_after: false,
        new_on_remote: false,
        share_settings: true,
        numbered: false,
        undo: None,
        skip_tip: None,
    };
    // Pin the base, so work isn't brought into whatever branch happens to be
    // checked out later.
    if let Some(engine) = host.ticket_engine() {
        engine
            .with_db(|db| {
                let partial = serde_json::json!({ "base_branch": base });
                config::save_override(db, Some(workspace_id), &partial)
            })
            .map_err(|e| format!("{e:#}"))?;
    }
    host.state()
        .update_link(
            workspace_id,
            |l| {
                *l = Some(link);
                Ok(())
            },
            &mut AppSink(host.clone()),
        )
        .map_err(|e| format!("{e:#}"))
}

/// Fetch the remote's base into its private ref; returns the tip.
pub fn fetch<H: Host>(host: &H, workspace_id: &str, end: &RemoteEnd) -> Result<String, String> {
    linked(host, workspace_id, end)?;
    let (repo, _) = base_of(host, workspace_id)?;
    git::fetch(&repo, &end.url()?, &end.remote_id, &end.base).map_err(|e| unreachable(end, e))
}

/// Send the Mac's base to the remote's inbox; returns the commit sent.
pub fn send<H: Host>(host: &H, workspace_id: &str, end: &RemoteEnd) -> Result<String, String> {
    linked(host, workspace_id, end)?;
    let (repo, base) = base_of(host, workspace_id)?;
    git::send(&repo, &end.url()?, &end.remote_id, &base).map_err(|e| unreachable(end, e))
}
