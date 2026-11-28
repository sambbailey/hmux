//! Relaunches the Agmen app in the background when it is not running.

use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};

/// Relaunch Agmen in the background. Never waits.
///
/// - `AGMEN_RELAUNCH_CMD` set → run it via `sh -c` (tests, QA).
/// - macOS → `open -g -b com.agmen.app --args --background`.
/// - Linux → `AGMEN_APP_BIN` (or `agmen` on PATH) with `--background`.
pub fn relaunch() {
    let mut cmd = match std::env::var("AGMEN_RELAUNCH_CMD") {
        Ok(c) if !c.is_empty() => {
            let mut sh = Command::new("/bin/sh");
            sh.arg("-c").arg(c);
            sh
        }
        _ => platform_cmd(),
    };
    // Detach: own process group, no inherited stdio (stdout must stay clean,
    // and Claude must not wait on our pipes).
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0);
    if let Err(e) = cmd.spawn() {
        eprintln!("agmen-hook: relaunch failed: {e}");
    }
}

#[cfg(target_os = "macos")]
fn platform_cmd() -> Command {
    let mut c = Command::new("/usr/bin/open");
    c.args(["-g", "-b", "com.agmen.app", "--args", "--background"]);
    c
}

#[cfg(not(target_os = "macos"))]
fn platform_cmd() -> Command {
    let bin = std::env::var("AGMEN_APP_BIN")
        .ok()
        .filter(|b| !b.is_empty())
        .unwrap_or_else(|| "agmen".into());
    let mut c = Command::new(bin);
    c.arg("--background");
    c
}
