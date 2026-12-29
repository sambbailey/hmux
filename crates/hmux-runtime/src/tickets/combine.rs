//! Merging into a checkout with uncommitted edits in files the merge changes.
//!
//! Each such file is combined three ways (the base's old version, the merged
//! one, the owner's). The owner's versions are saved first under the git
//! directory with a journal, so a kill halfway is put right on the next start.
//! Nothing here commits or stashes the owner's edits.

use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use super::git::MergeError;

/// Why hmux won't combine a file itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClashWhy {
    Overlap,
    Staged,
    Binary,
    Untracked,
    DeletedOrRenamed,
    NotAPlainFile,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Clash {
    pub path: String,
    pub why: ClashWhy,
}

/// A file's version now and what it becomes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Combined {
    pub path: String,
    pub local: Vec<u8>,
    pub result: Vec<u8>,
}

/// A landed (or half-landed) combine's journal folder name.
pub type LandId = String;

const DIR: &str = "hmux-merges";
const TMP_SUFFIX: &str = ".hmux-merge-tmp";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum State {
    Started,
    Done,
}

#[derive(Debug, Serialize, Deserialize)]
struct Journal {
    old: String,
    new: String,
    paths: Vec<String>,
    state: State,
    label: String,
    created_ms: u64,
}

/// Where `land` may be cut off, so tests can stand in for a kill.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Point {
    Saved,
    Wrote(usize),
    Index(usize),
    Indexed,
    Moved,
}

fn git(dir: &Path, args: &[&str]) -> Result<Vec<u8>, MergeError> {
    let o = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .map_err(|e| MergeError::Other(e.to_string()))?;
    if o.status.success() {
        return Ok(o.stdout);
    }
    let said = String::from_utf8_lossy(&o.stderr).trim().to_string();
    // Another git process holds a lock: the merge waits for it, as elsewhere.
    if let Some(lock) = super::git::lock_in(&said) {
        return Err(MergeError::Locked(lock));
    }
    Err(MergeError::Other(format!("git {}: {said}", args[0])))
}

fn line(dir: &Path, args: &[&str]) -> Result<String, MergeError> {
    Ok(String::from_utf8_lossy(&git(dir, args)?).trim().to_string())
}

fn names(dir: &Path, args: &[&str]) -> Result<Vec<String>, MergeError> {
    Ok(String::from_utf8_lossy(&git(dir, args)?)
        .split('\0')
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect())
}

fn io(e: std::io::Error) -> MergeError {
    MergeError::Other(e.to_string())
}

/// `(mode, blob)` of `path` in commit `rev`.
fn entry(dir: &Path, rev: &str, path: &str) -> Result<Option<(String, String)>, MergeError> {
    let out = line(dir, &["--literal-pathspecs", "ls-tree", rev, "--", path])?;
    let mut words = out.split_whitespace();
    Ok(match (words.next(), words.next(), words.next()) {
        (Some(mode), Some("blob"), Some(sha)) => Some((mode.to_string(), sha.to_string())),
        _ => None,
    })
}

/// The file as `rev` would be checked out (line endings and filters applied).
fn checked_out(dir: &Path, rev: &str, path: &str) -> Result<Vec<u8>, MergeError> {
    git(dir, &["cat-file", "--filters", &format!("{rev}:{path}")])
}

fn binary(bytes: &[u8]) -> bool {
    bytes.iter().take(8000).any(|b| *b == 0)
}

/// Where `checkout`'s journals live: its own git folder, not the one all
/// worktrees share, so one checkout never touches another's.
fn journals(checkout: &Path) -> Result<PathBuf, MergeError> {
    let dir = line(checkout, &["rev-parse", "--absolute-git-dir"])?;
    Ok(PathBuf::from(dir).join(DIR))
}

/// Every checkout of the repo `any` is in (its worktrees included).
fn checkouts(any: &Path) -> Vec<PathBuf> {
    let Ok(list) = line(any, &["worktree", "list", "--porcelain"]) else {
        return Vec::new();
    };
    list.lines()
        .filter_map(|l| l.strip_prefix("worktree "))
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .collect()
}

/// The checkout of `any`'s repo holding the journal `land`, and the journal.
fn find_land(any: &Path, land: &str) -> Option<(PathBuf, PathBuf)> {
    checkouts(any).into_iter().find_map(|c| {
        let dir = journals(&c).ok()?.join(land);
        dir.is_dir().then_some((c, dir))
    })
}

fn top(checkout: &Path) -> Result<PathBuf, MergeError> {
    Ok(PathBuf::from(line(
        checkout,
        &["rev-parse", "--show-toplevel"],
    )?))
}

/// Combine every file of `paths`, or name each one that can't be. Writes
/// nothing in the checkout.
pub fn plan(
    checkout: &Path,
    old: &str,
    new: &str,
    paths: &[String],
    resolved: &[Combined],
) -> Result<Vec<Combined>, Vec<Clash>> {
    let all_clash = |why| {
        let clash = |p: &String| Clash {
            path: p.clone(),
            why,
        };
        paths.iter().map(clash).collect::<Vec<_>>()
    };
    let (Ok(root), Ok(staged), Ok(untracked)) = (
        top(checkout),
        names(
            checkout,
            &["diff", "--cached", "--name-only", "--no-renames", "-z", old],
        ),
        names(
            checkout,
            &["ls-files", "-z", "--others", "--exclude-standard"],
        ),
    ) else {
        return Err(all_clash(ClashWhy::Overlap));
    };
    // The three versions `git merge-file` reads, private like the repo.
    let Ok(scratch) = journals(checkout).map(|d| d.join(unique("plan"))) else {
        return Err(all_clash(ClashWhy::Overlap));
    };
    if fs::create_dir_all(&scratch).is_err() {
        return Err(all_clash(ClashWhy::Overlap));
    }
    let mut done = Vec::new();
    let mut clashes = Vec::new();
    for path in paths {
        let settled = resolved
            .iter()
            .find(|c| c.path == *path && fs::read(root.join(path)).ok().as_ref() == Some(&c.local));
        let why = if staged.contains(path) {
            Err(ClashWhy::Staged)
        } else if untracked.contains(path) {
            Err(ClashWhy::Untracked)
        } else if let Some(c) = settled {
            Ok(c.clone())
        } else {
            one(checkout, &root, old, new, path, &scratch)
        };
        match why {
            Ok(c) => done.push(c),
            Err(why) => clashes.push(Clash {
                path: path.clone(),
                why,
            }),
        }
    }
    let _ = fs::remove_dir_all(&scratch);
    if clashes.is_empty() {
        Ok(done)
    } else {
        Err(clashes)
    }
}

fn one(
    checkout: &Path,
    root: &Path,
    old: &str,
    new: &str,
    path: &str,
    scratch: &Path,
) -> Result<Combined, ClashWhy> {
    let unknown = |_| ClashWhy::Overlap;
    let (Some(before), Some(after)) = (
        entry(checkout, old, path).map_err(unknown)?,
        entry(checkout, new, path).map_err(unknown)?,
    ) else {
        return Err(ClashWhy::DeletedOrRenamed);
    };
    let file = root.join(path);
    let meta = fs::symlink_metadata(&file).map_err(|_| ClashWhy::DeletedOrRenamed)?;
    let plain = |mode: &str| matches!(mode, "100644" | "100755");
    let executable = meta.permissions().mode() & 0o111 != 0;
    if !meta.is_file()
        || !plain(&before.0)
        || before.0 != after.0
        || executable != (before.0 == "100755")
    {
        return Err(ClashWhy::NotAPlainFile);
    }
    let local = fs::read(&file).map_err(|_| ClashWhy::NotAPlainFile)?;
    let base = checked_out(checkout, old, path).map_err(unknown)?;
    let theirs = checked_out(checkout, new, path).map_err(unknown)?;
    if binary(&local) || binary(&base) || binary(&theirs) {
        return Err(ClashWhy::Binary);
    }
    let write = |name: &str, bytes: &[u8]| {
        let at = scratch.join(name);
        fs::write(&at, bytes)
            .map(|()| at)
            .map_err(|_| ClashWhy::Overlap)
    };
    let merged = Command::new("git")
        .args(["merge-file", "-p", "--quiet"])
        .arg(write("local", &local)?)
        .arg(write("base", &base)?)
        .arg(write("theirs", &theirs)?)
        .output()
        .map_err(|_| ClashWhy::Overlap)?;
    if !merged.status.success() {
        return Err(ClashWhy::Overlap);
    }
    Ok(Combined {
        path: path.to_string(),
        local,
        result: merged.stdout,
    })
}

/// `path`'s merged version (`new`) and the checkout's `local` one combined,
/// with conflict markers where they disagree.
pub(super) fn marked(
    checkout: &Path,
    old: &str,
    new: &str,
    path: &str,
    local: &[u8],
    scratch: &Path,
) -> Result<Vec<u8>, MergeError> {
    let at = |name: &str, bytes: &[u8]| {
        let at = scratch.join(name);
        fs::write(&at, bytes).map(|()| at).map_err(io)
    };
    let merged = Command::new("git")
        .args(["merge-file", "-p", "--quiet"])
        .args([
            "-L",
            "your uncommitted edits",
            "-L",
            "before",
            "-L",
            "the ticket",
        ])
        .arg(at("local", local)?)
        .arg(at("base", &checked_out(checkout, old, path)?)?)
        .arg(at("theirs", &checked_out(checkout, new, path)?)?)
        .output()
        .map_err(io)?;
    Ok(merged.stdout)
}

fn sync_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut f = fs::File::create(path)?;
    f.write_all(bytes)?;
    f.sync_all()
}

fn save_journal(dir: &Path, j: &Journal) -> std::io::Result<()> {
    let tmp = dir.join("journal.tmp");
    sync_write(&tmp, &serde_json::to_vec(j)?)?;
    fs::rename(tmp, dir.join("journal.json"))?;
    fs::File::open(dir)?.sync_all()
}

/// Put `bytes` in place of the file at `target`, keeping its mode.
fn replace(target: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut tmp = target.as_os_str().to_owned();
    tmp.push(TMP_SUFFIX);
    let tmp = PathBuf::from(tmp);
    sync_write(&tmp, bytes)?;
    fs::set_permissions(&tmp, fs::metadata(target)?.permissions())?;
    fs::rename(tmp, target)
}

/// Point the index's entry for `path` at its version in `rev`.
fn index_at(checkout: &Path, rev: &str, path: &str) -> Result<(), MergeError> {
    let Some((mode, sha)) = entry(checkout, rev, path)? else {
        return Err(MergeError::Other(format!("{path} is not in {rev}")));
    };
    let info = format!("{mode},{sha},{path}");
    git(checkout, &["update-index", "--cacheinfo", &info]).map(drop)
}

/// A folder name no other combine has.
fn unique(prefix: &str) -> String {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    format!("{prefix}-{}-{seq}", std::process::id())
}

/// Write the combined files and fast-forward the checkout from `old` to `new`.
/// `MergeError::Changed` when anything moved since `plan`: all is as it was.
pub fn land(
    checkout: &Path,
    old: &str,
    new: &str,
    files: &[Combined],
    label: &str,
) -> Result<LandId, MergeError> {
    land_until(checkout, old, new, files, label, &|_| false)
}

/// `land`, cut off (leaving everything as it is then) where `halt` says.
pub(super) fn land_until(
    checkout: &Path,
    old: &str,
    new: &str,
    files: &[Combined],
    label: &str,
    halt: &dyn Fn(Point) -> bool,
) -> Result<LandId, MergeError> {
    let halted = |p| {
        if halt(p) {
            Err(MergeError::Other("cut off".into()))
        } else {
            Ok(())
        }
    };
    let root = top(checkout)?;
    let checkout = root.as_path();
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    let id = unique(&now_ms.to_string());
    let dir = journals(checkout)?.join(&id);
    fs::create_dir_all(&dir).map_err(io)?;
    let mut journal = Journal {
        old: old.to_string(),
        new: new.to_string(),
        paths: files.iter().map(|f| f.path.clone()).collect(),
        state: State::Started,
        label: label.to_string(),
        created_ms: now_ms,
    };
    for (n, f) in files.iter().enumerate() {
        sync_write(&dir.join(format!("{n}.local")), &f.local).map_err(io)?;
        sync_write(&dir.join(format!("{n}.result")), &f.result).map_err(io)?;
    }
    save_journal(&dir, &journal).map_err(io)?;
    halted(Point::Saved)?;

    let give_up = |e: MergeError| {
        let _ = fs::remove_dir_all(&dir);
        Err(e)
    };
    let at_old = line(checkout, &["rev-parse", "HEAD"])? == old;
    let staged = names(
        checkout,
        &["diff", "--cached", "--name-only", "--no-renames", "-z", old],
    )?;
    let moved = files.iter().any(|f| {
        staged.contains(&f.path) || fs::read(root.join(&f.path)).ok().as_ref() != Some(&f.local)
    });
    if !at_old || moved {
        return give_up(MergeError::Changed);
    }

    // Take back what was written; a file saved over since stays as saved.
    // `false` when something could not be taken back (a lock, say).
    let undo = |upto: usize, indexed: bool| {
        let mut whole = true;
        for f in &files[..upto] {
            let at = root.join(&f.path);
            if fs::read(&at).ok().as_ref() == Some(&f.result) {
                whole &= replace(&at, &f.local).is_ok();
            }
            if indexed {
                whole &= index_at(checkout, old, &f.path).is_ok();
            }
        }
        whole
    };
    // Undone: drop the journal. Not wholly: keep it, unfinished, so
    // `recover` (run before the next merge here) finishes the job.
    let back_out = |upto: usize, indexed: bool, e: MergeError| {
        if undo(upto, indexed) {
            give_up(e)
        } else {
            Err(e)
        }
    };
    for (n, f) in files.iter().enumerate() {
        let at = root.join(&f.path);
        // Read again right before writing: the narrowest window there is.
        if fs::read(&at).ok().as_ref() != Some(&f.local) {
            return back_out(n, false, MergeError::Changed);
        }
        if let Err(e) = replace(&at, &f.result) {
            return back_out(n, false, io(e));
        }
        halted(Point::Wrote(n))?;
    }
    // With the index already at the new version, the fast-forward leaves
    // these working files alone.
    for (n, f) in files.iter().enumerate() {
        if let Err(e) = index_at(checkout, new, &f.path) {
            return back_out(files.len(), true, e);
        }
        halted(Point::Index(n))?;
    }
    halted(Point::Indexed)?;
    if let Err(e) = git(checkout, &["merge", "--ff-only", "--quiet", new]) {
        if line(checkout, &["rev-parse", "HEAD"])? != new {
            return back_out(files.len(), true, e);
        }
    }
    halted(Point::Moved)?;
    journal.state = State::Done;
    save_journal(&dir, &journal).map_err(io)?;
    Ok(id)
}

/// Finish or take back the combines a kill cut off: every file ends as the
/// owner's old version while the base has not moved, else the combined one.
pub fn recover(checkout: &Path) -> Result<(), MergeError> {
    // Paths in a journal are from the top: so are all git calls here.
    let root = top(checkout)?;
    let checkout = root.as_path();
    let Ok(read) = fs::read_dir(journals(checkout)?) else {
        return Ok(());
    };
    for dir in read.flatten().map(|e| e.path()) {
        let journal = fs::read(dir.join("journal.json"))
            .ok()
            .and_then(|b| serde_json::from_slice::<Journal>(&b).ok());
        // No journal: cut off while saving, before anything was touched.
        let Some(mut journal) = journal else {
            fs::remove_dir_all(&dir).map_err(io)?;
            continue;
        };
        if journal.state != State::Started {
            continue;
        }
        for path in &journal.paths {
            let mut tmp = root.join(path).into_os_string();
            tmp.push(TMP_SUFFIX);
            let _ = fs::remove_file(tmp);
        }
        let landed = git(
            checkout,
            &["merge-base", "--is-ancestor", &journal.new, "HEAD"],
        )
        .is_ok();
        if landed {
            journal.state = State::Done;
            save_journal(&dir, &journal).map_err(io)?;
            continue;
        }
        for (n, path) in journal.paths.iter().enumerate() {
            let at = root.join(path);
            let local = fs::read(dir.join(format!("{n}.local"))).map_err(io)?;
            let result = fs::read(dir.join(format!("{n}.result"))).map_err(io)?;
            if fs::read(&at).ok() == Some(result) {
                replace(&at, &local).map_err(io)?;
            }
            // Only an entry this combine staged.
            let ours = entry(checkout, &journal.new, path)?.map(|(_, sha)| sha);
            let staged = line(
                checkout,
                &["--literal-pathspecs", "ls-files", "-s", "--", path],
            )?;
            if ours.is_some_and(|sha| staged.contains(&sha)) {
                index_at(checkout, "HEAD", path)?;
            }
        }
        fs::remove_dir_all(&dir).map_err(io)?;
    }
    Ok(())
}

fn journal(dir: &Path) -> Option<Journal> {
    serde_json::from_slice(&fs::read(dir.join("journal.json")).ok()?).ok()
}

/// `recover` every checkout of `any`'s repo.
pub fn recover_all(any: &Path) -> Result<(), MergeError> {
    let mut first = Ok(());
    for c in checkouts(any) {
        if let (Err(e), true) = (recover(&c), first.is_ok()) {
            first = Err(e);
        }
    }
    first
}

/// True while the versions from before the combine `land` (in any checkout of
/// `any`'s repo) are still kept.
pub fn can_undo(any: &Path, land: &str) -> bool {
    find_land(any, land)
        .and_then(|(_, dir)| journal(&dir))
        .is_some_and(|j| j.state == State::Done)
}

/// Put back the versions the combine `land` replaced, leaving the commit
/// alone. All or nothing: a file saved over since means nothing is written.
pub fn undo(any: &Path, land: &str) -> Result<(), MergeError> {
    let (checkout, dir) = find_land(any, land).unzip();
    let Some(j) = dir
        .as_deref()
        .and_then(journal)
        .filter(|j| j.state == State::Done)
    else {
        return Err(MergeError::Other(
            "the versions from before are no longer kept".into(),
        ));
    };
    let (Some(checkout), Some(dir)) = (checkout, dir) else {
        unreachable!("a journal was read from it");
    };
    let root = top(&checkout)?;
    let kept = |n: usize, kind: &str| dir.join(format!("{n}.{kind}"));
    for (n, path) in j.paths.iter().enumerate() {
        if fs::read(root.join(path)).ok() != fs::read(kept(n, "result")).ok() {
            return Err(MergeError::Other(format!(
                "{path} changed since, so nothing was undone. Your version from before is in {}",
                kept(n, "local").display()
            )));
        }
    }
    for (n, path) in j.paths.iter().enumerate() {
        let local = fs::read(kept(n, "local")).map_err(io)?;
        replace(&root.join(path), &local).map_err(io)?;
    }
    fs::remove_dir_all(&dir).map_err(io)
}

/// Drop finished combines older than `days`; an unfinished one is never
/// dropped, `recover` puts it right.
pub fn sweep(any: &Path, now_ms: u64, days: u32) {
    let keep_ms = u64::from(days) * 24 * 60 * 60 * 1000;
    let all = checkouts(any)
        .into_iter()
        .filter_map(|c| fs::read_dir(journals(&c).ok()?).ok());
    for dir in all.flatten().flatten().map(|e| e.path()) {
        let old = journal(&dir)
            .is_some_and(|j| j.state == State::Done && now_ms > j.created_ms + keep_ms);
        if old {
            let _ = fs::remove_dir_all(&dir);
        }
    }
}

#[cfg(test)]
#[path = "tests/combine_tests.rs"]
mod tests;
