//! Git operations behind the ticket board: branch/commit inspection, file
//! diffs, and local merges. Everything shells out to `git -C <dir> …`, never
//! panics, and returns failures to the caller.
//!
//! A merge or catch-up that meets another git process's lock file waits for it
//! (see [`retry_locked`]) and reports it as `Locked`. Lock files are never
//! removed here.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use anyhow::{anyhow, Result};

use super::combine::{self, Clash, ClashWhy, Combined, LandId};
use super::config::MergeStyle;

use std::process::{Command, Output, Stdio};

use crate::acp_runtime::worktree::git;

/// Largest blob `changes` will return inline.
const MAX_BLOB: usize = 1_000_000;

fn raw(dir: &Path, args: &[&str]) -> Result<Output> {
    Ok(Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        // `status` must not take `index.lock` just to refresh the index.
        .env("GIT_OPTIONAL_LOCKS", "0")
        .output()?)
}

fn stderr_of(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).trim().to_string()
}

/// Make `dir` a git repo on `main` with its current files as the first commit.
pub fn init_repo(dir: &Path) -> Result<()> {
    init_repo_with(dir, &[])
}

/// `cfg` is extra `git -c k=v` pairs (tests pin an identity and hooks).
fn init_repo_with(dir: &Path, cfg: &[&str]) -> Result<()> {
    if !dir.is_dir() {
        return Err(anyhow!("{} is not a folder", dir.display()));
    }
    if crate::acp_runtime::worktree::repo_root(dir).is_some() {
        return Err(anyhow!("{} is already in a git repo", dir.display()));
    }
    let run = |args: &[&str]| -> Result<()> {
        let o = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(cfg)
            .args(args)
            .output()?;
        if o.status.success() {
            Ok(())
        } else {
            let (e, so) = (stderr_of(&o), String::from_utf8_lossy(&o.stdout));
            Err(anyhow!(
                "{}",
                if e.is_empty() {
                    so.trim().to_string()
                } else {
                    e
                }
            ))
        }
    };
    run(&["init", "-q", "-b", "main"])?;
    let made = run(&["add", "-A"]).and_then(|()| {
        let nothing = raw(dir, &["status", "--porcelain"]).is_ok_and(|o| o.stdout.is_empty());
        if nothing {
            run(&["commit", "-q", "--allow-empty", "-m", "Initial commit"])
        } else {
            run(&["commit", "-q", "-m", "Initial commit"])
        }
    });
    if let Err(e) = made {
        // Nothing half-done: drop the repo we just created.
        let _ = std::fs::remove_dir_all(dir.join(".git"));
        return Err(e);
    }
    Ok(())
}

/// Checked-out branch of `repo`; `None` when detached or not a repo.
pub fn current_branch(repo: &Path) -> Option<String> {
    git(repo, &["symbolic-ref", "--short", "-q", "HEAD"])
        .ok()
        .filter(|s| !s.is_empty())
}

/// Resolve `r` to a commit sha.
pub fn rev(repo: &Path, r: &str) -> Result<String> {
    git(
        repo,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{r}^{{commit}}"),
        ],
    )
    .map_err(|e| anyhow!("cannot resolve {r}: {e}"))
}

/// True when `status --porcelain` is non-empty (unreadable counts as dirty).
pub fn is_dirty(dir: &Path) -> bool {
    git(dir, &["status", "--porcelain"])
        .map(|s| !s.is_empty())
        .unwrap_or(true)
}

/// `is_dirty`, but untracked files and submodule changes count even when git
/// config hides them. Also true when git cannot be read.
pub fn has_uncommitted(dir: &Path) -> bool {
    let args = [
        "status",
        "--porcelain",
        "--untracked-files=normal",
        "--ignore-submodules=none",
    ];
    git(dir, &args).map(|s| !s.is_empty()).unwrap_or(true)
}

/// True when `dir` is the root of its own working tree, not merely a folder
/// inside another repo's.
pub fn is_worktree_root(dir: &Path) -> bool {
    let Ok(top) = git(dir, &["rev-parse", "--show-toplevel"]) else {
        return false;
    };
    matches!(
        (std::fs::canonicalize(top), std::fs::canonicalize(dir)),
        (Ok(a), Ok(b)) if a == b
    )
}

/// Commits reachable from `HEAD` but not from `base`.
pub fn commits_past(dir: &Path, base: &str) -> Result<u32> {
    let n = git(dir, &["rev-list", "--count", &format!("{base}..HEAD")])?;
    Ok(n.parse()?)
}

/// Merge-base of two refs, if any.
pub fn merge_base(repo: &Path, a: &str, b: &str) -> Option<String> {
    git(repo, &["merge-base", a, b])
        .ok()
        .filter(|s| !s.is_empty())
}

/// True when `commit` is an ancestor of (or equal to) `branch`.
pub fn contains(repo: &Path, branch: &str, commit: &str) -> bool {
    raw(repo, &["merge-base", "--is-ancestor", commit, branch])
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Every local branch and its commit. An Err when git fails, never an empty
/// map: a branch missing from it counts as deleted.
pub fn branch_tips(repo: &Path) -> Result<BTreeMap<String, String>> {
    let out = git(
        repo,
        &[
            "for-each-ref",
            "--format=%(refname:lstrip=2) %(objectname)",
            "refs/heads",
        ],
    )?;
    Ok(out
        .lines()
        .filter_map(|l| l.rsplit_once(' '))
        .map(|(name, sha)| (name.to_string(), sha.to_string()))
        .collect())
}

/// A commit was made on the local branch `branch`, as far as its reflog tells.
pub fn has_commit_entry(repo: &Path, branch: &str) -> bool {
    let r = format!("refs/heads/{branch}");
    git(repo, &["reflog", "show", "--format=%gs", &r, "--"]).is_ok_and(|log| {
        log.lines()
            .any(|l| l.starts_with("commit") || l.starts_with("cherry-pick"))
    })
}

/// The work of `commit` is in the branch `base`: it is an ancestor, or (a
/// squash merge) it changed something and merging it would change nothing.
pub fn is_merged(repo: &Path, base: &str, commit: &str) -> bool {
    let base = format!("refs/heads/{base}");
    if contains(repo, &base, commit) {
        return true;
    }
    let tree = |r: &str| git(repo, &["rev-parse", "--verify", &format!("{r}^{{tree}}")]).ok();
    let Some(fork) = merge_base(repo, &base, commit) else {
        return false;
    };
    let (Some(before), Some(after), Some(now)) = (tree(&fork), tree(commit), tree(&base)) else {
        return false;
    };
    before != after && matches!(merge_tree(repo, &base, commit), Ok(Ok(t)) if t == now)
}

/// `base` took a merge commit for `branch` on its own line after `since`,
/// bringing in something newer than `since`: a merge of what `since` already
/// held is an older merge of the same branch.
pub fn merged_by_name(repo: &Path, base: &str, branch: &str, since: &str) -> bool {
    let range = format!("{since}..refs/heads/{base}");
    let subject = format!("Merge branch '{branch}'");
    let Ok(log) = git(
        repo,
        &[
            "log",
            "--first-parent",
            "--merges",
            "--format=%P%x09%s",
            &range,
            "--",
        ],
    ) else {
        return false;
    };
    log.lines()
        .filter_map(|l| l.split_once('\t'))
        .filter(|(_, s)| s.starts_with(&subject))
        .any(|(parents, _)| {
            parents
                .split(' ')
                .nth(1)
                .is_some_and(|merged| !contains(repo, since, merged))
        })
}

/// The subject of the newest commit of `branch`'s own line that is not a
/// merge, not in `base` or `after`, and was written no earlier than `since_ms`.
/// The author date outlives a rebase, so old commits rebased onto the base are
/// not new work.
pub fn newest_own_commit(
    repo: &Path,
    branch: &str,
    base: &str,
    after: Option<&str>,
    since_ms: u64,
) -> Result<Option<String>> {
    let branch = format!("refs/heads/{branch}");
    let not_base = format!("^refs/heads/{base}");
    // A commit git no longer has cannot be left out.
    let not_after = after
        .filter(|a| rev(repo, a).is_ok())
        .map(|a| format!("^{a}"));
    let mut args = vec![
        "log",
        "--first-parent",
        "--no-merges",
        "--max-count=50",
        "--format=%at %s",
        &branch,
        &not_base,
    ];
    args.extend(not_after.as_deref());
    args.push("--");
    let log = git(repo, &args)?;
    Ok(log
        .lines()
        .filter_map(|l| l.split_once(' '))
        .find(|(at, _)| at.parse::<u64>().is_ok_and(|at| at >= since_ms / 1000))
        .map(|(_, subject)| subject.to_string()))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChange {
    pub path: String,
    /// `A`, `M`, `D` or `R`.
    pub status: char,
    /// Content at `from` (the old path for renames); `None` when absent,
    /// binary or over 1 MB.
    pub old: Option<String>,
    /// Content at `to`; same rules as `old`.
    pub new: Option<String>,
}

#[derive(Clone)]
enum Blob {
    Absent,
    Text(String),
    Skipped,
}

/// Run `git -C repo <args>` with one object id per line on stdin.
fn cat_file(repo: &Path, mode: &str, oids: &[&str]) -> Result<Vec<u8>> {
    let mut child = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["cat-file", mode])
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut stdin = child.stdin.take().ok_or_else(|| anyhow!("no stdin"))?;
    let mut input = oids.join("\n");
    input.push('\n');
    // Written from its own thread: git answers while it reads, so writing
    // everything first can fill both pipes and hang.
    let writer = std::thread::spawn(move || stdin.write_all(input.as_bytes()));
    let o = child.wait_with_output()?;
    let written = writer.join();
    if !o.status.success() {
        return Err(anyhow!("git cat-file failed: {}", stderr_of(&o)));
    }
    written.map_err(|_| anyhow!("git cat-file input failed"))??;
    Ok(o.stdout)
}

/// Contents of many blobs by object id, in two git calls however many there
/// are: sizes first, so a blob over [`MAX_BLOB`] is never read. Ids missing
/// from the result are not in the repo.
fn blobs(repo: &Path, oids: &[&str]) -> Result<HashMap<String, Blob>> {
    let mut out = HashMap::new();
    if oids.is_empty() {
        return Ok(out);
    }
    let sizes = cat_file(repo, "--batch-check=%(objectname) %(objectsize)", oids)?;
    let mut wanted = Vec::new();
    for line in String::from_utf8_lossy(&sizes).lines() {
        // A missing object answers `<oid> missing`.
        let Some((oid, size)) = line.split_once(' ') else {
            continue;
        };
        match size.parse::<usize>() {
            Ok(n) if n > MAX_BLOB => {
                out.insert(oid.to_string(), Blob::Skipped);
            }
            Ok(_) => wanted.push(oid.to_string()),
            Err(_) => {}
        }
    }
    if wanted.is_empty() {
        return Ok(out);
    }
    let ids: Vec<&str> = wanted.iter().map(String::as_str).collect();
    let data = cat_file(repo, "--batch=%(objectname) %(objectsize)", &ids)?;
    let malformed = || anyhow!("malformed git cat-file output");
    // Each answer: `<oid> <size>\n<contents>\n`.
    let mut rest = data.as_slice();
    while !rest.is_empty() {
        let eol = rest
            .iter()
            .position(|b| *b == b'\n')
            .ok_or_else(malformed)?;
        let head = std::str::from_utf8(&rest[..eol])?;
        let (oid, size) = head.split_once(' ').ok_or_else(malformed)?;
        let size: usize = size.parse().map_err(|_| malformed())?;
        let start = eol + 1;
        let body = rest.get(start..start + size).ok_or_else(malformed)?;
        let blob = match std::str::from_utf8(body) {
            Ok(t) if !t.contains('\0') => Blob::Text(t.to_string()),
            _ => Blob::Skipped,
        };
        out.insert(oid.to_string(), blob);
        rest = rest.get(start + size + 1..).ok_or_else(malformed)?;
    }
    Ok(out)
}

fn text_of(b: Blob) -> Option<String> {
    match b {
        Blob::Text(t) => Some(t),
        _ => None,
    }
}

/// A checkout of `sha` at `dir` on no branch, for a copy to build or break.
pub fn add_detached(repo: &Path, dir: &Path, sha: &str) -> Result<()> {
    let path = dir.to_string_lossy();
    let o = raw(
        repo,
        &["worktree", "add", "--quiet", "--detach", &path, sha],
    )?;
    if !o.status.success() {
        return Err(anyhow!("git worktree add failed: {}", stderr_of(&o)));
    }
    Ok(())
}

/// Drop a checkout made by [`add_detached`], with whatever was done to it.
pub fn drop_detached(repo: &Path, dir: &Path) {
    let path = dir.to_string_lossy();
    let _ = raw(repo, &["worktree", "remove", "--force", "--force", &path]);
    if dir.exists() {
        let _ = std::fs::remove_dir_all(dir);
        let _ = raw(repo, &["worktree", "prune"]);
    }
}

/// [`drop_detached`] for a checkout whose repository the caller does not know.
pub fn drop_found(dir: &Path) {
    let common = ["rev-parse", "--path-format=absolute", "--git-common-dir"];
    match raw(dir, &common) {
        Ok(o) if o.status.success() => {
            let repo = PathBuf::from(String::from_utf8_lossy(&o.stdout).trim());
            drop_detached(&repo, dir);
        }
        _ => {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

/// `git apply` (or reverse) the patch file in `dir`.
pub fn apply_patch(dir: &Path, patch: &Path, reverse: bool) -> Result<()> {
    let path = patch.to_string_lossy();
    let mut args = vec!["apply", "--recount", "--whitespace=nowarn"];
    if reverse {
        args.push("-R");
    }
    args.push(&path);
    let o = raw(dir, &args)?;
    if !o.status.success() {
        return Err(anyhow!("{}", stderr_of(&o)));
    }
    Ok(())
}

/// A file's text at `r`; `None` when absent, binary or over 1 MB.
pub fn text_at(repo: &Path, r: &str, path: &str) -> Option<String> {
    let oid = git(
        repo,
        &["rev-parse", "--verify", "--quiet", &format!("{r}:{path}")],
    )
    .ok()?;
    text_of(blobs(repo, &[&oid]).ok()?.remove(&oid)?)
}

/// Files changed between `from` and `to` (two-dot), with both sides' text.
/// Takes the same few git calls for one file or hundreds.
pub fn changes(repo: &Path, from: &str, to: &str) -> Result<Vec<FileChange>> {
    let o = raw(
        repo,
        &["diff", "--raw", "--no-abbrev", "-M", "-z", from, to],
    )?;
    if !o.status.success() {
        return Err(anyhow!("git diff failed: {}", stderr_of(&o)));
    }
    let text = String::from_utf8_lossy(&o.stdout);
    let mut parts = text.split('\0').filter(|s| !s.is_empty());
    let malformed = || anyhow!("malformed diff output");
    struct Entry<'a> {
        path: &'a str,
        status: char,
        old: Option<&'a str>,
        new: Option<&'a str>,
    }
    let mut entries = Vec::new();
    // `:<old mode> <new mode> <old id> <new id> <status>`, then the path (old
    // and new path for a rename or copy).
    while let Some(meta) = parts.next() {
        let f: Vec<&str> = meta.trim_start_matches(':').split(' ').collect();
        let &[_, _, old, new, code] = f.as_slice() else {
            return Err(malformed());
        };
        let first = code.chars().next().unwrap_or('M');
        if matches!(first, 'R' | 'C') {
            parts.next().ok_or_else(malformed)?;
        }
        let path = parts.next().ok_or_else(malformed)?;
        let status = match first {
            'A' | 'C' => 'A',
            'D' => 'D',
            'R' => 'R',
            _ => 'M',
        };
        entries.push(Entry {
            path,
            status,
            old: (status != 'A').then_some(old),
            new: (status != 'D').then_some(new),
        });
    }
    let oids: Vec<&str> = entries
        .iter()
        .flat_map(|e| [e.old, e.new])
        .flatten()
        .collect();
    let found = blobs(repo, &oids)?;
    let side = |oid: Option<&str>| {
        oid.and_then(|o| found.get(o).cloned())
            .unwrap_or(Blob::Absent)
    };
    Ok(entries
        .iter()
        .map(|e| {
            let (old, new) = match (side(e.old), side(e.new)) {
                (Blob::Skipped, _) | (_, Blob::Skipped) => (None, None),
                (o, n) => (text_of(o), text_of(n)),
            };
            FileChange {
                path: e.path.to_string(),
                status: e.status,
                old,
                new,
            }
        })
        .collect())
}

/// `(files changed, insertions, deletions)` between `from` and `to`.
pub fn diff_stat(repo: &Path, from: &str, to: &str) -> Result<(u32, u32, u32)> {
    let s = git(repo, &["diff", "--numstat", "-M", from, to])?;
    let (mut files, mut add, mut del) = (0, 0, 0);
    for line in s.lines() {
        let mut f = line.split('\t');
        files += 1;
        // Binary files show `-`; they count as a file but add no lines.
        add += f.next().and_then(|n| n.parse::<u32>().ok()).unwrap_or(0);
        del += f.next().and_then(|n| n.parse::<u32>().ok()).unwrap_or(0);
    }
    Ok((files, add, del))
}

/// One commit from `log_range`, with its numstat totals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogEntry {
    pub hash: String,
    pub short: String,
    pub subject: String,
    pub time_secs: i64,
    pub files: u32,
    pub additions: u32,
    pub deletions: u32,
}

/// Commits in `from..to`, newest first, at most `limit`.
pub fn log_range(repo: &Path, from: &str, to: &str, limit: usize) -> Result<Vec<LogEntry>> {
    let range = format!("{from}..{to}");
    let max = format!("--max-count={limit}");
    let o = raw(
        repo,
        &[
            "log",
            "--format=%x1e%H%x1f%h%x1f%s%x1f%ct",
            "--numstat",
            "-M",
            &max,
            &range,
            "--",
        ],
    )?;
    if !o.status.success() {
        return Err(anyhow!("git log failed: {}", stderr_of(&o)));
    }
    let text = String::from_utf8_lossy(&o.stdout).into_owned();
    let mut out = Vec::new();
    for rec in text.split('\x1e').filter(|r| !r.trim().is_empty()) {
        let mut lines = rec.lines();
        let head = lines.next().unwrap_or("");
        let mut f = head.split('\x1f');
        let (Some(hash), Some(short), Some(subject), Some(ct)) =
            (f.next(), f.next(), f.next(), f.next())
        else {
            continue;
        };
        let (mut files, mut add, mut del) = (0, 0, 0);
        for l in lines.filter(|l| !l.trim().is_empty()) {
            let mut n = l.split('\t');
            files += 1;
            // Binary files show `-`: counted as a file, no lines.
            add += n.next().and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
            del += n.next().and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
        }
        out.push(LogEntry {
            hash: hash.to_string(),
            short: short.to_string(),
            subject: subject.to_string(),
            time_secs: ct.trim().parse().unwrap_or(0),
            files,
            additions: add,
            deletions: del,
        });
    }
    Ok(out)
}

/// `(files, insertions, deletions)` of tracked changes (staged + unstaged)
/// in `dir` versus `HEAD`.
pub fn uncommitted_stat(dir: &Path) -> Result<(u32, u32, u32)> {
    // Reading must not rewrite the index. Only here: with the setting off,
    // `--name-only` also lists files whose content is unchanged.
    let args = [
        "-c",
        "diff.autoRefreshIndex=false",
        "diff",
        "--numstat",
        "-M",
        "HEAD",
        "--",
    ];
    let s = git(dir, &args)?;
    let (mut files, mut add, mut del) = (0, 0, 0);
    for line in s.lines() {
        let mut f = line.split('\t');
        files += 1;
        add += f.next().and_then(|n| n.parse::<u32>().ok()).unwrap_or(0);
        del += f.next().and_then(|n| n.parse::<u32>().ok()).unwrap_or(0);
    }
    Ok((files, add, del))
}

/// Worktree path where `branch` is checked out, if any.
pub fn checked_out_at(repo: &Path, branch: &str) -> Option<PathBuf> {
    let s = git(repo, &["worktree", "list", "--porcelain"]).ok()?;
    let want = format!("refs/heads/{branch}");
    let mut path: Option<PathBuf> = None;
    for line in s.lines() {
        if let Some(p) = line.strip_prefix("worktree ") {
            path = Some(PathBuf::from(p));
        } else if line.strip_prefix("branch ") == Some(want.as_str()) {
            return path;
        }
    }
    None
}

/// Pauses between tries while a lock is held: about 30 seconds in all.
#[cfg(not(test))]
const LOCK_PAUSES_MS: &[u64] = &[100, 200, 400, 800, 1600, 3200, 6400, 8000, 8000];
#[cfg(test)]
const LOCK_PAUSES_MS: &[u64] = &[100, 200, 400, 800, 1600];

/// Run `attempt`, and again after growing pauses while it reports a lock.
fn retry_locked<T>(mut attempt: impl FnMut() -> T, locked: impl Fn(&T) -> bool) -> T {
    let mut pauses = LOCK_PAUSES_MS.iter();
    loop {
        let done = attempt();
        match pauses.next() {
            Some(ms) if locked(&done) => std::thread::sleep(Duration::from_millis(*ms)),
            _ => return done,
        }
    }
}

/// Where git keeps `name` for the checkout at `dir`.
pub fn git_path(dir: &Path, name: &str) -> Option<PathBuf> {
    let p = git(dir, &["rev-parse", "--git-path", name]).ok()?;
    Some(dir.join(p))
}

/// The lock on `refs/heads/<branch>`, when another git process holds it.
fn held_ref_lock(dir: &Path, branch: &str) -> Option<PathBuf> {
    git_path(dir, &format!("refs/heads/{branch}.lock")).filter(|p| p.exists())
}

/// The first lock a merge in `dir`'s checkout of `branch` needs that another
/// git process holds. Looked for before starting, so that a merge does not
/// stop halfway.
fn held_lock(dir: &Path, branch: &str) -> Option<PathBuf> {
    ["index.lock", "HEAD.lock", "ORIG_HEAD.lock"]
        .iter()
        .filter_map(|name| git_path(dir, name))
        .find(|p| p.exists())
        .or_else(|| held_ref_lock(dir, branch))
}

/// The lock file a failed git command named, if that is why it failed.
pub(super) fn lock_in(message: &str) -> Option<PathBuf> {
    let (_, rest) = message.split_once("Unable to create '")?;
    let (path, _) = rest.split_once("': File exists")?;
    path.ends_with(".lock").then(|| PathBuf::from(path))
}

/// A merge of `tip` onto `head` that a lock stopped partway.
#[derive(Debug, Clone)]
struct HalfMerge {
    head: String,
    tip: String,
}

/// Half merges by checkout, until they are undone.
fn half_merges() -> std::sync::MutexGuard<'static, HashMap<PathBuf, HalfMerge>> {
    static HALF: OnceLock<Mutex<HashMap<PathBuf, HalfMerge>>> = OnceLock::new();
    HALF.get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// A lock stopped the merge of `tip` in `dir`: undo what it did, now or (while
/// the lock still prevents it) before the next try. Returns `lock`.
fn interrupted(dir: &Path, head: &str, tip: &str, lock: PathBuf) -> PathBuf {
    let half = HalfMerge {
        head: head.to_string(),
        tip: tip.to_string(),
    };
    half_merges().insert(dir.to_path_buf(), half);
    let _ = settle(dir);
    lock
}

/// Undo a half merge left in `dir`; `Err` with the lock still in the way.
fn settle(dir: &Path) -> Result<(), PathBuf> {
    let Some(half) = half_merges().get(dir).cloned() else {
        return Ok(());
    };
    undo(dir, &half)?;
    half_merges().remove(dir);
    Ok(())
}

/// Put back the files the half merge changed. Only those: other uncommitted
/// work, and a file edited since, stay as they are.
fn undo(dir: &Path, half: &HalfMerge) -> Result<(), PathBuf> {
    // HEAD moved on since: nothing of ours is left to take back.
    if !rev(dir, "HEAD").is_ok_and(|h| h == half.head) {
        return Ok(());
    }
    let blocked = || git_path(dir, "index.lock").unwrap_or_else(|| dir.join(".git/index.lock"));
    if rev(dir, "MERGE_HEAD").is_ok_and(|h| h == half.tip) {
        // Forgets the merge without touching index or files.
        let _ = raw(dir, &["merge", "--quit"]);
    }
    if let Some(msg) = git_path(dir, "SQUASH_MSG") {
        let _ = std::fs::remove_file(msg);
    }
    let from = merge_base(dir, &half.head, &half.tip).unwrap_or_else(|| half.head.clone());
    let names = |args: &[&str]| diff_names(dir, args).map_err(|_| blocked());
    let merged = names(&[&from, &half.tip])?;
    let staged = names(&["--cached", &half.head])?;
    let edited = names(&[])?;
    let restore: Vec<&String> = staged
        .iter()
        .filter(|p| merged.contains(p) && !edited.contains(p))
        .collect();
    if restore.is_empty() {
        return Ok(());
    }
    let source = format!("--source={}", half.head);
    let mut args = vec![
        "--literal-pathspecs",
        "restore",
        &source,
        "--staged",
        "--worktree",
        "--",
    ];
    args.extend(restore.iter().map(|p| p.as_str()));
    match raw(dir, &args) {
        Ok(o) if o.status.success() => Ok(()),
        Ok(o) => Err(lock_in(&stderr_of(&o)).unwrap_or_else(blocked)),
        Err(_) => Err(blocked()),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MergeError {
    /// Base is checked out here with uncommitted changes to these files, which
    /// the merge would also change and hmux can't combine.
    Clash(PathBuf, Vec<Clash>),
    Conflict(Vec<String>),
    /// The checkout changed while merging into it: nothing was lost, try again.
    Changed,
    /// Another git process holds this lock file.
    Locked(PathBuf),
    Other(String),
}

impl fmt::Display for MergeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MergeError::Clash(p, clashes) => write!(
                f,
                "commit or stash your changes to {} in {} first",
                clash_paths(clashes).join(", "),
                p.display()
            ),
            MergeError::Conflict(paths) => write!(f, "merge conflict in {}", paths.join(", ")),
            MergeError::Changed => write!(f, "the checkout changed while merging"),
            MergeError::Locked(lock) => write!(f, "git is locked: {} exists", lock.display()),
            MergeError::Other(m) => write!(f, "{m}"),
        }
    }
}

impl std::error::Error for MergeError {}

pub fn clash_paths(clashes: &[Clash]) -> Vec<String> {
    clashes.iter().map(|c| c.path.clone()).collect()
}

/// Merge `branch` into `base` and return the new `base` sha. Never leaves a
/// half-finished merge behind and never loses or commits uncommitted changes
/// in the checkout where `base` is checked out. Waits out a briefly held lock.
pub fn merge(
    repo: &Path,
    base: &str,
    tip: &str,
    style: MergeStyle,
    message: &str,
) -> Result<String, MergeError> {
    merge_as(repo, base, tip, style, message, None).map(|(sha, _)| sha)
}

/// As [`merge`], and uncommitted edits to the files it changes are combined
/// with it (see `combine`) instead of clashing.
pub fn merge_combining(
    repo: &Path,
    base: &str,
    tip: &str,
    style: MergeStyle,
    message: &str,
) -> Result<String, MergeError> {
    merge_resolved(repo, base, tip, style, message, &[]).map(|(sha, _)| sha)
}

/// As [`merge_combining`], taking the merger's `resolved` versions for files it
/// settled; also returns the combine's journal when one was needed.
pub fn merge_resolved(
    repo: &Path,
    base: &str,
    tip: &str,
    style: MergeStyle,
    message: &str,
    resolved: &[Combined],
) -> Result<(String, Option<LandId>), MergeError> {
    merge_as(repo, base, tip, style, message, Some(resolved))
}

/// Waits out a briefly held lock around [`merge_once`].
fn merge_as(
    repo: &Path,
    base: &str,
    tip: &str,
    style: MergeStyle,
    message: &str,
    combine: Option<&[Combined]>,
) -> Result<(String, Option<LandId>), MergeError> {
    retry_locked(
        || merge_once(repo, base, tip, style, message, combine),
        |r| matches!(r, Err(MergeError::Locked(_))),
    )
}

fn merge_once(
    repo: &Path,
    base: &str,
    tip: &str,
    style: MergeStyle,
    message: &str,
    combine: Option<&[Combined]>,
) -> Result<(String, Option<LandId>), MergeError> {
    let other = |e: anyhow::Error| MergeError::Other(e.to_string());
    let base_ref = format!("refs/heads/{base}");
    let old = rev(repo, &base_ref).map_err(other)?;
    let tip = rev(repo, tip).map_err(other)?;
    if contains(repo, &base_ref, &tip) {
        return Ok((old, None)); // already merged
    }
    let checkout = checked_out_at(repo, base);
    let lock = match &checkout {
        Some(p) => {
            settle(p).map_err(MergeError::Locked)?;
            held_lock(p, base)
        }
        None => held_ref_lock(repo, base),
    };
    if let Some(lock) = lock {
        return Err(MergeError::Locked(lock));
    }
    // A combine a lock or a kill left half undone is put right first.
    if let Some(p) = &checkout {
        combine::recover(p)?;
    }
    match checkout {
        // Untracked files count too: a real merge would stop on one it would
        // overwrite and then roll back; the fast-forward path names them.
        Some(p) if is_dirty(&p) => {
            merge_around_local_changes(&p, base, &old, &tip, style, message, combine)
        }
        Some(p) => merge_in_checkout(&p, &tip, style, message).map(|sha| (sha, None)),
        None => merge_ref_only(repo, base, &old, &tip, style, message).map(|sha| (sha, None)),
    }
}

/// `git -C dir args`: its stdout, or what it said on failure.
pub(super) fn output(dir: &Path, args: &[&str]) -> Result<String> {
    git(dir, args)
}

/// `git merge-tree --write-tree` of `a` and `b`: `Ok(tree)` when they merge
/// cleanly, `Err(paths)` with the conflicting paths otherwise. Touches no
/// checkout and no ref.
fn merge_tree(repo: &Path, a: &str, b: &str) -> Result<Result<String, Vec<String>>, MergeError> {
    let fail = |m: String| MergeError::Other(m);
    let o = raw(repo, &["merge-tree", "--write-tree", "--name-only", a, b])
        .map_err(|e| fail(e.to_string()))?;
    let stdout = String::from_utf8_lossy(&o.stdout).into_owned();
    match o.status.code() {
        Some(0) => {}
        Some(1) => {
            let mut paths: Vec<String> = Vec::new();
            for l in stdout.lines().skip(1).take_while(|l| !l.is_empty()) {
                if !paths.iter().any(|p| p == l) {
                    paths.push(l.to_string());
                }
            }
            return Ok(Err(paths));
        }
        _ => return Err(fail(format!("git merge-tree failed: {}", stderr_of(&o)))),
    }
    let tree = stdout.lines().next().unwrap_or("").trim().to_string();
    if tree.is_empty() {
        return Err(fail("git merge-tree returned no tree".into()));
    }
    Ok(Ok(tree))
}

/// Paths that would conflict if `base` were merged into `branch` (empty when
/// they merge cleanly). Read-only: no checkout or ref is touched.
pub fn conflicts_with(repo: &Path, base: &str, branch: &str) -> Result<Vec<String>> {
    match merge_tree(repo, base, branch) {
        Ok(Ok(_)) => Ok(Vec::new()),
        Ok(Err(paths)) => Ok(paths),
        Err(e) => Err(anyhow!("{e}")),
    }
}

/// True when `tip` is just `from` with a commit of `base` merged into it (or
/// nothing but `base`): what [`catch_up`] makes, and no commit of anyone else.
pub fn is_catch_up_of(repo: &Path, tip: &str, from: &str, base: &str) -> bool {
    if contains(repo, base, tip) {
        return true;
    }
    let parents = git(repo, &["show", "-s", "--format=%P", tip]).unwrap_or_default();
    match parents.split_whitespace().collect::<Vec<_>>()[..] {
        [first, second] => first == from && contains(repo, base, second),
        _ => false,
    }
}

/// True when the branch at `tip` holds nothing new since `checked` but
/// catch-up merges of `base`: `tip` is `checked`, or every commit on the
/// first-parent line back to it is a merge whose second parent `base` contains.
/// False when in doubt.
pub fn only_catch_ups_since(repo: &Path, tip: &str, checked: &str, base: &str) -> bool {
    let (Ok(mut at), Ok(checked)) = (rev(repo, tip), rev(repo, checked)) else {
        return false;
    };
    while at != checked {
        let parents = git(repo, &["show", "-s", "--format=%P", &at]).unwrap_or_default();
        match parents.split_whitespace().collect::<Vec<_>>()[..] {
            [first, second] if contains(repo, base, second) => at = first.to_string(),
            _ => return false,
        }
    }
    true
}

/// Outcome of [`catch_up`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CatchUp {
    /// `base_tip` is now merged into the branch.
    Merged,
    /// The merge conflicted on these paths; the worktree is back where it was.
    Conflict(Vec<String>),
    /// The board left the worktree alone (uncommitted changes, another branch
    /// checked out); the reason is for the agent.
    Refused(String),
    /// Another git process holds this lock file.
    Locked(PathBuf),
}

/// Merge `base_tip` (the tip of `base`) into `branch`, checked out in the
/// worktree `wt`, with `git merge --no-edit`. Only runs in a clean worktree
/// on `branch`, so it can never lose uncommitted work; a failed merge is
/// rolled back to the commit it started from.
pub fn catch_up(wt: &Path, branch: &str, base: &str, base_tip: &str) -> Result<CatchUp> {
    retry_locked(
        || catch_up_once(wt, branch, base, base_tip),
        |r| matches!(r, Ok(CatchUp::Locked(_))),
    )
}

fn catch_up_once(wt: &Path, branch: &str, base: &str, base_tip: &str) -> Result<CatchUp> {
    if current_branch(wt).as_deref() != Some(branch) {
        return Ok(CatchUp::Refused(format!(
            "{} does not have {branch} checked out",
            wt.display()
        )));
    }
    if let Err(lock) = settle(wt) {
        return Ok(CatchUp::Locked(lock));
    }
    if let Some(lock) = held_lock(wt, branch) {
        return Ok(CatchUp::Locked(lock));
    }
    if is_dirty(wt) {
        return Ok(CatchUp::Refused(format!(
            "{branch} has uncommitted changes, so the board did not merge {base} into it"
        )));
    }
    let before = rev(wt, "HEAD")?;
    let msg = format!("Merge branch '{base}' into {branch}");
    let o = raw(wt, &["merge", "--no-edit", "-m", &msg, base_tip])?;
    if o.status.success() {
        return Ok(CatchUp::Merged);
    }
    let unmerged = git(wt, &["diff", "--name-only", "--diff-filter=U"]).unwrap_or_default();
    let paths: Vec<String> = unmerged.lines().map(str::to_string).collect();
    if paths.is_empty() {
        if let Some(lock) = lock_in(&stderr_of(&o)).or_else(|| held_lock(wt, branch)) {
            return Ok(CatchUp::Locked(interrupted(wt, &before, base_tip, lock)));
        }
    }
    // Clean when we began, so going back to `before` loses nothing.
    let _ = raw(wt, &["merge", "--abort"]);
    if rev(wt, "HEAD").is_ok_and(|h| h == before) {
        let _ = git(wt, &["reset", "--hard", &before]);
    }
    if paths.is_empty() {
        return Err(anyhow!("git merge {base} failed: {}", stderr_of(&o)));
    }
    Ok(CatchUp::Conflict(paths))
}

/// Outcome of [`merge_into_worktree`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorktreeMerge {
    /// Merged; the worktree's new `HEAD`.
    Merged(String),
    /// The merge conflicted on these paths and is **left in progress** in the
    /// worktree for the lead to resolve.
    Conflicts(Vec<String>),
    /// Tracked files have uncommitted changes (these paths); nothing was touched.
    Dirty(Vec<String>),
    /// The worktree is not on the epic branch (what it is on: a branch name
    /// or "a detached HEAD"); nothing was touched.
    WrongBranch(String),
    /// Another git process holds this lock file.
    Locked(PathBuf),
}

/// `None` when `wt` has `branch` checked out, else what it is on instead.
fn off_branch(wt: &Path, branch: &str) -> Result<Option<String>> {
    let o = raw(wt, &["symbolic-ref", "-q", "HEAD"])?;
    if !o.status.success() {
        return Ok(Some("a detached HEAD".into()));
    }
    let head = String::from_utf8_lossy(&o.stdout).trim().to_string();
    if head == format!("refs/heads/{branch}") {
        return Ok(None);
    }
    Ok(Some(
        head.strip_prefix("refs/heads/")
            .unwrap_or(&head)
            .to_string(),
    ))
}

/// Paths with uncommitted changes to tracked files (untracked files ignored).
fn tracked_changes(wt: &Path) -> Result<Vec<String>> {
    let o = raw(wt, &["status", "--porcelain", "--untracked-files=no"])?;
    if !o.status.success() {
        return Err(anyhow!("git status failed: {}", stderr_of(&o)));
    }
    Ok(String::from_utf8_lossy(&o.stdout)
        .lines()
        .filter(|l| l.len() > 3)
        .map(|l| l[3..].trim().to_string())
        .collect())
}

/// `git merge --no-ff -m message branch` inside the worktree `wt` (an epic's
/// checkout, which must be on `epic_branch`). Refuses, touching nothing, when
/// it is on something else or tracked files have uncommitted changes. A
/// conflict is not rolled back: the merge stays in progress.
pub fn merge_into_worktree(
    wt: &Path,
    epic_branch: &str,
    branch: &str,
    message: &str,
) -> Result<WorktreeMerge> {
    retry_locked(
        || merge_into_worktree_once(wt, epic_branch, branch, message),
        |r| matches!(r, Ok(WorktreeMerge::Locked(_))),
    )
}

fn merge_into_worktree_once(
    wt: &Path,
    epic_branch: &str,
    branch: &str,
    message: &str,
) -> Result<WorktreeMerge> {
    if let Some(on) = off_branch(wt, epic_branch)? {
        return Ok(WorktreeMerge::WrongBranch(on));
    }
    if let Err(lock) = settle(wt) {
        return Ok(WorktreeMerge::Locked(lock));
    }
    if let Some(lock) = held_lock(wt, epic_branch) {
        return Ok(WorktreeMerge::Locked(lock));
    }
    let dirty = tracked_changes(wt)?;
    if !dirty.is_empty() {
        return Ok(WorktreeMerge::Dirty(dirty));
    }
    let before = rev(wt, "HEAD")?;
    let tip = rev(wt, branch)?;
    let o = raw(wt, &["merge", "--no-ff", "-m", message, branch])?;
    if o.status.success() {
        return Ok(WorktreeMerge::Merged(rev(wt, "HEAD")?));
    }
    let unmerged = git(wt, &["diff", "--name-only", "--diff-filter=U"]).unwrap_or_default();
    let paths: Vec<String> = unmerged.lines().map(str::to_string).collect();
    if paths.is_empty() {
        if let Some(lock) = lock_in(&stderr_of(&o)).or_else(|| held_lock(wt, epic_branch)) {
            let lock = interrupted(wt, &before, &tip, lock);
            return Ok(WorktreeMerge::Locked(lock));
        }
        let _ = raw(wt, &["merge", "--abort"]);
        return Err(anyhow!("git merge {branch} failed: {}", stderr_of(&o)));
    }
    Ok(WorktreeMerge::Conflicts(paths))
}

/// What is left before the merge of `branch` into `wt`'s checkout is
/// finished, or `None` when it is: no merge in progress, no unmerged paths, a
/// clean tree, `wt` still on `epic_branch`, and `HEAD` contains the tip of
/// `refs/heads/<branch>`.
pub fn merge_pending(wt: &Path, epic_branch: &str, branch: &str) -> Result<Option<String>> {
    if let Some(on) = off_branch(wt, epic_branch)? {
        return Ok(Some(format!(
            "your worktree is on {on}, not {epic_branch}; switch back to {epic_branch}"
        )));
    }
    let unmerged = git(wt, &["diff", "--name-only", "--diff-filter=U"])?;
    if !unmerged.is_empty() {
        return Ok(Some(format!(
            "unmerged paths: {}",
            unmerged.lines().collect::<Vec<_>>().join(", ")
        )));
    }
    let dirty = tracked_changes(wt)?;
    if !dirty.is_empty() {
        return Ok(Some(format!("uncommitted changes: {}", dirty.join(", "))));
    }
    if raw(wt, &["rev-parse", "-q", "--verify", "MERGE_HEAD"])?
        .status
        .success()
    {
        return Ok(Some("the merge is still in progress; commit it".into()));
    }
    let tip = rev(wt, &format!("refs/heads/{branch}"))?;
    if !contains(wt, "HEAD", &tip) {
        return Ok(Some(format!("{branch} is not merged into this branch")));
    }
    Ok(None)
}

/// True when the merge of `branch` into `wt`'s checkout is finished (see
/// [`merge_pending`]).
pub fn merge_completed(wt: &Path, epic_branch: &str, branch: &str) -> Result<bool> {
    Ok(merge_pending(wt, epic_branch, branch)?.is_none())
}

/// Build the commit `base` should move to when `tip` is merged into `old`,
/// without moving any ref. For ff-only that is `tip` itself.
pub(super) fn build_merge_commit(
    repo: &Path,
    base: &str,
    old: &str,
    tip: &str,
    style: MergeStyle,
    message: &str,
) -> Result<String, MergeError> {
    let fail = |m: String| MergeError::Other(m);
    if style == MergeStyle::FfOnly {
        if !contains(repo, tip, old) {
            return Err(fail(format!(
                "{base} cannot be fast-forwarded to the branch"
            )));
        }
        return Ok(tip.to_string());
    }
    let tree = match merge_tree(repo, old, tip)? {
        Ok(tree) => tree,
        Err(paths) => return Err(MergeError::Conflict(paths)),
    };
    let mut args = vec!["commit-tree", tree.as_str(), "-p", old];
    if style == MergeStyle::NoFf {
        args.extend(["-p", tip]);
    }
    args.extend(["-m", message]);
    git(repo, &args).map_err(|e| fail(e.to_string()))
}

/// `base` is not checked out anywhere: build the commit in the object store
/// and move the ref with a compare-and-swap on the old sha.
fn merge_ref_only(
    repo: &Path,
    base: &str,
    old: &str,
    tip: &str,
    style: MergeStyle,
    message: &str,
) -> Result<String, MergeError> {
    let new = build_merge_commit(repo, base, old, tip, style, message)?;
    git(
        repo,
        &["update-ref", &format!("refs/heads/{base}"), &new, old],
    )
    .map_err(|e| match lock_in(&e.to_string()) {
        Some(lock) => MergeError::Locked(lock),
        None => MergeError::Other(e.to_string()),
    })?;
    Ok(new)
}

/// NUL-separated path list from `git diff --name-only -z …` (renames split
/// into delete + add so both paths count).
fn diff_names(dir: &Path, args: &[&str]) -> Result<Vec<String>, MergeError> {
    let mut all = vec!["diff", "--name-only", "--no-renames", "-z"];
    all.extend_from_slice(args);
    let o = raw(dir, &all).map_err(|e| MergeError::Other(e.to_string()))?;
    if !o.status.success() {
        return Err(MergeError::Other(format!(
            "git diff failed: {}",
            stderr_of(&o)
        )));
    }
    Ok(String::from_utf8_lossy(&o.stdout)
        .split('\0')
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect())
}

/// `base` is checked out at `p` with uncommitted tracked changes. Running a
/// real merge there would sweep staged edits into a squash and could roll them
/// back on failure, so build the merge commit in the object store and
/// fast-forward the checkout to it. A fast-forward keeps local changes to
/// files it does not touch; files it does touch are combined first.
fn merge_around_local_changes(
    p: &Path,
    base: &str,
    old: &str,
    tip: &str,
    style: MergeStyle,
    message: &str,
    combine: Option<&[Combined]>,
) -> Result<(String, Option<LandId>), MergeError> {
    let moved = || MergeError::Other(format!("{base} moved while merging; rebase needed"));
    let new = build_merge_commit(p, base, old, tip, style, message)?;
    let touched = diff_names(p, &[old, &new])?;
    let mut local = diff_names(p, &["--cached", old])?;
    local.extend(diff_names(p, &[])?);
    let untracked = git(p, &["ls-files", "-z", "--others", "--exclude-standard"])
        .map_err(|e| MergeError::Other(e.to_string()))?;
    local.extend(
        untracked
            .split('\0')
            .filter(|s| !s.is_empty())
            .map(str::to_string),
    );
    let mut overlap: Vec<String> = touched.into_iter().filter(|t| local.contains(t)).collect();
    overlap.sort();
    overlap.dedup();
    if !overlap.is_empty() {
        let clash = |c| MergeError::Clash(p.to_path_buf(), c);
        let Some(resolved) = combine else {
            let why = ClashWhy::Overlap;
            return Err(clash(
                overlap
                    .into_iter()
                    .map(|path| Clash { path, why })
                    .collect(),
            ));
        };
        let files = combine::plan(p, old, &new, &overlap, resolved).map_err(clash)?;
        let landed = combine::land(p, old, &new, &files, message)?;
        let sha = rev(p, "HEAD").map_err(|e| MergeError::Other(e.to_string()))?;
        return Ok((sha, Some(landed)));
    }
    // The fast-forward only lands where `new` was built for.
    if !rev(p, "HEAD").is_ok_and(|h| h == old) {
        return Err(moved());
    }
    let o = raw(p, &["merge", "--ff-only", "--quiet", &new])
        .map_err(|e| MergeError::Other(e.to_string()))?;
    if !o.status.success() {
        if !rev(p, "HEAD").is_ok_and(|h| h == old) {
            return Err(moved());
        }
        if let Some(lock) = lock_in(&stderr_of(&o)).or_else(|| held_lock(p, base)) {
            return Err(MergeError::Locked(interrupted(p, old, &new, lock)));
        }
        return Err(MergeError::Other(format!(
            "git merge failed: {}",
            stderr_of(&o)
        )));
    }
    let sha = rev(p, "HEAD").map_err(|e| MergeError::Other(e.to_string()))?;
    Ok((sha, None))
}

/// `base` is checked out at `p` with no tracked changes: merge there. On
/// failure the checkout goes back to the HEAD recorded right before the merge
/// (never to an older sha, which could discard a merge that landed in
/// between), and only while HEAD is still that commit.
fn merge_in_checkout(
    p: &Path,
    tip: &str,
    style: MergeStyle,
    message: &str,
) -> Result<String, MergeError> {
    let before = rev(p, "HEAD").map_err(|e| MergeError::Other(e.to_string()))?;
    let branch = current_branch(p).unwrap_or_default();
    let locked = |said: &str| lock_in(said).or_else(|| held_lock(p, &branch));
    let attempt = || -> Result<(), MergeError> {
        let mut args: Vec<&str> = vec!["merge"];
        match style {
            MergeStyle::NoFf => args.extend(["--no-ff", "-m", message]),
            MergeStyle::Squash => args.push("--squash"),
            MergeStyle::FfOnly => args.push("--ff-only"),
        }
        args.push(tip);
        let o = raw(p, &args).map_err(|e| MergeError::Other(e.to_string()))?;
        if !o.status.success() {
            let unmerged = git(p, &["diff", "--name-only", "--diff-filter=U"]).unwrap_or_default();
            let paths: Vec<String> = unmerged.lines().map(str::to_string).collect();
            if !paths.is_empty() {
                return Err(MergeError::Conflict(paths));
            }
            if let Some(lock) = locked(&stderr_of(&o)) {
                return Err(MergeError::Locked(lock));
            }
            return Err(MergeError::Other(format!(
                "git merge failed: {}",
                stderr_of(&o)
            )));
        }
        if style == MergeStyle::Squash {
            git(p, &["commit", "-m", message]).map_err(|e| match locked(&e.to_string()) {
                Some(lock) => MergeError::Locked(lock),
                None => MergeError::Other(e.to_string()),
            })?;
        }
        Ok(())
    };
    match attempt() {
        Ok(()) => rev(p, "HEAD").map_err(|e| MergeError::Other(e.to_string())),
        Err(MergeError::Locked(lock)) => {
            Err(MergeError::Locked(interrupted(p, &before, tip, lock)))
        }
        Err(e) => {
            // Back to where this merge started: no MERGE_HEAD, no staged squash.
            // `reset --merge` keeps a file saved since the merge began.
            let _ = raw(p, &["merge", "--abort"]);
            if rev(p, "HEAD").is_ok_and(|h| h == before) {
                let _ = git(p, &["reset", "--merge", &before]);
            }
            if matches!(e, MergeError::Other(_)) && is_dirty(p) {
                return Err(MergeError::Changed);
            }
            Err(e)
        }
    }
}

/// Force-delete a local branch.
pub fn delete_branch(repo: &Path, branch: &str) -> Result<()> {
    git(repo, &["branch", "-D", branch]).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::acp_runtime::worktree;
    use std::process::Command;

    fn have_git() -> bool {
        Command::new("git").arg("--version").output().is_ok()
    }

    fn run(dir: &Path, args: &[&str]) {
        let st = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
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

    fn out(dir: &Path, args: &[&str]) -> String {
        let o = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .unwrap();
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    }

    fn write(dir: &Path, name: &str, body: &str) {
        let p = dir.join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, body).unwrap();
    }

    fn commit_file(dir: &Path, name: &str, body: &str, msg: &str) {
        write(dir, name, body);
        run(dir, &["add", "."]);
        run(dir, &["commit", "-q", "-m", msg]);
    }

    /// Repo on `main` with `a.txt`.
    fn init() -> Option<tempfile::TempDir> {
        if !have_git() {
            println!("git not available; skipping");
            return None;
        }
        let d = tempfile::tempdir().unwrap();
        run(d.path(), &["init", "-q", "-b", "main"]);
        run(d.path(), &["config", "user.name", "t"]);
        run(d.path(), &["config", "user.email", "t@t"]);
        commit_file(d.path(), "a.txt", "a\n", "init");
        Some(d)
    }

    /// `topic` branch adding `b.txt`; checkout ends on `main` (or `other` when `detach_main`).
    fn with_topic(d: &Path, detach_main: bool) {
        run(d, &["checkout", "-q", "-b", "topic"]);
        commit_file(d, "b.txt", "b\n", "topic work");
        run(d, &["checkout", "-q", "main"]);
        if detach_main {
            run(d, &["checkout", "-q", "-b", "other"]);
        }
    }

    fn parents(d: &Path, r: &str) -> usize {
        out(d, &["rev-list", "--parents", "-n1", r])
            .split_whitespace()
            .count()
            - 1
    }

    fn no_merge_head(d: &Path) -> bool {
        !Command::new("git")
            .arg("-C")
            .arg(d)
            .args(["rev-parse", "-q", "--verify", "MERGE_HEAD"])
            .status()
            .unwrap()
            .success()
    }

    #[test]
    fn create_from_starts_at_base_not_head() {
        let Some(d) = init() else { return };
        run(d.path(), &["checkout", "-q", "-b", "feature"]);
        commit_file(d.path(), "f.txt", "f\n", "feature work");
        let root = tempfile::tempdir().unwrap();
        let wt =
            worktree::create_from(d.path(), root.path(), "hmux/t-1", "main", d.path()).unwrap();
        let main = out(d.path(), &["rev-parse", "main"]);
        assert_eq!(wt.base, main);
        assert_eq!(out(&wt.path, &["rev-parse", "HEAD"]), main);
        assert_eq!(wt.branch, "hmux/t-1");
        assert!(!wt.path.join("f.txt").exists());
    }

    #[test]
    fn create_from_suffixes_on_clash() {
        let Some(d) = init() else { return };
        let root = tempfile::tempdir().unwrap();
        worktree::create_from(d.path(), root.path(), "hmux/t-1", "main", d.path()).unwrap();
        let wt =
            worktree::create_from(d.path(), root.path(), "hmux/t-1", "main", d.path()).unwrap();
        assert_eq!(wt.branch, "hmux/t-1-2");
        assert_eq!(wt.path, root.path().join("t-1-2"));
    }

    #[test]
    fn subdir_project_runs_in_subdir() {
        let Some(d) = init() else { return };
        write(d.path(), "app/x.txt", "x\n");
        run(d.path(), &["add", "."]);
        run(d.path(), &["commit", "-q", "-m", "app"]);
        let root = tempfile::tempdir().unwrap();
        let wt = worktree::create_from(
            d.path(),
            root.path(),
            "hmux/t-2",
            "main",
            &d.path().join("app"),
        )
        .unwrap();
        assert_eq!(wt.subdir, PathBuf::from("app"));
        assert!(wt.path.join("app/x.txt").exists());
    }

    #[test]
    fn inspection_helpers() {
        let Some(d) = init() else { return };
        let main = rev(d.path(), "main").unwrap();
        assert_eq!(main, out(d.path(), &["rev-parse", "main"]));
        assert!(rev(d.path(), "nope").is_err());
        assert_eq!(current_branch(d.path()).as_deref(), Some("main"));
        assert!(!is_dirty(d.path()));
        write(d.path(), "a.txt", "changed\n");
        assert!(is_dirty(d.path()));
        run(d.path(), &["checkout", "-q", "."]);
        run(d.path(), &["checkout", "-q", "-b", "topic"]);
        commit_file(d.path(), "b.txt", "b\n", "one");
        commit_file(d.path(), "c.txt", "c\n", "two");
        assert_eq!(commits_past(d.path(), "main").unwrap(), 2);
        assert!(contains(d.path(), "topic", &main));
        assert!(!contains(d.path(), "main", "topic"));
        assert_eq!(
            checked_out_at(d.path(), "topic")
                .unwrap()
                .canonicalize()
                .unwrap(),
            d.path().canonicalize().unwrap()
        );
        assert!(checked_out_at(d.path(), "main").is_none());
    }

    #[test]
    fn changes_lists_old_and_new() {
        let Some(d) = init() else { return };
        commit_file(d.path(), "gone.txt", "bye\n", "add gone");
        let from = rev(d.path(), "HEAD").unwrap();
        write(d.path(), "a.txt", "a2\n");
        write(d.path(), "new.txt", "n\n");
        std::fs::remove_file(d.path().join("gone.txt")).unwrap();
        write(d.path(), "bin.dat", "\0\u{1}\u{2}");
        run(d.path(), &["add", "-A"]);
        run(d.path(), &["commit", "-q", "-m", "edit"]);
        let to = rev(d.path(), "HEAD").unwrap();
        let mut ch = changes(d.path(), &from, &to).unwrap();
        ch.sort_by(|a, b| a.path.cmp(&b.path));
        let by = |p: &str| ch.iter().find(|c| c.path == p).unwrap().clone();
        let a = by("a.txt");
        assert_eq!(
            (a.status, a.old.as_deref(), a.new.as_deref()),
            ('M', Some("a\n"), Some("a2\n"))
        );
        let n = by("new.txt");
        assert_eq!(
            (n.status, n.old, n.new.as_deref()),
            ('A', None, Some("n\n"))
        );
        let g = by("gone.txt");
        assert_eq!(
            (g.status, g.old.as_deref(), g.new),
            ('D', Some("bye\n"), None)
        );
        let b = by("bin.dat");
        assert_eq!((b.status, b.old, b.new), ('A', None, None));
        assert_eq!(diff_stat(d.path(), &from, &to).unwrap().0, 4);
    }

    #[test]
    fn changes_reports_rename_and_skips_big() {
        let Some(d) = init() else { return };
        write(d.path(), "big.txt", &"x".repeat(1_100_000));
        run(d.path(), &["add", "."]);
        run(d.path(), &["commit", "-q", "-m", "big"]);
        let from = rev(d.path(), "HEAD").unwrap();
        run(d.path(), &["mv", "a.txt", "z.txt"]);
        write(d.path(), "big.txt", &"y".repeat(1_100_000));
        run(d.path(), &["add", "-A"]);
        run(d.path(), &["commit", "-q", "-m", "mv"]);
        let ch = changes(d.path(), &from, "HEAD").unwrap();
        let r = ch.iter().find(|c| c.status == 'R').unwrap();
        assert_eq!(
            (r.path.as_str(), r.old.as_deref(), r.new.as_deref()),
            ("z.txt", Some("a\n"), Some("a\n"))
        );
        let big = ch.iter().find(|c| c.path == "big.txt").unwrap();
        assert_eq!((big.status, &big.old, &big.new), ('M', &None, &None));
        let (files, add, del) = diff_stat(d.path(), &from, "HEAD").unwrap();
        assert_eq!((files, add, del), (2, 1, 1));
    }

    /// Enough files that both pipes to git fill up, plus contents that could
    /// throw off reading the answers: empty, no final newline, the same text
    /// twice, and a path with a newline.
    #[test]
    fn changes_reads_thousands_of_files() {
        let Some(d) = init() else { return };
        let from = rev(d.path(), "HEAD").unwrap();
        for i in 0..2000 {
            write(
                d.path(),
                &format!("f{i}.txt"),
                &format!("file {i}\n").repeat(20),
            );
        }
        write(d.path(), "empty.txt", "");
        write(d.path(), "no-eol.txt", "x\ny");
        write(d.path(), "same1.txt", "same\n");
        write(d.path(), "same2.txt", "same\n");
        write(d.path(), "odd\nname.txt", "odd\n");
        run(d.path(), &["add", "-A"]);
        run(d.path(), &["commit", "-q", "-m", "many"]);
        let ch = changes(d.path(), &from, "HEAD").unwrap();
        assert_eq!(ch.len(), 2005);
        let new = |p: &str| {
            ch.iter()
                .find(|c| c.path == p)
                .unwrap()
                .new
                .clone()
                .unwrap()
        };
        for i in [0, 999, 1999] {
            assert_eq!(new(&format!("f{i}.txt")), format!("file {i}\n").repeat(20));
        }
        assert_eq!(new("empty.txt"), "");
        assert_eq!(new("no-eol.txt"), "x\ny");
        assert_eq!(new("same1.txt"), "same\n");
        assert_eq!(new("same2.txt"), "same\n");
        assert_eq!(new("odd\nname.txt"), "odd\n");
    }

    #[test]
    fn merge_without_checkout_no_ff() {
        let Some(d) = init() else { return };
        with_topic(d.path(), true);
        let old = rev(d.path(), "main").unwrap();
        let new = merge(d.path(), "main", "topic", MergeStyle::NoFf, "T-1: X").unwrap();
        assert_eq!(new, rev(d.path(), "main").unwrap());
        assert_ne!(new, old);
        assert_eq!(parents(d.path(), "main"), 2);
        assert_eq!(
            out(d.path(), &["log", "-1", "--format=%s", "main"]),
            "T-1: X"
        );
        assert!(!d.path().join("b.txt").exists(), "checkout untouched");
        assert!(out(d.path(), &["ls-tree", "--name-only", "main"]).contains("b.txt"));
    }

    #[test]
    fn merge_in_clean_checkout() {
        let Some(d) = init() else { return };
        with_topic(d.path(), false);
        let new = merge(d.path(), "main", "topic", MergeStyle::NoFf, "T-1: X").unwrap();
        assert_eq!(new, rev(d.path(), "main").unwrap());
        assert_eq!(parents(d.path(), "main"), 2);
        assert_eq!(out(d.path(), &["log", "-1", "--format=%s"]), "T-1: X");
        assert!(d.path().join("b.txt").exists());
        assert!(no_merge_head(d.path()));
    }

    const STYLES: [MergeStyle; 3] = [MergeStyle::NoFf, MergeStyle::Squash, MergeStyle::FfOnly];

    /// `topic` commits `file` on top of `main`; for non-ff styles `main` also
    /// gains a commit so the merge is a real one. Checkout ends on `main`.
    fn topic_touching(d: &Path, file: &str, style: MergeStyle) {
        run(d, &["checkout", "-q", "-b", "topic"]);
        commit_file(d, file, "topic\n", "topic work");
        run(d, &["checkout", "-q", "main"]);
        if style != MergeStyle::FfOnly {
            commit_file(d, "c.txt", "c\n", "main work");
        }
    }

    /// Leave `a.txt` modified in the checkout, staged or not.
    fn dirty_a(d: &Path, staged: bool) {
        write(d, "a.txt", "mine\n");
        if staged {
            run(d, &["add", "a.txt"]);
        }
    }

    fn assert_a_still_dirty(d: &Path, staged: bool, ctx: &str) {
        assert_eq!(
            std::fs::read_to_string(d.join("a.txt")).unwrap(),
            "mine\n",
            "{ctx}"
        );
        let (cached, unstaged) = (
            out(d, &["diff", "--cached", "--name-only"]),
            out(d, &["diff", "--name-only"]),
        );
        if staged {
            assert_eq!((cached.as_str(), unstaged.as_str()), ("a.txt", ""), "{ctx}");
        } else {
            assert_eq!((cached.as_str(), unstaged.as_str()), ("", "a.txt"), "{ctx}");
        }
    }

    #[test]
    fn merge_keeps_unrelated_local_changes() {
        for style in STYLES {
            for staged in [false, true] {
                let ctx = format!("{style:?} staged={staged}");
                let Some(d) = init() else { return };
                let d = d.path();
                topic_touching(d, "b.txt", style);
                dirty_a(d, staged);
                let old = rev(d, "main").unwrap();
                let new = merge(d, "main", "topic", style, "T-1: X")
                    .unwrap_or_else(|e| panic!("{ctx}: {e}"));
                assert_eq!(rev(d, "main").unwrap(), new, "{ctx}");
                assert_eq!(rev(d, "HEAD").unwrap(), new, "{ctx}");
                assert_ne!(new, old, "{ctx}");
                match style {
                    MergeStyle::FfOnly => assert_eq!(new, rev(d, "topic").unwrap(), "{ctx}"),
                    MergeStyle::NoFf => assert_eq!(parents(d, &new), 2, "{ctx}"),
                    MergeStyle::Squash => assert_eq!(parents(d, &new), 1, "{ctx}"),
                }
                if style != MergeStyle::FfOnly {
                    assert_eq!(out(d, &["log", "-1", "--format=%s", &new]), "T-1: X");
                }
                // The merge landed in the checkout, without the local edit.
                assert_eq!(std::fs::read_to_string(d.join("b.txt")).unwrap(), "topic\n");
                assert_eq!(out(d, &["show", "main:a.txt"]), "a", "{ctx}");
                assert_a_still_dirty(d, staged, &ctx);
                assert!(no_merge_head(d), "{ctx}");
            }
        }
    }

    #[test]
    fn a_save_that_lands_during_a_clean_checkout_merge_survives() {
        for style in STYLES {
            let Some(d) = init() else { return };
            let d = d.path();
            topic_touching(d, "a.txt", style);
            // Saved after the checkout was seen to be clean.
            dirty_a(d, false);
            let saved = std::fs::read(d.join("a.txt")).unwrap();
            let tip = rev(d, "topic").unwrap();
            let r = merge_in_checkout(d, &tip, style, "m");
            assert_eq!(r, Err(MergeError::Changed), "{style:?}");
            assert_eq!(std::fs::read(d.join("a.txt")).unwrap(), saved, "{style:?}");
        }
    }

    #[test]
    fn merge_refuses_overlapping_local_changes() {
        for style in STYLES {
            for staged in [false, true] {
                let ctx = format!("{style:?} staged={staged}");
                let Some(d) = init() else { return };
                let d = d.path();
                topic_touching(d, "a.txt", style);
                dirty_a(d, staged);
                let old = rev(d, "main").unwrap();
                match merge(d, "main", "topic", style, "m") {
                    Err(e @ MergeError::Clash(..)) => {
                        let MergeError::Clash(p, clashes) = &e else {
                            unreachable!()
                        };
                        assert_eq!(
                            p.canonicalize().unwrap(),
                            d.canonicalize().unwrap(),
                            "{ctx}"
                        );
                        assert_eq!(clash_paths(clashes), vec!["a.txt".to_string()], "{ctx}");
                        assert!(e.to_string().contains("a.txt"), "{ctx}: {e}");
                    }
                    other => panic!("{ctx}: expected a clash, got {other:?}"),
                }
                assert_eq!(rev(d, "main").unwrap(), old, "{ctx}");
                assert_eq!(rev(d, "HEAD").unwrap(), old, "{ctx}");
                assert_a_still_dirty(d, staged, &ctx);
                assert!(no_merge_head(d), "{ctx}");
            }
        }
    }

    #[test]
    fn merge_refuses_untracked_file_it_would_overwrite() {
        for style in STYLES {
            for also_tracked in [false, true] {
                let ctx = format!("{style:?} also_tracked={also_tracked}");
                let Some(d) = init() else { return };
                let d = d.path();
                topic_touching(d, "b.txt", style);
                write(d, "b.txt", "untracked\n");
                if also_tracked {
                    dirty_a(d, false);
                }
                let old = rev(d, "main").unwrap();
                match merge(d, "main", "topic", style, "m") {
                    Err(MergeError::Clash(_, clashes)) => {
                        assert_eq!(clash_paths(&clashes), vec!["b.txt".to_string()], "{ctx}")
                    }
                    other => panic!("{ctx}: expected a clash, got {other:?}"),
                }
                assert_eq!(rev(d, "main").unwrap(), old, "{ctx}");
                assert_eq!(
                    std::fs::read_to_string(d.join("b.txt")).unwrap(),
                    "untracked\n",
                    "{ctx}"
                );
                if also_tracked {
                    assert_a_still_dirty(d, false, &ctx);
                }
            }
        }
    }

    #[test]
    fn dirty_checkout_reports_base_moved_when_head_is_not_old() {
        let Some(d) = init() else { return };
        let d = d.path();
        topic_touching(d, "b.txt", MergeStyle::NoFf);
        let stale = rev(d, "main~1").unwrap();
        let tip = rev(d, "topic").unwrap();
        dirty_a(d, false);
        let head = rev(d, "HEAD").unwrap();
        let r = merge_around_local_changes(d, "main", &stale, &tip, MergeStyle::NoFf, "m", None);
        match r {
            Err(MergeError::Other(m)) => assert!(m.contains("main moved"), "{m}"),
            other => panic!("expected base moved, got {other:?}"),
        }
        assert_eq!(rev(d, "HEAD").unwrap(), head);
        assert_a_still_dirty(d, false, "moved");
    }

    #[test]
    fn dirty_checkout_conflict_leaves_everything() {
        let Some(d) = init() else { return };
        let d = d.path();
        conflict_setup(d, false);
        write(d, "z.txt", "z\n");
        run(d, &["add", "z.txt"]);
        let old = rev(d, "main").unwrap();
        assert_eq!(
            merge(d, "main", "topic", MergeStyle::NoFf, "m"),
            Err(MergeError::Conflict(vec!["a.txt".into()]))
        );
        assert_eq!(rev(d, "main").unwrap(), old);
        assert_eq!(out(d, &["status", "--porcelain"]), "A  z.txt");
    }

    #[test]
    fn merge_ignores_untracked_in_checkout() {
        let Some(d) = init() else { return };
        with_topic(d.path(), false);
        write(d.path(), "scratch.log", "not tracked\n");
        let new = merge(d.path(), "main", "topic", MergeStyle::NoFf, "T-1: X").unwrap();
        assert_eq!(rev(d.path(), "main").unwrap(), new);
        assert_eq!(parents(d.path(), "main"), 2);
        assert!(d.path().join("scratch.log").exists());
    }

    #[test]
    fn failed_checkout_merge_never_resets_to_a_stale_sha() {
        let Some(d) = init() else { return };
        conflict_setup(d.path(), false);
        let head = rev(d.path(), "main").unwrap();
        let r = merge_in_checkout(d.path(), "topic", MergeStyle::NoFf, "m");
        assert_eq!(r, Err(MergeError::Conflict(vec!["a.txt".into()])));
        assert_eq!(rev(d.path(), "main").unwrap(), head, "base kept its commit");
        assert!(no_merge_head(d.path()));
    }

    fn conflict_setup(d: &Path, detach_main: bool) {
        run(d, &["checkout", "-q", "-b", "topic"]);
        commit_file(d, "a.txt", "topic\n", "topic edit");
        run(d, &["checkout", "-q", "main"]);
        commit_file(d, "a.txt", "main\n", "main edit");
        if detach_main {
            run(d, &["checkout", "-q", "-b", "other"]);
        }
    }

    /// The status and index of a checkout, to show nothing was left behind.
    fn untouched(d: &Path, head: &str, ctx: &str) {
        assert_eq!(rev(d, "HEAD").unwrap(), head, "{ctx}");
        assert_eq!(out(d, &["status", "--porcelain"]), "", "{ctx}");
        assert!(no_merge_head(d), "{ctx}");
    }

    #[test]
    fn a_lock_stops_the_merge_before_it_starts() {
        for lock in ["index.lock", "HEAD.lock", "refs/heads/main.lock"] {
            for style in STYLES {
                let Some(d) = init() else { return };
                let d = d.path();
                topic_touching(d, "b.txt", style);
                let head = rev(d, "HEAD").unwrap();
                let file = d.join(".git").join(lock);
                std::fs::write(&file, "").unwrap();
                let ctx = format!("{lock} {style:?}");
                match merge_once(d, "main", "topic", style, "m", None) {
                    Err(MergeError::Locked(p)) => assert!(p.ends_with(lock), "{ctx}: {p:?}"),
                    other => panic!("{ctx}: {other:?}"),
                }
                assert!(file.exists(), "{ctx}");
                untouched(d, &head, &ctx);
            }
        }
    }

    /// The lock appears after the merge has started.
    #[test]
    fn a_lock_met_midway_leaves_nothing_half_merged() {
        for lock in ["index.lock", "HEAD.lock", "refs/heads/main.lock"] {
            for style in STYLES {
                for dirty in [false, true] {
                    let Some(d) = init() else { return };
                    let d = d.path();
                    commit_file(d, "keep.txt", "k\n", "keep");
                    topic_touching(d, "b.txt", style);
                    if dirty {
                        write(d, "keep.txt", "mine\n");
                        run(d, &["add", "keep.txt"]);
                        write(d, "a.txt", "mine too\n");
                    }
                    let head = rev(d, "HEAD").unwrap();
                    let tip = rev(d, "topic").unwrap();
                    let status = out(d, &["status", "--porcelain"]);
                    let file = d.join(".git").join(lock);
                    std::fs::write(&file, "").unwrap();
                    let ctx = format!("{lock} {style:?} dirty={dirty}");
                    let r = if dirty {
                        merge_around_local_changes(d, "main", &head, &tip, style, "m", None)
                    } else {
                        merge_in_checkout(d, &tip, style, "m").map(|sha| (sha, None))
                    };
                    assert!(matches!(r, Err(MergeError::Locked(_))), "{ctx}: {r:?}");
                    assert!(file.exists(), "{ctx}");
                    std::fs::remove_file(&file).unwrap();
                    // The next try undoes whatever the lock kept it from undoing.
                    assert!(settle(d).is_ok(), "{ctx}");
                    assert_eq!(rev(d, "HEAD").unwrap(), head, "{ctx}");
                    assert_eq!(out(d, &["status", "--porcelain"]), status, "{ctx}");
                    assert!(no_merge_head(d), "{ctx}");
                }
            }
        }
    }

    #[test]
    fn uncommitted_stat_leaves_the_index_alone() {
        let Some(d) = init() else { return };
        let d = d.path();
        // Same content, new mtime: what makes `git diff` rewrite the index.
        let earlier = std::time::SystemTime::now() - Duration::from_secs(100);
        let file = std::fs::File::options()
            .write(true)
            .open(d.join("a.txt"))
            .unwrap();
        file.set_modified(earlier).unwrap();
        let index = d.join(".git/index");
        let stamp = || std::fs::metadata(&index).unwrap().modified().unwrap();
        let before = stamp();
        assert_eq!(uncommitted_stat(d).unwrap(), (0, 0, 0));
        assert_eq!(stamp(), before);
    }

    #[test]
    fn catch_up_and_worktree_merges_report_a_lock() {
        let Some(d) = init() else { return };
        let d = d.path();
        with_topic(d, false);
        commit_file(d, "c.txt", "c\n", "moved");
        run(d, &["checkout", "-q", "topic"]);
        let head = rev(d, "HEAD").unwrap();
        let file = d.join(".git/index.lock");
        std::fs::write(&file, "").unwrap();
        let main = rev(d, "main").unwrap();
        let r = catch_up_once(d, "topic", "main", &main).unwrap();
        assert!(matches!(r, CatchUp::Locked(_)), "{r:?}");
        let r = merge_into_worktree_once(d, "topic", "main", "m").unwrap();
        assert!(matches!(r, WorktreeMerge::Locked(_)), "{r:?}");
        assert!(file.exists());
        untouched(d, &head, "locked");
    }

    #[test]
    fn merge_conflict_reports_paths_and_leaves_base() {
        for style in [MergeStyle::NoFf, MergeStyle::Squash] {
            for detach in [false, true] {
                let Some(d) = init() else { return };
                conflict_setup(d.path(), detach);
                let old = rev(d.path(), "main").unwrap();
                let r = merge(d.path(), "main", "topic", style, "m");
                assert_eq!(
                    r,
                    Err(MergeError::Conflict(vec!["a.txt".into()])),
                    "{style:?} detach={detach}"
                );
                assert_eq!(rev(d.path(), "main").unwrap(), old);
                assert!(no_merge_head(d.path()));
                assert!(
                    out(d.path(), &["status", "--porcelain"]).is_empty(),
                    "{style:?} clean"
                );
            }
        }
    }

    #[test]
    fn squash_has_one_parent() {
        for detach in [false, true] {
            let Some(d) = init() else { return };
            with_topic(d.path(), detach);
            let new = merge(d.path(), "main", "topic", MergeStyle::Squash, "T-1: X").unwrap();
            assert_eq!(new, rev(d.path(), "main").unwrap());
            assert_eq!(parents(d.path(), "main"), 1);
            assert_eq!(
                out(d.path(), &["log", "-1", "--format=%s", "main"]),
                "T-1: X"
            );
            assert!(out(d.path(), &["ls-tree", "--name-only", "main"]).contains("b.txt"));
        }
    }

    #[test]
    fn ff_only_fast_forwards_or_errors() {
        for detach in [false, true] {
            let Some(d) = init() else { return };
            with_topic(d.path(), detach);
            let tip = rev(d.path(), "topic").unwrap();
            assert_eq!(
                merge(d.path(), "main", "topic", MergeStyle::FfOnly, "m").unwrap(),
                tip
            );
            assert_eq!(rev(d.path(), "main").unwrap(), tip);
        }
        let Some(d) = init() else { return };
        conflict_setup(d.path(), true);
        run(d.path(), &["checkout", "-q", "-b", "side", "main~1"]);
        commit_file(d.path(), "s.txt", "s\n", "side");
        run(d.path(), &["checkout", "-q", "other"]);
        let old = rev(d.path(), "main").unwrap();
        assert!(matches!(
            merge(d.path(), "main", "side", MergeStyle::FfOnly, "m"),
            Err(MergeError::Other(_))
        ));
        assert_eq!(rev(d.path(), "main").unwrap(), old);
    }

    #[test]
    fn merge_already_merged_is_noop() {
        let Some(d) = init() else { return };
        run(d.path(), &["branch", "same"]);
        let old = rev(d.path(), "main").unwrap();
        assert_eq!(
            merge(d.path(), "main", "same", MergeStyle::NoFf, "m").unwrap(),
            old
        );
        assert_eq!(rev(d.path(), "main").unwrap(), old);
    }

    #[test]
    fn delete_branch_removes_it() {
        let Some(d) = init() else { return };
        run(d.path(), &["branch", "gone"]);
        delete_branch(d.path(), "gone").unwrap();
        assert!(out(d.path(), &["branch", "--list", "gone"]).is_empty());
        assert!(delete_branch(d.path(), "gone").is_err());
    }

    /// Identity + no signing/hooks, so commits work on any machine.
    const TEST_CFG: &[&str] = &[
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@t",
        "-c",
        "commit.gpgsign=false",
        "-c",
        "core.hooksPath=/dev/null",
    ];

    #[test]
    fn init_repo_creates_main_with_initial_commit() {
        if !have_git() {
            return;
        }
        let d = tempfile::tempdir().unwrap();
        write(d.path(), "a.txt", "a");
        write(d.path(), "sub/b.txt", "b");
        write(d.path(), ".gitignore", "secret.txt\n");
        write(d.path(), "secret.txt", "s");
        init_repo_with(d.path(), TEST_CFG).unwrap();
        assert_eq!(current_branch(d.path()).as_deref(), Some("main"));
        assert_eq!(out(d.path(), &["log", "--format=%s"]), "Initial commit");
        let files = out(d.path(), &["ls-tree", "-r", "--name-only", "HEAD"]);
        assert!(files.contains("a.txt") && files.contains("sub/b.txt"));
        assert!(!files.contains("secret.txt"));
    }

    #[test]
    fn init_repo_empty_dir_makes_empty_commit() {
        if !have_git() {
            return;
        }
        let d = tempfile::tempdir().unwrap();
        init_repo_with(d.path(), TEST_CFG).unwrap();
        assert_eq!(out(d.path(), &["rev-list", "--count", "HEAD"]), "1");
        assert_eq!(current_branch(d.path()).as_deref(), Some("main"));
    }

    #[test]
    fn init_repo_refuses_inside_existing_repo() {
        let Some(d) = init() else { return };
        let sub = d.path().join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        assert!(init_repo_with(&sub, TEST_CFG).is_err());
        assert!(init_repo_with(d.path(), TEST_CFG).is_err());
        assert!(!sub.join(".git").exists());
        assert!(init_repo_with(&d.path().join("missing"), TEST_CFG).is_err());
    }

    #[test]
    fn init_repo_failure_leaves_no_git_dir() {
        if !have_git() {
            return;
        }
        let d = tempfile::tempdir().unwrap();
        write(d.path(), "a.txt", "a");
        // A failing pre-commit hook makes the commit fail deterministically.
        let hooks = tempfile::tempdir().unwrap();
        let hook = hooks.path().join("pre-commit");
        hmux_test_util::write_executable(&hook, "#!/bin/sh\necho nope >&2\nexit 1\n");
        let hp = format!("core.hooksPath={}", hooks.path().display());
        let err = init_repo_with(
            d.path(),
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
                "-c",
                &hp,
            ],
        )
        .unwrap_err();
        assert!(format!("{err:#}").contains("nope"), "{err:#}");
        assert!(!d.path().join(".git").exists());
        assert!(d.path().join("a.txt").exists());
    }

    /// Epic checkout on `epic` plus a `sub` branch (cut from the same commit)
    /// adding `file` with `body`.
    fn epic_and_sub(d: &Path, file: &str, body: &str) {
        run(d, &["checkout", "-q", "-b", "epic"]);
        run(d, &["checkout", "-q", "-b", "sub"]);
        commit_file(d, file, body, "sub work");
        run(d, &["checkout", "-q", "epic"]);
    }

    #[test]
    fn merge_into_worktree_merges_clean() {
        let Some(d) = init() else { return };
        epic_and_sub(d.path(), "b.txt", "b\n");
        let m = merge_into_worktree(d.path(), "epic", "sub", "Merge sub").unwrap();
        let WorktreeMerge::Merged(tip) = m else {
            panic!("{m:?}")
        };
        assert_eq!(tip, out(d.path(), &["rev-parse", "HEAD"]));
        assert!(d.path().join("b.txt").exists());
        assert!(merge_completed(d.path(), "epic", "sub").unwrap());
    }

    #[test]
    fn merge_into_worktree_leaves_conflict_in_progress() {
        let Some(d) = init() else { return };
        epic_and_sub(d.path(), "a.txt", "sub\n");
        commit_file(d.path(), "a.txt", "epic\n", "epic edit");
        let m = merge_into_worktree(d.path(), "epic", "sub", "Merge sub").unwrap();
        assert_eq!(m, WorktreeMerge::Conflicts(vec!["a.txt".into()]));
        // The merge is left for the lead to resolve.
        assert!(!no_merge_head(d.path()));
        assert!(!merge_completed(d.path(), "epic", "sub").unwrap());
    }

    #[test]
    fn merge_into_worktree_refuses_dirty() {
        let Some(d) = init() else { return };
        epic_and_sub(d.path(), "b.txt", "b\n");
        write(d.path(), "a.txt", "edited\n");
        let before = out(d.path(), &["rev-parse", "HEAD"]);
        let m = merge_into_worktree(d.path(), "epic", "sub", "Merge sub").unwrap();
        assert_eq!(m, WorktreeMerge::Dirty(vec!["a.txt".into()]));
        assert_eq!(out(d.path(), &["rev-parse", "HEAD"]), before);
        assert_eq!(
            std::fs::read_to_string(d.path().join("a.txt")).unwrap(),
            "edited\n"
        );
        assert!(no_merge_head(d.path()));
    }

    #[test]
    fn merge_into_worktree_refuses_another_branch() {
        let Some(d) = init() else { return };
        epic_and_sub(d.path(), "b.txt", "b\n");
        run(d.path(), &["checkout", "-q", "-b", "scratch"]);
        let before = out(d.path(), &["rev-parse", "HEAD"]);
        let m = merge_into_worktree(d.path(), "epic", "sub", "Merge sub").unwrap();
        assert_eq!(m, WorktreeMerge::WrongBranch("scratch".into()));
        assert_eq!(out(d.path(), &["rev-parse", "HEAD"]), before);
        assert!(!d.path().join("b.txt").exists(), "nothing merged");
        assert!(no_merge_head(d.path()));
        // Detached too.
        run(d.path(), &["checkout", "-q", "--detach"]);
        let m = merge_into_worktree(d.path(), "epic", "sub", "Merge sub").unwrap();
        assert_eq!(m, WorktreeMerge::WrongBranch("a detached HEAD".into()));
    }

    #[test]
    fn merge_pending_reports_another_branch() {
        let Some(d) = init() else { return };
        epic_and_sub(d.path(), "b.txt", "b\n");
        merge_into_worktree(d.path(), "epic", "sub", "Merge sub").unwrap();
        assert!(merge_completed(d.path(), "epic", "sub").unwrap());
        // The merge happened, but on a scratch branch: not complete.
        run(d.path(), &["checkout", "-q", "-b", "scratch"]);
        let left = merge_pending(d.path(), "epic", "sub").unwrap().unwrap();
        assert!(
            left.contains("scratch") && left.contains("switch back to epic"),
            "{left}"
        );
    }

    #[test]
    fn merge_completed_after_resolve() {
        let Some(d) = init() else { return };
        epic_and_sub(d.path(), "a.txt", "sub\n");
        commit_file(d.path(), "a.txt", "epic\n", "epic edit");
        merge_into_worktree(d.path(), "epic", "sub", "Merge sub").unwrap();
        assert!(!merge_completed(d.path(), "epic", "sub").unwrap());
        write(d.path(), "a.txt", "resolved\n");
        run(d.path(), &["add", "a.txt"]);
        // Resolved but not yet committed: still in progress.
        assert!(!merge_completed(d.path(), "epic", "sub").unwrap());
        run(d.path(), &["commit", "-q", "--no-edit"]);
        assert!(merge_completed(d.path(), "epic", "sub").unwrap());
        // A branch the epic never merged is not complete.
        run(d.path(), &["branch", "other", "main"]);
        run(d.path(), &["checkout", "-q", "other"]);
        commit_file(d.path(), "c.txt", "c\n", "c");
        run(d.path(), &["checkout", "-q", "epic"]);
        assert!(!merge_completed(d.path(), "epic", "other").unwrap());
    }

    #[test]
    fn only_catch_ups_since_sees_anyone_elses_commit() {
        let Some(d) = init() else { return };
        let d = d.path();
        run(d, &["checkout", "-q", "-b", "topic"]);
        commit_file(d, "b.txt", "b\n", "work");
        let checked = out(d, &["rev-parse", "HEAD"]);
        let tip = || out(d, &["rev-parse", "topic"]);
        let only = || only_catch_ups_since(d, &tip(), &checked, "main");
        assert!(only(), "the same commit");
        for name in ["one.txt", "two.txt"] {
            run(d, &["checkout", "-q", "main"]);
            commit_file(d, name, "m\n", "base side");
            run(d, &["checkout", "-q", "topic"]);
            run(d, &["merge", "-q", "--no-edit", "main"]);
            assert!(only(), "catch-up with {name}");
        }
        let caught_up = tip();
        commit_file(d, "c.txt", "c\n", "more work");
        assert!(!only(), "an ordinary commit on the line");
        assert!(
            !only_catch_ups_since(d, &checked, &caught_up, "main"),
            "not an ancestor"
        );
        assert!(!only_catch_ups_since(d, &tip(), "nope", "main"));
    }

    fn tip(d: &Path, r: &str) -> String {
        out(d, &["rev-parse", r])
    }

    #[test]
    fn is_merged_sees_a_merge_a_fast_forward_and_a_squash() {
        for how in [
            &["merge", "--no-ff"][..],
            &["merge", "--ff-only"],
            &["merge", "--squash"],
        ] {
            let Some(d) = init() else { return };
            let d = d.path();
            with_topic(d, false);
            let work = tip(d, "topic");
            assert!(!is_merged(d, "main", &work), "{how:?}: before");
            let mut args = how.to_vec();
            args.extend(["-q", "topic"]);
            run(d, &args);
            if how[1] == "--squash" {
                run(d, &["commit", "-q", "-m", "squashed"]);
                commit_file(d, "c.txt", "c\n", "later work");
            }
            assert!(is_merged(d, "main", &work), "{how:?}");
            assert_eq!(branch_tips(d).unwrap()["topic"], work);
        }
    }

    #[test]
    fn is_merged_is_false_for_open_and_for_empty_commits() {
        let Some(d) = init() else { return };
        let d = d.path();
        with_topic(d, false);
        commit_file(d, "c.txt", "c\n", "main moves");
        assert!(!is_merged(d, "main", &tip(d, "topic")));
        run(d, &["checkout", "-q", "-b", "empty"]);
        run(d, &["commit", "-q", "--allow-empty", "-m", "nothing"]);
        run(d, &["checkout", "-q", "main"]);
        commit_file(d, "e.txt", "e\n", "main moves again");
        assert!(!is_merged(d, "main", &tip(d, "empty")));
    }

    #[test]
    fn is_merged_is_false_for_a_missing_commit() {
        let Some(d) = init() else { return };
        assert!(!is_merged(d.path(), "main", &"1".repeat(40)));
    }

    #[test]
    fn commit_entry_only_after_a_commit() {
        let Some(d) = init() else { return };
        let d = d.path();
        run(d, &["checkout", "-q", "-b", "fresh"]);
        assert!(!has_commit_entry(d, "fresh"));
        commit_file(d, "b.txt", "b\n", "work");
        assert!(has_commit_entry(d, "fresh"));
        assert!(!has_commit_entry(d, "nope"));
    }

    #[test]
    fn merged_by_name_finds_only_that_branch() {
        let Some(d) = init() else { return };
        let d = d.path();
        let start = tip(d, "main");
        with_topic(d, false);
        run(d, &["merge", "-q", "--no-ff", "--no-edit", "topic"]);
        assert!(merged_by_name(d, "main", "topic", &start));
        assert!(!merged_by_name(d, "main", "top", &start));
        assert!(!merged_by_name(d, "main", "topic", &tip(d, "main")));
    }
}
