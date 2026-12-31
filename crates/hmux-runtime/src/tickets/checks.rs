//! Check runner for the ticket board: runs a shell command under the login
//! PATH, merges stdout and stderr, keeps only the output tail, and kills the
//! whole process group when the timeout elapses.

use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use hmux_core::full_run::{self, Slot};

#[derive(Debug, Clone, PartialEq)]
pub struct CheckOutcome {
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub output_tail: String,
    pub duration_ms: u64,
    /// Killed because nobody wanted its result any more.
    pub stopped: bool,
}

/// Wait for a turn in the machine-wide full-run queue, which agents' `hmux
/// full-run` shares. `None` as soon as the check is no longer `wanted`.
pub fn slot(what: &str, wanted: impl Fn() -> bool) -> Option<Slot> {
    let inherited = full_run::inherited();
    // Read once here so a bad value is logged once; the wait reads it again.
    full_run_limit();
    let slot = full_run::wait(
        &lock_path(),
        current_limit,
        what,
        inherited.as_ref(),
        wanted,
    )
    .unwrap_or_else(|e| {
        crate::eventlog::log(format!("full-run queue unusable, running anyway: {e}"));
        Some(Slot::unqueued())
    });
    if let Some(s) = &slot {
        trim_cache(s);
    }
    slot
}

/// Clear this turn's check cache when it is over the cap (see `check_cache`).
#[cfg(not(test))]
fn trim_cache(slot: &Slot) {
    use hmux_core::check_cache;
    let Some(root) = check_cache::real_root() else {
        return;
    };
    let cap = check_cache::CAP_GB * hmux_core::disk::GB;
    if let Some(freed) = check_cache::trim(slot, &root, cap) {
        crate::eventlog::log(format!(
            "check cache of slot {} cleared: {:.1} GB over the {} GB cap",
            slot.number(),
            freed as f64 / hmux_core::disk::GB as f64,
            check_cache::CAP_GB
        ));
    }
}

/// Tests never touch the real cache.
#[cfg(test)]
fn trim_cache(_: &Slot) {}

/// How many full runs this machine allows at once.
#[cfg(not(test))]
pub(crate) fn full_run_limit() -> usize {
    let (limit, note) = full_run::limit();
    if let Some(note) = note {
        crate::eventlog::log(note);
    }
    limit
}

/// A developer's own settings must not change the tests.
#[cfg(test)]
pub(crate) fn full_run_limit() -> usize {
    1
}

/// The number again, while waiting, without logging.
#[cfg(not(test))]
fn current_limit() -> usize {
    full_run::limit().0
}

#[cfg(test)]
fn current_limit() -> usize {
    1
}

#[cfg(not(test))]
pub(crate) fn lock_path() -> PathBuf {
    full_run::default_path()
}

/// Tests must not wait behind a real full run on this machine.
#[cfg(test)]
pub(crate) fn lock_path() -> PathBuf {
    std::env::temp_dir().join(format!("hmux-test-full-run-{}.lock", std::process::id()))
}

/// Tells a check command the branch its work is compared against, so it can
/// check only what changed.
pub const BASE_ENV: &str = "HMUX_BASE_BRANCH";

const POLL: Duration = Duration::from_millis(20);
/// How often a running check is asked whether it should stop.
const STOP_POLL: Duration = Duration::from_millis(250);
/// How long to wait for the output pipe to reach EOF after the child is gone.
const DRAIN_GRACE: Duration = Duration::from_millis(500);

/// Run `cmd` via `/bin/zsh -lc` in `cwd` with the login PATH. stdout and
/// stderr are merged; only the last `tail_bytes` of output are kept. The
/// child runs in its own process group, which is SIGKILLed on timeout and
/// again after a normal exit so background jobs cannot hold the pipe open.
pub fn run(cmd: &str, cwd: &Path, timeout: Duration, tail_bytes: usize) -> CheckOutcome {
    run_in(None, None, cmd, cwd, timeout, tail_bytes, &[], &|| false)
}

/// [`run`] in a turn taken with [`slot`]: a full run the command starts
/// itself does not wait for this one. `base` goes to the command as
/// [`BASE_ENV`]; without one the command inherits none. `envs` are added to
/// the command's own. The process group is also SIGKILLed once `stop` says so.
#[allow(clippy::too_many_arguments)]
pub fn run_in(
    turn: Option<&Slot>,
    base: Option<&str>,
    cmd: &str,
    cwd: &Path,
    timeout: Duration,
    tail_bytes: usize,
    envs: &[(&str, &str)],
    stop: &dyn Fn() -> bool,
) -> CheckOutcome {
    let started = Instant::now();
    // `exec 2>&1` merges stderr into the stdout pipe for the whole command
    // string, including `;` sequences and background jobs.
    let script = format!("exec 2>&1; {cmd}");
    let mut shell = Command::new("/bin/zsh");
    if let Some(turn) = turn {
        let env = turn.env();
        if env.is_empty() {
            shell
                .env_remove(full_run::HELD_ENV)
                .env_remove(full_run::SLOT_ENV);
        }
        shell.envs(env);
    }
    match base {
        Some(base) => shell.env(BASE_ENV, base),
        None => shell.env_remove(BASE_ENV),
    };
    let spawned = shell
        .arg("-lc")
        .arg(&script)
        .current_dir(cwd)
        .env("PATH", hmux_core::paths::login_path())
        .envs(envs.iter().copied())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn();
    let mut child = match spawned {
        Ok(c) => c,
        Err(_) => return outcome(None, false, false, String::new(), started),
    };
    let pgid = child.id() as i32;
    let mut stdout = child.stdout.take().expect("stdout piped");
    let buf = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&buf);
    // Detached on purpose: a descendant that escaped the group can hold the
    // pipe open forever, so nothing below may block on this thread.
    thread::spawn(move || pump(&mut stdout, &sink, tail_bytes));

    let mut timed_out = false;
    let mut stopped = false;
    let mut asked = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) if started.elapsed() >= timeout => {
                timed_out = true;
                kill_group(pgid);
                break child.wait().ok();
            }
            Ok(None) if asked.elapsed() >= STOP_POLL => {
                asked = Instant::now();
                if stop() {
                    stopped = true;
                    kill_group(pgid);
                    break child.wait().ok();
                }
            }
            Ok(None) => thread::sleep(POLL),
            Err(_) => break None,
        }
    };
    // Reap stragglers (background jobs) so the pipe reaches EOF.
    kill_group(pgid);
    // Give the pipe a short grace to drain, then return what was read.
    let grace = Instant::now();
    while Instant::now().duration_since(grace) < DRAIN_GRACE {
        if Arc::strong_count(&buf) == 1 {
            break;
        }
        thread::sleep(POLL);
    }
    let bytes = buf.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let exit_code = status.and_then(|s| s.code());
    outcome(
        exit_code,
        timed_out,
        stopped,
        tail_of(&bytes, tail_bytes),
        started,
    )
}

fn outcome(
    exit_code: Option<i32>,
    timed_out: bool,
    stopped: bool,
    output_tail: String,
    started: Instant,
) -> CheckOutcome {
    CheckOutcome {
        exit_code,
        timed_out,
        output_tail,
        duration_ms: started.elapsed().as_millis() as u64,
        stopped,
    }
}

fn kill_group(pgid: i32) {
    // SAFETY: plain syscall; a stale or dead group just yields ESRCH.
    unsafe {
        libc::kill(-pgid, libc::SIGKILL);
    }
}

/// Read to EOF into `sink`, trimming it to roughly the last `tail_bytes`.
/// Dropping the `Arc` clone (strong count back to 1) signals EOF to the caller.
fn pump(r: &mut impl Read, sink: &Mutex<Vec<u8>>, tail_bytes: usize) {
    let mut chunk = [0u8; 8192];
    loop {
        match r.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                let mut buf = sink.lock().unwrap_or_else(|e| e.into_inner());
                buf.extend_from_slice(&chunk[..n]);
                if buf.len() > tail_bytes.saturating_mul(2) {
                    let cut = buf.len() - tail_bytes;
                    buf.drain(..cut);
                }
            }
        }
    }
}

/// Last `tail_bytes` of `bytes`, starting on a UTF-8 character boundary and
/// with trailing whitespace trimmed.
fn tail_of(bytes: &[u8], tail_bytes: usize) -> String {
    let mut start = bytes.len().saturating_sub(tail_bytes);
    while start < bytes.len() && (bytes[start] & 0xC0) == 0x80 {
        start += 1;
    }
    String::from_utf8_lossy(&bytes[start..])
        .trim_end()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir() -> std::path::PathBuf {
        std::env::temp_dir()
    }

    #[test]
    fn a_check_waits_for_another_full_run() {
        let other = full_run::wait(&lock_path(), || 1, "an agent", None, || true)
            .unwrap()
            .unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let check = thread::spawn(move || {
            let turn = slot("a check", || true).unwrap();
            tx.send(()).unwrap();
            drop(turn);
        });
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
        drop(other);
        rx.recv_timeout(Duration::from_secs(60)).unwrap();
        check.join().unwrap();
    }

    #[test]
    fn a_command_in_a_turn_knows_who_holds_it() {
        let turn = slot("a check", || true).unwrap();
        let out = run_in(
            Some(&turn),
            None,
            "echo $HMUX_FULL_RUN_HELD",
            &dir(),
            Duration::from_secs(10),
            16_384,
            &[],
            &|| false,
        );
        assert!(out.output_tail.ends_with(turn.holder_pid().unwrap()));
    }

    #[test]
    fn a_check_knows_its_base_branch() {
        for (base, says) in [(Some("trunk"), "[trunk]"), (None, "[]")] {
            let out = run_in(
                None,
                base,
                r#"echo "[$HMUX_BASE_BRANCH]""#,
                &dir(),
                Duration::from_secs(10),
                16_384,
                &[],
                &|| false,
            );
            assert!(out.output_tail.ends_with(says), "{}", out.output_tail);
        }
    }

    #[test]
    fn passing_command() {
        let out = run("true", &dir(), Duration::from_secs(10), 16_384);
        assert_eq!(out.exit_code, Some(0));
        assert!(!out.timed_out);
    }

    #[test]
    fn failing_command_keeps_tail() {
        let out = run(
            "printf 'a%.0s' {1..20000}; echo END; exit 3",
            &dir(),
            Duration::from_secs(10),
            16_384,
        );
        assert_eq!(out.exit_code, Some(3));
        assert!(
            out.output_tail.ends_with("END"),
            "tail: {:?}",
            &out.output_tail[out.output_tail.len().saturating_sub(40)..]
        );
        assert!(out.output_tail.len() <= 16_384);
    }

    #[test]
    fn timeout_kills_children() {
        let started = Instant::now();
        let out = run(
            "sleep 30 & sleep 30",
            &dir(),
            Duration::from_secs(1),
            16_384,
        );
        assert!(out.timed_out);
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "took {:?}",
            started.elapsed()
        );
    }

    fn run_stopping(cmd: &str, stop: &dyn Fn() -> bool) -> CheckOutcome {
        let timeout = Duration::from_secs(20);
        run_in(None, None, cmd, &dir(), timeout, 16_384, &[], stop)
    }

    #[test]
    fn a_stopped_check_is_killed_with_its_children() {
        let started = Instant::now();
        let out = run_stopping("sleep 30 & sleep 30", &|| {
            started.elapsed() >= Duration::from_millis(200)
        });
        assert!(out.stopped);
        assert!(!out.timed_out);
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "took {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn a_check_nobody_stops_reports_its_exit() {
        let out = run_stopping("exit 3", &|| false);
        assert_eq!(out.exit_code, Some(3));
        assert!(!out.stopped);
    }

    #[test]
    fn stderr_is_merged() {
        let out = run(
            "echo err >&2; echo out",
            &dir(),
            Duration::from_secs(10),
            16_384,
        );
        assert!(
            out.output_tail.contains("err"),
            "tail: {:?}",
            out.output_tail
        );
        assert!(
            out.output_tail.contains("out"),
            "tail: {:?}",
            out.output_tail
        );
    }

    #[test]
    fn escaped_child_does_not_hang() {
        // perl setsid() moves the child into a new session, outside the
        // process group, while it keeps the stdout pipe open. The shell
        // stays alive past the timeout so the group kill runs after setsid.
        let started = Instant::now();
        let out = run(
            "perl -MPOSIX -e 'setsid(); sleep 20' & echo started; sleep 5",
            &dir(),
            Duration::from_secs(2),
            16_384,
        );
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "took {:?}",
            started.elapsed()
        );
        assert!(
            out.output_tail.contains("started"),
            "tail: {:?}",
            out.output_tail
        );
    }
}
