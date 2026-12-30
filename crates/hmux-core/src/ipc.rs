//! Unix-socket IPC between `hmux-hook` and the app. Implemented in Task 5.

use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Context;
use serde::{Deserialize, Serialize};

use crate::data_lock::InUse;
use crate::hook_event::HookMessage;
use crate::usage::Usage;

/// `hmux-hook usage` → app, one JSON line per statusline update: the latest
/// plan usage (account-wide) and, when the statusline runs inside an hmux
/// agent (`HMUX_AGENT_ID`), that agent's current model:
/// `{"usage": {...}, "agent_id": "a…", "model_id": "…", "model_display": "…"}`.
/// Every field is optional; an older hook sends only `usage`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UsageMessage {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<Usage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    /// Statusline `model.id`, e.g. `claude-opus-5-5`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_id: Option<String>,
    /// Statusline `model.display_name`, e.g. `Opus 5.5`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_display: Option<String>,
    /// Statusline `effort.level` (`low` … `max`), when the model reports one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// Statusline `context_window.used_percentage` (0–100), when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_pct: Option<f64>,
    /// Statusline `context_window.context_window_size`: the tokens the
    /// agent's model gets on this account (a plan may cap it below the
    /// model's maximum).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u64>,
}

impl UsageMessage {
    /// The agent and its context-window usage. `Some((id, Some(pct)))` for a
    /// reported (finite) value; `Some((id, None))` for a line that carries
    /// the agent's model but no usable value (it has none: clear it); `None`
    /// when the line says nothing about the agent.
    pub fn agent_context(&self) -> Option<(&str, Option<f64>)> {
        let id = self.agent_id.as_deref().filter(|s| !s.is_empty())?;
        let pct = self.context_pct.filter(|p| p.is_finite());
        let has_model = self.model_id.is_some() || self.model_display.is_some();
        (has_model || self.context_pct.is_some()).then_some((id, pct))
    }

    /// The agent and its effort level, when this message carries both and
    /// the level is a known one.
    pub fn agent_effort(&self) -> Option<(&str, &str)> {
        let id = self.agent_id.as_deref().filter(|s| !s.is_empty())?;
        let level = self
            .effort
            .as_deref()
            .filter(|l| crate::models::valid_effort(l))?;
        Some((id, level))
    }

    /// The agent and its model, when this message carries both.
    /// The model id and the context window Claude Code gives it, when this
    /// message carries both.
    pub fn model_window(&self) -> Option<(&str, u64)> {
        let id = self.model_id.as_deref().filter(|s| !s.is_empty())?;
        Some((id, self.context_window.filter(|w| *w > 0)?))
    }

    pub fn agent_model(&self) -> Option<(&str, Option<&str>, Option<&str>)> {
        let id = self.agent_id.as_deref().filter(|s| !s.is_empty())?;
        let (mid, disp) = (self.model_id.as_deref(), self.model_display.as_deref());
        (mid.is_some() || disp.is_some()).then_some((id, mid, disp))
    }
}

/// Wire protocol version carried in [`Request::v`].
pub const PROTOCOL_VERSION: u32 = 1;

/// `hmux` → app: one JSON line, answered with one [`Response`] line on the
/// same connection. `agent_id` is the caller's `HMUX_AGENT_ID`; `pane` and
/// `session_id` (tmux pane / Claude session) are optional caller identity
/// for pane-level features. Unknown fields are ignored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub v: u32,
    pub id: u64,
    pub agent_id: String,
    pub op: String,
    #[serde(default)]
    pub args: serde_json::Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ErrorBody {
    pub code: String,
    pub message: String,
}

/// App → `hmux`: `{"id":…,"ok":true,"data":…}` or
/// `{"id":…,"ok":false,"error":{"code":…,"message":…}}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Response {
    pub id: u64,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorBody>,
}

impl Response {
    pub fn ok(id: u64, data: serde_json::Value) -> Response {
        Response {
            id,
            ok: true,
            data: Some(data),
            error: None,
        }
    }

    pub fn err(id: u64, code: &str, message: impl Into<String>) -> Response {
        Response {
            id,
            ok: false,
            data: None,
            error: Some(ErrorBody {
                code: code.into(),
                message: message.into(),
            }),
        }
    }
}

/// Every line the server accepts. Untagged: a hook line has `agent_id`,
/// `event` and `ts_ms`; a request has `v`, `id`, `agent_id` and `op`;
/// anything else is a usage line (all fields optional), so old hooks keep
/// working unchanged. `Request` must stay before `Usage`, which matches
/// any object.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum WireMessage {
    Hook(HookMessage),
    Request(Request),
    Usage(UsageMessage),
}

/// How long a connection is read on the accept thread before it is moved to
/// its own thread (keeps arrival order for normal hooks).
const INLINE_BUDGET: Duration = Duration::from_millis(25);
/// After this many connections in a row sent nothing within the inline
/// budget, stop waiting inline for [`IDLE_WINDOW`]: a flood of silent
/// clients must not cost [`INLINE_BUDGET`] each on the accept thread.
const IDLE_STRIKES: u32 = 3;
/// How long the inline wait stays off after [`IDLE_STRIKES`] idle clients
/// (measured from the last idle one).
const IDLE_WINDOW: Duration = Duration::from_secs(1);
/// Overall deadline for one connection, however slowly it trickles bytes.
const CLIENT_DEADLINE: Duration = Duration::from_secs(2);
/// Longest accepted line.
const MAX_LINE: usize = 16 * 1024 * 1024;

/// Connect, write one JSON line, close.
///
/// Unix-socket `connect` does not block on a missing/dead socket (it fails
/// immediately), so `timeout` bounds the write.
pub fn send<T: Serialize>(socket: &Path, msg: &T, timeout: Duration) -> std::io::Result<()> {
    let mut line = serde_json::to_vec(msg).map_err(std::io::Error::other)?;
    line.push(b'\n');
    let mut stream = UnixStream::connect(socket)?;
    stream.set_write_timeout(Some(timeout))?;
    stream.write_all(&line)?;
    stream.flush()?;
    stream.shutdown(std::net::Shutdown::Write)
}

/// Send `req` and wait up to `timeout` for the one-line reply.
pub fn request(socket: &Path, req: &Request, timeout: Duration) -> std::io::Result<Response> {
    let deadline = Instant::now() + timeout;
    let mut line = serde_json::to_vec(req).map_err(std::io::Error::other)?;
    line.push(b'\n');
    let mut stream = UnixStream::connect(socket)?;
    stream.set_write_timeout(Some(timeout))?;
    stream.write_all(&line)?;
    stream.flush()?;
    stream.shutdown(std::net::Shutdown::Write)?;
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(std::io::Error::new(
                ErrorKind::TimedOut,
                "no reply from hmux",
            ));
        }
        let _ = stream.set_read_timeout(Some(left));
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if buf.contains(&b'\n') {
                    break;
                }
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                return Err(std::io::Error::new(
                    ErrorKind::TimedOut,
                    "no reply from hmux",
                ));
            }
            Err(e) => return Err(e),
        }
    }
    serde_json::from_slice(buf.trim_ascii())
        .map_err(|e| std::io::Error::new(ErrorKind::InvalidData, e))
}

#[derive(Debug)]
pub struct HookServer {
    listener: UnixListener,
    path: PathBuf,
}

impl HookServer {
    /// Bind the socket. An existing file at `socket` is removed only if nothing
    /// answers on it (stale, e.g. after a crash); a live server → error.
    pub fn bind(socket: &Path) -> anyhow::Result<HookServer> {
        if std::fs::symlink_metadata(socket).is_ok() {
            if UnixStream::connect(socket).is_ok() {
                let msg = format!(
                    "another hmux is running (socket {} is live)",
                    socket.display()
                );
                return Err(InUse(msg).into());
            }
            std::fs::remove_file(socket)
                .with_context(|| format!("removing stale socket {}", socket.display()))?;
        }
        let listener =
            UnixListener::bind(socket).with_context(|| format!("binding {}", socket.display()))?;
        std::fs::set_permissions(socket, std::fs::Permissions::from_mode(0o600))
            .with_context(|| format!("chmod 0600 {}", socket.display()))?;
        Ok(HookServer {
            listener,
            path: socket.to_path_buf(),
        })
    }

    /// Socket path this server is bound to.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Accept connections on a background thread; each JSON line received is
    /// passed to `on_msg`. A connection is first read inline for a short
    /// budget so well-behaved clients (which write one line and shut down)
    /// are delivered in arrival order; a client that has not finished by then
    /// is moved to its own thread with an overall deadline, so idle or
    /// trickling clients never delay others. Malformed lines are skipped.
    pub fn spawn(
        self,
        on_msg: impl Fn(HookMessage) + Send + Sync + 'static,
    ) -> std::thread::JoinHandle<()> {
        self.spawn_with(on_msg, |_| {})
    }

    /// [`HookServer::spawn`], also passing usage lines (plan usage and/or an
    /// agent's model) to `on_usage`. Requests are answered `unsupported`.
    pub fn spawn_with(
        self,
        on_hook: impl Fn(HookMessage) + Send + Sync + 'static,
        on_usage: impl Fn(UsageMessage) + Send + Sync + 'static,
    ) -> std::thread::JoinHandle<()> {
        self.spawn_full(on_hook, on_usage, |r| {
            Response::err(r.id, "unsupported", "this hmux does not serve requests")
        })
    }

    /// [`HookServer::spawn_with`], also answering [`Request`]s: each runs
    /// `on_request` on its own thread (handlers may call tmux), never on the
    /// accept thread, and its [`Response`] is written back on the connection.
    /// A request whose `v` is not [`PROTOCOL_VERSION`] is answered with a
    /// `version` error without calling `on_request`.
    pub fn spawn_full(
        self,
        on_hook: impl Fn(HookMessage) + Send + Sync + 'static,
        on_usage: impl Fn(UsageMessage) + Send + Sync + 'static,
        on_request: impl Fn(Request) -> Response + Send + Sync + 'static,
    ) -> std::thread::JoinHandle<()> {
        let h = Arc::new(Handlers {
            on_hook: Box::new(on_hook),
            on_usage: Box::new(on_usage),
            on_request: Box::new(on_request),
        });
        std::thread::Builder::new()
            .name("hmux-hook-server".into())
            .spawn(move || {
                let mut idle = IdleState::default();
                for conn in self.listener.incoming() {
                    match conn {
                        Ok(stream) => handle_conn(stream, &h, &mut idle),
                        Err(e) => eprintln!("hmux ipc: accept failed: {e}"),
                    }
                }
            })
            .expect("spawn hook server thread")
    }
}

/// Idle-client bookkeeping for the accept thread (see [`IDLE_STRIKES`]).
#[derive(Default)]
struct IdleState {
    strikes: u32,
    last: Option<Instant>,
}

impl IdleState {
    /// The inline read budget for the next connection.
    fn budget(&self, now: Instant) -> Duration {
        let recent = self
            .last
            .is_some_and(|t| now.duration_since(t) < IDLE_WINDOW);
        if self.strikes >= IDLE_STRIKES && recent {
            Duration::ZERO
        } else {
            INLINE_BUDGET
        }
    }

    /// A connection was read inline: finished (`true`) or still open and
    /// silent (`false`, one more strike).
    fn record(&mut self, finished: bool, now: Instant) {
        if finished {
            self.strikes = 0;
        } else {
            let stale = self
                .last
                .is_none_or(|t| now.duration_since(t) >= IDLE_WINDOW);
            self.strikes = if stale { 1 } else { self.strikes + 1 };
            self.last = Some(now);
        }
    }
}

struct Handlers {
    on_hook: Box<dyn Fn(HookMessage) + Send + Sync>,
    on_usage: Box<dyn Fn(UsageMessage) + Send + Sync>,
    on_request: Box<dyn Fn(Request) -> Response + Send + Sync>,
}

/// How long a reply may take to write.
const REPLY_TIMEOUT: Duration = Duration::from_secs(2);

fn handle_conn(mut stream: UnixStream, h: &Arc<Handlers>, idle: &mut IdleState) {
    let start = Instant::now();
    let mut buf = Vec::new();
    let budget = idle.budget(start);
    let finished = read_lines(&mut stream, &mut buf, start + budget, h);
    // A zero budget learns nothing about the client: only real waits count.
    if !budget.is_zero() {
        idle.record(finished, Instant::now());
    }
    if finished {
        return;
    }
    let h = h.clone();
    let spawned = std::thread::Builder::new()
        .name("hmux-hook-conn".into())
        .spawn(move || {
            read_lines(&mut stream, &mut buf, start + CLIENT_DEADLINE, &h);
        });
    if let Err(e) = spawned {
        eprintln!("hmux ipc: could not spawn connection thread: {e}");
    }
}

/// Read until EOF or `deadline`, delivering each complete line as it
/// arrives. Returns true when the connection is finished (EOF, error, or
/// deadline), false when the deadline passed with the client still open.
fn read_lines(
    stream: &mut UnixStream,
    buf: &mut Vec<u8>,
    deadline: Instant,
    h: &Arc<Handlers>,
) -> bool {
    let mut chunk = [0u8; 8192];
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return false;
        }
        // macOS rejects setsockopt (EINVAL) once the peer has shut down;
        // then the data and EOF are already buffered and read won't block.
        let _ = stream.set_read_timeout(Some(left));
        match stream.read(&mut chunk) {
            Ok(0) => {
                // EOF: a final line without a trailing newline counts too.
                let rest = std::mem::take(buf);
                deliver_line(&rest, stream, h);
                return true;
            }
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                while let Some(i) = buf.iter().position(|b| *b == b'\n') {
                    let line: Vec<u8> = buf.drain(..=i).collect();
                    deliver_line(&line, stream, h);
                }
                if buf.len() > MAX_LINE {
                    eprintln!("hmux ipc: line over {MAX_LINE} bytes; dropping connection");
                    return true;
                }
            }
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                // Loop re-checks the deadline.
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => {
                eprintln!("hmux ipc: read failed: {e}");
                return true;
            }
        }
    }
}

fn deliver_line(line: &[u8], stream: &UnixStream, h: &Arc<Handlers>) {
    if line.iter().all(u8::is_ascii_whitespace) {
        return;
    }
    match serde_json::from_slice::<WireMessage>(line) {
        Ok(WireMessage::Hook(m)) => (h.on_hook)(m),
        Ok(WireMessage::Usage(m)) => (h.on_usage)(m),
        Ok(WireMessage::Request(r)) => {
            let Ok(mut out) = stream.try_clone() else {
                eprintln!("hmux ipc: cannot clone stream for reply");
                return;
            };
            let h = h.clone();
            let spawned = std::thread::Builder::new()
                .name("hmux-request".into())
                .spawn(move || {
                    let resp = if r.v != PROTOCOL_VERSION {
                        Response::err(
                            r.id,
                            "version",
                            format!("unsupported protocol version {}", r.v),
                        )
                    } else {
                        (h.on_request)(r)
                    };
                    let Ok(mut bytes) = serde_json::to_vec(&resp) else {
                        return;
                    };
                    bytes.push(b'\n');
                    let _ = out.set_write_timeout(Some(REPLY_TIMEOUT));
                    let _ = out.write_all(&bytes);
                    let _ = out.flush();
                });
            if let Err(e) = spawned {
                eprintln!("hmux ipc: could not spawn request thread: {e}");
            }
        }
        Err(e) => eprintln!("hmux ipc: skipping malformed line: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hook_event::HookEvent;
    use std::sync::mpsc;
    use std::sync::Mutex;

    fn msg(i: u64) -> HookMessage {
        HookMessage {
            agent_id: "a000001".into(),
            event: HookEvent::PromptSubmitted,
            ts_ms: i,
            pane: None,
            sub: None,
            origin: None,
        }
    }

    fn collect(server: HookServer) -> mpsc::Receiver<HookMessage> {
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let _h = server.spawn(move |m| {
            let _ = tx.lock().unwrap().send(m);
        });
        rx
    }

    #[test]
    fn send_and_receive() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("hmux.sock");
        let rx = collect(HookServer::bind(&sock).unwrap());
        for i in 0..3 {
            send(&sock, &msg(i), Duration::from_millis(300)).unwrap();
        }
        let deadline = std::time::Instant::now() + Duration::from_secs(1);
        let mut got = vec![];
        while got.len() < 3 {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            got.push(rx.recv_timeout(left).expect("message within 1s"));
        }
        assert_eq!(got, vec![msg(0), msg(1), msg(2)]);
    }

    #[test]
    fn socket_mode_is_0600() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("hmux.sock");
        let _server = HookServer::bind(&sock).unwrap();
        let mode = std::fs::metadata(&sock).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    #[test]
    fn send_fails_without_server() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("none.sock");
        assert!(send(&sock, &msg(0), Duration::from_millis(300)).is_err());
    }

    #[test]
    fn bind_replaces_stale_socket() {
        let dir = tempfile::tempdir().unwrap();
        // Plain file at the path.
        let sock = dir.path().join("hmux.sock");
        std::fs::write(&sock, b"junk").unwrap();
        drop(HookServer::bind(&sock).expect("bind over plain file"));
        // Dead socket: bind a listener, drop it without unlinking.
        let sock2 = dir.path().join("dead.sock");
        drop(UnixListener::bind(&sock2).unwrap());
        assert!(sock2.exists());
        let rx = collect(HookServer::bind(&sock2).expect("bind over dead socket"));
        send(&sock2, &msg(7), Duration::from_millis(300)).unwrap();
        assert_eq!(rx.recv_timeout(Duration::from_secs(1)).unwrap(), msg(7));
    }

    #[test]
    fn bind_refuses_live_server() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("hmux.sock");
        let _live = HookServer::bind(&sock).unwrap();
        let err = HookServer::bind(&sock).unwrap_err();
        assert!(err.to_string().contains("another hmux is running"), "{err}");
        assert!(sock.exists(), "live socket must not be removed");
    }

    #[test]
    fn stalled_clients_do_not_delay_messages() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("hmux.sock");
        let rx = collect(HookServer::bind(&sock).unwrap());
        // Idle connections that never send anything (killed hook, half-open).
        let stalled: Vec<UnixStream> = (0..5)
            .map(|_| UnixStream::connect(&sock).unwrap())
            .collect();
        // One that trickles bytes and never finishes.
        let mut trickle = UnixStream::connect(&sock).unwrap();
        trickle.write_all(b"{\"agent_id\"").unwrap();
        let start = std::time::Instant::now();
        send(&sock, &msg(5), Duration::from_millis(300)).unwrap();
        assert_eq!(rx.recv_timeout(Duration::from_secs(3)).unwrap(), msg(5));
        assert!(
            start.elapsed() < Duration::from_millis(400),
            "delivered after {:?}",
            start.elapsed()
        );
        drop(stalled);
        drop(trickle);
    }

    #[test]
    fn message_without_shutdown_delivered_after_deadline() {
        // A client that sends a full line but keeps the connection open still
        // gets its message through (bounded by the per-connection deadline).
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("hmux.sock");
        let rx = collect(HookServer::bind(&sock).unwrap());
        let mut s = UnixStream::connect(&sock).unwrap();
        let mut line = serde_json::to_vec(&msg(3)).unwrap();
        line.push(b'\n');
        s.write_all(&line).unwrap();
        assert_eq!(rx.recv_timeout(Duration::from_secs(4)).unwrap(), msg(3));
        drop(s);
    }

    #[test]
    fn usage_and_hook_lines_routed() {
        use crate::usage::UsageWindow;
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("hmux.sock");
        let (htx, hrx) = mpsc::channel();
        let (utx, urx) = mpsc::channel();
        let (htx, utx) = (Mutex::new(htx), Mutex::new(utx));
        let _h = HookServer::bind(&sock).unwrap().spawn_with(
            move |m| {
                let _ = htx.lock().unwrap().send(m);
            },
            move |u| {
                let _ = utx.lock().unwrap().send(u);
            },
        );
        let usage = Usage {
            five_hour: Some(UsageWindow {
                poll_only: false,
                pct: 26.0,
                resets_at: Some(1_764_445_800),
            }),
            seven_day: None,
            observed_ms: 99,
            source: crate::usage::UsageSource::default(),
            no_session: false,
        };
        let um = UsageMessage {
            usage: Some(usage),
            ..Default::default()
        };
        send(&sock, &um, Duration::from_millis(300)).unwrap();
        send(&sock, &msg(4), Duration::from_millis(300)).unwrap();
        assert_eq!(urx.recv_timeout(Duration::from_secs(1)).unwrap(), um);
        assert_eq!(hrx.recv_timeout(Duration::from_secs(1)).unwrap(), msg(4));
        assert!(urx.try_recv().is_err() && hrx.try_recv().is_err());
    }

    #[test]
    fn usage_wire_shape() {
        let line = r#"{"usage":{"five_hour":{"pct":26.0,"resets_at":5},"seven_day":null,"observed_ms":1}}"#;
        let m: WireMessage = serde_json::from_str(line).unwrap();
        let WireMessage::Usage(u) = m else {
            panic!("not a usage line")
        };
        assert_eq!(u.usage.as_ref().map(|u| u.observed_ms), Some(1));
        assert_eq!(u.agent_model(), None, "old hook: no agent fields");
        let h: WireMessage = serde_json::from_slice(&serde_json::to_vec(&msg(2)).unwrap()).unwrap();
        assert_eq!(h, WireMessage::Hook(msg(2)));
    }

    #[test]
    fn usage_wire_with_agent_model() {
        let line = r#"{"usage":{"five_hour":null,"seven_day":null,"observed_ms":3},"agent_id":"a000001","model_id":"claude-opus-5-5","model_display":"Opus 5.5"}"#;
        let WireMessage::Usage(u) = serde_json::from_str(line).unwrap() else {
            panic!("not a usage line")
        };
        assert_eq!(
            u.agent_model(),
            Some(("a000001", Some("claude-opus-5-5"), Some("Opus 5.5")))
        );
        // Model only (no rate limits, e.g. an API-key login).
        let line = r#"{"agent_id":"a000001","model_display":"Sonnet 4.5"}"#;
        let WireMessage::Usage(u) = serde_json::from_str(line).unwrap() else {
            panic!("not a usage line")
        };
        assert_eq!(u.usage, None);
        assert_eq!(u.agent_model(), Some(("a000001", None, Some("Sonnet 4.5"))));
        // An agent without a model, or a model without an agent: nothing to record.
        let only_agent = UsageMessage {
            agent_id: Some("a1".into()),
            ..Default::default()
        };
        assert_eq!(only_agent.agent_model(), None);
        let only_model = UsageMessage {
            model_id: Some("x".into()),
            ..Default::default()
        };
        assert_eq!(only_model.agent_model(), None);
        // Absent fields are left out on the wire.
        assert_eq!(
            serde_json::to_string(&only_agent).unwrap(),
            r#"{"agent_id":"a1"}"#
        );
    }

    #[test]
    fn malformed_lines_skipped() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("hmux.sock");
        let rx = collect(HookServer::bind(&sock).unwrap());
        let mut s = std::os::unix::net::UnixStream::connect(&sock).unwrap();
        s.write_all(b"not json\n").unwrap();
        drop(s);
        send(&sock, &msg(9), Duration::from_millis(300)).unwrap();
        assert_eq!(rx.recv_timeout(Duration::from_secs(1)).unwrap(), msg(9));
    }

    #[test]
    fn request_round_trips_through_wire_message() {
        let line = r#"{"v":1,"id":7,"agent_id":"a1","op":"term.ls","args":{"x":1}}"#;
        let WireMessage::Request(r) = serde_json::from_str(line).unwrap() else {
            panic!("not a request")
        };
        assert_eq!(
            (r.v, r.id, r.agent_id.as_str(), r.op.as_str()),
            (1, 7, "a1", "term.ls")
        );
        assert_eq!(r.args["x"], 1);
        assert_eq!(r.pane, None);
        let h: WireMessage = serde_json::from_slice(&serde_json::to_vec(&msg(2)).unwrap()).unwrap();
        assert_eq!(h, WireMessage::Hook(msg(2)));
        assert!(matches!(
            serde_json::from_str::<WireMessage>("{}").unwrap(),
            WireMessage::Usage(_)
        ));
    }

    #[test]
    fn request_ignores_unknown_fields() {
        let line = r#"{"v":1,"id":1,"agent_id":"a","op":"x","future":true}"#;
        assert!(matches!(
            serde_json::from_str::<WireMessage>(line).unwrap(),
            WireMessage::Request(_)
        ));
    }

    #[test]
    fn response_err_shape() {
        let r = Response::err(3, "not_found", "no such tab");
        assert!(!r.ok);
        assert_eq!(r.id, 3);
        assert_eq!(r.error.as_ref().unwrap().code, "not_found");
        let ok = Response::ok(4, serde_json::json!({"a": 1}));
        assert!(ok.ok && ok.error.is_none());
        assert_eq!(ok.data.unwrap()["a"], 1);
    }

    fn req(id: u64, op: &str, args: serde_json::Value) -> Request {
        Request {
            v: PROTOCOL_VERSION,
            id,
            agent_id: "a1".into(),
            op: op.into(),
            args,
            pane: None,
            session_id: None,
        }
    }

    fn echo_server(sock: &Path, delay: Duration) -> mpsc::Receiver<HookMessage> {
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let _h = HookServer::bind(sock).unwrap().spawn_full(
            move |m| {
                let _ = tx.lock().unwrap().send(m);
            },
            |_| {},
            move |r| {
                std::thread::sleep(delay);
                Response::ok(r.id, r.args)
            },
        );
        rx
    }

    #[test]
    fn request_gets_reply() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("hmux.sock");
        let _rx = echo_server(&sock, Duration::ZERO);
        let r = request(
            &sock,
            &req(5, "echo", serde_json::json!({"k": "v"})),
            Duration::from_secs(2),
        )
        .unwrap();
        assert!(r.ok);
        assert_eq!(
            (r.id, r.data.unwrap()["k"].clone()),
            (5, serde_json::json!("v"))
        );
    }

    #[test]
    fn slow_request_does_not_block_hooks() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("hmux.sock");
        let rx = echo_server(&sock, Duration::from_millis(500));
        let s2 = sock.clone();
        let t = std::thread::spawn(move || {
            request(
                &s2,
                &req(1, "echo", serde_json::json!(null)),
                Duration::from_secs(3),
            )
        });
        std::thread::sleep(Duration::from_millis(100));
        let start = Instant::now();
        send(&sock, &msg(1), Duration::from_millis(300)).unwrap();
        assert_eq!(rx.recv_timeout(Duration::from_secs(1)).unwrap(), msg(1));
        assert!(
            start.elapsed() < Duration::from_millis(100),
            "{:?}",
            start.elapsed()
        );
        assert!(t.join().unwrap().unwrap().ok);
    }

    #[test]
    fn wrong_version_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("hmux.sock");
        let called = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let c = called.clone();
        let _h = HookServer::bind(&sock).unwrap().spawn_full(
            |_| {},
            |_| {},
            move |r| {
                c.store(true, std::sync::atomic::Ordering::SeqCst);
                Response::ok(r.id, serde_json::json!(null))
            },
        );
        let mut bad = req(2, "echo", serde_json::json!(null));
        bad.v = 99;
        let r = request(&sock, &bad, Duration::from_secs(2)).unwrap();
        assert!(!r.ok);
        assert_eq!(r.error.unwrap().code, "version");
        assert!(!called.load(std::sync::atomic::Ordering::SeqCst));
    }

    #[test]
    fn hung_handler_times_out_client() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("hmux.sock");
        let _rx = echo_server(&sock, Duration::from_secs(3));
        let start = Instant::now();
        let e = request(
            &sock,
            &req(1, "echo", serde_json::json!(null)),
            Duration::from_millis(300),
        )
        .unwrap_err();
        assert_eq!(e.kind(), ErrorKind::TimedOut);
        assert!(start.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn spawn_with_answers_requests_unsupported() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("hmux.sock");
        let _h = HookServer::bind(&sock).unwrap().spawn_with(|_| {}, |_| {});
        let r = request(
            &sock,
            &req(1, "x", serde_json::json!(null)),
            Duration::from_secs(2),
        )
        .unwrap();
        assert_eq!(r.error.unwrap().code, "unsupported");
    }

    #[test]
    fn usage_wire_with_effort_round_trips() {
        let line = r#"{"agent_id":"a1","effort":"high"}"#;
        let WireMessage::Usage(u) = serde_json::from_str(line).unwrap() else {
            panic!("not a usage line")
        };
        assert_eq!(u.effort.as_deref(), Some("high"));
        assert_eq!(serde_json::to_string(&u).unwrap(), line);
        // Absent on older hooks, and left out when unset.
        let old = UsageMessage {
            agent_id: Some("a1".into()),
            ..Default::default()
        };
        assert_eq!(serde_json::to_string(&old).unwrap(), r#"{"agent_id":"a1"}"#);
    }

    #[test]
    fn agent_effort_needs_agent_and_valid_level() {
        let mk = |agent: Option<&str>, effort: Option<&str>| UsageMessage {
            agent_id: agent.map(str::to_string),
            effort: effort.map(str::to_string),
            ..Default::default()
        };
        assert_eq!(
            mk(Some("a1"), Some("xhigh")).agent_effort(),
            Some(("a1", "xhigh"))
        );
        assert_eq!(mk(None, Some("high")).agent_effort(), None);
        assert_eq!(mk(Some(""), Some("high")).agent_effort(), None);
        assert_eq!(mk(Some("a1"), None).agent_effort(), None);
        assert_eq!(mk(Some("a1"), Some("ultracode")).agent_effort(), None);
        assert_eq!(mk(Some("a1"), Some("")).agent_effort(), None);
    }

    #[test]
    fn many_idle_clients_do_not_delay_a_reply() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("hmux.sock");
        let _rx = echo_server(&sock, Duration::ZERO);
        // 100 clients that connect and never send a byte.
        let idle: Vec<UnixStream> = (0..100)
            .map(|_| UnixStream::connect(&sock).unwrap())
            .collect();
        let start = Instant::now();
        let r = request(
            &sock,
            &req(1, "echo", serde_json::json!(null)),
            Duration::from_secs(5),
        )
        .unwrap();
        assert!(r.ok);
        assert!(
            start.elapsed() < Duration::from_millis(500),
            "reply took {:?}",
            start.elapsed()
        );
        drop(idle);
    }

    #[test]
    fn hooks_still_arrive_in_order_after_idle_clients_settle() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("hmux.sock");
        let rx = collect(HookServer::bind(&sock).unwrap());
        let idle: Vec<UnixStream> = (0..10)
            .map(|_| UnixStream::connect(&sock).unwrap())
            .collect();
        for i in 0..5 {
            send(&sock, &msg(i), Duration::from_millis(300)).unwrap();
        }
        let mut got = vec![];
        for _ in 0..5 {
            got.push(rx.recv_timeout(Duration::from_secs(2)).unwrap());
        }
        got.sort_by_key(|m| m.ts_ms);
        assert_eq!(
            got,
            (0..5).map(msg).collect::<Vec<_>>(),
            "every hook delivered"
        );
        drop(idle);
        // After a quiet second the server reads inline again: order preserved.
        std::thread::sleep(Duration::from_millis(1100));
        for i in 10..15 {
            send(&sock, &msg(i), Duration::from_millis(300)).unwrap();
        }
        let got: Vec<u64> = (0..5)
            .map(|_| rx.recv_timeout(Duration::from_secs(2)).unwrap().ts_ms)
            .collect();
        assert_eq!(
            got,
            vec![10, 11, 12, 13, 14],
            "arrival order after the strike window"
        );
    }

    #[test]
    fn usage_wire_with_context_round_trips() {
        let line = r#"{"agent_id":"a1","model_display":"Opus 5.5","context_pct":6.5}"#;
        let WireMessage::Usage(u) = serde_json::from_str(line).unwrap() else {
            panic!("not a usage line")
        };
        assert_eq!(u.context_pct, Some(6.5));
        assert_eq!(serde_json::to_string(&u).unwrap(), line);
        let old = UsageMessage {
            agent_id: Some("a1".into()),
            ..Default::default()
        };
        assert_eq!(
            serde_json::to_string(&old).unwrap(),
            r#"{"agent_id":"a1"}"#,
            "left out when unset"
        );
    }

    #[test]
    fn agent_context_needs_agent_and_a_model_or_context_line() {
        let mk = |agent: Option<&str>, model: Option<&str>, ctx: Option<f64>| UsageMessage {
            agent_id: agent.map(str::to_string),
            model_display: model.map(str::to_string),
            context_pct: ctx,
            ..Default::default()
        };
        assert_eq!(
            mk(Some("a1"), Some("Opus"), Some(6.0)).agent_context(),
            Some(("a1", Some(6.0)))
        );
        assert_eq!(
            mk(Some("a1"), Some("Opus"), None).agent_context(),
            Some(("a1", None)),
            "model line, no value: clear"
        );
        assert_eq!(
            mk(Some("a1"), None, Some(70.0)).agent_context(),
            Some(("a1", Some(70.0))),
            "context alone counts"
        );
        assert_eq!(
            mk(Some("a1"), None, None).agent_context(),
            None,
            "nothing about the agent"
        );
        assert_eq!(mk(None, Some("Opus"), Some(6.0)).agent_context(), None);
        assert_eq!(mk(Some(""), Some("Opus"), Some(6.0)).agent_context(), None);
        assert_eq!(
            mk(Some("a1"), Some("Opus"), Some(f64::NAN)).agent_context(),
            Some(("a1", None)),
            "NaN is missing"
        );
        assert_eq!(
            mk(Some("a1"), Some("Opus"), Some(f64::INFINITY)).agent_context(),
            Some(("a1", None))
        );
    }
}
