//! Unix-socket IPC between `hootty-hook` and the app. Implemented in Task 5.

use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{bail, Context};

use crate::hook_event::HookMessage;

/// How long a connection is read on the accept thread before it is moved to
/// its own thread (keeps arrival order for normal hooks).
const INLINE_BUDGET: Duration = Duration::from_millis(25);
/// Overall deadline for one connection, however slowly it trickles bytes.
const CLIENT_DEADLINE: Duration = Duration::from_secs(2);
/// Longest accepted line.
const MAX_LINE: usize = 16 * 1024 * 1024;

/// Connect, write one JSON line, close.
///
/// Unix-socket `connect` does not block on a missing/dead socket (it fails
/// immediately), so `timeout` bounds the write.
pub fn send(socket: &Path, msg: &HookMessage, timeout: Duration) -> std::io::Result<()> {
    let mut line = serde_json::to_vec(msg).map_err(std::io::Error::other)?;
    line.push(b'\n');
    let mut stream = UnixStream::connect(socket)?;
    stream.set_write_timeout(Some(timeout))?;
    stream.write_all(&line)?;
    stream.flush()?;
    stream.shutdown(std::net::Shutdown::Write)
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
                bail!(
                    "another Hootty is running (socket {} is live)",
                    socket.display()
                );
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
        let on_msg: Arc<dyn Fn(HookMessage) + Send + Sync> = Arc::new(on_msg);
        std::thread::Builder::new()
            .name("hootty-hook-server".into())
            .spawn(move || {
                for conn in self.listener.incoming() {
                    match conn {
                        Ok(stream) => handle_conn(stream, &on_msg),
                        Err(e) => eprintln!("hootty ipc: accept failed: {e}"),
                    }
                }
            })
            .expect("spawn hook server thread")
    }
}

type OnMsg = Arc<dyn Fn(HookMessage) + Send + Sync>;

fn handle_conn(mut stream: UnixStream, on_msg: &OnMsg) {
    let start = Instant::now();
    let mut buf = Vec::new();
    if read_lines(&mut stream, &mut buf, start + INLINE_BUDGET, on_msg) {
        return;
    }
    let on_msg = on_msg.clone();
    let spawned = std::thread::Builder::new()
        .name("hootty-hook-conn".into())
        .spawn(move || {
            read_lines(&mut stream, &mut buf, start + CLIENT_DEADLINE, &on_msg);
        });
    if let Err(e) = spawned {
        eprintln!("hootty ipc: could not spawn connection thread: {e}");
    }
}

/// Read until EOF or `deadline`, delivering each complete line as it
/// arrives. Returns true when the connection is finished (EOF, error, or
/// deadline), false when the deadline passed with the client still open.
fn read_lines(stream: &mut UnixStream, buf: &mut Vec<u8>, deadline: Instant, on_msg: &OnMsg) -> bool {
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
                deliver_line(&rest, on_msg);
                return true;
            }
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                while let Some(i) = buf.iter().position(|b| *b == b'\n') {
                    let line: Vec<u8> = buf.drain(..=i).collect();
                    deliver_line(&line, on_msg);
                }
                if buf.len() > MAX_LINE {
                    eprintln!("hootty ipc: line over {MAX_LINE} bytes; dropping connection");
                    return true;
                }
            }
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                // Loop re-checks the deadline.
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => {
                eprintln!("hootty ipc: read failed: {e}");
                return true;
            }
        }
    }
}

fn deliver_line(line: &[u8], on_msg: &OnMsg) {
    if line.iter().all(u8::is_ascii_whitespace) {
        return;
    }
    match serde_json::from_slice::<HookMessage>(line) {
        Ok(m) => on_msg(m),
        Err(e) => eprintln!("hootty ipc: skipping malformed line: {e}"),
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
        let sock = dir.path().join("hootty.sock");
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
        let sock = dir.path().join("hootty.sock");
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
        let sock = dir.path().join("hootty.sock");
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
        let sock = dir.path().join("hootty.sock");
        let _live = HookServer::bind(&sock).unwrap();
        let err = HookServer::bind(&sock).unwrap_err();
        assert!(
            err.to_string().contains("another Hootty is running"),
            "{err}"
        );
        assert!(sock.exists(), "live socket must not be removed");
    }

    #[test]
    fn stalled_clients_do_not_delay_messages() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("hootty.sock");
        let rx = collect(HookServer::bind(&sock).unwrap());
        // Idle connections that never send anything (killed hook, half-open).
        let stalled: Vec<UnixStream> = (0..5).map(|_| UnixStream::connect(&sock).unwrap()).collect();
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
        let sock = dir.path().join("hootty.sock");
        let rx = collect(HookServer::bind(&sock).unwrap());
        let mut s = UnixStream::connect(&sock).unwrap();
        let mut line = serde_json::to_vec(&msg(3)).unwrap();
        line.push(b'\n');
        s.write_all(&line).unwrap();
        assert_eq!(rx.recv_timeout(Duration::from_secs(4)).unwrap(), msg(3));
        drop(s);
    }

    #[test]
    fn malformed_lines_skipped() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("hootty.sock");
        let rx = collect(HookServer::bind(&sock).unwrap());
        let mut s = std::os::unix::net::UnixStream::connect(&sock).unwrap();
        s.write_all(b"not json\n").unwrap();
        drop(s);
        send(&sock, &msg(9), Duration::from_millis(300)).unwrap();
        assert_eq!(rx.recv_timeout(Duration::from_secs(1)).unwrap(), msg(9));
    }
}
