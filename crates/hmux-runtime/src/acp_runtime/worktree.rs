//! Git worktrees for agents: one isolated checkout + branch per agent.
//! Every function shells out to `git -C <dir> …` and never panics; failures
//! are returned or logged (ids and paths only). Adding and removing worktrees
//! holds [`WORKTREE_LOCK`]: concurrent `git worktree add` in one repo can read
//! another add's half-written `.git/worktrees/<name>` and fail.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, MutexGuard};

use anyhow::{anyhow, Result};
use hmux_core::store::AgentWorktree;

use crate::eventlog;

static WORKTREE_LOCK: Mutex<()> = Mutex::new(());

fn worktree_lock() -> MutexGuard<'static, ()> {
    WORKTREE_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        // Reading must not take `index.lock` under another git command.
        .env("GIT_OPTIONAL_LOCKS", "0")
        .output()?;
    if !out.status.success() {
        return Err(anyhow!(
            "git {} failed: {}",
            args.first().copied().unwrap_or(""),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Top-level of the repo containing `dir`; `None` when not a repo or git is missing.
pub fn repo_root(dir: &Path) -> Option<PathBuf> {
    let s = git(dir, &["rev-parse", "--show-toplevel"]).ok()?;
    if s.is_empty() {
        None
    } else {
        Some(PathBuf::from(s))
    }
}

/// Whether `dir` is in a git checkout, without running git.
pub fn in_repo(dir: &Path) -> bool {
    dir.ancestors().any(|d| d.join(".git").exists())
}

/// `dir` relative to the repo root (empty when it is the root or not inside it).
pub fn subdir_of(repo: &Path, dir: &Path) -> PathBuf {
    if let Ok(rel) = dir.strip_prefix(repo) {
        return rel.to_path_buf();
    }
    match (repo.canonicalize(), dir.canonicalize()) {
        (Ok(r), Ok(d)) => d
            .strip_prefix(&r)
            .map(Path::to_path_buf)
            .unwrap_or_default(),
        _ => PathBuf::new(),
    }
}

/// Lowercase, runs of non-alphanumerics become one `-`, trimmed; empty -> "agent".
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    let mut pending_dash = false;
    for c in name.chars() {
        if c.is_alphanumeric() {
            if pending_dash && !out.is_empty() {
                out.push('-');
            }
            pending_dash = false;
            out.extend(c.to_lowercase());
        } else {
            pending_dash = true;
        }
    }
    if out.is_empty() {
        "agent".to_string()
    } else {
        out
    }
}

fn branch_exists(repo: &Path, branch: &str) -> bool {
    let r = format!("refs/heads/{branch}");
    git(repo, &["rev-parse", "--verify", "--quiet", &r]).is_ok()
}

/// Create `<root>/<slug>` on a new branch `hmux/<slug>` from `HEAD`.
pub fn create(repo: &Path, root: &Path, name: &str) -> Result<AgentWorktree> {
    let s = slug(name);
    create_from(repo, root, &format!("hmux/{s}"), "HEAD", repo)
}

/// Create a worktree on a new branch from `start_point`. The directory is
/// `<root>/<last segment of branch>`; a clash on directory or branch gets a
/// `-2`, `-3`, … suffix on both. `subdir` is `project_dir` relative to `repo`.
pub fn create_from(
    repo: &Path,
    root: &Path,
    branch: &str,
    start_point: &str,
    project_dir: &Path,
) -> Result<AgentWorktree> {
    let dir_base = branch
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or("agent");
    std::fs::create_dir_all(root)?;
    let base = git(
        repo,
        &[
            "rev-parse",
            "--verify",
            &format!("{start_point}^{{commit}}"),
        ],
    )?;
    // Held from picking a free slug to the add: both race with a parallel start.
    let _lock = worktree_lock();
    let mut n = 1u32;
    let (path, branch) = loop {
        let sfx = if n == 1 {
            String::new()
        } else {
            format!("-{n}")
        };
        let path = root.join(format!("{dir_base}{sfx}"));
        let branch = format!("{branch}{sfx}");
        if !path.exists() && !branch_exists(repo, &branch) {
            break (path, branch);
        }
        n += 1;
        if n > 10_000 {
            return Err(anyhow!("no free worktree slug for {dir_base}"));
        }
    };
    let path_str = path.to_string_lossy().to_string();
    if let Err(e) = git(repo, &["worktree", "add", "-b", &branch, &path_str, &base]) {
        // Both names were free a moment ago, so whatever is there now is
        // this add's half-made work: a folder, a worktree entry, a branch.
        if path.exists() {
            if let Err(rm) = std::fs::remove_dir_all(&path) {
                eventlog::log(format!("failed worktree {path_str} not removed: {rm}"));
            }
        }
        let _ = git(repo, &["worktree", "prune"]);
        if branch_exists(repo, &branch) {
            let _ = git(repo, &["branch", "-D", &branch]);
        }
        eventlog::log(format!("worktree add {path_str} failed, cleaned up: {e}"));
        return Err(e);
    }
    drop(_lock);
    eventlog::log(format!("worktree created {path_str} branch {branch}"));
    let subdir = subdir_of(repo, project_dir);
    Ok(AgentWorktree {
        path,
        branch,
        base,
        subdir,
    })
}

/// True when the worktree has uncommitted changes or commits past `base`.
/// An unreadable worktree counts as changed (so it is kept).
pub fn has_changes(wt: &AgentWorktree) -> bool {
    match git(&wt.path, &["status", "--porcelain"]) {
        Ok(s) if s.is_empty() => {}
        _ => return true,
    }
    // Commits on the branch count even when HEAD has moved off it.
    let branch_ref = format!("refs/heads/{}", wt.branch);
    [
        format!("{}..HEAD", wt.base),
        format!("{}..{branch_ref}", wt.base),
    ]
    .iter()
    .any(
        |range| match git(&wt.path, &["rev-list", "--count", range]) {
            Ok(s) => s.parse::<u64>().map(|n| n > 0).unwrap_or(true),
            Err(_) => true,
        },
    )
}

/// Remove the worktree and its branch; errors are only logged.
pub fn remove(repo: &Path, wt: &AgentWorktree) {
    let _lock = worktree_lock();
    remove_dir_locked(repo, &wt.path);
    if let Err(e) = git(repo, &["branch", "-D", &wt.branch]) {
        eventlog::log(format!("worktree branch {} delete failed: {e}", wt.branch));
    }
}

/// Remove the worktree's checkout and keep its branch.
pub fn remove_keep_branch(repo: &Path, path: &Path) {
    let _lock = worktree_lock();
    remove_dir_locked(repo, path);
}

fn remove_dir_locked(repo: &Path, path: &Path) {
    let p = path.to_string_lossy().to_string();
    let Err(e) = git(repo, &["worktree", "remove", "--force", &p]) else {
        return;
    };
    if !path.exists() {
        eventlog::log(format!("worktree remove {p} failed, folder gone: {e}"));
        let _ = git(repo, &["worktree", "prune"]);
        return;
    }
    // Git no longer knows it as a worktree (its `.git` file is gone, say):
    // the folder still goes.
    match std::fs::remove_dir_all(path) {
        Ok(()) => eventlog::log(format!(
            "worktree remove {p} failed ({e}); folder removed instead"
        )),
        Err(rm) => eventlog::log(format!("worktree remove {p} failed: {e}; and {rm}")),
    }
    let _ = git(repo, &["worktree", "prune"]);
}

/// Remove a clean worktree; returns true when it was kept (has changes).
pub fn release(repo: &Path, wt: &AgentWorktree) -> bool {
    if has_changes(wt) {
        return true;
    }
    remove(repo, wt);
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn have_git() -> bool {
        Command::new("git").arg("--version").output().is_ok()
    }

    fn run(dir: &Path, args: &[&str]) {
        let st = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args([
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .status()
            .unwrap();
        assert!(st.success(), "git {args:?}");
    }

    fn init() -> Option<tempfile::TempDir> {
        if !have_git() {
            println!("git not available; skipping");
            return None;
        }
        let d = tempfile::tempdir().unwrap();
        run(d.path(), &["init", "-q"]);
        run(d.path(), &["config", "user.name", "t"]);
        run(d.path(), &["config", "user.email", "t@example.com"]);
        std::fs::write(d.path().join("a.txt"), "a").unwrap();
        run(d.path(), &["add", "."]);
        run(d.path(), &["commit", "-q", "-m", "init"]);
        Some(d)
    }

    #[test]
    fn slug_rules() {
        assert_eq!(slug("Code Review!"), "code-review");
        assert_eq!(slug("  a -- b  "), "a-b");
        assert_eq!(slug(""), "agent");
        assert_eq!(slug("!!!"), "agent");
    }

    #[test]
    fn not_a_repo_is_none() {
        if !have_git() {
            return;
        }
        let d = tempfile::tempdir().unwrap();
        assert!(repo_root(d.path()).is_none());
    }

    #[test]
    fn create_makes_branch_and_dir() {
        let Some(d) = init() else { return };
        let root = tempfile::tempdir().unwrap();
        let wt = create(d.path(), root.path(), "tests").unwrap();
        assert!(wt.path.is_dir());
        assert_eq!(wt.branch, "hmux/tests");
        assert!(!git(d.path(), &["branch", "--list", "hmux/tests"])
            .unwrap()
            .is_empty());
    }

    #[test]
    fn second_create_same_name_gets_suffix() {
        let Some(d) = init() else { return };
        let root = tempfile::tempdir().unwrap();
        create(d.path(), root.path(), "tests").unwrap();
        let wt = create(d.path(), root.path(), "tests").unwrap();
        assert_eq!(wt.path, root.path().join("tests-2"));
        assert_eq!(wt.branch, "hmux/tests-2");
    }

    #[test]
    fn a_failed_add_leaves_no_folder_and_no_branch() {
        use std::os::unix::fs::PermissionsExt;
        let Some(d) = init() else { return };
        let hooks = d.path().join(".git/hooks");
        std::fs::create_dir_all(&hooks).unwrap();
        let hook = hooks.join("post-checkout");
        std::fs::write(&hook, "#!/bin/sh\nexit 1\n").unwrap();
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        run(d.path(), &["config", "core.hooksPath", ".git/hooks"]);
        let root = tempfile::tempdir().unwrap();
        let err = create(d.path(), root.path(), "tests").unwrap_err();
        assert!(
            format!("{err:#}").contains("git worktree failed"),
            "{err:#}"
        );
        assert!(!root.path().join("tests").exists());
        assert!(git(d.path(), &["branch", "--list", "hmux/tests"])
            .unwrap()
            .is_empty());
        let list = git(d.path(), &["worktree", "list", "--porcelain"]).unwrap();
        assert!(!list.contains("tests"), "{list}");
        // The same name works once the hook is gone.
        std::fs::remove_file(&hook).unwrap();
        let wt = create(d.path(), root.path(), "tests").unwrap();
        assert_eq!(wt.branch, "hmux/tests");
    }

    #[test]
    fn a_folder_git_will_not_remove_still_goes() {
        let Some(d) = init() else { return };
        let root = tempfile::tempdir().unwrap();
        let wt = create(d.path(), root.path(), "tests").unwrap();
        std::fs::write(wt.path.join("target.txt"), "build").unwrap();
        std::fs::remove_file(wt.path.join(".git")).unwrap();
        remove(d.path(), &wt);
        assert!(!wt.path.exists());
        let list = git(d.path(), &["worktree", "list", "--porcelain"]).unwrap();
        assert!(!list.contains("tests"), "{list}");
    }

    #[test]
    fn release_removes_clean_worktree() {
        let Some(d) = init() else { return };
        let root = tempfile::tempdir().unwrap();
        let wt = create(d.path(), root.path(), "tests").unwrap();
        assert!(!release(d.path(), &wt));
        assert!(!wt.path.exists());
        assert!(git(d.path(), &["branch", "--list", "hmux/tests"])
            .unwrap()
            .is_empty());
    }

    #[test]
    fn release_keeps_uncommitted_change() {
        let Some(d) = init() else { return };
        let root = tempfile::tempdir().unwrap();
        let wt = create(d.path(), root.path(), "tests").unwrap();
        std::fs::write(wt.path.join("new.txt"), "x").unwrap();
        assert!(release(d.path(), &wt));
        assert!(wt.path.exists());
    }

    #[test]
    fn release_keeps_committed_change() {
        let Some(d) = init() else { return };
        let root = tempfile::tempdir().unwrap();
        let wt = create(d.path(), root.path(), "tests").unwrap();
        std::fs::write(wt.path.join("new.txt"), "x").unwrap();
        run(&wt.path, &["add", "."]);
        run(&wt.path, &["commit", "-q", "-m", "work"]);
        assert!(release(d.path(), &wt));
        assert!(wt.path.exists());
    }

    #[test]
    fn release_keeps_branch_commits_when_head_moved() {
        let Some(d) = init() else { return };
        let root = tempfile::tempdir().unwrap();
        let wt = create(d.path(), root.path(), "tests").unwrap();
        std::fs::write(wt.path.join("new.txt"), "x").unwrap();
        run(&wt.path, &["add", "."]);
        run(&wt.path, &["commit", "-q", "-m", "work"]);
        run(&wt.path, &["checkout", "-q", "--detach", &wt.base]);
        assert!(release(d.path(), &wt));
        assert!(wt.path.exists());
    }
}
