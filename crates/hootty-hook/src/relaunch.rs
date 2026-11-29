//! Relaunches the Hootty app in the background when it is not running.
//!
//! `relaunch()` must return immediately (the hook has a < 1 s budget), so it
//! spawns a detached copy of `hootty-hook --relaunch-worker`. The worker runs
//! the launch command and retries until the app's socket accepts connections:
//! a launch issued while a just-quit instance is still deregistering from
//! LaunchServices is silently dropped by `open`, so one attempt is not enough.

use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const WORKER_ARG: &str = "--relaunch-worker";
/// Product default; with `HOOTTY_RELAUNCH_CMD` (tests) the default is 1.
const DEFAULT_ATTEMPTS: u32 = 6;
const WAIT_PER_ATTEMPT: Duration = Duration::from_millis(2000);
const POLL: Duration = Duration::from_millis(100);

/// Spawn the detached relaunch worker. Never waits.
pub fn relaunch() {
    let exe = match std::env::current_exe() {
        Ok(e) => e,
        Err(e) => {
            eprintln!("hootty-hook: relaunch failed: {e}");
            return;
        }
    };
    let mut cmd = Command::new(exe);
    cmd.arg(WORKER_ARG);
    detach(&mut cmd);
    if let Err(e) = cmd.spawn() {
        eprintln!("hootty-hook: relaunch failed: {e}");
    }
}

fn attempts() -> u32 {
    let default = if hootty_core::env::var("RELAUNCH_CMD").is_some() {
        1
    } else {
        DEFAULT_ATTEMPTS
    };
    hootty_core::env::var("RELAUNCH_ATTEMPTS")
        .and_then(|v| v.parse().ok())
        .filter(|n: &u32| *n >= 1)
        .unwrap_or(default)
}

fn app_up() -> bool {
    hootty_core::env::var("SOCKET")
        .is_some_and(|s| UnixStream::connect(PathBuf::from(s)).is_ok())
}

/// Body of `hootty-hook --relaunch-worker`: launch, wait for the socket,
/// retry. Stops as soon as the app answers.
pub fn worker() {
    for _ in 0..attempts() {
        if app_up() {
            return;
        }
        let mut cmd = launch_cmd();
        cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        match cmd.status() {
            Ok(_) => {}
            Err(e) => eprintln!("hootty-hook: relaunch failed: {e}"),
        }
        let start = Instant::now();
        while start.elapsed() < WAIT_PER_ATTEMPT {
            if app_up() {
                return;
            }
            std::thread::sleep(POLL);
        }
    }
}

fn detach(cmd: &mut Command) {
    // Own process group, no inherited stdio (stdout must stay clean, and
    // Claude must not wait on our pipes).
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0);
}

/// The command that starts the app.
///
/// - `HOOTTY_RELAUNCH_CMD` set → run it via `sh -c` (tests, QA).
/// - macOS → `open -g -b com.hootty.app --args --background`.
/// - Linux → `HOOTTY_APP_BIN` (or `hootty` on PATH) with `--background`.
fn launch_cmd() -> Command {
    match hootty_core::env::var("RELAUNCH_CMD") {
        Some(c) => {
            let mut sh = Command::new("/bin/sh");
            sh.arg("-c").arg(c);
            sh
        }
        _ => platform_cmd(),
    }
}

#[cfg(target_os = "macos")]
fn platform_cmd() -> Command {
    let mut c = Command::new("/usr/bin/open");
    c.args(["-g", "-b", "com.hootty.app", "--args", "--background"]);
    c
}

#[cfg(not(target_os = "macos"))]
fn platform_cmd() -> Command {
    let bin = hootty_core::env::var("APP_BIN")
        .unwrap_or_else(|| "hootty".into());
    let mut c = Command::new(bin);
    c.arg("--background");
    c
}
