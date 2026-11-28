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

use agmen_core::hook_event::{parse_hook, HookEvent, HookMessage};
use agmen_core::{ipc, spool};

/// Generous cap: payloads carry whole tool inputs (a big Write can exceed
/// 1 MiB). Anything cut off by the cap falls back to [`lenient_payload`].
const STDIN_CAP: u64 = 64 * 1024 * 1024;
/// Longest `last_assistant_message` forwarded (only a summary line is shown).
const LAST_MESSAGE_CAP: usize = 4096;
const STDIN_TIMEOUT: Duration = Duration::from_millis(500);
const SEND_TIMEOUT: Duration = Duration::from_millis(300);

fn main() {
    if std::env::args().nth(1).as_deref() == Some(relaunch::WORKER_ARG) {
        relaunch::worker();
        std::process::exit(0);
    }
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
    let payload = match serde_json::from_slice::<serde_json::Value>(&input) {
        Ok(p) => p,
        // Truncated (over the cap) or otherwise broken object: salvage the
        // few fields we need rather than lose a permission prompt.
        Err(_) if input.trim_ascii_start().starts_with(b"{") => {
            eprintln!("agmen-hook: stdin is not valid JSON; scanning for known fields");
            lenient_payload(&input)
        }
        Err(_) => {
            eprintln!("agmen-hook: stdin is not valid JSON");
            return;
        }
    };
    let Some(mut event) = parse_hook(&event_name, &payload) else {
        return;
    };
    if let HookEvent::Stopped { last_message: Some(m) } = &mut event {
        truncate_chars(m, LAST_MESSAGE_CAP);
    }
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

/// Fields `parse_hook` reads.
const KNOWN_FIELDS: [&str; 6] = [
    "session_id",
    "tool_name",
    "notification_type",
    "message",
    "last_assistant_message",
    "reason",
];

/// Best-effort payload from invalid/truncated JSON: the first complete
/// `"key": "string"` for each field `parse_hook` needs.
fn lenient_payload(input: &[u8]) -> serde_json::Value {
    let text = String::from_utf8_lossy(input);
    let mut obj = serde_json::Map::new();
    for key in KNOWN_FIELDS {
        if let Some(v) = scan_string_field(&text, key) {
            obj.insert(key.to_string(), serde_json::Value::String(v));
        }
    }
    serde_json::Value::Object(obj)
}

fn scan_string_field(text: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let mut from = 0;
    while let Some(i) = text[from..].find(&needle) {
        let after = from + i + needle.len();
        from = after;
        let rest = text[after..].trim_start();
        let Some(rest) = rest.strip_prefix(':') else { continue };
        let rest = rest.trim_start();
        if !rest.starts_with('"') {
            continue;
        }
        // Find the closing unescaped quote.
        let bytes = rest.as_bytes();
        let mut j = 1;
        let mut esc = false;
        while j < bytes.len() {
            match bytes[j] {
                b'\\' if !esc => esc = true,
                b'"' if !esc => {
                    return serde_json::from_str::<String>(&rest[..=j]).ok();
                }
                _ => esc = false,
            }
            j += 1;
        }
        return None; // unterminated (truncated) string
    }
    None
}

fn truncate_chars(s: &mut String, max: usize) {
    if let Some((i, _)) = s.char_indices().nth(max) {
        s.truncate(i);
    }
}

/// Read stdin up to [`STDIN_CAP`], giving up after 500 ms. `None` on timeout/error.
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
