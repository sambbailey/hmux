//! `hmux-hook <EventName>` — invoked by Claude Code hooks.
//!
//! Contract: no-op instantly when `HMUX_AGENT_ID` is unset/empty; never
//! writes to stdout (Claude parses hook stdout, e.g. for PermissionRequest);
//! always exits 0; finishes well under 1 s (a silent open stdin is abandoned
//! after 500 ms; a still-streaming one is read for at most 3 s). Errors go to
//! stderr only.
//!
//! `hmux-hook usage` is separate: fed the statusLine JSON, it forwards plan
//! usage to the app (see [`usage`]), with the agent's model when
//! `HMUX_AGENT_ID` is set.
//!
//! `hmux-hook statusline` is hmux's own statusLine command: it forwards the
//! usage the same way, then prints one status line to stdout (see
//! [`statusline`]).
//!
//! `hmux-hook remote-tools` runs on a remote machine and serves its file and
//! command tools over stdio (see [`remote_tools`]).
//!
//! `hmux-hook remote-mcp` runs on the user's Mac and reaches such a server on
//! the remote over ssh (see [`remote_mcp`]).
//!
//! `hmux-hook acp-bridge` and `acp-join` carry a chat's adapter to the user's
//! Mac and back (see [`acp_bridge`]).

mod acp_bridge;
mod acp_host;
mod beat;
mod link_board;
mod mcp;
mod origin;
mod relaunch;
mod remote_mcp;
mod remote_tools;
mod statusline;
mod usage;

use std::io::Read;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use hmux_core::hook_event::{parse_hook, sub_ref, HookEvent, HookMessage};
use hmux_core::{ipc, spool};

/// Generous cap: payloads carry whole tool inputs (a big Write can exceed
/// 1 MiB). Anything cut off by the cap falls back to [`lenient_payload`].
const STDIN_CAP: u64 = 64 * 1024 * 1024;
/// Longest `last_assistant_message` forwarded (only a summary line is shown).
const LAST_MESSAGE_CAP: usize = 4096;
/// Longest silence on stdin before giving up (Claude normally writes the
/// payload at once and closes stdin).
const STDIN_IDLE: Duration = Duration::from_millis(500);
/// Hard cap on reading stdin, however steadily bytes trickle in.
const STDIN_DEADLINE: Duration = Duration::from_secs(3);
const SEND_TIMEOUT: Duration = Duration::from_millis(300);

fn main() {
    if std::env::args().nth(1).as_deref() == Some(relaunch::WORKER_ARG) {
        relaunch::worker();
        std::process::exit(0);
    }
    if std::env::args().nth(1).as_deref() == Some(acp_host::ARG) {
        std::process::exit(acp_host::run());
    }
    if let Some(name @ (acp_bridge::BRIDGE_ARG | acp_bridge::JOIN_ARG)) =
        std::env::args().nth(1).as_deref()
    {
        std::process::exit(acp_bridge::run(name));
    }
    if std::env::args().nth(1).as_deref() == Some(mcp::ARG) {
        std::process::exit(mcp::run());
    }
    if std::env::args().nth(1).as_deref() == Some(hmux_core::link_board::ARG) {
        std::process::exit(link_board::run());
    }
    if std::env::args().nth(1).as_deref() == Some(remote_mcp::ARG) {
        std::process::exit(remote_mcp::run());
    }
    if std::env::args().nth(1).as_deref() == Some(remote_tools::ARG) {
        std::process::exit(remote_tools::run());
    }
    if std::env::args().nth(1).as_deref() == Some(usage::ARG) {
        usage::run();
        std::process::exit(0);
    }
    if std::env::args().nth(1).as_deref() == Some(statusline::ARG) {
        statusline::run();
        std::process::exit(0);
    }
    run();
    // Exit explicitly: a stdin reader thread may still be blocked.
    std::process::exit(0);
}

/// `HMUX_<suffix>`, falling back to the pre-rename `MAVVY_<suffix>` then
/// `AGMEN_<suffix>` (sessions started by Mavvy or Agmen still carry those).
fn env_nonempty(suffix: &str) -> Option<String> {
    hmux_core::env::var(suffix)
}

fn run() {
    let Some(agent_id) = env_nonempty("AGENT_ID") else {
        return;
    };
    let Some(event_name) = std::env::args().nth(1) else {
        eprintln!("hmux-hook: missing event name");
        return;
    };
    let Some(input) = read_stdin(STDIN_CAP) else {
        eprintln!("hmux-hook: stdin not finished (idle {STDIN_IDLE:?} / cap {STDIN_DEADLINE:?})");
        return;
    };
    let payload = match serde_json::from_slice::<serde_json::Value>(&input) {
        Ok(p) => p,
        // Truncated (over the cap) or otherwise broken object: salvage the
        // few fields we need rather than lose a permission prompt.
        Err(_) if input.trim_ascii_start().starts_with(b"{") => {
            eprintln!("hmux-hook: stdin is not valid JSON; scanning for known fields");
            lenient_payload(&input)
        }
        Err(_) => {
            eprintln!("hmux-hook: stdin is not valid JSON");
            return;
        }
    };
    let Some(mut event) = parse_hook(&event_name, &payload) else {
        return;
    };
    if let HookEvent::Stopped {
        last_message: Some(m),
    }
    | HookEvent::SubagentStopped {
        last_message: Some(m),
        ..
    } = &mut event
    {
        truncate_chars(m, LAST_MESSAGE_CAP);
    }
    let msg = HookMessage {
        agent_id,
        event,
        ts_ms: now_ms(),
        pane: std::env::var("TMUX_PANE").ok().filter(|p| !p.is_empty()),
        sub: sub_ref(&payload),
        origin: origin::current(),
    };
    deliver(&msg);
}

/// Send to the app; if it is down, spool the message and relaunch the app for
/// attention events (unless a server does that).
fn deliver(msg: &HookMessage) {
    let sent = match env_nonempty("SOCKET") {
        Some(sock) => ipc::send(&PathBuf::from(sock), msg, SEND_TIMEOUT),
        None => Err(std::io::Error::other(
            "HMUX_SOCKET (or MAVVY_/AGMEN_SOCKET) unset",
        )),
    };
    let Err(e) = sent else {
        return;
    };
    eprintln!("hmux-hook: app unreachable ({e}); spooling");
    match env_nonempty("SPOOL") {
        Some(sp) => {
            if let Err(e) = spool::append(&PathBuf::from(sp), msg) {
                eprintln!("hmux-hook: spool append failed: {e}");
            }
        }
        None => eprintln!("hmux-hook: HMUX_SPOOL (or MAVVY_/AGMEN_SPOOL) unset; event dropped"),
    }
    if msg.event.is_attention() && !server_owned() {
        relaunch::relaunch();
    }
}

/// A background server owns this agent: it reads the spool when it is back,
/// and opens the app itself.
fn server_owned() -> bool {
    env_nonempty("SOCKET").is_some_and(|s| {
        PathBuf::from(s)
            .with_file_name(hmux_core::paths::SERVER_OWNED)
            .exists()
    })
}

/// Fields `parse_hook` reads.
const KNOWN_FIELDS: [&str; 9] = [
    "session_id",
    "tool_name",
    "notification_type",
    "message",
    "last_assistant_message",
    "reason",
    "agent_id",
    "agent_type",
    "agent_transcript_path",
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
        let Some(rest) = rest.strip_prefix(':') else {
            continue;
        };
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

/// Read stdin to EOF (up to `cap` bytes), or until it holds one complete
/// JSON object (so a writer that never closes stdin, or a leaked copy of the
/// pipe's write end, cannot cost the event). Gives up when no byte arrives
/// for [`STDIN_IDLE`] (stdin held open but silent) or after
/// [`STDIN_DEADLINE`] overall. A payload that is still streaming is not cut
/// off by the idle window: under load a multi-MiB pipe transfer can take
/// longer than it. `None` on timeout/error.
pub(crate) fn read_stdin(cap: u64) -> Option<Vec<u8>> {
    let (tx, rx) = mpsc::channel::<std::io::Result<Option<Vec<u8>>>>();
    std::thread::spawn(move || {
        let mut stdin = std::io::stdin().lock().take(cap);
        let mut chunk = vec![0u8; 64 * 1024];
        loop {
            match stdin.read(&mut chunk) {
                Ok(0) => {
                    let _ = tx.send(Ok(None));
                    return;
                }
                Ok(n) => {
                    if tx.send(Ok(Some(chunk[..n].to_vec()))).is_err() {
                        return;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => {
                    let _ = tx.send(Err(e));
                    return;
                }
            }
        }
    });
    let deadline = Instant::now() + STDIN_DEADLINE;
    let mut buf = Vec::new();
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(STDIN_IDLE.min(left)).ok()? {
            Ok(Some(part)) => {
                buf.extend_from_slice(&part);
                if is_complete_object(&buf) {
                    return Some(buf);
                }
            }
            Ok(None) => return Some(buf),
            Err(_) => return None,
        }
    }
}

/// True when `buf` is exactly one valid JSON object (plus whitespace). Only
/// parses when the data ends in `}`, so streaming a big payload stays linear.
fn is_complete_object(buf: &[u8]) -> bool {
    let t = buf.trim_ascii();
    t.starts_with(b"{")
        && t.ends_with(b"}")
        && serde_json::from_slice::<serde_json::Value>(t).is_ok()
}

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
