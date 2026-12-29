//! Read the models an ACP adapter offers: start it, `initialize`, open one
//! throwaway `session/new`, take the result, kill it. Used for Codex's
//! settings page and for the Claude model list. Nothing the adapter prints
//! is logged.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{json, Value};

/// Why the list couldn't be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelsError {
    NotInstalled,
    NotLoggedIn,
    Failed,
}

impl ModelsError {
    /// The kind string the UI matches on.
    pub fn kind(self) -> &'static str {
        match self {
            ModelsError::NotInstalled => "not_installed",
            ModelsError::NotLoggedIn => "not_logged_in",
            ModelsError::Failed => "failed",
        }
    }
}

const TIMEOUT: Duration = Duration::from_secs(10);
/// ACP's "authentication required" error code.
const AUTH_REQUIRED: i64 = -32000;

/// Read one reply with `id` from the adapter's lines.
fn reply(rx: &mpsc::Receiver<String>, id: u64, deadline: Instant) -> Result<Value, ModelsError> {
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let line = rx.recv_timeout(left).map_err(|_| ModelsError::Failed)?;
        let Ok(v) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if v["id"] == id && v.get("method").is_none() {
            return Ok(v);
        }
    }
}

/// Sends one request and returns the whole reply (`result` or `error`).
pub(crate) type Ask<'a> = &'a mut dyn FnMut(u64, &str, Value) -> Result<Value, ModelsError>;

/// Start `cmd` (its program, args, cwd and environment already set), let `talk`
/// ask it things over JSON-RPC lines, then kill it. It runs in its own process
/// group, so what it started goes with it.
pub(crate) fn converse<T>(
    mut cmd: Command,
    talk: impl FnOnce(Ask<'_>) -> Result<T, ModelsError>,
) -> Result<T, ModelsError> {
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map_err(|_| ModelsError::Failed)?;
    let pgid = child.id() as libc::pid_t;
    let mut stdin = child.stdin.take().expect("piped");
    let stdout = child.stdout.take().expect("piped");
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    let deadline = Instant::now() + TIMEOUT;
    let result = talk(&mut |id, method, params| {
        let msg = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        writeln!(stdin, "{msg}").map_err(|_| ModelsError::Failed)?;
        stdin.flush().map_err(|_| ModelsError::Failed)?;
        reply(&rx, id, deadline)
    });
    // SAFETY: plain signal to the process group created above.
    unsafe { libc::killpg(pgid, libc::SIGKILL) };
    let _ = child.kill();
    let _ = child.wait();
    result
}

/// Run `cmd` (an ACP adapter) for one `session/new` and return that call's `result`.
pub fn new_session(cmd: Command) -> Result<Value, ModelsError> {
    let tmp = std::env::temp_dir();
    converse(cmd, |ask| {
        let init = ask(
            1,
            "initialize",
            json!({"protocolVersion": 1, "clientCapabilities": {}, "clientInfo": {"name": "hmux", "version": env!("CARGO_PKG_VERSION")}}),
        )?;
        if init.get("error").is_some() {
            return Err(ModelsError::Failed);
        }
        if let Some(method) = super::grok::auth_method(&init["result"]) {
            let auth = ask(3, "authenticate", json!({"methodId": method}))?;
            if auth.get("error").is_some() {
                return Err(ModelsError::NotLoggedIn);
            }
        }
        let new = ask(2, "session/new", json!({"cwd": tmp, "mcpServers": []}))?;
        if new["error"]["code"] == AUTH_REQUIRED {
            return Err(ModelsError::NotLoggedIn);
        }
        if new.get("error").is_some() {
            return Err(ModelsError::Failed);
        }
        Ok(new["result"].clone())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stand-in adapter that answers `initialize` and `session/new`.
    fn fake(dir: &std::path::Path, new_reply: &str) -> Command {
        let p = dir.join("adapter.sh");
        let script = format!(
            "while read -r line; do\n id=$(printf '%s' \"$line\" | sed 's/.*\"id\":\\([0-9]*\\).*/\\1/')\n case \"$line\" in\n  *'\"initialize\"'*) printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{}}}}\\n' \"$id\" ;;\n  *'\"session/new\"'*) printf '%s\\n' '{new_reply}' | sed \"s/__ID__/$id/\" ;;\n esac\ndone\n"
        );
        std::fs::write(&p, script).unwrap();
        let mut cmd = Command::new("/bin/sh");
        cmd.arg(p);
        cmd
    }

    #[test]
    fn new_session_returns_the_result() {
        let d = tempfile::tempdir().unwrap();
        let cmd = fake(
            d.path(),
            r#"{"jsonrpc":"2.0","id":__ID__,"result":{"sessionId":"s"}}"#,
        );
        assert_eq!(new_session(cmd), Ok(json!({"sessionId": "s"})));
    }

    #[test]
    fn auth_required_is_not_logged_in() {
        let d = tempfile::tempdir().unwrap();
        let cmd = fake(
            d.path(),
            r#"{"jsonrpc":"2.0","id":__ID__,"error":{"code":-32000,"message":"Authentication required"}}"#,
        );
        assert_eq!(new_session(cmd), Err(ModelsError::NotLoggedIn));
        assert_eq!(ModelsError::NotInstalled.kind(), "not_installed");
        assert_eq!(ModelsError::NotLoggedIn.kind(), "not_logged_in");
    }
}
