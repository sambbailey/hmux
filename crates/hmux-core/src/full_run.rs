//! The machine-wide queue for full test runs: one file lock per slot, shared
//! by hmux's own checks and `hmux full-run`. A machine has one slot unless its
//! settings say otherwise ([`RUNS_ENV`]). The system drops a lock when its
//! holder dies, so a crashed or stopped run never blocks the queue.

use std::fs::{File, TryLockError};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::machine_conf;

/// Overrides where the lock file is.
pub const LOCK_ENV: &str = "HMUX_FULL_RUN_LOCK";
/// Set on a command run under the lock to the holder's process id, so a full
/// run it starts itself does not wait for its own parent.
pub const HELD_ENV: &str = "HMUX_FULL_RUN_HELD";
/// Set with [`HELD_ENV`] to the slot the run is in. An older hmux sets only the
/// former, and only ever holds slot 1.
pub const SLOT_ENV: &str = "HMUX_FULL_RUN_SLOT";
/// How many full runs may go at once on this machine: an environment variable
/// or a line of the settings file (see [`machine_conf`]).
pub const RUNS_ENV: &str = "HMUX_FULL_RUNS";
/// The most full runs a machine may allow at once.
pub const MAX_RUNS: usize = 8;

/// How to queue for a full run, for any agent. Ticket prompts add their own
/// sentences after it; chats get [`chat_rule`].
pub const QUEUE_RULE: &str = "Full test runs queue on this machine: start a whole suite as `hmux full-run -- <command>` (several commands: `hmux full-run -- sh -c '<commands>'`). It may wait for another run, so run it in the background if your command tool has a time limit. Targeted tests don't need it. If `hmux full-run` isn't available, run the command directly.";

/// What every chat that is told to queue receives.
pub fn chat_rule() -> String {
    format!("{QUEUE_RULE} Pass this on to subagents you start.")
}

const POLL: Duration = Duration::from_millis(50);

/// Slot 1's lock. One per user, the same for every app, daemon and agent. It is in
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

/// The number of slots [`RUNS_ENV`] asks for, and a note when its value could
/// not be used.
pub fn parse_limit(value: Option<&str>) -> (usize, Option<String>) {
    let Some(value) = value else { return (1, None) };
    match value.parse() {
        Ok(n @ 1..=MAX_RUNS) => (n, None),
        _ => (
            1,
            Some(format!(
                "{RUNS_ENV}={value} is not 1 to {MAX_RUNS}: using 1"
            )),
        ),
    }
}

/// This machine's number of slots, read now.
pub fn limit() -> (usize, Option<String>) {
    parse_limit(machine_conf::value(RUNS_ENV).as_deref())
}

/// The number of full runs at once, as the settings show it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunsSetting {
    pub runs: usize,
    pub max: usize,
    /// Set by [`RUNS_ENV`] in this process's environment, which wins over the file.
    pub from_env: bool,
    /// Why the value in use is not the one asked for.
    pub note: Option<String>,
}

/// This machine's number of full runs at once, and where it comes from.
pub fn setting() -> RunsSetting {
    let env = machine_conf::env_value(RUNS_ENV);
    let file = machine_conf::path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| machine_conf::value_in(&t, RUNS_ENV));
    setting_from(env.as_deref(), file.as_deref())
}

fn setting_from(env: Option<&str>, file: Option<&str>) -> RunsSetting {
    let (runs, note) = parse_limit(env.or(file));
    RunsSetting {
        runs,
        max: MAX_RUNS,
        from_env: env.is_some(),
        note,
    }
}

/// Save `runs` as this machine's number in the settings file at `path`.
pub fn save_limit(path: &Path, runs: usize) -> anyhow::Result<()> {
    if !(1..=MAX_RUNS).contains(&runs) {
        anyhow::bail!("full runs at once must be 1 to {MAX_RUNS}");
    }
    machine_conf::save(path, RUNS_ENV, &runs.to_string())
}

/// The lock file of `slot`, counted from 1: `base` itself for the first, so an
/// older hmux queues behind it.
pub fn slot_path(base: &Path, slot: usize) -> PathBuf {
    if slot <= 1 {
        return base.to_path_buf();
    }
    let mut name = base.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{slot}"));
    base.with_file_name(name)
}

/// The run this process was started inside.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inherited {
    pub pid: String,
    pub slot: usize,
}

/// What [`HELD_ENV`] and [`SLOT_ENV`] say about this process.
pub fn inherited() -> Option<Inherited> {
    let pid = std::env::var(HELD_ENV).ok().filter(|v| !v.is_empty())?;
    let slot = std::env::var(SLOT_ENV)
        .ok()
        .and_then(|v| v.parse().ok())
        .filter(|n| (1..=MAX_RUNS).contains(n))
        .unwrap_or(1);
    Some(Inherited { pid, slot })
}

/// A turn in the queue, given back on drop.
#[derive(Debug)]
pub struct Slot {
    /// `None` when an enclosing run already holds the lock.
    file: Option<File>,
    holder_pid: Option<String>,
    slot: usize,
}

impl Slot {
    /// The holder's process id.
    pub fn holder_pid(&self) -> Option<&str> {
        self.holder_pid.as_deref()
    }

    /// This turn holds its slot's lock file itself: not one nested in a run
    /// that holds it, nor an unqueued one.
    pub fn holds_lock(&self) -> bool {
        self.file.is_some()
    }

    /// Which slot it is, from 1.
    pub fn number(&self) -> usize {
        self.slot
    }

    /// What to set on a command run in this turn; empty when unqueued.
    pub fn env(&self) -> Vec<(&'static str, String)> {
        match &self.holder_pid {
            Some(pid) => vec![(HELD_ENV, pid.clone()), (SLOT_ENV, self.slot.to_string())],
            None => Vec::new(),
        }
    }

    /// A turn that holds nothing, for when the lock file cannot be used.
    pub fn unqueued() -> Slot {
        Slot {
            file: None,
            holder_pid: None,
            slot: 1,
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

/// Who holds (or last held) the lock at `path`: `(pid, what it runs)`.
pub fn holder(path: &Path) -> Option<(String, String)> {
    let text = std::fs::read_to_string(path).ok()?;
    let (pid, what) = text.split_once('\n')?;
    Some((pid.to_string(), what.trim().to_string()))
}

/// The lock file at `path`, locked; `None` when another run has it.
fn lock_file(path: &Path) -> io::Result<Option<File>> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let file = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        // `/tmp` is shared: never write through a link someone left there.
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(e),
    }
}

/// Take a free one of `limit` slots. A run inside another shares its parent's.
/// `Ok(None)` means other runs have them all.
pub fn try_take(
    base: &Path,
    limit: usize,
    what: &str,
    inherited: Option<&Inherited>,
) -> io::Result<Option<Slot>> {
    // Before anything else: the parent's slot may be above `limit` by now.
    if let Some(parent) = inherited {
        let path = slot_path(base, parent.slot);
        let ours = holder(&path).is_some_and(|(pid, _)| pid == parent.pid);
        if ours {
            match lock_file(&path)? {
                None => {
                    return Ok(Some(Slot {
                        file: None,
                        holder_pid: Some(parent.pid.clone()),
                        slot: parent.slot,
                    }))
                }
                // The parent is gone: queue like anyone.
                Some(file) => file.unlock()?,
            }
        }
    }
    for slot in 1..=limit.max(1) {
        let Some(mut file) = lock_file(&slot_path(base, slot))? else {
            continue;
        };
        let pid = std::process::id().to_string();
        file.set_len(0)?;
        writeln!(file, "{pid}\n{}", what.replace('\n', " "))?;
        return Ok(Some(Slot {
            file: Some(file),
            holder_pid: Some(pid),
            slot,
        }));
    }
    Ok(None)
}

/// How often a waiting run reads the number of slots again.
const LIMIT_EVERY: Duration = Duration::from_secs(1);

/// Wait for one of `limit()` slots, read at the start and then about once a
/// second, so a raised number lets a waiting run in. `Ok(None)` as soon as the
/// run is no longer `wanted`.
pub fn wait(
    base: &Path,
    limit: impl Fn() -> usize,
    what: &str,
    inherited: Option<&Inherited>,
    wanted: impl Fn() -> bool,
) -> io::Result<Option<Slot>> {
    let mut n = limit();
    let mut read = Instant::now();
    loop {
        if read.elapsed() >= LIMIT_EVERY {
            n = limit();
            read = Instant::now();
        }
        if let Some(slot) = try_take(base, n, what, inherited)? {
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

    fn take(p: &Path, limit: usize, what: &str) -> Option<Slot> {
        try_take(p, limit, what, None).unwrap()
    }

    fn inside(slot: &Slot) -> Inherited {
        Inherited {
            pid: slot.holder_pid().unwrap().to_string(),
            slot: slot.slot,
        }
    }

    #[test]
    fn one_at_a_time_until_dropped() {
        let (_d, p) = lock();
        let first = take(&p, 1, "first").unwrap();
        assert!(take(&p, 1, "second").is_none());
        assert_eq!(holder(&p).unwrap().1, "first");
        drop(first);
        assert!(take(&p, 1, "second").is_some());
        assert_eq!(holder(&p).unwrap().1, "second");
    }

    #[test]
    fn two_slots_hold_two_and_a_third_waits() {
        let (_d, p) = lock();
        let first = take(&p, 2, "first").unwrap();
        let second = take(&p, 2, "second").unwrap();
        assert_eq!((first.slot, second.slot), (1, 2));
        assert_eq!(holder(&slot_path(&p, 2)).unwrap().1, "second");
        assert!(take(&p, 2, "third").is_none());
        drop(first);
        let third = take(&p, 2, "third").unwrap();
        assert_eq!(third.slot, 1);
        drop(second);
        assert_eq!(take(&p, 2, "fourth").unwrap().slot, 2);
    }

    #[test]
    fn a_nested_run_does_not_wait_for_its_parent() {
        let (_d, p) = lock();
        let outer = take(&p, 1, "outer").unwrap();
        let inner = try_take(&p, 1, "inner", Some(&inside(&outer)))
            .unwrap()
            .unwrap();
        drop(inner);
        assert!(take(&p, 1, "other").is_none());
    }

    #[test]
    fn a_nested_run_stays_in_its_parents_slot() {
        let (_d, p) = lock();
        let _first = take(&p, 2, "first").unwrap();
        let second = take(&p, 2, "second").unwrap();
        // Even when the machine's limit has since gone down.
        for limit in [2, 1] {
            let inner = try_take(&p, limit, "inner", Some(&inside(&second)))
                .unwrap()
                .unwrap();
            assert_eq!(inner.env(), second.env(), "{limit}");
        }
    }

    #[test]
    fn a_stale_inherited_pid_waits_like_anyone() {
        let (_d, p) = lock();
        let _held = take(&p, 1, "other").unwrap();
        let stale = Inherited {
            pid: "1".into(),
            slot: 1,
        };
        assert!(try_take(&p, 1, "late", Some(&stale)).unwrap().is_none());
    }

    #[test]
    fn a_link_is_not_followed() {
        let (d, p) = lock();
        let victim = d.path().join("victim");
        std::fs::write(&victim, "keep").unwrap();
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&victim, &p).unwrap();
        assert!(try_take(&p, 1, "me", None).is_err());
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "keep");
    }

    #[test]
    fn waiting_gives_up_when_no_longer_wanted() {
        let (_d, p) = lock();
        let _held = take(&p, 1, "other").unwrap();
        assert!(wait(&p, || 1, "me", None, || false).unwrap().is_none());
    }

    #[test]
    fn limits_from_one_to_eight() {
        assert_eq!(parse_limit(None), (1, None));
        assert_eq!(parse_limit(Some("1")), (1, None));
        assert_eq!(parse_limit(Some("2")), (2, None));
        for bad in ["0", "9", "x"] {
            let (limit, note) = parse_limit(Some(bad));
            assert_eq!(limit, 1);
            assert_eq!(
                note.unwrap(),
                format!("HMUX_FULL_RUNS={bad} is not 1 to 8: using 1")
            );
        }
    }

    #[test]
    fn waiting_follows_a_raised_limit() {
        let (_d, p) = lock();
        let _held = take(&p, 1, "other").unwrap();
        let limit = std::sync::atomic::AtomicUsize::new(1);
        let turn = std::thread::scope(|s| {
            let w = s.spawn(|| {
                wait(
                    &p,
                    || limit.load(std::sync::atomic::Ordering::SeqCst),
                    "me",
                    None,
                    || true,
                )
            });
            std::thread::sleep(Duration::from_millis(200));
            limit.store(2, std::sync::atomic::Ordering::SeqCst);
            w.join().unwrap().unwrap().unwrap()
        });
        assert_eq!(turn.slot, 2);
    }

    #[test]
    fn save_limit_refuses_out_of_range() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("machine.conf");
        for bad in [0, 9] {
            let e = save_limit(&p, bad).unwrap_err();
            assert_eq!(e.to_string(), "full runs at once must be 1 to 8");
        }
        assert!(!p.exists());
        save_limit(&p, 3).unwrap();
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "HMUX_FULL_RUNS=3\n");
    }

    #[test]
    fn the_setting_prefers_the_environment_and_reports_a_bad_value() {
        let s = setting_from(Some("3"), Some("2"));
        assert_eq!((s.runs, s.from_env, s.max, s.note), (3, true, 8, None));
        let s = setting_from(None, Some("2"));
        assert_eq!((s.runs, s.from_env), (2, false));
        assert_eq!(setting_from(None, None).runs, 1);
        let s = setting_from(None, Some("12"));
        assert_eq!(s.runs, 1);
        assert_eq!(s.note.unwrap(), "HMUX_FULL_RUNS=12 is not 1 to 8: using 1");
    }

    #[test]
    fn slot_one_is_the_old_lock() {
        let base = Path::new("/tmp/x.lock");
        assert_eq!(slot_path(base, 1), base);
        assert_eq!(slot_path(base, 3), Path::new("/tmp/x.lock.3"));
    }
}
