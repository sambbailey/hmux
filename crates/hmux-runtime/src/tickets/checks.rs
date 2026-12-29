//! Check runner for the ticket board: runs a shell command under the login
//! PATH, merges stdout and stderr, keeps only the output tail, and kills the
//! whole process group when the timeout elapses.

use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, TryLockError};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq)]
pub struct CheckOutcome {
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub output_tail: String,
    pub duration_ms: u64,
}

/// Held while a check runs: one at a time across the machine.
static SLOT: Mutex<()> = Mutex::new(());

/// Wait for the check slot. `None` as soon as the check is no longer `wanted`.
pub fn slot(wanted: impl Fn() -> bool) -> Option<MutexGuard<'static, ()>> {
    loop {
        match SLOT.try_lock() {
            Ok(g) => return Some(g),
            Err(TryLockError::Poisoned(g)) => return Some(g.into_inner()),
            Err(TryLockError::WouldBlock) if !wanted() => return None,
            Err(TryLockError::WouldBlock) => thread::sleep(QUEUE_POLL),
        }
    }
}

const QUEUE_POLL: Duration = Duration::from_millis(50);
const POLL: Duration = Duration::from_millis(20);
/// How long to wait for the output pipe to reach EOF after the child is gone.
const DRAIN_GRACE: Duration = Duration::from_millis(500);

/// Run `cmd` via `/bin/zsh -lc` in `cwd` with the login PATH. stdout and
/// stderr are merged; only the last `tail_bytes` of output are kept. The
/// child runs in its own process group, which is SIGKILLed on timeout and
/// again after a normal exit so background jobs cannot hold the pipe open.
pub fn run(cmd: &str, cwd: &Path, timeout: Duration, tail_bytes: usize) -> CheckOutcome {
    let started = Instant::now();
    // `exec 2>&1` merges stderr into the stdout pipe for the whole command
    // string, including `;` sequences and background jobs.
    let script = format!("exec 2>&1; {cmd}");
    let spawned = Command::new("/bin/zsh")
        .arg("-lc")
        .arg(&script)
        .current_dir(cwd)
        .env("PATH", hmux_core::paths::login_path())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn();
    let mut child = match spawned {
        Ok(c) => c,
        Err(_) => return outcome(None, false, String::new(), started),
    };
    let pgid = child.id() as i32;
    let mut stdout = child.stdout.take().expect("stdout piped");
    let buf = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&buf);
    // Detached on purpose: a descendant that escaped the group can hold the
    // pipe open forever, so nothing below may block on this thread.
    thread::spawn(move || pump(&mut stdout, &sink, tail_bytes));

    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) if started.elapsed() >= timeout => {
                timed_out = true;
                kill_group(pgid);
                break child.wait().ok();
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
    outcome(exit_code, timed_out, tail_of(&bytes, tail_bytes), started)
}

fn outcome(
    exit_code: Option<i32>,
    timed_out: bool,
    output_tail: String,
    started: Instant,
) -> CheckOutcome {
    CheckOutcome {
        exit_code,
        timed_out,
        output_tail,
        duration_ms: started.elapsed().as_millis() as u64,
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
