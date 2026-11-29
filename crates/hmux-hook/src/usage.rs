//! `hmux-hook usage`: read the statusLine JSON on stdin, extract the plan
//! usage, send it to the app, or — when the app is down — save it to
//! `<data dir>/usage.json` for the next launch. Never relaunches the app,
//! never spools, never writes stdout, and needs no `HMUX_AGENT_ID` (the
//! statusline runs for every Claude session; usage is account-wide).

use std::path::{Path, PathBuf};
use std::time::Duration;

use hmux_core::ipc::{self, UsageMessage};
use hmux_core::paths::Paths;
use hmux_core::usage::{self, Usage};

pub const ARG: &str = "usage";
/// The statusline payload is small; anything bigger is not it.
pub const STDIN_CAP: u64 = 1024 * 1024;
/// Keep the statusline fast.
const SEND_TIMEOUT: Duration = Duration::from_millis(30);

pub fn run() {
    let Some(input) = crate::read_stdin(STDIN_CAP) else {
        return;
    };
    forward(&input);
}

/// Forward the plan usage in a statusline payload (shared with
/// `hmux-hook statusline`). No usage in it → nothing happens.
pub fn forward(input: &[u8]) {
    let Some(u) = usage::parse_statusline(input, crate::now_ms()) else {
        return;
    };
    let (socket, file) = targets();
    deliver(&u, &socket, &file);
}

/// Socket and fallback file. Inside an hmux agent `HMUX_SOCKET`/`HMUX_SPOOL`
/// point at the running app's; elsewhere the data-dir default
/// (`HMUX_DATA_DIR` or the platform data dir) is used.
fn targets() -> (PathBuf, PathBuf) {
    let paths = Paths::from_env().ok();
    let socket = hmux_core::env::var_os("SOCKET")
        .map(PathBuf::from)
        .or_else(|| paths.as_ref().map(|p| p.socket.clone()))
        .unwrap_or_default();
    let file = hmux_core::env::var_os("SPOOL")
        .and_then(|s| PathBuf::from(s).parent().map(|d| d.join("usage.json")))
        .or_else(|| paths.as_ref().map(|p| p.usage.clone()))
        .unwrap_or_default();
    (socket, file)
}

/// Send over the socket; on failure write the file (only if newer).
pub fn deliver(u: &Usage, socket: &Path, file: &Path) {
    let msg = UsageMessage { usage: u.clone() };
    if !socket.as_os_str().is_empty() && ipc::send(socket, &msg, SEND_TIMEOUT).is_ok() {
        return;
    }
    if file.as_os_str().is_empty() {
        return;
    }
    if let Err(e) = usage::save_if_newer(file, u) {
        eprintln!("hmux-hook usage: could not save {}: {e}", file.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hmux_core::ipc::HookServer;
    use hmux_core::usage::UsageWindow;
    use std::sync::{mpsc, Mutex};

    fn sample(ms: u64) -> Usage {
        Usage {
            five_hour: Some(UsageWindow { pct: 26.0, resets_at: Some(1_764_445_800) }),
            seven_day: Some(UsageWindow { pct: 71.0, resets_at: None }),
            observed_ms: ms,
        }
    }

    #[test]
    fn sends_to_live_app_without_touching_file() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("hmux.sock");
        let file = dir.path().join("usage.json");
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let _h = HookServer::bind(&sock).unwrap().spawn_with(
            |_| {},
            move |u| {
                let _ = tx.lock().unwrap().send(u);
            },
        );
        deliver(&sample(5), &sock, &file);
        assert_eq!(rx.recv_timeout(Duration::from_secs(1)).unwrap(), sample(5));
        assert!(!file.exists());
    }

    #[test]
    fn app_down_writes_file_newest_wins() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("none.sock");
        let file = dir.path().join("usage.json");
        deliver(&sample(10), &sock, &file);
        assert_eq!(usage::load(&file), Some(sample(10)));
        deliver(&sample(3), &sock, &file);
        assert_eq!(usage::load(&file), Some(sample(10)), "older ignored");
        assert!(!dir.path().join("spool.jsonl").exists(), "never spools");
    }
}
