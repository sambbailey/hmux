//! Relaunches the hmux app in the background when it is not running.
//!
//! `relaunch()` must return immediately (the hook has a < 1 s budget), so it
//! spawns a detached copy of `hmux-hook --relaunch-worker`. The worker runs
//! the launch command and retries until the app's socket accepts connections:
//! a launch issued while a just-quit instance is still deregistering from
//! LaunchServices is silently dropped by `open`, so one attempt is not enough.

use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const WORKER_ARG: &str = "--relaunch-worker";
/// Product default; with `HMUX_RELAUNCH_CMD` (tests) the default is 1.
const DEFAULT_ATTEMPTS: u32 = 6;
const WAIT_PER_ATTEMPT: Duration = Duration::from_millis(2000);
const POLL: Duration = Duration::from_millis(100);

/// Spawn the detached relaunch worker. Never waits.
pub fn relaunch() {
    let exe = match std::env::current_exe() {
        Ok(e) => e,
        Err(e) => {
            eprintln!("hmux-hook: relaunch failed: {e}");
            return;
        }
    };
    let mut cmd = Command::new(exe);
    cmd.arg(WORKER_ARG);
    detach(&mut cmd);
    if let Err(e) = cmd.spawn() {
        eprintln!("hmux-hook: relaunch failed: {e}");
    }
}

fn attempts() -> u32 {
    let default = if hmux_core::env::var("RELAUNCH_CMD").is_some() {
        1
    } else {
        DEFAULT_ATTEMPTS
    };
    hmux_core::env::var("RELAUNCH_ATTEMPTS")
        .and_then(|v| v.parse().ok())
        .filter(|n: &u32| *n >= 1)
        .unwrap_or(default)
}

fn app_up() -> bool {
    hmux_core::env::var("SOCKET").is_some_and(|s| UnixStream::connect(PathBuf::from(s)).is_ok())
}

/// Body of `hmux-hook --relaunch-worker`: launch, wait for the socket,
/// retry. Stops as soon as the app answers.
pub fn worker() {
    for _ in 0..attempts() {
        if app_up() {
            return;
        }
        let mut cmd = launch_cmd();
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        match cmd.status() {
            Ok(_) => {}
            Err(e) => eprintln!("hmux-hook: relaunch failed: {e}"),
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
/// - `HMUX_RELAUNCH_CMD` set → run it via `sh -c` (tests, QA).
/// - macOS → `open -g -b <app id> --args --background`, where the app id is
///   the agent's `HMUX_APP_ID` (injected by the app that owns the agent, so a
///   dev agent relaunches hmux Dev, never prod), else `com.hmux.app`.
/// - Linux → `HMUX_APP_BIN` (or `hmux` on PATH) with `--background`.
fn launch_cmd() -> Command {
    match hmux_core::env::var("RELAUNCH_CMD") {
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
    c.args(open_args(&app_id(hmux_core::env::var("APP_ID"))));
    c
}

/// Bundle id to relaunch: the agent's `HMUX_APP_ID` when it looks like a
/// bundle identifier, else prod (`com.hmux.app`) — agents started before
/// the variable existed belong to prod.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn app_id(env: Option<String>) -> String {
    env.map(|v| v.trim().to_string())
        .filter(|v| {
            !v.is_empty()
                && !v.starts_with('-')
                && v.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
        })
        .unwrap_or_else(|| hmux_core::flavor::PROD_APP_ID.to_string())
}

/// `open` arguments that start `app_id` hidden in the background.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn open_args(app_id: &str) -> Vec<String> {
    ["-g", "-b", app_id, "--args", "--background"]
        .iter()
        .map(|s| s.to_string())
        .collect()
}

#[cfg(not(target_os = "macos"))]
fn platform_cmd() -> Command {
    let bin = hmux_core::env::var("APP_BIN").unwrap_or_else(|| "hmux".into());
    let mut c = Command::new(bin);
    c.arg("--background");
    c
}

#[cfg(test)]
mod tests {
    use super::*;
    use hmux_core::flavor::Flavor;

    #[test]
    fn relaunch_target_defaults_to_prod() {
        assert_eq!(app_id(None), "com.hmux.app");
        assert_eq!(app_id(Some("".into())), "com.hmux.app");
        assert_eq!(app_id(Some("  ".into())), "com.hmux.app");
    }

    #[test]
    fn relaunch_target_follows_hmux_app_id() {
        assert_eq!(
            app_id(Some(Flavor::Dev.app_id().into())),
            "com.hmux.app.dev"
        );
        assert_eq!(
            app_id(Some(" com.hmux.app.dev\n".into())),
            "com.hmux.app.dev"
        );
        assert_eq!(app_id(Some(Flavor::Prod.app_id().into())), "com.hmux.app");
    }

    #[test]
    fn relaunch_target_rejects_junk() {
        // Never pass something `open` would read as a flag or a path.
        assert_eq!(app_id(Some("-a Terminal".into())), "com.hmux.app");
        assert_eq!(app_id(Some("/Applications/x.app".into())), "com.hmux.app");
        assert_eq!(app_id(Some("--args".into())), "com.hmux.app");
    }

    #[test]
    fn open_args_launch_the_bundle_in_background() {
        assert_eq!(
            open_args("com.hmux.app.dev"),
            ["-g", "-b", "com.hmux.app.dev", "--args", "--background"]
        );
    }
}
