//! Git panel backend for a project's main checkout: status, unpushed log,
//! file diffs, and the only two writes (commit the checked files, push).
//! Every function shells out to `git -C <dir> …` with a timeout, never
//! forces, never panics, and returns git's own message on failure.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::Serialize;

const TIMEOUT: Duration = Duration::from_secs(30);
const PUSH_TIMEOUT: Duration = Duration::from_secs(120);
/// Largest file `file_diff` returns inline.
const MAX_BLOB: usize = 1_000_000;

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum FileStatus {
    Modified,
    Added,
    Deleted,
    Renamed,
    Untracked,
    Conflicted,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FileEntryDto {
    pub path: String,
    pub dir: String,
    pub name: String,
    pub status: FileStatus,
    pub added: Option<u32>,
    pub removed: Option<u32>,
    pub tracked: bool,
    /// Old path of a staged rename.
    pub orig_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct GitStatusDto {
    pub branch: String,
    pub detached: bool,
    /// The branch's configured upstream (`origin/master`), if any.
    pub upstream: Option<String>,
    /// What ahead/behind were measured against: the upstream, else the
    /// default-branch fallback.
    pub base: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub files: Vec<FileEntryDto>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CommitDto {
    pub hash: String,
    pub short: String,
    pub subject: String,
    pub author: String,
    pub time_secs: i64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FileDiffDto {
    pub old_text: Option<String>,
    pub new_text: Option<String>,
    pub binary: bool,
    pub too_large: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PushResult {
    pub pushed: u32,
    pub upstream: String,
}

/// Run `f` while holding the workspace's write lock, so a commit and a push
/// for the same workspace never overlap.
pub fn with_write_lock<T>(workspace: &str, f: impl FnOnce() -> T) -> T {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex, OnceLock};
    static LOCKS: OnceLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> = OnceLock::new();
    let lock = {
        let mut m = LOCKS
            .get_or_init(Default::default)
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        m.entry(workspace.to_string()).or_default().clone()
    };
    let _g = lock.lock().unwrap_or_else(|e| e.into_inner());
    f()
}

pub(crate) struct Out {
    pub(crate) ok: bool,
    stdout: Vec<u8>,
    stderr: String,
}

impl Out {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }
    /// Git's message for a failure: stderr, else stdout.
    pub(crate) fn message(&self) -> String {
        let e = self.stderr.trim();
        if e.is_empty() {
            self.text().trim().to_string()
        } else if self.stdout.is_empty() {
            e.to_string()
        } else {
            format!("{e}\n{}", self.text().trim())
        }
    }
}

fn drain<R: Read + Send + 'static>(r: Option<R>) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut r) = r {
            let _ = r.read_to_end(&mut buf);
        }
        buf
    })
}

/// Run git in `dir`; `Err` for spawn failure or timeout (child killed).
fn run(dir: &Path, args: &[&str], timeout: Duration) -> Result<Out, String> {
    run_env(dir, args, &[], timeout)
}

const HALF_MADE_PAUSES_MS: [u64; 6] = [50, 100, 200, 400, 800, 1600];

/// [`run_env`] for a fetch or push, tried again while it meets a half-made
/// worktree. `git worktree add` first writes an all-zero id to the new
/// worktree's `HEAD`, and a fetch or push that checks all refs at that moment
/// fails with `bad object worktrees/<name>/HEAD`. A failed one moves no ref,
/// so it is safe to run again. No lock is used: a fetch can take two minutes,
/// and worktrees are also made outside this process.
pub(crate) fn run_transport(
    dir: &Path,
    args: &[&str],
    env: &[(&str, &str)],
    timeout: Duration,
) -> Result<Out, String> {
    let mut pauses = HALF_MADE_PAUSES_MS.iter();
    loop {
        let out = run_env(dir, args, env, timeout)?;
        if out.ok || !out.message().contains("bad object worktrees/") {
            return Ok(out);
        }
        let Some(&ms) = pauses.next() else {
            return Ok(out);
        };
        std::thread::sleep(Duration::from_millis(ms));
    }
}

/// [`run`] with more environment.
pub(crate) fn run_env(
    dir: &Path,
    args: &[&str],
    env: &[(&str, &str)],
    timeout: Duration,
) -> Result<Out, String> {
    let mut child = Command::new("git")
        .arg("-C")
        .arg(dir)
        // Reads (status, diff) must not take `index.lock` just to refresh the
        // index: a ticket's merge in the same checkout would meet it.
        .args(["-c", "diff.autoRefreshIndex=false"])
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .envs(env.iter().copied())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("could not run git: {e}"))?;
    let so = drain(child.stdout.take());
    let se = drain(child.stderr.take());
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                let name = args.iter().find(|a| !a.starts_with('-')).unwrap_or(&"");
                return Err(format!("git {name} timed out after {}s", timeout.as_secs()));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(e) => return Err(format!("git failed: {e}")),
        }
    };
    Ok(Out {
        ok: status.success(),
        stdout: so.join().unwrap_or_default(),
        stderr: String::from_utf8_lossy(&se.join().unwrap_or_default()).into_owned(),
    })
}

/// Run and require success, returning stdout.
fn ok(dir: &Path, args: &[&str]) -> Result<String, String> {
    let o = run(dir, args, TIMEOUT)?;
    if o.ok {
        Ok(o.text())
    } else {
        Err(o.message())
    }
}

/// Repo top-level; `None` when not a work tree or git is missing.
fn root(dir: &Path) -> Option<PathBuf> {
    let o = run(dir, &["rev-parse", "--show-toplevel"], TIMEOUT).ok()?;
    if !o.ok {
        return None;
    }
    let s = o.text().trim().to_string();
    (!s.is_empty()).then(|| PathBuf::from(s))
}

fn has_commits(dir: &Path) -> bool {
    run(dir, &["rev-parse", "--verify", "--quiet", "HEAD"], TIMEOUT)
        .map(|o| o.ok)
        .unwrap_or(false)
}

fn ref_exists(dir: &Path, r: &str) -> bool {
    run(dir, &["rev-parse", "--verify", "--quiet", r], TIMEOUT)
        .map(|o| o.ok)
        .unwrap_or(false)
}

/// Default-branch fallback when the branch has no upstream.
fn fallback_base(dir: &Path, branch: &str) -> Option<String> {
    if let Ok(o) = run(
        dir,
        &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"],
        TIMEOUT,
    ) {
        let s = o.text().trim().to_string();
        if o.ok && !s.is_empty() {
            let short = s.strip_prefix("origin/").unwrap_or(&s);
            return (short != branch && ref_exists(dir, &s)).then_some(s);
        }
    }
    ["main", "master"]
        .into_iter()
        .find(|b| *b != branch && ref_exists(dir, &format!("refs/heads/{b}")))
        .map(String::from)
}

fn split_path(path: &str) -> (String, String) {
    match path.rsplit_once('/') {
        Some((d, n)) => (d.to_string(), n.to_string()),
        None => (String::new(), path.to_string()),
    }
}

fn entry(path: &str, status: FileStatus, tracked: bool, orig: Option<String>) -> FileEntryDto {
    let (dir, name) = split_path(path);
    FileEntryDto {
        path: path.to_string(),
        dir,
        name,
        status,
        added: None,
        removed: None,
        tracked,
        orig_path: orig,
    }
}

fn letter_status(c: char) -> FileStatus {
    match c {
        'A' | 'C' => FileStatus::Added,
        'D' => FileStatus::Deleted,
        'R' => FileStatus::Renamed,
        _ => FileStatus::Modified,
    }
}

/// Parse `git status --porcelain=v2 --branch -z`.
type Parsed = (
    String,
    bool,
    Option<String>,
    Option<(u32, u32)>,
    Vec<FileEntryDto>,
);

fn parse_status(text: &str) -> Parsed {
    let mut head = String::new();
    let mut oid = String::new();
    let mut upstream = None;
    let mut ab = None;
    let mut files = Vec::new();
    let mut parts = text.split('\0');
    while let Some(rec) = parts.next() {
        if rec.is_empty() {
            continue;
        }
        if let Some(h) = rec.strip_prefix("# ") {
            if let Some(v) = h.strip_prefix("branch.head ") {
                head = v.to_string();
            } else if let Some(v) = h.strip_prefix("branch.oid ") {
                oid = v.to_string();
            } else if let Some(v) = h.strip_prefix("branch.upstream ") {
                upstream = Some(v.to_string());
            } else if let Some(v) = h.strip_prefix("branch.ab ") {
                let mut it = v.split(' ');
                let a = it
                    .next()
                    .and_then(|s| s.trim_start_matches('+').parse().ok());
                let b = it
                    .next()
                    .and_then(|s| s.trim_start_matches('-').parse().ok());
                if let (Some(a), Some(b)) = (a, b) {
                    ab = Some((a, b));
                }
            }
            continue;
        }
        let kind = rec.chars().next().unwrap_or(' ');
        match kind {
            '1' => {
                let f: Vec<&str> = rec.splitn(9, ' ').collect();
                if f.len() == 9 {
                    let xy: Vec<char> = f[1].chars().collect();
                    let c = if xy[0] != '.' { xy[0] } else { xy[1] };
                    files.push(entry(f[8], letter_status(c), true, None));
                }
            }
            '2' => {
                let f: Vec<&str> = rec.splitn(10, ' ').collect();
                let orig = parts.next().map(String::from);
                if f.len() == 10 {
                    files.push(entry(f[9], FileStatus::Renamed, true, orig));
                }
            }
            'u' => {
                let f: Vec<&str> = rec.splitn(11, ' ').collect();
                if f.len() == 11 {
                    files.push(entry(f[10], FileStatus::Conflicted, true, None));
                }
            }
            '?' => {
                if let Some(p) = rec.strip_prefix("? ") {
                    files.push(entry(p, FileStatus::Untracked, false, None));
                }
            }
            _ => {}
        }
    }
    let detached = head == "(detached)";
    let branch = if detached {
        let short: String = oid.chars().take(7).collect();
        format!("HEAD detached at {short}")
    } else {
        head
    };
    (branch, detached, upstream, ab, files)
}

/// `+N −N` per path from `git diff --numstat -z HEAD`; binary → no entry.
fn parse_numstat(text: &str) -> Vec<(String, u32, u32)> {
    let mut out = Vec::new();
    let mut parts = text.split('\0');
    while let Some(rec) = parts.next() {
        if rec.is_empty() {
            continue;
        }
        let mut f = rec.splitn(3, '\t');
        let (Some(a), Some(r), Some(p)) = (f.next(), f.next(), f.next()) else {
            continue;
        };
        let path = if p.is_empty() {
            // rename: old and new paths follow as their own records
            let _old = parts.next();
            parts.next().unwrap_or("").to_string()
        } else {
            p.to_string()
        };
        if let (Ok(a), Ok(r)) = (a.parse(), r.parse()) {
            out.push((path, a, r));
        }
    }
    out
}

/// Current status of the repo containing `dir`; `None` when not a repo.
pub fn status(dir: &Path) -> Result<Option<GitStatusDto>, String> {
    let Some(dir) = root(dir) else {
        return Ok(None);
    };
    let dir = dir.as_path();
    let raw = ok(
        dir,
        &[
            "status",
            "--porcelain=v2",
            "--branch",
            "-z",
            "--untracked-files=all",
        ],
    )?;
    let (branch, detached, upstream, ab, mut files) = parse_status(&raw);
    let commits = has_commits(dir);
    if commits {
        if let Ok(n) = ok(dir, &["diff", "--numstat", "-z", "HEAD"]) {
            for (p, a, r) in parse_numstat(&n) {
                if let Some(f) = files.iter_mut().find(|f| f.tracked && f.path == p) {
                    f.added = Some(a);
                    f.removed = Some(r);
                }
            }
        }
    }
    let (mut base, mut ahead, mut behind) = (None, 0, 0);
    if let Some(u) = &upstream {
        base = Some(u.clone());
        (ahead, behind) = ab.unwrap_or((0, 0));
    } else if commits && !detached {
        if let Some(b) = fallback_base(dir, &branch) {
            let range = format!("{b}...HEAD");
            if let Ok(s) = ok(dir, &["rev-list", "--left-right", "--count", &range]) {
                let mut it = s.split_whitespace();
                behind = it.next().and_then(|v| v.parse().ok()).unwrap_or(0);
                ahead = it.next().and_then(|v| v.parse().ok()).unwrap_or(0);
                base = Some(b);
            }
        }
    }
    Ok(Some(GitStatusDto {
        branch,
        detached,
        upstream,
        base,
        ahead,
        behind,
        files,
    }))
}

/// Commits ahead of the base (newest first, at most `limit`) plus the total.
pub fn log_ahead(dir: &Path, limit: u32) -> Result<(Vec<CommitDto>, u32), String> {
    let Some(st) = status(dir)? else {
        return Ok((Vec::new(), 0));
    };
    let (Some(base), Some(dir)) = (st.base, root(dir)) else {
        return Ok((Vec::new(), 0));
    };
    log_range(dir.as_path(), &format!("{base}..HEAD"), limit)
}

/// The checked-out branch's whole history (newest first, at most `limit`)
/// plus the total: the Git pane's History tab.
pub fn log_branch(dir: &Path, limit: u32) -> Result<(Vec<CommitDto>, u32), String> {
    let Some(dir) = root(dir) else {
        return Ok((Vec::new(), 0));
    };
    if !has_commits(dir.as_path()) {
        return Ok((Vec::new(), 0));
    }
    log_range(dir.as_path(), "HEAD", limit)
}

fn log_range(dir: &Path, range: &str, limit: u32) -> Result<(Vec<CommitDto>, u32), String> {
    let range = range.to_string();
    let total: u32 = ok(dir, &["rev-list", "--count", &range])?
        .trim()
        .parse()
        .unwrap_or(0);
    let n = format!("-n{limit}");
    let raw = ok(
        dir,
        &[
            "log",
            &n,
            "--format=%H%x1f%h%x1f%s%x1f%an%x1f%ct%x1e",
            &range,
        ],
    )?;
    let commits = raw
        .split('\x1e')
        .filter_map(|rec| {
            let f: Vec<&str> = rec.trim_start_matches('\n').split('\x1f').collect();
            (f.len() == 5).then(|| CommitDto {
                hash: f[0].to_string(),
                short: f[1].to_string(),
                subject: f[2].to_string(),
                author: f[3].to_string(),
                time_secs: f[4].trim().parse().unwrap_or(0),
            })
        })
        .collect();
    Ok((commits, total))
}

/// A commit in the all-branches graph: parents for the lanes, and the
/// branches and tags that point at it.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct GraphCommitDto {
    pub hash: String,
    pub short: String,
    pub parents: Vec<String>,
    pub subject: String,
    pub author: String,
    pub time_secs: i64,
    /// Branch names (`master`, `origin/master`) at this commit.
    pub refs: Vec<String>,
    pub tags: Vec<String>,
    /// HEAD points here.
    pub head: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BranchDto {
    /// Short name: `master`, `hmux/t-35-x`, `origin/master`.
    pub name: String,
    pub hash: String,
    pub remote: bool,
    pub current: bool,
    pub upstream: Option<String>,
    /// Local branches: against the default branch (the default branch
    /// itself: against its upstream). Remote branches: 0.
    pub ahead: u32,
    pub behind: u32,
    pub time_secs: i64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TagDto {
    pub name: String,
    /// The tagged commit (annotated tags peeled).
    pub hash: String,
    pub time_secs: i64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct GraphDto {
    /// The local default branch (`main`/`master`), if any.
    pub default_branch: Option<String>,
    /// Newest first (date order, children before parents).
    pub commits: Vec<GraphCommitDto>,
    /// More commits exist past `limit`.
    pub more: bool,
    pub branches: Vec<BranchDto>,
    pub tags: Vec<TagDto>,
}

/// Local default branch: origin's HEAD when a local branch of that name
/// exists, else `main` or `master`.
fn default_branch(dir: &Path) -> Option<String> {
    if let Ok(o) = run(
        dir,
        &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"],
        TIMEOUT,
    ) {
        let s = o.text().trim().to_string();
        let short = s.strip_prefix("origin/").unwrap_or(&s).to_string();
        if o.ok && !short.is_empty() && ref_exists(dir, &format!("refs/heads/{short}")) {
            return Some(short);
        }
    }
    ["main", "master"]
        .into_iter()
        .find(|b| ref_exists(dir, &format!("refs/heads/{b}")))
        .map(String::from)
}

/// `ahead 2, behind 1` (from `%(upstream:track,nobracket)`) → (2, 1).
fn parse_track(s: &str) -> (u32, u32) {
    let (mut a, mut b) = (0, 0);
    for part in s.split(',') {
        let mut it = part.split_whitespace();
        match (it.next(), it.next().and_then(|n| n.parse().ok())) {
            (Some("ahead"), Some(n)) => a = n,
            (Some("behind"), Some(n)) => b = n,
            _ => {}
        }
    }
    (a, b)
}

/// Split `%D` decorations into (branches, tags, head).
fn parse_decorations(d: &str) -> (Vec<String>, Vec<String>, bool) {
    let (mut refs, mut tags, mut head) = (Vec::new(), Vec::new(), false);
    for item in d.split(", ").map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(t) = item.strip_prefix("tag: ") {
            tags.push(t.to_string());
        } else if let Some(b) = item.strip_prefix("HEAD -> ") {
            head = true;
            refs.push(b.to_string());
        } else if item == "HEAD" {
            head = true;
        } else if !item.ends_with("/HEAD") {
            refs.push(item.to_string());
        }
    }
    (refs, tags, head)
}

/// Every branch (local and remote) and tag, and the newest `limit` commits
/// reachable from any of them, for the Git view's graph. `None` when not a
/// repo.
pub fn graph(dir: &Path, limit: u32) -> Result<Option<GraphDto>, String> {
    let Some(dir) = root(dir) else {
        return Ok(None);
    };
    let dir = dir.as_path();
    let default = default_branch(dir);
    if !has_commits(dir) {
        return Ok(Some(GraphDto {
            default_branch: default,
            commits: Vec::new(),
            more: false,
            branches: Vec::new(),
            tags: Vec::new(),
        }));
    }
    let n = format!("-n{}", limit.saturating_add(1));
    let raw = ok(
        dir,
        &[
            "log",
            "--date-order",
            &n,
            "--decorate=short",
            "--decorate-refs=refs/heads",
            "--decorate-refs=refs/remotes",
            "--decorate-refs=refs/tags",
            "--decorate-refs=HEAD",
            "--format=%H%x1f%h%x1f%P%x1f%s%x1f%an%x1f%ct%x1f%D%x1e",
            "--branches",
            "--remotes",
            "--tags",
            "HEAD",
        ],
    )?;
    let mut commits: Vec<GraphCommitDto> = raw
        .split('\x1e')
        .filter_map(|rec| {
            let f: Vec<&str> = rec.trim_start_matches('\n').split('\x1f').collect();
            (f.len() == 7).then(|| {
                let (refs, tags, head) = parse_decorations(f[6]);
                GraphCommitDto {
                    hash: f[0].to_string(),
                    short: f[1].to_string(),
                    parents: f[2].split_whitespace().map(String::from).collect(),
                    subject: f[3].to_string(),
                    author: f[4].to_string(),
                    time_secs: f[5].trim().parse().unwrap_or(0),
                    refs,
                    tags,
                    head,
                }
            })
        })
        .collect();
    let more = commits.len() > limit as usize;
    commits.truncate(limit as usize);

    let refs_raw = ok(
        dir,
        &[
            "for-each-ref",
            "--format=%(refname)%1f%(objectname)%1f%(upstream:short)%1f%(upstream:track,nobracket)%1f%(HEAD)%1f%(committerdate:unix)",
            "refs/heads", "refs/remotes",
        ],
    )?;
    let mut branches = Vec::new();
    for line in refs_raw.lines() {
        let f: Vec<&str> = line.split('\x1f').collect();
        if f.len() != 6 || f[0].ends_with("/HEAD") {
            continue;
        }
        let (name, remote) = match (
            f[0].strip_prefix("refs/heads/"),
            f[0].strip_prefix("refs/remotes/"),
        ) {
            (Some(n), _) => (n.to_string(), false),
            (_, Some(n)) => (n.to_string(), true),
            _ => continue,
        };
        let upstream = (!f[2].is_empty()).then(|| f[2].to_string());
        let (mut ahead, mut behind) = (0, 0);
        if !remote {
            match &default {
                Some(d) if *d != name => {
                    let range = format!("refs/heads/{d}...refs/heads/{name}");
                    if let Ok(s) = ok(dir, &["rev-list", "--left-right", "--count", &range]) {
                        let mut it = s.split_whitespace();
                        behind = it.next().and_then(|v| v.parse().ok()).unwrap_or(0);
                        ahead = it.next().and_then(|v| v.parse().ok()).unwrap_or(0);
                    }
                }
                _ => (ahead, behind) = parse_track(f[3]),
            }
        }
        branches.push(BranchDto {
            name,
            hash: f[1].to_string(),
            remote,
            current: f[4] == "*",
            upstream,
            ahead,
            behind,
            time_secs: f[5].trim().parse().unwrap_or(0),
        });
    }

    let tags_raw = ok(
        dir,
        &[
            "for-each-ref",
            "--sort=-creatordate",
            "--count=50",
            "--format=%(refname:short)%1f%(objectname)%1f%(*objectname)%1f%(creatordate:unix)",
            "refs/tags",
        ],
    )?;
    let tags = tags_raw
        .lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.split('\x1f').collect();
            (f.len() == 4).then(|| TagDto {
                name: f[0].to_string(),
                hash: if f[2].is_empty() { f[1] } else { f[2] }.to_string(),
                time_secs: f[3].trim().parse().unwrap_or(0),
            })
        })
        .collect();

    Ok(Some(GraphDto {
        default_branch: default,
        commits,
        more,
        branches,
        tags,
    }))
}

/// The checked-out branch's newest commit, for the Changes tab's "Last"
/// row and its Undo.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LastCommitDto {
    pub hash: String,
    pub short: String,
    pub subject: String,
    /// The whole message (subject and body).
    pub message: String,
    pub time_secs: i64,
    /// Some remote branch already has it.
    pub pushed: bool,
    /// Sent to a linked remote, which has it now: as fixed as a pushed one.
    pub sent: bool,
    pub merge: bool,
    /// Not pushed, not a merge, not the first commit.
    pub undoable: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UndoDto {
    /// The undone commit's message, to put back in the box.
    pub message: String,
    /// Files it changed, to check again.
    pub paths: Vec<String>,
}

/// Last commit on HEAD; `None` when not a repo or no commits yet.
pub fn last_commit(dir: &Path) -> Result<Option<LastCommitDto>, String> {
    let Some(dir) = root(dir) else {
        return Ok(None);
    };
    let dir = dir.as_path();
    if !has_commits(dir) {
        return Ok(None);
    }
    let raw = ok(
        dir,
        &[
            "log",
            "-1",
            "--format=%H%x1f%h%x1f%s%x1f%ct%x1f%P%x1f%B",
            "HEAD",
        ],
    )?;
    let f: Vec<&str> = raw.splitn(6, '\x1f').collect();
    if f.len() != 6 {
        return Err("could not read the last commit".into());
    }
    let parents = f[4].split_whitespace().count();
    let pushed = ok(dir, &["branch", "-r", "--contains", "HEAD"])
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    let sent = ok(
        dir,
        &["for-each-ref", "--contains", "HEAD", "refs/hmux/sent/"],
    )
    .map(|s| !s.trim().is_empty())
    .unwrap_or(false);
    Ok(Some(LastCommitDto {
        hash: f[0].to_string(),
        short: f[1].to_string(),
        subject: f[2].to_string(),
        message: f[5].trim().to_string(),
        time_secs: f[3].trim().parse().unwrap_or(0),
        pushed,
        sent,
        merge: parents > 1,
        undoable: !pushed && !sent && parents == 1,
    }))
}

/// Take back the last commit (`hash`, which must still be HEAD): HEAD moves
/// to its parent and its changes stay in the files, unstaged. Refused once
/// pushed, for merges and for the first commit.
pub fn undo_commit(dir: &Path, hash: &str) -> Result<UndoDto, String> {
    let last = last_commit(dir)?.ok_or("there is no commit to undo")?;
    if hash.len() < 7 || !last.hash.starts_with(hash) {
        return Err("the last commit has changed; refresh and try again".into());
    }
    if !last.undoable {
        return Err(if last.pushed {
            "the last commit is already pushed".into()
        } else if last.sent {
            "the last commit is already sent to the linked remote".into()
        } else {
            "the last commit can't be undone (a merge or the first commit)".into()
        });
    }
    let dir = root(dir).ok_or("not a git repository")?;
    let dir = dir.as_path();
    let names = ok(
        dir,
        &[
            "diff-tree",
            "--no-commit-id",
            "--name-only",
            "-r",
            "-z",
            "-M",
            "HEAD",
        ],
    )?;
    let paths = names
        .split('\0')
        .filter(|p| !p.is_empty())
        .map(String::from)
        .collect();
    ok(dir, &["reset", "--quiet", "--mixed", "HEAD~1"])?;
    Ok(UndoDto {
        message: last.message,
        paths,
    })
}

/// Put an undone commit back: only while HEAD is still its parent. The files
/// keep any edits made since.
pub fn redo_commit(dir: &Path, hash: &str) -> Result<(), String> {
    if !(7..=40).contains(&hash.len()) || !hash.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("invalid commit hash".into());
    }
    let dir = root(dir).ok_or("not a git repository")?;
    let dir = dir.as_path();
    let full = ok(
        dir,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{hash}^{{commit}}"),
        ],
    )
    .map_err(|_| format!("no commit {hash}"))?
    .trim()
    .to_string();
    let parent = ok(
        dir,
        &["rev-parse", "--verify", "--quiet", &format!("{full}^")],
    )
    .map_err(|_| "that commit has no parent".to_string())?;
    let head = ok(dir, &["rev-parse", "HEAD"])?;
    if parent.trim() != head.trim() {
        return Err("new commits since the undo; it can't be redone".into());
    }
    ok(dir, &["reset", "--quiet", "--mixed", &full]).map(|_| ())
}

/// `git fetch --prune` from every remote; a repo with none is a no-op.
pub fn fetch(dir: &Path) -> Result<(), String> {
    let dir = root(dir).ok_or("not a git repository")?;
    let dir = dir.as_path();
    if ok(dir, &["remote"])?.trim().is_empty() {
        return Ok(());
    }
    let args = ["fetch", "--all", "--prune", "--quiet"];
    let o = run_transport(dir, &args, &[], PUSH_TIMEOUT)?;
    if o.ok {
        Ok(())
    } else {
        Err(o.message())
    }
}

/// Fast-forward the branch to its upstream (never a merge commit); returns
/// how many commits came in.
pub fn pull(dir: &Path) -> Result<u32, String> {
    let st = status(dir)?.ok_or("not a git repository")?;
    if st.upstream.is_none() {
        return Err("this branch has no upstream to pull from".into());
    }
    if st.behind == 0 {
        return Ok(0);
    }
    if st.ahead > 0 {
        return Err(format!(
            "{} has {} local commit(s) that {} doesn't; pull would need a merge",
            st.branch,
            st.ahead,
            st.upstream.unwrap_or_default()
        ));
    }
    let dir = root(dir).ok_or("not a git repository")?;
    let o = run(&dir, &["merge", "--ff-only", "--quiet", "@{u}"], TIMEOUT)?;
    if o.ok {
        Ok(st.behind)
    } else {
        Err(o.message())
    }
}

/// Switch the checkout to branch `name`, or create it here first. Git refuses
/// (and we pass its message on) when local changes would be overwritten.
/// `start` (only when creating) is the branch or commit to branch from; default HEAD.
pub fn switch_branch(
    dir: &Path,
    name: &str,
    create: bool,
    start: Option<&str>,
) -> Result<(), String> {
    let name = name.trim();
    let dir = root(dir).ok_or("not a git repository")?;
    let dir = dir.as_path();
    if name.is_empty()
        || name.starts_with('-')
        || ok(dir, &["check-ref-format", "--branch", name]).is_err()
    {
        return Err(format!("'{name}' is not a valid branch name"));
    }
    let args: Vec<&str> = if create {
        let mut a = vec!["switch", "--quiet", "-c", name];
        if let Some(start) = start {
            let start = start.trim();
            if start.is_empty() || start.starts_with('-') {
                return Err(format!("'{start}' is not a valid start point"));
            }
            // Never track the start point: `origin/master` as upstream makes
            // the new branch push to (or compare with) the wrong place.
            a.push("--no-track");
            a.push(start);
        }
        a
    } else {
        vec!["switch", "--quiet", name]
    };
    let o = run(dir, &args, TIMEOUT)?;
    if o.ok {
        Ok(())
    } else {
        Err(o.message())
    }
}

/// Is `name` a board-managed ticket branch (`hmux/t-<n>-slug`)? The board
/// records these by name, so renaming one would orphan its ticket.
fn is_ticket_branch(name: &str) -> bool {
    name.strip_prefix("hmux/t-")
        .and_then(|r| r.split('-').next())
        .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
}

/// Rename local branch `old` to `new` (`git branch -m`). Validated like
/// `switch_branch`; refuses an existing name, the default branch, and ticket
/// branches (the board records them by name).
pub fn rename_branch(dir: &Path, old: &str, new: &str) -> Result<(), String> {
    let (old, new) = (old.trim(), new.trim());
    let dir = root(dir).ok_or("not a git repository")?;
    let dir = dir.as_path();
    if old.is_empty() || old.starts_with('-') || !ref_exists(dir, &format!("refs/heads/{old}")) {
        return Err(format!("No branch named '{old}'."));
    }
    if new.is_empty()
        || new.starts_with('-')
        || ok(dir, &["check-ref-format", "--branch", new]).is_err()
    {
        return Err(format!("'{new}' is not a valid branch name"));
    }
    if old == new {
        return Err("The new name is the same as the old one.".into());
    }
    if ref_exists(dir, &format!("refs/heads/{new}")) {
        return Err(format!("A branch named '{new}' already exists."));
    }
    if default_branch(dir).as_deref() == Some(old) {
        return Err(format!("'{old}' is the default branch."));
    }
    if is_ticket_branch(old) {
        return Err(format!(
            "'{old}' belongs to a ticket; the board tracks it by name, so it cannot be renamed."
        ));
    }
    let o = run(dir, &["branch", "-m", "--", old, new], TIMEOUT)?;
    if o.ok {
        Ok(())
    } else {
        Err(o.message())
    }
}

/// What merging a branch into the checked-out one would do.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MergePreview {
    pub source: String,
    /// The checked-out branch the merge lands on.
    pub target: String,
    /// Commits on `source` that `target` lacks.
    pub commits: u32,
    /// `target` is an ancestor of `source`: no merge commit needed.
    pub fast_forward: bool,
}

/// Outcome of a merge that git accepted to start.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MergeResult {
    /// Files left conflicted; empty when the merge completed.
    pub conflicts: Vec<String>,
}

fn merge_source_ok(dir: &Path, source: &str) -> Result<(), String> {
    if source.is_empty()
        || source.starts_with('-')
        || !(ref_exists(dir, &format!("refs/heads/{source}"))
            || ref_exists(dir, &format!("refs/remotes/{source}")))
    {
        return Err(format!("No branch named '{source}'."));
    }
    Ok(())
}

/// Files with unresolved merge conflicts.
fn conflicted(dir: &Path) -> Vec<String> {
    ok(dir, &["diff", "--name-only", "--diff-filter=U"])
        .map(|s| s.lines().map(String::from).collect())
        .unwrap_or_default()
}

/// A merge is waiting to be finished or aborted: its conflicted files.
pub fn merge_in_progress(dir: &Path) -> Result<Option<Vec<String>>, String> {
    let Some(dir) = root(dir) else {
        return Ok(None);
    };
    let o = run(
        &dir,
        &["rev-parse", "-q", "--verify", "MERGE_HEAD"],
        TIMEOUT,
    )?;
    Ok(o.ok.then(|| conflicted(&dir)))
}

/// Count and fast-forwardness of merging `source` into the checked-out branch.
pub fn merge_preview(dir: &Path, source: &str) -> Result<MergePreview, String> {
    let source = source.trim();
    let dir = root(dir).ok_or("not a git repository")?;
    let dir = dir.as_path();
    merge_source_ok(dir, source)?;
    let target = ok(dir, &["symbolic-ref", "--quiet", "--short", "HEAD"])
        .map_err(|_| "HEAD is detached; switch to a branch first.".to_string())?
        .trim()
        .to_string();
    if target == source {
        return Err("Cannot merge a branch into itself.".into());
    }
    let range = format!("HEAD..{source}");
    let commits = ok(dir, &["rev-list", "--count", &range])?
        .trim()
        .parse()
        .unwrap_or(0);
    let fast_forward = run(
        dir,
        &["merge-base", "--is-ancestor", "HEAD", source],
        TIMEOUT,
    )?
    .ok;
    Ok(MergePreview {
        source: source.to_string(),
        target,
        commits,
        fast_forward,
    })
}

/// Merge `source` into the checked-out branch (`--no-edit`). `Err` carries
/// git's message when it refuses (e.g. local changes would be overwritten);
/// conflicts come back as `Ok` with the files, leaving the merge in progress
/// for `merge_abort`.
pub fn merge_branch(dir: &Path, source: &str) -> Result<MergeResult, String> {
    let source = source.trim();
    let dir = root(dir).ok_or("not a git repository")?;
    let dir = dir.as_path();
    merge_source_ok(dir, source)?;
    if merge_in_progress(dir)?.is_some() {
        return Err("A merge is already in progress. Abort it first.".into());
    }
    let o = run(dir, &["merge", "--no-edit", "--", source], PUSH_TIMEOUT)?;
    if o.ok {
        return Ok(MergeResult {
            conflicts: Vec::new(),
        });
    }
    if let Some(files) = merge_in_progress(dir)? {
        if !files.is_empty() {
            return Ok(MergeResult { conflicts: files });
        }
    }
    Err(o.message())
}

/// `git merge --abort`.
pub fn merge_abort(dir: &Path) -> Result<(), String> {
    let dir = root(dir).ok_or("not a git repository")?;
    let o = run(&dir, &["merge", "--abort"], TIMEOUT)?;
    if o.ok {
        Ok(())
    } else {
        Err(o.message())
    }
}

/// One entry of the stash stack.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StashDto {
    /// `stash@{n}`.
    pub name: String,
    /// The stash commit; its first parent is the commit it was made on, so
    /// `commit_files` shows its diff.
    pub hash: String,
    /// What the user typed, or git's `<sha> <subject>` for an unnamed stash.
    pub message: String,
    /// Branch it was made on; empty when git did not record one.
    pub branch: String,
    pub time_secs: i64,
}

/// Parse a stash reflog subject: `WIP on master: abc1234 subject` or
/// `On master: message` → (branch, message).
fn parse_stash_subject(s: &str) -> (String, String) {
    let rest = s.strip_prefix("WIP on ").or_else(|| s.strip_prefix("On "));
    match rest.and_then(|r| r.split_once(": ")) {
        Some((b, m)) => (b.to_string(), m.to_string()),
        None => (String::new(), s.to_string()),
    }
}

/// The stash stack, newest first. Shared by every worktree of the repo.
pub fn stash_list(dir: &Path) -> Result<Vec<StashDto>, String> {
    let Some(dir) = root(dir) else {
        return Ok(Vec::new());
    };
    let raw = ok(
        &dir,
        &["stash", "list", "--format=%gd%x1f%H%x1f%ct%x1f%gs%x1e"],
    )?;
    Ok(raw
        .split('\x1e')
        .filter_map(|rec| {
            let f: Vec<&str> = rec.trim_start_matches('\n').split('\x1f').collect();
            (f.len() == 4).then(|| {
                let (branch, message) = parse_stash_subject(f[3].trim());
                StashDto {
                    name: f[0].to_string(),
                    hash: f[1].to_string(),
                    message,
                    branch,
                    time_secs: f[2].trim().parse().unwrap_or(0),
                }
            })
        })
        .collect())
}

/// The current `stash@{n}` of the stash commit `hash` (indexes shift as
/// others drop or push, so the UI names stashes by hash).
fn stash_ref(dir: &Path, hash: &str) -> Result<String, String> {
    stash_list(dir)?
        .into_iter()
        .find(|s| s.hash == hash)
        .map(|s| s.name)
        .ok_or_else(|| "That stash no longer exists.".to_string())
}

/// Apply (or pop) the stash `hash`. Conflicts come back as `Ok` with the
/// files; the stash is then kept (git never drops it on a failed apply), as
/// it is when git refuses outright (`Err`, e.g. local changes in the way).
pub fn stash_apply(dir: &Path, hash: &str, pop: bool) -> Result<MergeResult, String> {
    let dir = root(dir).ok_or("not a git repository")?;
    let dir = dir.as_path();
    let name = stash_ref(dir, hash)?;
    let verb = if pop { "pop" } else { "apply" };
    let o = run(dir, &["stash", verb, "--quiet", &name], PUSH_TIMEOUT)?;
    if o.ok {
        return Ok(MergeResult {
            conflicts: Vec::new(),
        });
    }
    let files = conflicted(dir);
    if !files.is_empty() {
        return Ok(MergeResult { conflicts: files });
    }
    Err(o.message())
}

/// Drop the stash `hash`. Not undoable from the UI, so it asks first.
pub fn stash_drop(dir: &Path, hash: &str) -> Result<(), String> {
    let dir = root(dir).ok_or("not a git repository")?;
    let name = stash_ref(&dir, hash)?;
    let o = run(&dir, &["stash", "drop", "--quiet", &name], TIMEOUT)?;
    if o.ok {
        Ok(())
    } else {
        Err(o.message())
    }
}

/// Delete local branch `name` (even if unmerged; the UI confirms and offers
/// Undo). Returns the tip it pointed at so `restore_branch` can bring it
/// back. Refuses the checked-out and default branches; git itself refuses a
/// branch checked out in another worktree.
pub fn delete_branch(dir: &Path, name: &str) -> Result<String, String> {
    let name = name.trim();
    let dir = root(dir).ok_or("not a git repository")?;
    let dir = dir.as_path();
    if name.is_empty() || name.starts_with('-') || !ref_exists(dir, &format!("refs/heads/{name}")) {
        return Err(format!("No branch named '{name}'."));
    }
    let current = ok(dir, &["symbolic-ref", "--quiet", "--short", "HEAD"]).unwrap_or_default();
    if current.trim() == name {
        return Err(format!(
            "'{name}' is checked out. Switch to another branch first."
        ));
    }
    if default_branch(dir).as_deref() == Some(name) {
        return Err(format!("'{name}' is the default branch."));
    }
    let hash = ok(
        dir,
        &["rev-parse", "--verify", &format!("refs/heads/{name}")],
    )?
    .trim()
    .to_string();
    let o = run(dir, &["branch", "-D", "--", name], TIMEOUT)?;
    if o.ok {
        Ok(hash)
    } else {
        Err(o.message())
    }
}

/// One branch's outcome in a batch delete: the tip it pointed at (for Undo)
/// or why it could not be deleted.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct BranchDeleteResult {
    pub name: String,
    pub hash: Option<String>,
    pub error: Option<String>,
}

/// Delete several local branches, applying `delete_branch`'s guards to each.
/// A failure is reported for that branch only; the rest still run.
pub fn delete_branches(dir: &Path, names: &[String]) -> Vec<BranchDeleteResult> {
    names
        .iter()
        .map(|name| match delete_branch(dir, name) {
            Ok(hash) => BranchDeleteResult {
                name: name.clone(),
                hash: Some(hash),
                error: None,
            },
            Err(e) => BranchDeleteResult {
                name: name.clone(),
                hash: None,
                error: Some(e),
            },
        })
        .collect()
}

/// Split a remote-tracking short name (`origin/feat/x`) into (remote, branch),
/// matching the longest configured remote name.
fn split_remote<'a>(dir: &Path, full: &'a str) -> Option<(String, &'a str)> {
    let remotes = ok(dir, &["remote"]).ok()?;
    remotes
        .lines()
        .map(str::trim)
        .filter(|r| !r.is_empty())
        .filter(|r| {
            full.strip_prefix(r)
                .is_some_and(|rest| rest.starts_with('/'))
        })
        .max_by_key(|r| r.len())
        .map(|r| (r.to_string(), &full[r.len() + 1..]))
}

/// Delete a branch on its remote (`git push <remote> --delete <branch>`);
/// `full` is the remote-tracking name, e.g. `origin/feat/x`. Refuses the
/// remote's HEAD and the default branch. When the remote no longer has it,
/// the stale tracking ref is dropped and the error says so.
pub fn delete_remote_branch(dir: &Path, full: &str) -> Result<(), String> {
    let full = full.trim();
    let dir = root(dir).ok_or("not a git repository")?;
    let dir = dir.as_path();
    if full.is_empty() || full.starts_with('-') || !ref_exists(dir, &format!("refs/remotes/{full}"))
    {
        return Err(format!("No remote branch named '{full}'."));
    }
    let (remote, branch) =
        split_remote(dir, full).ok_or_else(|| format!("'{full}' is not on a known remote."))?;
    if branch == "HEAD" || default_branch(dir).as_deref() == Some(branch) {
        return Err(format!("'{full}' is the default branch."));
    }
    let o = run(
        dir,
        &["push", &remote, "--delete", "--", branch],
        PUSH_TIMEOUT,
    )?;
    if o.ok {
        return Ok(());
    }
    let msg = o.message();
    if msg.contains("remote ref does not exist") {
        let _ = run(dir, &["branch", "-d", "-r", "--", full], TIMEOUT);
        return Err(format!(
            "'{branch}' is already gone from {remote}; removed the stale local reference."
        ));
    }
    Err(msg)
}

/// Undo of `delete_branch`: recreate `name` at `hash`.
pub fn restore_branch(dir: &Path, name: &str, hash: &str) -> Result<(), String> {
    let name = name.trim();
    let dir = root(dir).ok_or("not a git repository")?;
    let dir = dir.as_path();
    if name.is_empty()
        || name.starts_with('-')
        || ok(dir, &["check-ref-format", "--branch", name]).is_err()
    {
        return Err(format!("'{name}' is not a valid branch name"));
    }
    if hash.is_empty() || !hash.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("bad commit".into());
    }
    if ref_exists(dir, &format!("refs/heads/{name}")) {
        return Err(format!("A branch named '{name}' already exists."));
    }
    let o = run(dir, &["branch", "--", name, hash], TIMEOUT)?;
    if o.ok {
        Ok(())
    } else {
        Err(o.message())
    }
}

/// Largest diff sent to Claude for a commit message.
const MESSAGE_DIFF_MAX: usize = 60_000;

/// What Claude reads to write a commit message for `paths`: recent subjects
/// (for style), optional context (the ticket), and the diff, capped.
pub fn message_input(
    dir: &Path,
    paths: &[String],
    context: Option<&str>,
) -> Result<String, String> {
    if paths.is_empty() {
        return Err("no files selected".into());
    }
    let st = status(dir)?.ok_or("not a git repository")?;
    let dir = root(dir).ok_or("not a git repository")?;
    let dir = dir.as_path();
    let mut out = String::new();
    if let Ok(subjects) = ok(dir, &["log", "-n", "10", "--no-merges", "--format=%s"]) {
        if !subjects.trim().is_empty() {
            out.push_str("Recent commit subjects in this repo (match their style):\n");
            out.push_str(subjects.trim_end());
            out.push_str("\n\n");
        }
    }
    if let Some(c) = context.map(str::trim).filter(|c| !c.is_empty()) {
        out.push_str(c);
        out.push_str("\n\n");
    }
    out.push_str("Changes to commit:\n");
    let tracked: Vec<&str> = paths
        .iter()
        .filter(|p| st.files.iter().any(|f| &f.path == *p && f.tracked))
        .map(String::as_str)
        .collect();
    if !tracked.is_empty() && has_commits(dir) {
        let mut args = vec![
            "--literal-pathspecs",
            "diff",
            "--no-color",
            "--no-ext-diff",
            "-M",
            "HEAD",
            "--",
        ];
        args.extend(&tracked);
        out.push_str(&ok(dir, &args)?);
    }
    for p in paths.iter().filter(|p| !tracked.contains(&p.as_str())) {
        out.push_str(&format!("\nNew file: {p}\n"));
        if let Ok(text) = std::fs::read_to_string(dir.join(p)) {
            for line in text.lines().take(80) {
                out.push('+');
                out.push_str(line);
                out.push('\n');
            }
        }
    }
    if out.len() > MESSAGE_DIFF_MAX {
        let mut cut = MESSAGE_DIFF_MAX;
        while !out.is_char_boundary(cut) {
            cut -= 1;
        }
        out.truncate(cut);
        out.push_str("\n[diff truncated]\n");
    }
    Ok(out)
}

pub const MESSAGE_SYSTEM_PROMPT: &str = "You write git commit messages. The user message holds recent subjects from the repo, maybe the ticket the work is for, and the diff. Reply with only the commit message: a subject line under 72 characters, imperative mood, in the style of the recent subjects (keep a ticket prefix like `T-35:` if they use one); then, only when the change needs explaining, a blank line and a short body wrapped at 72 columns saying why. No code fences, quotes, labels or preamble.";

/// How long Claude gets to write a commit message.
const MESSAGE_TIMEOUT: Duration = Duration::from_secs(90);

/// Ask the installed Claude Code (`claude -p`, no tools, no MCP, no
/// settings or hooks, nothing saved) for a commit message for `input`.
pub fn ask_claude(
    claude: &Path,
    dir: &Path,
    input: &str,
    path_env: &str,
) -> Result<String, String> {
    use std::io::Write;
    let mut child = Command::new(claude)
        .current_dir(dir)
        .args([
            "-p",
            "--tools",
            "",
            "--strict-mcp-config",
            "--setting-sources",
            "",
            "--no-session-persistence",
            "--model",
            "haiku",
            "--system-prompt",
            MESSAGE_SYSTEM_PROMPT,
        ])
        .env("PATH", path_env)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("could not run Claude Code: {e}"))?;
    let mut stdin = child.stdin.take();
    let text = input.to_string();
    let writer = std::thread::spawn(move || {
        if let Some(s) = stdin.as_mut() {
            let _ = s.write_all(text.as_bytes());
        }
    });
    let so = drain(child.stdout.take());
    let se = drain(child.stderr.take());
    let deadline = Instant::now() + MESSAGE_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Claude took too long to write a message".into());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => return Err(format!("Claude Code failed: {e}")),
        }
    };
    let _ = writer.join();
    let out = String::from_utf8_lossy(&so.join().unwrap_or_default()).into_owned();
    if !status.success() {
        let err = String::from_utf8_lossy(&se.join().unwrap_or_default())
            .trim()
            .to_string();
        let msg = if err.is_empty() {
            out.trim().to_string()
        } else {
            err
        };
        return Err(if msg.is_empty() {
            "Claude Code couldn't write a message".into()
        } else {
            msg
        });
    }
    let msg = clean_message(&out);
    if msg.is_empty() {
        return Err("Claude returned an empty message".into());
    }
    Ok(msg)
}

/// Clean Claude's reply into a commit message: strip fences and quotes.
pub fn clean_message(raw: &str) -> String {
    let mut t = raw.trim();
    if let Some(rest) = t.strip_prefix("```") {
        t = rest.split_once('\n').map(|(_, b)| b).unwrap_or("");
        t = t.trim_end().strip_suffix("```").unwrap_or(t);
    }
    let t = t.trim().trim_matches('"').trim();
    t.lines().map(str::trim_end).collect::<Vec<_>>().join("\n")
}

/// Git's empty tree, the "parent" of a root commit.
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// Files one commit changed (against its first parent), with both sides'
/// text. `hash` is 7–40 hex digits naming a commit in the repo.
pub fn commit_files(
    dir: &Path,
    hash: &str,
) -> Result<Vec<crate::tickets::commands::FileChangeDto>, String> {
    if !(7..=40).contains(&hash.len()) || !hash.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("invalid commit hash".into());
    }
    let dir = root(dir).ok_or("not a git repository")?;
    let full = ok(
        &dir,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{hash}^{{commit}}"),
        ],
    )
    .map_err(|_| format!("no commit {hash}"))?
    .trim()
    .to_string();
    let parent = ok(
        &dir,
        &["rev-parse", "--verify", "--quiet", &format!("{full}^")],
    )
    .map(|s| s.trim().to_string())
    .unwrap_or_else(|_| EMPTY_TREE.to_string());
    let changes = crate::tickets::git::changes(&dir, &parent, &full).map_err(|e| e.to_string())?;
    Ok(changes
        .into_iter()
        .map(|c| crate::tickets::commands::FileChangeDto {
            path: c.path,
            status: c.status.to_string(),
            old: c.old,
            new: c.new,
        })
        .collect())
}

enum Side {
    Absent,
    Text(String),
    Binary,
    Large,
}

fn classify(bytes: Vec<u8>) -> Side {
    if bytes.len() > MAX_BLOB {
        return Side::Large;
    }
    match String::from_utf8(bytes) {
        Ok(t) if !t.contains('\0') => Side::Text(t),
        _ => Side::Binary,
    }
}

fn head_side(dir: &Path, path: &str) -> Side {
    let spec = format!("HEAD:{path}");
    let Ok(size) = ok(dir, &["cat-file", "-s", &spec]) else {
        return Side::Absent;
    };
    if size
        .trim()
        .parse::<usize>()
        .map(|n| n > MAX_BLOB)
        .unwrap_or(true)
    {
        return Side::Large;
    }
    match run(dir, &["show", &spec], TIMEOUT) {
        Ok(o) if o.ok => classify(o.stdout),
        _ => Side::Absent,
    }
}

fn work_side(dir: &Path, path: &str) -> Side {
    let p = dir.join(path);
    match std::fs::metadata(&p) {
        Ok(m) if m.len() as usize > MAX_BLOB => Side::Large,
        Ok(_) => std::fs::read(&p).map(classify).unwrap_or(Side::Absent),
        Err(_) => Side::Absent,
    }
}

/// Old (`HEAD`) and new (working tree) text of a changed file.
pub fn file_diff(dir: &Path, path: &str) -> Result<FileDiffDto, String> {
    let st = status(dir)?.ok_or("not a git repository")?;
    let f = st
        .files
        .iter()
        .find(|f| f.path == path)
        .ok_or_else(|| format!("{path} has no changes"))?;
    let dir = root(dir).ok_or("not a git repository")?;
    let old = if f.tracked {
        head_side(&dir, f.orig_path.as_deref().unwrap_or(path))
    } else {
        Side::Absent
    };
    let new = work_side(&dir, path);
    let (mut binary, mut too_large) = (false, false);
    let mut text = |s: Side| match s {
        Side::Text(t) => Some(t),
        Side::Binary => {
            binary = true;
            None
        }
        Side::Large => {
            too_large = true;
            None
        }
        Side::Absent => None,
    };
    let (old_text, new_text) = (text(old), text(new));
    Ok(FileDiffDto {
        old_text,
        new_text,
        binary,
        too_large,
    })
}

/// Stage and commit exactly `paths` (each must be in the current status).
pub fn commit(dir: &Path, paths: &[String], message: &str) -> Result<(), String> {
    commit_with(dir, paths, message, false)
}

/// Fold the checked files and a new message into the last commit. With no
/// files, only the message changes. Refused once that commit is pushed.
pub fn amend(dir: &Path, paths: &[String], message: &str) -> Result<(), String> {
    let last = last_commit(dir)?.ok_or("there is no commit to amend")?;
    if last.pushed {
        return Err(
            "the last commit is already pushed; amending it would rewrite shared history".into(),
        );
    }
    if last.sent {
        return Err(
            "the last commit is already sent to the linked remote; amending it would rewrite shared history"
                .into(),
        );
    }
    if last.merge {
        return Err("the last commit is a merge".into());
    }
    commit_with(dir, paths, message, true)
}

fn commit_with(dir: &Path, paths: &[String], message: &str, amend: bool) -> Result<(), String> {
    let message = message.trim();
    if message.is_empty() {
        return Err("commit message is empty".into());
    }
    if paths.is_empty() && !amend {
        return Err("no files selected".into());
    }
    let st = status(dir)?.ok_or("not a git repository")?;
    let mut specs: Vec<&str> = Vec::new();
    // Old sides of staged renames: committed, but already staged (nothing to add).
    let mut olds: Vec<&str> = Vec::new();
    for p in paths {
        let Some(f) = st.files.iter().find(|f| &f.path == p) else {
            return Err(format!("{p} no longer has changes; refresh and try again"));
        };
        if f.status == FileStatus::Conflicted {
            return Err(format!("{p} has merge conflicts"));
        }
        specs.push(p.as_str());
        if let Some(o) = &f.orig_path {
            olds.push(o.as_str());
        }
    }
    let dir = root(dir).ok_or("not a git repository")?;
    let dir = dir.as_path();
    if !specs.is_empty() {
        let mut add = vec!["--literal-pathspecs", "add", "-A", "--"];
        add.extend(&specs);
        ok(dir, &add)?;
    }
    let mut com = vec!["--literal-pathspecs", "commit", "-m", message];
    if amend {
        // `--only` with no paths changes just the message, not what is staged.
        com.extend(["--amend", "--only"]);
    }
    com.push("--");
    com.extend(&specs);
    com.extend(&olds);
    let o = run(dir, &com, TIMEOUT)?;
    if o.ok {
        Ok(())
    } else {
        Err(o.message())
    }
}

/// Push the current branch: its upstream, or `-u origin <branch>` when it has
/// none. Never forced.
pub fn push(dir: &Path) -> Result<PushResult, String> {
    let st = status(dir)?.ok_or("not a git repository")?;
    if st.detached {
        return Err("cannot push a detached HEAD".into());
    }
    push_branch(dir, &st.branch)
}

/// [`push`] for `branch`, whatever is checked out.
pub fn push_branch(dir: &Path, branch: &str) -> Result<PushResult, String> {
    let dir = root(dir).ok_or("not a git repository")?;
    let dir = dir.as_path();
    let config = |key: &str| {
        ok(dir, &["config", "--get", key])
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    };
    let local = format!("refs/heads/{branch}");
    let remote = config(&format!("branch.{branch}.remote"));
    let merge = config(&format!("branch.{branch}.merge"));
    let count = |range: String| {
        ok(dir, &["rev-list", "--count", &range, "--"])
            .ok()
            .and_then(|n| n.trim().parse().ok())
            .unwrap_or(0)
    };
    let (args, upstream, pushed) = match (remote, merge) {
        (Some(remote), Some(merge)) => {
            let to = config(&format!("branch.{branch}.pushRemote"))
                .or_else(|| config("remote.pushDefault"))
                .unwrap_or_else(|| remote.clone());
            // Elsewhere than the upstream, the branch keeps its own name.
            let dst = if to == remote { merge } else { local.clone() };
            let short = dst.strip_prefix("refs/heads/").unwrap_or(&dst).to_string();
            let pushed = count(format!("{branch}@{{upstream}}..{local}"));
            let args = vec!["push".into(), to.clone(), format!("{local}:{dst}")];
            (args, format!("{to}/{short}"), pushed)
        }
        _ => {
            let args: Vec<String> = ["push", "-u", "origin", branch].map(String::from).into();
            (args, format!("origin/{branch}"), count(local.clone()))
        }
    };
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let o = run(dir, &args, PUSH_TIMEOUT)?;
    if !o.ok {
        return Err(o.message());
    }
    Ok(PushResult { pushed, upstream })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn have_git() -> bool {
        Command::new("git").arg("--version").output().is_ok()
    }

    fn g(dir: &Path, args: &[&str]) -> String {
        let o = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .unwrap();
        assert!(
            o.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    }

    fn conf(d: &Path) {
        g(d, &["config", "user.name", "T"]);
        g(d, &["config", "user.email", "t@t"]);
        g(d, &["config", "commit.gpgsign", "false"]);
        g(d, &["config", "core.hooksPath", ".git/hooks"]);
    }

    fn write(d: &Path, name: &str, body: &str) {
        let p = d.join(name);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(p, body).unwrap();
    }

    fn commit_file(d: &Path, name: &str, body: &str) {
        write(d, name, body);
        g(d, &["add", "-A"]);
        g(d, &["commit", "-m", &format!("edit {name}")]);
    }

    /// Repo with one commit on master.
    fn repo() -> Option<tempfile::TempDir> {
        if !have_git() {
            return None;
        }
        let t = tempfile::tempdir().unwrap();
        g(t.path(), &["init", "-b", "master"]);
        conf(t.path());
        commit_file(t.path(), "a.txt", "one\ntwo\n");
        Some(t)
    }

    /// The git pill reads status on a timer: writing the index then would
    /// hold `index.lock` under a ticket's merge.
    #[test]
    fn reading_status_leaves_the_index_alone() {
        let Some(t) = repo() else { return };
        let d = t.path();
        // Same content, new mtime: what makes git want to refresh the index.
        std::thread::sleep(Duration::from_millis(20));
        fs::write(d.join("a.txt"), "one\ntwo\n").unwrap();
        fs::write(d.join("new.txt"), "n\n").unwrap();
        let index = d.join(".git/index");
        let stamp = || fs::metadata(&index).unwrap().modified().unwrap();
        let before = stamp();
        status(d).unwrap();
        assert_eq!(stamp(), before);
    }

    /// Repo plus a bare origin it tracks.
    fn with_origin() -> Option<(tempfile::TempDir, tempfile::TempDir)> {
        let t = repo()?;
        let o = tempfile::tempdir().unwrap();
        g(o.path(), &["init", "--bare", "-b", "master"]);
        g(
            t.path(),
            &["remote", "add", "origin", o.path().to_str().unwrap()],
        );
        g(t.path(), &["push", "-u", "origin", "master"]);
        Some((t, o))
    }

    fn clone_of(o: &Path) -> tempfile::TempDir {
        let c = tempfile::tempdir().unwrap();
        g(c.path(), &["clone", o.to_str().unwrap(), "."]);
        conf(c.path());
        c
    }

    fn st(d: &Path) -> GitStatusDto {
        status(d).unwrap().unwrap()
    }

    #[test]
    fn not_a_repo_is_none() {
        if !have_git() {
            return;
        }
        let t = tempfile::tempdir().unwrap();
        assert_eq!(status(t.path()).unwrap(), None);
    }

    #[test]
    fn clean_repo_reports_branch_and_zero_counts() {
        let Some(t) = repo() else { return };
        let s = st(t.path());
        assert_eq!(s.branch, "master");
        assert!(!s.detached);
        assert_eq!((s.ahead, s.behind), (0, 0));
        assert!(s.files.is_empty());
    }

    #[test]
    fn ahead_and_behind_against_upstream() {
        let Some((t, o)) = with_origin() else { return };
        let c = clone_of(o.path());
        commit_file(c.path(), "c.txt", "c");
        g(c.path(), &["push"]);
        commit_file(t.path(), "x.txt", "1");
        commit_file(t.path(), "y.txt", "2");
        g(t.path(), &["fetch"]);
        let s = st(t.path());
        assert_eq!((s.ahead, s.behind), (2, 1));
        assert_eq!(s.upstream.as_deref(), Some("origin/master"));
    }

    #[test]
    fn no_upstream_falls_back_to_default_branch_or_none() {
        let Some(t) = repo() else { return };
        let s = st(t.path());
        assert_eq!((s.upstream.clone(), s.ahead), (None, 0));
        g(t.path(), &["checkout", "-b", "feature"]);
        commit_file(t.path(), "f1.txt", "1");
        commit_file(t.path(), "f2.txt", "2");
        let s = st(t.path());
        assert_eq!(s.upstream, None);
        assert_eq!(s.base.as_deref(), Some("master"));
        assert_eq!(s.ahead, 2);
        let (log, total) = log_ahead(t.path(), 10).unwrap();
        assert_eq!((log.len(), total), (2, 2));
    }

    #[test]
    fn detached_head_is_labelled() {
        let Some(t) = repo() else { return };
        g(t.path(), &["checkout", "--detach"]);
        let s = st(t.path());
        assert!(s.detached);
        assert!(s.branch.starts_with("HEAD detached at "), "{}", s.branch);
        assert_eq!(s.ahead, 0);
    }

    #[test]
    fn fresh_repo_without_commits_does_not_error() {
        if !have_git() {
            return;
        }
        let t = tempfile::tempdir().unwrap();
        g(t.path(), &["init", "-b", "master"]);
        conf(t.path());
        write(t.path(), "n.txt", "new\n");
        let s = st(t.path());
        assert_eq!(s.branch, "master");
        assert_eq!(s.files.len(), 1);
        assert_eq!(s.files[0].status, FileStatus::Untracked);
        let (log, total) = log_ahead(t.path(), 10).unwrap();
        assert_eq!((log.len(), total), (0, 0));
    }

    #[test]
    fn parses_spaces_renames_deletes() {
        let Some(t) = repo() else { return };
        let d = t.path();
        commit_file(d, "a b.txt", "x\n");
        commit_file(d, "gone.txt", "bye\n");
        commit_file(d, "old.txt", "keep me around\nline2\nline3\n");
        commit_file(d, "dir/héllo.txt", "u\n");
        write(d, "a b.txt", "y\n");
        fs::remove_file(d.join("gone.txt")).unwrap();
        g(d, &["mv", "old.txt", "new name.txt"]);
        write(d, "dir/héllo.txt", "v\n");
        let s = st(d);
        let by = |p: &str| {
            s.files
                .iter()
                .find(|f| f.path == p)
                .unwrap_or_else(|| panic!("{p} in {:?}", s.files))
                .clone()
        };
        assert_eq!(by("a b.txt").status, FileStatus::Modified);
        assert_eq!(by("gone.txt").status, FileStatus::Deleted);
        let r = by("new name.txt");
        assert_eq!(r.status, FileStatus::Renamed);
        assert_eq!(r.orig_path.as_deref(), Some("old.txt"));
        let u = by("dir/héllo.txt");
        assert_eq!((u.dir.as_str(), u.name.as_str()), ("dir", "héllo.txt"));
    }

    #[test]
    fn counts_numstat_for_tracked_and_none_for_untracked() {
        let Some(t) = repo() else { return };
        let d = t.path();
        write(d, "a.txt", "one\nTWO\nthree\nfour\n"); // +3 -1
        write(d, "u.txt", "untracked\n");
        fs::write(d.join("bin.dat"), [0u8, 1, 2, 0]).unwrap();
        g(d, &["add", "bin.dat"]);
        g(d, &["commit", "-m", "bin"]);
        fs::write(d.join("bin.dat"), [0u8, 9, 9, 0, 5]).unwrap();
        let s = st(d);
        let by = |p: &str| s.files.iter().find(|f| f.path == p).unwrap().clone();
        assert_eq!((by("a.txt").added, by("a.txt").removed), (Some(3), Some(1)));
        assert_eq!((by("u.txt").added, by("u.txt").removed), (None, None));
        assert_eq!((by("bin.dat").added, by("bin.dat").removed), (None, None));
    }

    #[test]
    fn log_branch_lists_the_whole_history_even_when_pushed() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path();
        let git = |args: &[&str]| {
            assert!(
                std::process::Command::new("git")
                    .args(args)
                    .current_dir(dir)
                    .output()
                    .unwrap()
                    .status
                    .success(),
                "git {args:?}"
            );
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["config", "user.email", "t@t"]);
        git(&["config", "user.name", "T"]);
        assert_eq!(log_branch(dir, 10).unwrap().1, 0, "no commits yet");
        for i in 0..3 {
            std::fs::write(dir.join("f"), i.to_string()).unwrap();
            git(&["add", "f"]);
            git(&["commit", "-q", "-m", &format!("c{i}")]);
        }
        let (commits, total) = log_branch(dir, 2).unwrap();
        assert_eq!(total, 3);
        assert_eq!(
            commits
                .iter()
                .map(|c| c.subject.as_str())
                .collect::<Vec<_>>(),
            ["c2", "c1"]
        );
        // Nothing ahead of anything (no upstream): log_ahead is empty, log_branch is not.
        assert_eq!(log_ahead(dir, 10).unwrap().1, 0);
    }

    #[test]
    fn log_ahead_lists_newest_first_and_caps() {
        let Some((t, _o)) = with_origin() else { return };
        for i in 1..=3 {
            commit_file(t.path(), &format!("f{i}.txt"), "x");
        }
        let (log, total) = log_ahead(t.path(), 2).unwrap();
        assert_eq!(total, 3);
        assert_eq!(log.len(), 2);
        assert_eq!(log[0].subject, "edit f3.txt");
        assert_eq!(log[1].subject, "edit f2.txt");
        assert_eq!(log[0].author, "T");
        assert!(log[0].time_secs > 0);
    }

    // ---- Task 2: diff, commit, push ----

    #[test]
    fn file_diff_returns_old_and_new() {
        let Some(t) = repo() else { return };
        write(t.path(), "a.txt", "one\nTWO\n");
        let d = file_diff(t.path(), "a.txt").unwrap();
        assert_eq!(d.old_text.as_deref(), Some("one\ntwo\n"));
        assert_eq!(d.new_text.as_deref(), Some("one\nTWO\n"));
        assert!(!d.binary && !d.too_large);
    }

    #[test]
    fn file_diff_untracked_has_no_old_text() {
        let Some(t) = repo() else { return };
        write(t.path(), "n.txt", "hi\n");
        let d = file_diff(t.path(), "n.txt").unwrap();
        assert_eq!(d.old_text, None);
        assert_eq!(d.new_text.as_deref(), Some("hi\n"));
    }

    #[test]
    fn file_diff_binary_flagged() {
        let Some(t) = repo() else { return };
        fs::write(t.path().join("b.dat"), [0u8, 1, 0]).unwrap();
        let d = file_diff(t.path(), "b.dat").unwrap();
        assert!(d.binary);
        assert_eq!((d.old_text, d.new_text), (None, None));
    }

    #[test]
    fn commit_stages_and_commits_only_checked_paths() {
        let Some(t) = repo() else { return };
        let d = t.path();
        commit_file(d, "b.txt", "b\n");
        write(d, "a.txt", "changed\n");
        write(d, "b.txt", "changed\n");
        commit(d, &["a.txt".into()], "  only a  ").unwrap();
        assert_eq!(g(d, &["log", "-1", "--format=%s"]), "only a");
        assert_eq!(g(d, &["show", "--name-only", "--format=", "HEAD"]), "a.txt");
        let s = st(d);
        assert_eq!(s.files.len(), 1);
        assert_eq!(s.files[0].path, "b.txt");
    }

    #[test]
    fn commit_includes_deletion() {
        let Some(t) = repo() else { return };
        fs::remove_file(t.path().join("a.txt")).unwrap();
        commit(t.path(), &["a.txt".into()], "rm a").unwrap();
        assert!(st(t.path()).files.is_empty());
        assert_eq!(
            g(t.path(), &["show", "--name-status", "--format=", "HEAD"]),
            "D\ta.txt"
        );
    }

    #[test]
    fn commit_includes_untracked_when_checked() {
        let Some(t) = repo() else { return };
        write(t.path(), "new dir/n.txt", "n\n");
        commit(t.path(), &["new dir/n.txt".into()], "add n").unwrap();
        assert!(st(t.path()).files.is_empty());
    }

    #[test]
    fn commit_includes_staged_rename_both_sides() {
        let Some(t) = repo() else { return };
        g(t.path(), &["mv", "a.txt", "z.txt"]);
        commit(t.path(), &["z.txt".into()], "mv").unwrap();
        assert!(st(t.path()).files.is_empty());
    }

    #[test]
    fn commit_in_fresh_repo_makes_first_commit() {
        if !have_git() {
            return;
        }
        let t = tempfile::tempdir().unwrap();
        g(t.path(), &["init", "-b", "master"]);
        conf(t.path());
        write(t.path(), "n.txt", "x\n");
        commit(t.path(), &["n.txt".into()], "first").unwrap();
        assert_eq!(g(t.path(), &["log", "-1", "--format=%s"]), "first");
    }

    #[test]
    fn commit_rejects_empty_message_and_empty_selection() {
        let Some(t) = repo() else { return };
        write(t.path(), "a.txt", "x\n");
        assert!(commit(t.path(), &["a.txt".into()], "   ").is_err());
        assert!(commit(t.path(), &[], "msg").is_err());
        assert_eq!(g(t.path(), &["rev-list", "--count", "HEAD"]), "1");
    }

    #[test]
    fn commit_rejects_unknown_path() {
        let Some(t) = repo() else { return };
        write(t.path(), "a.txt", "x\n");
        let r = commit(t.path(), &["a.txt".into(), "nope.txt".into()], "msg");
        assert!(r.is_err());
        assert_eq!(g(t.path(), &["rev-list", "--count", "HEAD"]), "1");
        assert!(commit(t.path(), &["../etc/passwd".into()], "msg").is_err());
    }

    #[test]
    fn commit_leaves_unrelated_staged_files_out() {
        let Some(t) = repo() else { return };
        let d = t.path();
        write(d, "staged.txt", "s\n");
        g(d, &["add", "staged.txt"]);
        write(d, "a.txt", "changed\n");
        commit(d, &["a.txt".into()], "just a").unwrap();
        assert_eq!(g(d, &["show", "--name-only", "--format=", "HEAD"]), "a.txt");
        assert_eq!(g(d, &["diff", "--cached", "--name-only"]), "staged.txt");
    }

    #[cfg(unix)]
    #[test]
    fn commit_hook_failure_reports_and_changes_nothing() {
        let Some(t) = repo() else { return };
        let d = t.path();
        let hook = d.join(".git/hooks/pre-commit");
        fs::create_dir_all(hook.parent().unwrap()).unwrap();
        hmux_test_util::write_executable(&hook, "#!/bin/sh\necho 'lint says no' >&2\nexit 1\n");
        write(d, "a.txt", "changed\n");
        let before = g(d, &["rev-parse", "HEAD"]);
        let e = commit(d, &["a.txt".into()], "msg").unwrap_err();
        assert!(e.contains("lint says no"), "{e}");
        assert_eq!(g(d, &["rev-parse", "HEAD"]), before);
    }

    #[test]
    fn push_publishes_with_upstream_when_none() {
        let Some(t) = repo() else { return };
        let o = tempfile::tempdir().unwrap();
        g(o.path(), &["init", "--bare", "-b", "master"]);
        g(
            t.path(),
            &["remote", "add", "origin", o.path().to_str().unwrap()],
        );
        let r = push(t.path()).unwrap();
        assert_eq!(r.upstream, "origin/master");
        assert_eq!(
            g(o.path(), &["rev-parse", "master"]),
            g(t.path(), &["rev-parse", "HEAD"])
        );
        assert_eq!(st(t.path()).upstream.as_deref(), Some("origin/master"));
    }

    #[test]
    fn push_sends_ahead_commits_and_reports_count() {
        let Some((t, o)) = with_origin() else { return };
        commit_file(t.path(), "p1.txt", "1");
        commit_file(t.path(), "p2.txt", "2");
        let r = push(t.path()).unwrap();
        assert_eq!(r.pushed, 2);
        assert_eq!(
            g(o.path(), &["rev-parse", "master"]),
            g(t.path(), &["rev-parse", "HEAD"])
        );
        assert_eq!(st(t.path()).ahead, 0);
    }

    #[test]
    fn push_rejected_returns_git_message() {
        let Some((t, o)) = with_origin() else { return };
        let c = clone_of(o.path());
        commit_file(c.path(), "other.txt", "o");
        g(c.path(), &["push"]);
        commit_file(t.path(), "mine.txt", "m");
        let e = push(t.path()).unwrap_err();
        assert!(
            e.contains("rejected") || e.contains("non-fast-forward"),
            "{e}"
        );
        // origin untouched by a force
        assert_eq!(
            g(o.path(), &["rev-parse", "master"]),
            g(c.path(), &["rev-parse", "HEAD"])
        );
    }

    #[test]
    fn write_lock_serialises_per_workspace() {
        use std::sync::atomic::{AtomicU32, Ordering};
        use std::sync::Arc;
        let active = Arc::new(AtomicU32::new(0));
        let peak = Arc::new(AtomicU32::new(0));
        let hs: Vec<_> = (0..4)
            .map(|_| {
                let (a, p) = (active.clone(), peak.clone());
                std::thread::spawn(move || {
                    with_write_lock("w-lock-test", || {
                        let n = a.fetch_add(1, Ordering::SeqCst) + 1;
                        p.fetch_max(n, Ordering::SeqCst);
                        std::thread::sleep(Duration::from_millis(20));
                        a.fetch_sub(1, Ordering::SeqCst);
                    })
                })
            })
            .collect();
        for h in hs {
            h.join().unwrap();
        }
        assert_eq!(peak.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn push_without_remote_errors_cleanly() {
        let Some(t) = repo() else { return };
        let e = push(t.path()).unwrap_err();
        assert!(!e.is_empty());
    }

    #[test]
    fn graph_lists_all_branches_with_parents_refs_and_tags() {
        let Some(t) = repo() else { return };
        let d = t.path();
        g(d, &["checkout", "-b", "hmux/t-1"]);
        commit_file(d, "b.txt", "b\n");
        g(d, &["checkout", "master"]);
        commit_file(d, "c.txt", "c\n");
        g(d, &["tag", "-a", "v1", "-m", "v1"]);
        g(d, &["merge", "--no-ff", "-m", "merge t-1", "hmux/t-1"]);
        let gr = graph(d, 50).unwrap().unwrap();
        assert_eq!(gr.default_branch.as_deref(), Some("master"));
        assert!(!gr.more);
        assert_eq!(gr.commits.len(), 4);
        let top = &gr.commits[0];
        assert_eq!(top.subject, "merge t-1");
        assert_eq!(top.parents.len(), 2);
        assert!(top.head);
        assert_eq!(top.refs, vec!["master".to_string()]);
        let tagged = gr
            .commits
            .iter()
            .find(|c| c.subject == "edit c.txt")
            .unwrap();
        assert_eq!(tagged.tags, vec!["v1".to_string()]);
        let tag = gr.tags.iter().find(|x| x.name == "v1").unwrap();
        assert_eq!(tag.hash, tagged.hash, "annotated tag peeled to its commit");
        let br = gr.branches.iter().find(|b| b.name == "hmux/t-1").unwrap();
        assert!(!br.remote && !br.current);
        assert_eq!((br.ahead, br.behind), (0, 2));
        assert!(
            gr.branches
                .iter()
                .find(|b| b.name == "master")
                .unwrap()
                .current
        );
        // Every parent of a listed commit is listed too (small history).
        for c in &gr.commits {
            for p in &c.parents {
                assert!(gr.commits.iter().any(|x| &x.hash == p));
            }
        }
    }

    #[test]
    fn graph_caps_and_flags_more() {
        let Some(t) = repo() else { return };
        commit_file(t.path(), "b.txt", "b\n");
        commit_file(t.path(), "c.txt", "c\n");
        let gr = graph(t.path(), 2).unwrap().unwrap();
        assert_eq!(gr.commits.len(), 2);
        assert!(gr.more);
    }

    #[test]
    fn graph_includes_remote_branches_and_track_counts() {
        let Some((t, _o)) = with_origin() else { return };
        commit_file(t.path(), "b.txt", "b\n");
        let gr = graph(t.path(), 50).unwrap().unwrap();
        let m = gr.branches.iter().find(|b| b.name == "master").unwrap();
        assert_eq!(m.upstream.as_deref(), Some("origin/master"));
        assert_eq!((m.ahead, m.behind), (1, 0));
        assert!(gr
            .branches
            .iter()
            .any(|b| b.name == "origin/master" && b.remote));
        assert!(gr.commits[1].refs.contains(&"origin/master".to_string()));
    }

    #[test]
    fn graph_not_a_repo_is_none_and_empty_repo_is_empty() {
        let d = tempfile::tempdir().unwrap();
        assert!(graph(d.path(), 10).unwrap().is_none());
        if !have_git() {
            return;
        }
        g(d.path(), &["init", "-b", "master"]);
        let gr = graph(d.path(), 10).unwrap().unwrap();
        assert!(gr.commits.is_empty());
    }

    #[test]
    fn commit_files_for_root_normal_and_bad_hash() {
        let Some(t) = repo() else { return };
        let d = t.path();
        let root_hash = g(d, &["rev-parse", "HEAD"]);
        commit_file(d, "a.txt", "one\nthree\n");
        let head = g(d, &["rev-parse", "--short", "HEAD"]);
        let f = commit_files(d, &head).unwrap();
        assert_eq!(f.len(), 1);
        assert_eq!((f[0].path.as_str(), f[0].status.as_str()), ("a.txt", "M"));
        assert_eq!(f[0].old.as_deref(), Some("one\ntwo\n"));
        assert_eq!(f[0].new.as_deref(), Some("one\nthree\n"));
        let r = commit_files(d, &root_hash).unwrap();
        assert_eq!((r[0].status.as_str(), r[0].old.as_deref()), ("A", None));
        assert!(commit_files(d, "zzzzzzz").is_err());
        assert!(commit_files(d, "HEAD~1").is_err());
        assert!(commit_files(d, "1234567").is_err());
    }

    #[test]
    fn parses_track_and_decorations() {
        assert_eq!(parse_track("ahead 2, behind 1"), (2, 1));
        assert_eq!(parse_track("behind 3"), (0, 3));
        assert_eq!(parse_track(""), (0, 0));
        let (r, t, h) = parse_decorations("HEAD -> master, origin/master, origin/HEAD, tag: v1");
        assert_eq!(r, vec!["master", "origin/master"]);
        assert_eq!(t, vec!["v1"]);
        assert!(h);
    }

    #[test]
    fn last_commit_undo_and_redo() {
        let Some(t) = repo() else { return };
        let d = t.path();
        commit_file(d, "b.txt", "b\n");
        let last = last_commit(d).unwrap().unwrap();
        assert_eq!(last.subject, "edit b.txt");
        assert!(!last.pushed && last.undoable);
        let u = undo_commit(d, &last.short).unwrap();
        assert_eq!(u.message, "edit b.txt");
        assert_eq!(u.paths, vec!["b.txt".to_string()]);
        assert_eq!(last_commit(d).unwrap().unwrap().subject, "edit a.txt");
        assert!(
            st(d).files.iter().any(|f| f.path == "b.txt"),
            "changes are back in the files"
        );
        redo_commit(d, &last.short).unwrap();
        assert_eq!(last_commit(d).unwrap().unwrap().hash, last.hash);
        assert!(st(d).files.is_empty());
        // Stale hash, first commit.
        assert!(undo_commit(d, "0000000").is_err());
        undo_commit(d, &last.short).unwrap();
        let first = last_commit(d).unwrap().unwrap();
        assert!(!first.undoable);
        assert!(undo_commit(d, &first.short).is_err());
    }

    #[test]
    fn pushed_commits_cannot_be_undone_or_amended() {
        let Some((t, _o)) = with_origin() else { return };
        let last = last_commit(t.path()).unwrap().unwrap();
        assert!(last.pushed && !last.undoable);
        assert!(undo_commit(t.path(), &last.short)
            .unwrap_err()
            .contains("pushed"));
        assert!(amend(t.path(), &[], "new").unwrap_err().contains("pushed"));
    }

    #[test]
    fn amend_folds_files_and_message_into_last_commit() {
        let Some(t) = repo() else { return };
        let d = t.path();
        commit_file(d, "b.txt", "b\n");
        write(d, "c.txt", "c\n");
        amend(d, &["c.txt".to_string()], "add b and c").unwrap();
        assert_eq!(g(d, &["log", "--format=%s"]), "add b and c\nedit a.txt");
        assert_eq!(
            g(d, &["show", "--name-only", "--format=", "HEAD"]),
            "b.txt\nc.txt"
        );
        // Message only.
        write(d, "e.txt", "e\n");
        amend(d, &[], "renamed").unwrap();
        assert_eq!(g(d, &["log", "-1", "--format=%s"]), "renamed");
        assert!(
            st(d).files.iter().any(|f| f.path == "e.txt"),
            "unchecked file not folded in"
        );
    }

    #[test]
    fn fetch_and_fast_forward_pull() {
        let Some((t, o)) = with_origin() else { return };
        let other = clone_of(o.path());
        commit_file(other.path(), "x.txt", "x\n");
        g(other.path(), &["push"]);
        fetch(t.path()).unwrap();
        assert_eq!(st(t.path()).behind, 1);
        assert_eq!(pull(t.path()).unwrap(), 1);
        assert_eq!(st(t.path()).behind, 0);
        assert_eq!(pull(t.path()).unwrap(), 0);
        // Diverged: refuse rather than merge.
        commit_file(other.path(), "y.txt", "y\n");
        g(other.path(), &["push"]);
        commit_file(t.path(), "z.txt", "z\n");
        fetch(t.path()).unwrap();
        assert!(pull(t.path()).unwrap_err().contains("merge"));
    }

    #[test]
    fn a_fetch_waits_out_a_half_made_worktree() {
        let Some((t, o)) = with_origin() else { return };
        let other = clone_of(o.path());
        commit_file(other.path(), "x.txt", "x\n");
        g(other.path(), &["push"]);
        let dir = tempfile::tempdir().unwrap();
        let at = dir.path().join("half");
        g(
            t.path(),
            &["worktree", "add", "-q", "--detach", at.to_str().unwrap()],
        );
        // What `git worktree add` writes first, for a moment.
        let head = t.path().join(".git/worktrees/half/HEAD");
        let whole = fs::read_to_string(&head).unwrap();
        fs::write(&head, format!("{}\n", "0".repeat(40))).unwrap();
        let made = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            fs::write(head, whole).unwrap();
        });
        let got = fetch(t.path());
        made.join().unwrap();
        assert_eq!(got, Ok(()));
        assert_eq!(st(t.path()).behind, 1);
    }

    #[test]
    fn fetch_without_remote_is_a_no_op() {
        let Some(t) = repo() else { return };
        fetch(t.path()).unwrap();
        assert!(pull(t.path()).is_err());
    }

    #[test]
    fn switch_and_create_branches() {
        let Some(t) = repo() else { return };
        let d = t.path();
        switch_branch(d, "feature/x", true, None).unwrap();
        assert_eq!(st(d).branch, "feature/x");
        switch_branch(d, "master", false, None).unwrap();
        assert_eq!(st(d).branch, "master");
        assert!(switch_branch(d, "bad name", true, None).is_err());
        assert!(switch_branch(d, "-x", true, None).is_err());
        assert!(switch_branch(d, "nope", false, None).is_err());
    }

    #[test]
    fn create_branch_from_start_point() {
        let Some(t) = repo() else { return };
        let d = t.path();
        switch_branch(d, "a", true, None).unwrap();
        commit_file(d, "a.txt", "a\n");
        switch_branch(d, "master", false, None).unwrap();
        switch_branch(d, "from-a", true, Some("a")).unwrap();
        assert_eq!(st(d).branch, "from-a");
        let head = ok(d, &["rev-parse", "HEAD"]).unwrap();
        let a = ok(d, &["rev-parse", "a"]).unwrap();
        assert_eq!(head, a);
        assert!(switch_branch(d, "x", true, Some("-bad")).is_err());
        assert!(switch_branch(d, "y", true, Some("nope")).is_err());
    }

    #[test]
    fn create_from_remote_ref_does_not_track_it() {
        let Some((t, o)) = with_origin() else { return };
        let d = t.path();
        switch_branch(d, "my-fix", true, Some("origin/master")).unwrap();
        let s = st(d);
        assert_eq!(s.branch, "my-fix");
        assert_eq!(s.upstream, None);
        // Plain switch to a remote-only branch (git DWIM) still tracks.
        let other = clone_of(o.path());
        g(
            other.path(),
            &["push", "origin", "HEAD:refs/heads/remote-only"],
        );
        fetch(d).unwrap();
        switch_branch(d, "remote-only", false, None).unwrap();
        assert_eq!(st(d).upstream.as_deref(), Some("origin/remote-only"));
    }

    #[test]
    fn delete_branches_reports_failures_and_continues() {
        let Some(t) = repo() else { return };
        let d = t.path();
        switch_branch(d, "a", true, None).unwrap();
        switch_branch(d, "master", false, None).unwrap();
        switch_branch(d, "b", true, None).unwrap();
        commit_file(d, "b.txt", "b\n");
        // On "b": "b" is checked out, "master" is default, "nope" is missing.
        let names: Vec<String> = ["master", "a", "nope", "b"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let r = delete_branches(d, &names);
        assert_eq!(r.len(), 4);
        assert!(r[0].error.as_deref().unwrap().contains("default"));
        assert!(r[1].error.is_none() && r[1].hash.is_some());
        assert!(r[2].error.is_some());
        assert!(r[3].error.as_deref().unwrap().contains("checked out"));
        assert!(!ref_exists(d, "refs/heads/a"));
        assert!(ref_exists(d, "refs/heads/b"));
        restore_branch(d, "a", r[1].hash.as_deref().unwrap()).unwrap();
        assert!(ref_exists(d, "refs/heads/a"));
    }

    #[test]
    fn delete_and_restore_branch() {
        let Some(t) = repo() else { return };
        let d = t.path();
        switch_branch(d, "feature/x", true, None).unwrap();
        commit_file(d, "x.txt", "x\n");
        assert!(delete_branch(d, "feature/x")
            .unwrap_err()
            .contains("checked out"));
        switch_branch(d, "master", false, None).unwrap();
        assert!(delete_branch(d, "master").is_err());
        assert!(delete_branch(d, "nope").is_err());
        assert!(delete_branch(d, "-D").is_err());
        let hash = delete_branch(d, "feature/x").unwrap();
        assert!(!ref_exists(d, "refs/heads/feature/x"));
        restore_branch(d, "feature/x", &hash).unwrap();
        assert_eq!(
            ok(d, &["rev-parse", "refs/heads/feature/x"])
                .unwrap()
                .trim(),
            hash
        );
        assert!(restore_branch(d, "feature/x", &hash).is_err());
        assert!(restore_branch(d, "y", "not-hex").is_err());
    }

    #[test]
    fn message_input_has_subjects_context_diff_and_new_files() {
        let Some(t) = repo() else { return };
        let d = t.path();
        write(d, "a.txt", "one\nthree\n");
        write(d, "n.txt", "hello\n");
        let s = message_input(
            d,
            &["a.txt".into(), "n.txt".into()],
            Some("Ticket T-1: Fix"),
        )
        .unwrap();
        assert!(s.contains("edit a.txt"));
        assert!(s.contains("Ticket T-1: Fix"));
        assert!(s.contains("+three"));
        assert!(s.contains("New file: n.txt\n+hello"));
        assert!(message_input(d, &[], None).is_err());
    }

    #[test]
    fn cleans_claude_replies() {
        assert_eq!(
            clean_message("```\nFix it\n\nBody  \n```"),
            "Fix it\n\nBody"
        );
        assert_eq!(clean_message("  \"Add thing\"  "), "Add thing");
    }

    #[test]
    fn deletes_a_remote_branch() {
        let Some((t, o)) = with_origin() else { return };
        let d = t.path();
        g(d, &["switch", "-c", "feat/x"]);
        commit_file(d, "b.txt", "b");
        g(d, &["push", "-u", "origin", "feat/x"]);
        g(d, &["switch", "master"]);
        assert!(g(o.path(), &["branch"]).contains("feat/x"));
        delete_remote_branch(d, "origin/feat/x").unwrap();
        assert!(!g(o.path(), &["branch"]).contains("feat/x"));
        assert!(!ref_exists(d, "refs/remotes/origin/feat/x"));
        // The local branch is untouched.
        assert!(ref_exists(d, "refs/heads/feat/x"));
    }

    #[test]
    fn remote_delete_refuses_default_head_and_unknown() {
        let Some((t, o)) = with_origin() else { return };
        let d = t.path();
        let e = delete_remote_branch(d, "origin/master").unwrap_err();
        assert!(e.contains("default branch"), "{e}");
        assert!(g(o.path(), &["branch"]).contains("master"));
        assert!(delete_remote_branch(d, "origin/HEAD").is_err());
        assert!(delete_remote_branch(d, "origin/nope")
            .unwrap_err()
            .contains("No remote branch"));
        assert!(delete_remote_branch(d, "-x").is_err());
    }

    #[test]
    fn remote_delete_already_gone_drops_stale_ref() {
        let Some((t, o)) = with_origin() else { return };
        let d = t.path();
        g(d, &["switch", "-c", "gone"]);
        g(d, &["push", "-u", "origin", "gone"]);
        g(d, &["switch", "master"]);
        g(o.path(), &["branch", "-D", "gone"]);
        let e = delete_remote_branch(d, "origin/gone").unwrap_err();
        assert!(e.contains("already gone"), "{e}");
        assert!(!ref_exists(d, "refs/remotes/origin/gone"));
    }

    #[test]
    fn remote_delete_surfaces_a_rejection() {
        let Some((t, o)) = with_origin() else { return };
        let d = t.path();
        g(d, &["switch", "-c", "keep"]);
        g(d, &["push", "-u", "origin", "keep"]);
        g(d, &["switch", "master"]);
        g(o.path(), &["config", "receive.denyDeletes", "true"]);
        let e = delete_remote_branch(d, "origin/keep").unwrap_err();
        assert!(
            e.to_lowercase().contains("den") || e.contains("rejected") || e.contains("failed"),
            "{e}"
        );
        assert!(g(o.path(), &["branch"]).contains("keep"));
    }

    #[test]
    fn renames_a_local_branch_with_validation() {
        let Some(t) = repo() else { return };
        let d = t.path();
        g(d, &["branch", "old"]);
        g(d, &["branch", "taken"]);
        rename_branch(d, "old", "feat/new").unwrap();
        assert!(ref_exists(d, "refs/heads/feat/new"));
        assert!(!ref_exists(d, "refs/heads/old"));
        let e = rename_branch(d, "feat/new", "taken").unwrap_err();
        assert!(e.contains("already exists"), "{e}");
        for bad in ["", "-x", "a b", "a..b", "x.lock", "bad~name"] {
            assert!(
                rename_branch(d, "feat/new", bad)
                    .unwrap_err()
                    .contains("not a valid"),
                "{bad}"
            );
        }
        assert!(rename_branch(d, "ghost", "z")
            .unwrap_err()
            .contains("No branch"));
        assert!(rename_branch(d, "feat/new", "feat/new").is_err());
        assert!(rename_branch(d, "master", "main2")
            .unwrap_err()
            .contains("default branch"));
        assert!(ref_exists(d, "refs/heads/master"));
    }

    #[test]
    fn rename_current_branch_keeps_checkout_and_blocks_ticket_branches() {
        let Some(t) = repo() else { return };
        let d = t.path();
        g(d, &["switch", "-c", "wip"]);
        rename_branch(d, "wip", "wip2").unwrap();
        assert_eq!(g(d, &["branch", "--show-current"]), "wip2");
        g(d, &["branch", "hmux/t-47-git-view"]);
        let e = rename_branch(d, "hmux/t-47-git-view", "other").unwrap_err();
        assert!(e.contains("ticket"), "{e}");
        assert!(ref_exists(d, "refs/heads/hmux/t-47-git-view"));
        // Not a ticket branch: `hmux/t-x` has no number.
        g(d, &["branch", "hmux/t-x"]);
        rename_branch(d, "hmux/t-x", "other").unwrap();
    }

    /// master has a.txt "one\ntwo\n"; `side` edits line one, master edits it differently.
    fn conflicting() -> Option<tempfile::TempDir> {
        let t = repo()?;
        let d = t.path();
        g(d, &["switch", "-c", "side"]);
        commit_file(d, "a.txt", "side\ntwo\n");
        g(d, &["switch", "master"]);
        commit_file(d, "a.txt", "main\ntwo\n");
        Some(t)
    }

    #[test]
    fn merge_preview_counts_commits_and_fast_forward() {
        let Some(t) = repo() else { return };
        let d = t.path();
        g(d, &["switch", "-c", "f"]);
        commit_file(d, "b.txt", "b");
        commit_file(d, "c.txt", "c");
        g(d, &["switch", "master"]);
        let p = merge_preview(d, "f").unwrap();
        assert_eq!((p.commits, p.fast_forward), (2, true));
        assert_eq!((p.source.as_str(), p.target.as_str()), ("f", "master"));
        commit_file(d, "m.txt", "m");
        assert!(!merge_preview(d, "f").unwrap().fast_forward);
        assert!(merge_preview(d, "master").unwrap_err().contains("itself"));
        assert!(merge_preview(d, "nope").is_err());
        assert!(merge_preview(d, "-x").is_err());
    }

    #[test]
    fn merge_branch_merges_cleanly() {
        let Some(t) = repo() else { return };
        let d = t.path();
        g(d, &["switch", "-c", "f"]);
        commit_file(d, "b.txt", "b");
        g(d, &["switch", "master"]);
        commit_file(d, "m.txt", "m");
        let r = merge_branch(d, "f").unwrap();
        assert!(r.conflicts.is_empty());
        assert!(d.join("b.txt").exists());
        assert_eq!(merge_in_progress(d).unwrap(), None);
        assert_eq!(
            g(d, &["rev-list", "--parents", "-n1", "HEAD"])
                .split_whitespace()
                .count(),
            3
        );
    }

    #[test]
    fn merge_conflict_lists_files_and_abort_restores() {
        let Some(t) = conflicting() else { return };
        let d = t.path();
        let before = g(d, &["rev-parse", "HEAD"]);
        let r = merge_branch(d, "side").unwrap();
        assert_eq!(r.conflicts, vec!["a.txt".to_string()]);
        assert_eq!(
            merge_in_progress(d).unwrap(),
            Some(vec!["a.txt".to_string()])
        );
        assert!(merge_branch(d, "side")
            .unwrap_err()
            .contains("already in progress"));
        merge_abort(d).unwrap();
        assert_eq!(merge_in_progress(d).unwrap(), None);
        assert_eq!(g(d, &["rev-parse", "HEAD"]), before);
        assert_eq!(fs::read_to_string(d.join("a.txt")).unwrap(), "main\ntwo\n");
        assert!(merge_abort(d).is_err());
    }

    #[test]
    fn merge_refuses_when_local_changes_would_be_overwritten() {
        let Some(t) = repo() else { return };
        let d = t.path();
        g(d, &["switch", "-c", "f"]);
        commit_file(d, "a.txt", "changed\ntwo\n");
        g(d, &["switch", "master"]);
        write(d, "a.txt", "dirty\ntwo\n");
        let e = merge_branch(d, "f").unwrap_err();
        assert!(e.contains("would be overwritten"), "{e}");
        assert_eq!(merge_in_progress(d).unwrap(), None);
        assert_eq!(fs::read_to_string(d.join("a.txt")).unwrap(), "dirty\ntwo\n");
    }

    fn stash_with(d: &Path, file: &str, body: &str, msg: &str) {
        write(d, file, body);
        g(d, &["stash", "push", "-m", msg, "--", file]);
    }

    #[test]
    fn stash_list_has_message_branch_and_hash() {
        let Some(t) = repo() else { return };
        let d = t.path();
        assert!(stash_list(d).unwrap().is_empty());
        stash_with(d, "a.txt", "named\ntwo\n", "my idea");
        write(d, "a.txt", "unnamed\ntwo\n");
        g(d, &["stash"]);
        let l = stash_list(d).unwrap();
        assert_eq!(l.len(), 2);
        assert_eq!(
            (l[0].name.as_str(), l[0].branch.as_str()),
            ("stash@{0}", "master")
        );
        assert!(l[0].message.contains("edit a.txt"), "{}", l[0].message);
        assert_eq!(
            (l[1].name.as_str(), l[1].message.as_str()),
            ("stash@{1}", "my idea")
        );
        assert_eq!(l[1].hash.len(), 40);
        assert!(l[1].time_secs > 0);
        // The stash diff is readable through the commit file view.
        let files = commit_files(d, &l[1].hash).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, "a.txt");
        assert_eq!(files[0].new.as_deref(), Some("named\ntwo\n"));
    }

    #[test]
    fn stash_apply_keeps_and_pop_removes() {
        let Some(t) = repo() else { return };
        let d = t.path();
        stash_with(d, "a.txt", "stashed\ntwo\n", "s1");
        let h = stash_list(d).unwrap()[0].hash.clone();
        let r = stash_apply(d, &h, false).unwrap();
        assert!(r.conflicts.is_empty());
        assert_eq!(
            fs::read_to_string(d.join("a.txt")).unwrap(),
            "stashed\ntwo\n"
        );
        assert_eq!(stash_list(d).unwrap().len(), 1);
        g(d, &["checkout", "--", "a.txt"]);
        stash_apply(d, &h, true).unwrap();
        assert!(stash_list(d).unwrap().is_empty());
        assert!(stash_apply(d, &h, true)
            .unwrap_err()
            .contains("no longer exists"));
    }

    #[test]
    fn stash_conflict_is_reported_and_the_stash_survives() {
        let Some(t) = repo() else { return };
        let d = t.path();
        stash_with(d, "a.txt", "stashed\ntwo\n", "s1");
        commit_file(d, "a.txt", "other\ntwo\n");
        let h = stash_list(d).unwrap()[0].hash.clone();
        let r = stash_apply(d, &h, true).unwrap();
        assert_eq!(r.conflicts, vec!["a.txt".to_string()]);
        assert_eq!(
            stash_list(d).unwrap().len(),
            1,
            "pop must keep the stash on conflict"
        );
    }

    #[test]
    fn stash_apply_refused_by_dirty_tree_keeps_stash() {
        let Some(t) = repo() else { return };
        let d = t.path();
        stash_with(d, "a.txt", "stashed\ntwo\n", "s1");
        let h = stash_list(d).unwrap()[0].hash.clone();
        write(d, "a.txt", "dirty\ntwo\n");
        let e = stash_apply(d, &h, true).unwrap_err();
        assert!(e.contains("overwritten"), "{e}");
        assert_eq!(stash_list(d).unwrap().len(), 1);
        assert_eq!(fs::read_to_string(d.join("a.txt")).unwrap(), "dirty\ntwo\n");
    }

    #[test]
    fn stash_drop_by_hash_survives_index_shift() {
        let Some(t) = repo() else { return };
        let d = t.path();
        stash_with(d, "a.txt", "eins\ntwo\n", "first");
        let first = stash_list(d).unwrap()[0].hash.clone();
        stash_with(d, "a.txt", "uno\ntwo\n", "second");
        // `first` is now stash@{1}; dropping by hash still hits it.
        stash_drop(d, &first).unwrap();
        let l = stash_list(d).unwrap();
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].message, "second");
        assert!(stash_drop(d, &first).is_err());
    }
}
