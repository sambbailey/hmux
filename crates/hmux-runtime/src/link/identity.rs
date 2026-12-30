//! The git name and email a repo commits with. A ticket merge on the remote
//! makes a commit there, and a repo with neither fails it with "Committer
//! identity unknown". Linking copies the Mac's to what the remote lacks: the
//! page reads the Mac's ([`mine`]) and hands them to the remote ([`fill_in`]).

use std::path::Path;
use std::process::Command;

use serde::{Deserialize, Serialize};

use super::repo_of;
use crate::host::Host;

/// Longest name or email that is copied.
const MAX_LEN: usize = 256;

/// What a repo's git config says, from any level (system, global, the repo's
/// own, a worktree's). `None`: not set. A blank value counts as not set: git
/// refuses to commit with one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Identity {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
}

/// What became of one value on the remote.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Has {
    /// Already set there; not touched.
    Had,
    /// Was not set; now set in the repo's own config.
    Copied,
    /// Not set there, and nothing to copy.
    Missing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Filled {
    pub name: Has,
    pub email: Has,
}

fn run(repo: &Path, args: &[&str]) -> Result<std::process::Output, String> {
    Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .map_err(|e| format!("could not run git: {e}"))
}

/// The effective value of `key` for `repo`; `Ok(None)` when no level has it.
fn get(repo: &Path, key: &str) -> Result<Option<String>, String> {
    let o = run(repo, &["config", "--get", key])?;
    match o.status.code() {
        Some(0) => {
            let v = String::from_utf8_lossy(&o.stdout).trim().to_string();
            Ok((!v.is_empty()).then_some(v))
        }
        // git's "no such key".
        Some(1) => Ok(None),
        _ => Err(String::from_utf8_lossy(&o.stderr).trim().to_string()),
    }
}

/// Only in the repo's own config, never the user's global one.
fn set(repo: &Path, key: &str, value: &str) -> Result<(), String> {
    let o = run(repo, &["config", "--local", "--", key, value])?;
    if o.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&o.stderr).trim().to_string())
    }
}

/// A value that can be written as a name or an email.
fn value_ok(v: &str) -> bool {
    !v.is_empty() && v.len() <= MAX_LEN && !v.chars().any(char::is_control)
}

/// What git has set for `repo`. A config git cannot read is as good as none.
pub fn of(repo: &Path) -> Identity {
    let get = |key| get(repo, key).ok().flatten();
    Identity {
        name: get("user.name"),
        email: get("user.email"),
    }
}

/// Set each of `from` that `repo` lacks, in its own config. A value that is
/// set at any level is never changed.
pub fn fill(repo: &Path, from: &Identity) -> Result<Filled, String> {
    let one = |key: &str, copy: &Option<String>| -> Result<Has, String> {
        if get(repo, key)?.is_some() {
            return Ok(Has::Had);
        }
        match copy.as_deref().map(str::trim).filter(|v| value_ok(v)) {
            Some(v) => set(repo, key, v).map(|()| Has::Copied),
            None => Ok(Has::Missing),
        }
    };
    Ok(Filled {
        name: one("user.name", &from.name)?,
        email: one("user.email", &from.email)?,
    })
}

/// The workspace's git name and email, run by the Mac.
pub fn mine<H: Host>(host: &H, workspace_id: &str) -> Result<Identity, String> {
    Ok(of(&repo_of(host, workspace_id)?))
}

/// Give the workspace's repo what it lacks of `from`, run by the remote.
pub fn fill_in<H: Host>(host: &H, workspace_id: &str, from: &Identity) -> Result<Filled, String> {
    fill(&repo_of(host, workspace_id)?, from)
}
