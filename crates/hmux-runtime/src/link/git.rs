//! Moving commits between the two folders. Only commits move, always started
//! by the Mac, over git's own transport. Nothing here touches a branch or a
//! file. The `url` is a folder path in tests.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use crate::git_panel;
use crate::tickets::git;

/// ssh never prompts: it fails instead.
const SSH: &str =
    "ssh -o BatchMode=yes -o IgnoreUnknown=UseKeychain -o UseKeychain=yes -o ConnectTimeout=10";
const TIMEOUT: Duration = Duration::from_secs(120);

/// A branch name that can sit in a refspec without changing its meaning.
pub(crate) fn branch_ok(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && !name.contains("..")
        && !name
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || ":*?[^~\\".contains(c))
}

fn transport(repo: &Path, args: &[&str]) -> Result<(), String> {
    let env = [("GIT_SSH_COMMAND", SSH)];
    let out = git_panel::run_transport(repo, args, &env, TIMEOUT)?;
    if out.ok {
        Ok(())
    } else {
        Err(out.message())
    }
}

fn rev(repo: &Path, r: &str) -> Result<String, String> {
    git::rev(repo, r).map_err(|e| format!("{e:#}"))
}

pub(crate) fn update_ref(repo: &Path, name: &str, sha: &str) -> Result<(), String> {
    let o = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["update-ref", name, sha])
        .output()
        .map_err(|e| format!("could not run git: {e}"))?;
    if o.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&o.stderr).trim().to_string())
    }
}

/// Where the remote's base was last fetched to.
pub(crate) fn from_ref(remote_id: &str) -> String {
    format!("refs/hmux/from/{remote_id}")
}

/// What was last sent to the remote.
pub(crate) fn sent_ref(remote_id: &str) -> String {
    format!("refs/hmux/sent/{remote_id}")
}

/// Fetch the remote's `remote_base` into a private ref; returns its tip.
pub fn fetch(repo: &Path, url: &str, remote_id: &str, remote_base: &str) -> Result<String, String> {
    if !branch_ok(remote_base) {
        return Err(format!("not a branch name: {remote_base:?}"));
    }
    let to = from_ref(remote_id);
    let spec = format!("+refs/heads/{remote_base}:{to}");
    let args = [
        "fetch",
        "--no-tags",
        "--no-write-fetch-head",
        "--",
        url,
        &spec,
    ];
    transport(repo, &args)?;
    rev(repo, &to)
}

/// Push `base` to the remote's private inbox; returns the commit sent.
pub fn send(repo: &Path, url: &str, remote_id: &str, base: &str) -> Result<String, String> {
    let base_ref = format!("refs/heads/{base}");
    let sha = rev(repo, &base_ref)?;
    // Overwriting the record would hide that history was rewritten.
    if rev(repo, &sent_ref(remote_id)).is_ok_and(|sent| !git::contains(repo, &base_ref, &sent)) {
        return Err(format!(
            "Commits you sent are gone from {base}. Bring work in first."
        ));
    }
    let spec = format!("+{sha}:refs/hmux/incoming");
    // The Mac's push settings must not carry tags or submodules along.
    let args = [
        "push",
        "--no-verify",
        "--no-follow-tags",
        "--recurse-submodules=no",
        "--",
        url,
        &spec,
    ];
    transport(repo, &args)?;
    update_ref(repo, &sent_ref(remote_id), &sha)?;
    Ok(sha)
}
