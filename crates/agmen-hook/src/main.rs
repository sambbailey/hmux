//! `agmen-hook <EventName>` — invoked by Claude Code hooks.
//!
//! Contract: no-op instantly when `AGMEN_AGENT_ID` is unset/empty; never
//! writes to stdout (Claude parses hook stdout, e.g. for PermissionRequest);
//! always exits 0; finishes well under 1 s. Errors go to stderr only.

mod relaunch;

use std::io::Read;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use agmen_core::hook_event::{parse_hook, HookMessage};
use agmen_core::{ipc, spool};

const STDIN_CAP: u64 = 1024 * 1024;
const STDIN_TIMEOUT: Duration = Duration::from_millis(500);
const SEND_TIMEOUT: Duration = Duration::from_millis(300);

fn main() {
    run();
    // Exit explicitly: a stdin reader thread may still be blocked.
    std::process::exit(0);
}

fn env_nonempty(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|v| !v.is_empty())
}

fn run() {
    let Some(agent_id) = env_nonempty("AGMEN_AGENT_ID") else {
        return;
    };
    let Some(event_name) = std::env::args().nth(1) else {
        eprintln!("agmen-hook: missing event name");
        return;
    };
    let Some(input) = read_stdin() else {
        eprintln!("agmen-hook: no input on stdin within {STDIN_TIMEOUT:?}");
        return;
    };
    let Ok(payload) = serde_json::from_slice::<serde_json::Value>(&input) else {
        eprintln!("agmen-hook: stdin is not valid JSON");
        return;
    };
    let Some(event) = parse_hook(&event_name, &payload) else {
        return;
    };
    let msg = HookMessage {
        agent_id,
        event,
        ts_ms: now_ms(),
    };
    deliver(&msg);
}

/// Send to the app; if it is down, spool the message and relaunch the app for
/// attention events.
fn deliver(msg: &HookMessage) {
    let sent = match env_nonempty("AGMEN_SOCKET") {
        Some(sock) => ipc::send(&PathBuf::from(sock), msg, SEND_TIMEOUT),
        None => Err(std::io::Error::other("AGMEN_SOCKET unset")),
    };
    let Err(e) = sent else {
        return;
    };
    eprintln!("agmen-hook: app unreachable ({e}); spooling");
    match env_nonempty("AGMEN_SPOOL") {
        Some(sp) => {
            if let Err(e) = spool::append(&PathBuf::from(sp), msg) {
                eprintln!("agmen-hook: spool append failed: {e}");
            }
        }
        None => eprintln!("agmen-hook: AGMEN_SPOOL unset; event dropped"),
    }
    if msg.event.is_attention() {
        relaunch::relaunch();
    }
}

/// Read stdin up to 1 MiB, giving up after 500 ms. `None` on timeout/error.
fn read_stdin() -> Option<Vec<u8>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let r = std::io::stdin().lock().take(STDIN_CAP).read_to_end(&mut buf);
        let _ = tx.send(r.map(|_| buf));
    });
    rx.recv_timeout(STDIN_TIMEOUT).ok()?.ok()
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
