//! The machine-wide queue for full test runs: one file lock, shared by hmux's
//! own checks and `hmux full-run`. The system drops the lock when its holder
//! dies, so a crashed or stopped run never blocks the queue.

use std::fs::{File, TryLockError};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Overrides where the lock file is.
pub const LOCK_ENV: &str = "HMUX_FULL_RUN_LOCK";
/// Set on a command run under the lock to the holder's process id, so a full
/// run it starts itself does not wait for its own parent.
pub const HELD_ENV: &str = "HMUX_FULL_RUN_HELD";

const POLL: Duration = Duration::from_millis(50);

/// One lock per user, the same for every app, daemon and agent. It is in
/// `/tmp` (not `$TMPDIR`, which differs between processes) because a sandboxed
/// agent, Codex's `workspace-write` among them, may not write under `$HOME`.
pub fn default_path() -> PathBuf {
    std::env::var_os(LOCK_ENV)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            // SAFETY: plain syscall, always succeeds.
            let uid = unsafe { libc::getuid() };
            PathBuf::from(format!("/tmp/hmux-full-run-{uid}.lock"))
        })
}

/// A turn in the queue, given back on drop.
#[derive(Debug)]
pub struct Slot {
    /// `None` when an enclosing run already holds the lock.
    file: Option<File>,
    holder_pid: Option<String>,
}

impl Slot {
    /// What to put in [`HELD_ENV`] for a command run in this turn.
    pub fn holder_pid(&self) -> Option<&str> {
        self.holder_pid.as_deref()
    }

    /// A turn that holds nothing, for when the lock file cannot be used.
    pub fn unqueued() -> Slot {
        Slot {
            file: None,
            holder_pid: None,
        }
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        // Closing alone would wait for any child still between fork and exec.
        if let Some(f) = &self.file {
            let _ = f.unlock();
        }
    }
}

/// Who holds (or last held) the lock: `(pid, what it runs)`.
pub fn holder(path: &Path) -> Option<(String, String)> {
    let text = std::fs::read_to_string(path).ok()?;
    let (pid, what) = text.split_once('\n')?;
    Some((pid.to_string(), what.trim().to_string()))
}

/// Take the turn if it is free. `inherited` is this process's [`HELD_ENV`].
/// `Ok(None)` means another run has it.
pub fn try_take(path: &Path, what: &str, inherited: Option<&str>) -> io::Result<Option<Slot>> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut file = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        // `/tmp` is shared: never write through a link someone left there.
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)?;
    match file.try_lock() {
        Ok(()) => {
            let pid = std::process::id().to_string();
            file.set_len(0)?;
            writeln!(file, "{pid}\n{}", what.replace('\n', " "))?;
            Ok(Some(Slot {
                file: Some(file),
                holder_pid: Some(pid),
            }))
        }
        Err(TryLockError::WouldBlock) => {
            let ours = holder(path).filter(|(pid, _)| Some(pid.as_str()) == inherited);
            Ok(ours.map(|(pid, _)| Slot {
                file: None,
                holder_pid: Some(pid),
            }))
        }
        Err(TryLockError::Error(e)) => Err(e),
    }
}

/// Wait for the turn. `Ok(None)` as soon as the run is no longer `wanted`.
pub fn wait(
    path: &Path,
    what: &str,
    inherited: Option<&str>,
    wanted: impl Fn() -> bool,
) -> io::Result<Option<Slot>> {
    loop {
        if let Some(slot) = try_take(path, what, inherited)? {
            return Ok(Some(slot));
        }
        if !wanted() {
            return Ok(None);
        }
        std::thread::sleep(POLL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lock() -> (tempfile::TempDir, PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("sub").join("full-run.lock");
        (d, p)
    }

    #[test]
    fn one_at_a_time_until_dropped() {
        let (_d, p) = lock();
        let first = try_take(&p, "first", None).unwrap().unwrap();
        assert!(try_take(&p, "second", None).unwrap().is_none());
        assert_eq!(holder(&p).unwrap().1, "first");
        drop(first);
        assert!(try_take(&p, "second", None).unwrap().is_some());
        assert_eq!(holder(&p).unwrap().1, "second");
    }

    #[test]
    fn a_nested_run_does_not_wait_for_its_parent() {
        let (_d, p) = lock();
        let outer = try_take(&p, "outer", None).unwrap().unwrap();
        let pid = outer.holder_pid().unwrap();
        let inner = try_take(&p, "inner", Some(pid)).unwrap().unwrap();
        drop(inner);
        assert!(try_take(&p, "other", None).unwrap().is_none());
    }

    #[test]
    fn a_stale_inherited_pid_waits_like_anyone() {
        let (_d, p) = lock();
        let _held = try_take(&p, "other", None).unwrap().unwrap();
        assert!(try_take(&p, "late", Some("1")).unwrap().is_none());
    }

    #[test]
    fn a_link_is_not_followed() {
        let (d, p) = lock();
        let victim = d.path().join("victim");
        std::fs::write(&victim, "keep").unwrap();
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&victim, &p).unwrap();
        assert!(try_take(&p, "me", None).is_err());
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "keep");
    }

    #[test]
    fn waiting_gives_up_when_no_longer_wanted() {
        let (_d, p) = lock();
        let _held = try_take(&p, "other", None).unwrap().unwrap();
        assert!(wait(&p, "me", None, || false).unwrap().is_none());
    }
}
