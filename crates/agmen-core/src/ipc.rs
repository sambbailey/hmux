//! Unix-socket IPC between `agmen-hook` and the app. Implemented in Task 5.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{bail, Context};

use crate::hook_event::HookMessage;

/// How long the server waits for a connected client to send its line.
const CLIENT_READ_TIMEOUT: Duration = Duration::from_secs(1);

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
                    "another Agmen is running (socket {} is live)",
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
    /// passed to `on_msg`. Connections are handled sequentially so messages are
    /// delivered in arrival order. Malformed lines are logged and skipped.
    pub fn spawn(
        self,
        on_msg: impl Fn(HookMessage) + Send + Sync + 'static,
    ) -> std::thread::JoinHandle<()> {
        std::thread::Builder::new()
            .name("agmen-hook-server".into())
            .spawn(move || {
                for conn in self.listener.incoming() {
                    match conn {
                        Ok(stream) => handle_conn(stream, &on_msg),
                        Err(e) => eprintln!("agmen ipc: accept failed: {e}"),
                    }
                }
            })
            .expect("spawn hook server thread")
    }
}

fn handle_conn(stream: UnixStream, on_msg: &impl Fn(HookMessage)) {
    let _ = stream.set_read_timeout(Some(CLIENT_READ_TIMEOUT));
    let reader = BufReader::new(stream);
    for line in reader.lines() {
        let line = match line {
            Ok(l) => l,
            Err(e) => {
                eprintln!("agmen ipc: read failed: {e}");
                return;
            }
        };
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<HookMessage>(&line) {
            Ok(m) => on_msg(m),
            Err(e) => eprintln!("agmen ipc: skipping malformed line: {e}"),
        }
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
        let sock = dir.path().join("agmen.sock");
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
        let sock = dir.path().join("agmen.sock");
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
        let sock = dir.path().join("agmen.sock");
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
        let sock = dir.path().join("agmen.sock");
        let _live = HookServer::bind(&sock).unwrap();
        let err = HookServer::bind(&sock).unwrap_err();
        assert!(
            err.to_string().contains("another Agmen is running"),
            "{err}"
        );
        assert!(sock.exists(), "live socket must not be removed");
    }

    #[test]
    fn malformed_lines_skipped() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("agmen.sock");
        let rx = collect(HookServer::bind(&sock).unwrap());
        let mut s = std::os::unix::net::UnixStream::connect(&sock).unwrap();
        s.write_all(b"not json\n").unwrap();
        drop(s);
        send(&sock, &msg(9), Duration::from_millis(300)).unwrap();
        assert_eq!(rx.recv_timeout(Duration::from_secs(1)).unwrap(), msg(9));
    }
}
