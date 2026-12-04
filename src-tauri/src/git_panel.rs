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

struct Out {
    ok: bool,
    stdout: Vec<u8>,
    stderr: String,
}

impl Out {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }
    /// Git's message for a failure: stderr, else stdout.
    fn message(&self) -> String {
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
    let mut child = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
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
type Parsed = (String, bool, Option<String>, Option<(u32, u32)>, Vec<FileEntryDto>);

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
                let a = it.next().and_then(|s| s.trim_start_matches('+').parse().ok());
                let b = it.next().and_then(|s| s.trim_start_matches('-').parse().ok());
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
        &["status", "--porcelain=v2", "--branch", "-z", "--untracked-files=all"],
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
    let dir = dir.as_path();
    let range = format!("{base}..HEAD");
    let total: u32 = ok(dir, &["rev-list", "--count", &range])?
        .trim()
        .parse()
        .unwrap_or(0);
    let n = format!("-n{limit}");
    let raw = ok(
        dir,
        &["log", &n, "--format=%H%x1f%h%x1f%s%x1f%an%x1f%ct%x1e", &range],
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
    if size.trim().parse::<usize>().map(|n| n > MAX_BLOB).unwrap_or(true) {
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
    let message = message.trim();
    if message.is_empty() {
        return Err("commit message is empty".into());
    }
    if paths.is_empty() {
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
    let mut add = vec!["--literal-pathspecs", "add", "-A", "--"];
    add.extend(&specs);
    ok(dir, &add)?;
    let mut com = vec!["--literal-pathspecs", "commit", "-m", message, "--"];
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
    let dir = root(dir).ok_or("not a git repository")?;
    let dir = dir.as_path();
    let pushed = st.ahead;
    let target = match &st.upstream {
        Some(u) => {
            let o = run(dir, &["push"], PUSH_TIMEOUT)?;
            if !o.ok {
                return Err(o.message());
            }
            u.clone()
        }
        None => {
            let o = run(dir, &["push", "-u", "origin", &st.branch], PUSH_TIMEOUT)?;
            if !o.ok {
                return Err(o.message());
            }
            format!("origin/{}", st.branch)
        }
    };
    Ok(PushResult {
        pushed,
        upstream: target,
    })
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

    /// Repo plus a bare origin it tracks.
    fn with_origin() -> Option<(tempfile::TempDir, tempfile::TempDir)> {
        let t = repo()?;
        let o = tempfile::tempdir().unwrap();
        g(o.path(), &["init", "--bare", "-b", "master"]);
        g(t.path(), &["remote", "add", "origin", o.path().to_str().unwrap()]);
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
        let by = |p: &str| s.files.iter().find(|f| f.path == p).unwrap_or_else(|| panic!("{p} in {:?}", s.files)).clone();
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
        assert_eq!(g(t.path(), &["show", "--name-status", "--format=", "HEAD"]), "D\ta.txt");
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
        use std::os::unix::fs::PermissionsExt;
        let Some(t) = repo() else { return };
        let d = t.path();
        let hook = d.join(".git/hooks/pre-commit");
        fs::create_dir_all(hook.parent().unwrap()).unwrap();
        fs::write(&hook, "#!/bin/sh\necho 'lint says no' >&2\nexit 1\n").unwrap();
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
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
        g(t.path(), &["remote", "add", "origin", o.path().to_str().unwrap()]);
        let r = push(t.path()).unwrap();
        assert_eq!(r.upstream, "origin/master");
        assert_eq!(g(o.path(), &["rev-parse", "master"]), g(t.path(), &["rev-parse", "HEAD"]));
        assert_eq!(st(t.path()).upstream.as_deref(), Some("origin/master"));
    }

    #[test]
    fn push_sends_ahead_commits_and_reports_count() {
        let Some((t, o)) = with_origin() else { return };
        commit_file(t.path(), "p1.txt", "1");
        commit_file(t.path(), "p2.txt", "2");
        let r = push(t.path()).unwrap();
        assert_eq!(r.pushed, 2);
        assert_eq!(g(o.path(), &["rev-parse", "master"]), g(t.path(), &["rev-parse", "HEAD"]));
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
        assert!(e.contains("rejected") || e.contains("non-fast-forward"), "{e}");
        // origin untouched by a force
        assert_eq!(g(o.path(), &["rev-parse", "master"]), g(c.path(), &["rev-parse", "HEAD"]));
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
}
