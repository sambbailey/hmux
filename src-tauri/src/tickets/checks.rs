//! Check runner for the ticket board: runs a shell command under the login
//! PATH, merges stdout and stderr, keeps only the output tail, and kills the
//! whole process group when the timeout elapses.

use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq)]
pub struct CheckOutcome {
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub output_tail: String,
    pub duration_ms: u64,
}

const POLL: Duration = Duration::from_millis(20);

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
    let reader = thread::spawn(move || read_tail(&mut stdout, tail_bytes));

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
    let tail = reader.join().unwrap_or_default();
    let exit_code = status.and_then(|s| s.code());
    outcome(exit_code, timed_out, tail, started)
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

/// Read to EOF, keeping roughly the last `tail_bytes` bytes. The result is at
/// most `tail_bytes` long and starts on a UTF-8 character boundary.
fn read_tail(r: &mut impl Read, tail_bytes: usize) -> String {
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        match r.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if buf.len() > tail_bytes.saturating_mul(2) {
                    let cut = buf.len() - tail_bytes;
                    buf.drain(..cut);
                }
            }
        }
    }
    let mut start = buf.len().saturating_sub(tail_bytes);
    while start < buf.len() && (buf[start] & 0xC0) == 0x80 {
        start += 1;
    }
    String::from_utf8_lossy(&buf[start..])
        .trim_end()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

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
}
