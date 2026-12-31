//! `hmux-hook acp-host --dir <dir> -- <program> [args…]` — a tiny relay that
//! keeps a Claude ACP adapter running (inside tmux) across app restarts.
//!
//! The adapter's stdio is piped through here. Every line in either direction
//! is appended to `<dir>/log.jsonl` (`>` adapter→client, `<` client→adapter,
//! the line itself unchanged). One client at a time connects to
//! `<dir>/host.sock`; a newly connected client replaces the old one.
//!
//! Wire (versioned by `"hello"`): the client sends `{"hello":1}` then raw
//! JSON lines for the adapter. The host replies `{"hello":1,"pid":<adapter>}`,
//! the whole log so far, `{"live":true}`, then live `>` lines and `!` lines
//! (adapter stderr chunk as a JSON string, live only), and finally
//! `{"exited":<code or -1>}` before closing.
//!
//! Lines the disk refuses (it is full) are kept in memory, sent to a new client
//! with the rest, and written once there is room. Past [`UNWRITTEN_KEEP`] they are
//! lost, and `{"gap":true}` stands in the log for them.
//!
//! Optional `--env-file <path>` (before `--`): NUL-separated `K=V` entries,
//! read and deleted at start; the adapter then gets exactly that environment.
//!
//! Conversation text is never logged anywhere except `log.jsonl`.

use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

pub const ARG: &str = "acp-host";

const WIRE_VERSION: u64 = 1;
const STDERR_KEEP: usize = 64 * 1024;
/// How much of the log is kept in memory while the disk takes no more.
const UNWRITTEN_KEEP: usize = 16 * 1024 * 1024;
const GAP: &[u8] = b"{\"gap\":true}\n";
/// How long a client write may block before the client is dropped.
const CLIENT_WRITE_TIMEOUT: Duration = Duration::from_secs(5);
const HELLO_TIMEOUT: Duration = Duration::from_secs(5);
const KILL_GRACE: Duration = Duration::from_secs(2);
const DRAIN_WAIT: Duration = Duration::from_secs(2);

/// (dev, ino) of the socket this process bound; 0 until bound.
static SOCK_DEV: AtomicU64 = AtomicU64::new(0);
static SOCK_INO: AtomicU64 = AtomicU64::new(0);
static STOP: AtomicBool = AtomicBool::new(false);
static CHILD_PGID: AtomicI32 = AtomicI32::new(0);
static NEXT_CLIENT: AtomicU64 = AtomicU64::new(1);

struct Client {
    id: u64,
    stream: UnixStream,
}

/// The log file, and what it could not take yet.
struct Log<W> {
    file: W,
    /// What comes next in the file; it may start mid-line, after a write cut short.
    backlog: Vec<u8>,
    keep: usize,
    /// Lines were lost after the backlog: later ones are too, until it is written.
    gap: bool,
}

impl<W: Write> Log<W> {
    fn new(file: W, keep: usize) -> Self {
        Log {
            file,
            backlog: Vec::new(),
            keep,
            gap: false,
        }
    }

    /// Add one line (with its newline), after everything not written yet.
    fn append(&mut self, line: &[u8]) {
        self.write_backlog();
        if self.gap || (!self.backlog.is_empty() && self.backlog.len() + line.len() > self.keep) {
            self.gap = true;
            return;
        }
        self.backlog.extend_from_slice(line);
        self.write_backlog();
    }

    /// What the log holds beyond the file.
    fn unwritten(&self) -> Vec<u8> {
        let mut v = self.backlog.clone();
        if self.gap {
            v.extend_from_slice(GAP);
        }
        v
    }

    fn write_backlog(&mut self) {
        if self.write_out() && self.gap {
            self.gap = false;
            self.backlog.extend_from_slice(GAP);
            self.write_out();
        }
    }

    /// Write as much of the backlog as the disk takes; true once none is left.
    fn write_out(&mut self) -> bool {
        let mut done = 0;
        while done < self.backlog.len() {
            match self.file.write(&self.backlog[done..]) {
                Ok(0) => break,
                Ok(n) => done += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
        self.backlog.drain(..done);
        self.backlog.is_empty()
    }
}

struct Shared {
    log: Log<File>,
    client: Option<Client>,
}

impl Shared {
    /// Append one line to the log, then forward it to the live client.
    fn log_line(&mut self, prefix: u8, line: &[u8], forward: bool) {
        let mut buf = Vec::with_capacity(line.len() + 2);
        buf.push(prefix);
        buf.extend_from_slice(line);
        buf.push(b'\n');
        self.log.append(&buf);
        if forward {
            self.send_client(&buf);
        }
    }

    /// Write to the attached client; a failing client is dropped.
    fn send_client(&mut self, bytes: &[u8]) {
        if let Some(c) = &mut self.client {
            if c.stream.write_all(bytes).is_err() {
                // Close the socket (also ends its reader thread) so the app
                // sees EOF instead of a silently dead connection.
                let _ = c.stream.shutdown(std::net::Shutdown::Both);
                self.client = None;
            }
        }
    }
}

type SharedRef = Arc<Mutex<Shared>>;

fn lock(s: &SharedRef) -> std::sync::MutexGuard<'_, Shared> {
    s.lock().unwrap_or_else(|e| e.into_inner())
}

/// Entry point: parse args, install signal handling, run the relay. Returns
/// the process exit code.
pub fn run() -> i32 {
    let args: Vec<String> = std::env::args().skip(2).collect();
    let (dir, cmd) = match parse_args(&args) {
        Some(x) => x,
        None => {
            eprintln!("usage: hmux-hook acp-host --dir <dir> -- <program> [args...]");
            return 2;
        }
    };
    install_signals(dir.clone());
    match serve(&dir, cmd) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("hmux-hook acp-host: {e}");
            1
        }
    }
}

fn parse_args(args: &[String]) -> Option<(PathBuf, Command)> {
    use std::os::unix::ffi::OsStrExt;
    if args.first().map(String::as_str) != Some("--dir") {
        return None;
    }
    let dir = PathBuf::from(args.get(1)?);
    let mut i = 2;
    let mut env_file = None;
    if args.get(i).map(String::as_str) == Some("--env-file") {
        env_file = Some(PathBuf::from(args.get(i + 1)?));
        i += 2;
    }
    if args.get(i).map(String::as_str) != Some("--") {
        return None;
    }
    let program = args.get(i + 1)?;
    let mut cmd = Command::new(program);
    cmd.args(&args[i + 2..]);
    if let Some(f) = env_file {
        // The complete environment for the adapter; the file is single-use.
        let data = std::fs::read(&f).ok()?;
        let _ = std::fs::remove_file(&f);
        cmd.env_clear();
        for kv in data.split(|b| *b == 0).filter(|kv| !kv.is_empty()) {
            let eq = kv.iter().position(|b| *b == b'=')?;
            cmd.env(
                std::ffi::OsStr::from_bytes(&kv[..eq]),
                std::ffi::OsStr::from_bytes(&kv[eq + 1..]),
            );
        }
    }
    Some((dir, cmd))
}

pub(crate) fn ident(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    std::fs::symlink_metadata(path)
        .ok()
        .map(|m| (m.dev(), m.ino()))
}

/// Unlink `path` only if it is still the socket this process bound.
pub(crate) fn unlink_if_mine(path: &Path, mine: (u64, u64)) {
    if ident(path) == Some(mine) {
        let _ = std::fs::remove_file(path);
    }
}

extern "C" fn on_signal(_: libc::c_int) {
    STOP.store(true, Ordering::SeqCst);
}

/// SIGHUP/SIGTERM (tmux pane closing, kill): stop the adapter's process group
/// politely, then forcefully, and exit. Done on a thread; the handler only
/// sets a flag.
fn install_signals(dir: PathBuf) {
    unsafe {
        libc::signal(libc::SIGHUP, on_signal as *const () as libc::sighandler_t);
        libc::signal(libc::SIGTERM, on_signal as *const () as libc::sighandler_t);
    }
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(100));
        if !STOP.load(Ordering::SeqCst) {
            continue;
        }
        let pgid = CHILD_PGID.load(Ordering::SeqCst);
        if pgid > 0 {
            unsafe { libc::kill(-pgid, libc::SIGTERM) };
            let deadline = Instant::now() + KILL_GRACE;
            while Instant::now() < deadline && unsafe { libc::kill(-pgid, 0) } == 0 {
                std::thread::sleep(Duration::from_millis(50));
            }
            unsafe { libc::kill(-pgid, libc::SIGKILL) };
        }
        unlink_if_mine(
            &dir.join("host.sock"),
            (
                SOCK_DEV.load(Ordering::SeqCst),
                SOCK_INO.load(Ordering::SeqCst),
            ),
        );
        std::process::exit(0);
    });
}

/// Run `cmd` as the adapter and relay it until it exits; returns its exit
/// code (-1 when killed by a signal).
pub fn serve(dir: &Path, cmd: Command) -> std::io::Result<i32> {
    serve_with(dir, cmd, CLIENT_WRITE_TIMEOUT)
}

/// [`serve`], dropping a client whose writes block longer than `write_timeout`.
fn serve_with(dir: &Path, mut cmd: Command, write_timeout: Duration) -> std::io::Result<i32> {
    std::fs::create_dir_all(dir)?;
    let log = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(dir.join("log.jsonl"))?;
    // Both logs before the adapter: a disk that takes neither ends here, with
    // the io error as the tab's crash line. A write that fails later is only
    // lost (see [`Log`]); it never ends the adapter.
    let stderr_path = dir.join("stderr.log");
    let stderr_file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&stderr_path)?;
    let sock_path = dir.join("host.sock");
    let _ = std::fs::remove_file(&sock_path);

    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    let mut child = cmd.spawn()?;
    let pid = child.id();
    CHILD_PGID.store(pid as i32, Ordering::SeqCst);
    let stdin = Arc::new(Mutex::new(child.stdin.take().expect("piped stdin")));
    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");

    let listener = UnixListener::bind(&sock_path)?;
    std::fs::set_permissions(&sock_path, std::fs::Permissions::from_mode(0o600))?;
    let mine = ident(&sock_path).unwrap_or((0, 0));
    SOCK_DEV.store(mine.0, Ordering::SeqCst);
    SOCK_INO.store(mine.1, Ordering::SeqCst);
    let shared: SharedRef = Arc::new(Mutex::new(Shared {
        log: Log::new(log, UNWRITTEN_KEEP),
        client: None,
    }));

    let (done_tx, done_rx) = mpsc::channel::<()>();

    // Adapter stdout -> log + live client.
    {
        let shared = shared.clone();
        let done = done_tx.clone();
        std::thread::spawn(move || {
            let mut r = BufReader::new(stdout);
            let mut line = Vec::new();
            loop {
                line.clear();
                match r.read_until(b'\n', &mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        if line.last() == Some(&b'\n') {
                            line.pop();
                        }
                        lock(&shared).log_line(b'>', &line, true);
                    }
                }
            }
            let _ = done.send(());
        });
    }

    // Adapter stderr -> stderr.log (tail) + live client.
    {
        let shared = shared.clone();
        let path = stderr_path;
        let done = done_tx;
        std::thread::spawn(move || {
            let mut file = Some(stderr_file);
            let mut size = 0usize;
            let mut stderr = stderr;
            let mut buf = [0u8; 8192];
            loop {
                let n = match stderr.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                let chunk = &buf[..n];
                if let Some(f) = &mut file {
                    let _ = f.write_all(chunk);
                    size += n;
                    if size > STDERR_KEEP * 2 {
                        size = trim_tail(&path, &mut file);
                    }
                }
                let text = String::from_utf8_lossy(chunk);
                let mut out = String::from("!");
                out.push_str(&serde_json::to_string(&*text).unwrap_or_default());
                out.push('\n');
                lock(&shared).send_client(out.as_bytes());
            }
            let _ = done.send(());
        });
    }

    // Accept clients.
    {
        let shared = shared.clone();
        let log_path = dir.join("log.jsonl");
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                let Ok(stream) = conn else { continue };
                let (shared, stdin, log_path) = (shared.clone(), stdin.clone(), log_path.clone());
                std::thread::spawn(move || {
                    handle_client(stream, shared, stdin, pid, &log_path, write_timeout)
                });
            }
        });
    }

    let status = child.wait()?;
    let code = status.code().unwrap_or(-1);
    // Let the readers drain what the adapter wrote before it died.
    let deadline = Instant::now() + DRAIN_WAIT;
    for _ in 0..2 {
        let _ = done_rx.recv_timeout(deadline.saturating_duration_since(Instant::now()));
    }
    {
        let mut s = lock(&shared);
        s.send_client(format!("{{\"exited\":{code}}}\n").as_bytes());
        if let Some(c) = s.client.take() {
            let _ = c.stream.shutdown(std::net::Shutdown::Both);
        }
    }
    unlink_if_mine(&sock_path, mine);
    Ok(code)
}

/// Rewrite `stderr.log` to its last [`STDERR_KEEP`] bytes; returns new size.
fn trim_tail(path: &Path, file: &mut Option<File>) -> usize {
    let Ok(data) = std::fs::read(path) else {
        return 0;
    };
    let tail = &data[data.len().saturating_sub(STDERR_KEEP)..];
    *file = File::create(path)
        .ok()
        .and_then(|mut f| f.write_all(tail).ok().map(|_| f));
    tail.len()
}

fn handle_client(
    stream: UnixStream,
    shared: SharedRef,
    stdin: Arc<Mutex<ChildStdin>>,
    pid: u32,
    log_path: &Path,
    write_timeout: Duration,
) {
    let _ = stream.set_read_timeout(Some(HELLO_TIMEOUT));
    let Ok(read_half) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(read_half);
    let mut hello = String::new();
    if reader.read_line(&mut hello).is_err() {
        return;
    }
    let version = serde_json::from_str::<serde_json::Value>(hello.trim())
        .ok()
        .and_then(|v| v.get("hello").and_then(|h| h.as_u64()));
    let Some(version) = version else { return };
    if version != WIRE_VERSION {
        // Say which version we speak so a newer client can tell, then close.
        let mut w = &stream;
        let _ = w.write_all(format!("{{\"hello\":{WIRE_VERSION},\"pid\":{pid}}}\n").as_bytes());
        return;
    }
    let _ = stream.set_read_timeout(None);
    let _ = stream.set_write_timeout(Some(write_timeout));

    // Same lock as the stdout thread: replay + live marker are atomic with
    // respect to new adapter lines, so none is missed or duplicated.
    let id = NEXT_CLIENT.fetch_add(1, Ordering::SeqCst);
    {
        let mut s = lock(&shared);
        let Ok(mut w) = stream.try_clone() else {
            return;
        };
        let log = std::fs::read(log_path).unwrap_or_default();
        let sent = w
            .write_all(format!("{{\"hello\":{WIRE_VERSION},\"pid\":{pid}}}\n").as_bytes())
            .and_then(|_| w.write_all(&log))
            .and_then(|_| w.write_all(&s.log.unwritten()))
            .and_then(|_| w.write_all(b"{\"live\":true}\n"));
        if sent.is_err() {
            return;
        }
        if let Some(old) = s.client.replace(Client { id, stream: w }) {
            let _ = old.stream.shutdown(std::net::Shutdown::Both);
        }
    }

    let mut line = Vec::new();
    loop {
        line.clear();
        match reader.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                if line.last() == Some(&b'\n') {
                    line.pop();
                }
                lock(&shared).log_line(b'<', &line, false);
                line.push(b'\n');
                let mut si = stdin.lock().unwrap_or_else(|e| e.into_inner());
                let _ = si.write_all(&line).and_then(|_| si.flush());
            }
        }
    }
    let mut s = lock(&shared);
    if s.client.as_ref().map(|c| c.id) == Some(id) {
        s.client = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread::JoinHandle;

    type Host = JoinHandle<std::io::Result<i32>>;

    fn sh(script: &str) -> Command {
        let mut c = Command::new("sh");
        c.args(["-c", script]);
        c
    }

    const ECHO: &str = r#"while IFS= read -r l; do printf "%s\n" "$l"; done"#;

    fn start(dir: &Path, cmd: Command) -> Host {
        start_with(dir, cmd, CLIENT_WRITE_TIMEOUT)
    }

    /// Start a relay and wait until it accepts connections: `bind` creates
    /// the socket file before `listen`, so the file existing is not enough.
    fn start_with(dir: &Path, cmd: Command, write_timeout: Duration) -> Host {
        let d = dir.to_path_buf();
        let h = std::thread::spawn(move || serve_with(&d, cmd, write_timeout));
        let sock = dir.join("host.sock");
        let t = Instant::now();
        // The probe sends no hello, so the relay drops it without a reply.
        while UnixStream::connect(&sock).is_err() {
            assert!(
                t.elapsed() < Duration::from_secs(5),
                "host.sock never accepted a connection"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        h
    }

    struct TestClient {
        r: BufReader<UnixStream>,
        w: UnixStream,
        pid: i32,
    }

    impl TestClient {
        fn connect(dir: &Path) -> TestClient {
            let w = UnixStream::connect(dir.join("host.sock")).unwrap();
            w.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            let mut c = TestClient {
                r: BufReader::new(w.try_clone().unwrap()),
                w,
                pid: 0,
            };
            c.send(r#"{"hello":1}"#);
            let hello: serde_json::Value = serde_json::from_str(&c.line()).unwrap();
            assert_eq!(hello["hello"], 1);
            c.pid = hello["pid"].as_i64().unwrap() as i32;
            c
        }
        fn send(&mut self, l: &str) {
            self.w.write_all(format!("{l}\n").as_bytes()).unwrap();
        }
        fn line(&mut self) -> String {
            let mut s = String::new();
            assert!(self.r.read_line(&mut s).unwrap() > 0, "unexpected EOF");
            s.trim_end_matches('\n').to_string()
        }
    }

    fn kill_and_join(pid: i32, h: Host) {
        unsafe { libc::kill(pid, libc::SIGKILL) };
        let _ = h.join();
    }

    #[test]
    fn env_file_is_the_complete_environment_and_is_consumed() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("env");
        std::fs::write(&f, b"FOO=bar\0PATH=/usr/bin:/bin\0").unwrap();
        let args: Vec<String> = [
            "--dir",
            d.path().to_str().unwrap(),
            "--env-file",
            f.to_str().unwrap(),
            "--",
            "/usr/bin/env",
        ]
        .map(String::from)
        .to_vec();
        let (_, mut cmd) = parse_args(&args).unwrap();
        assert!(!f.exists());
        let out = String::from_utf8(cmd.output().unwrap().stdout).unwrap();
        let mut got: Vec<&str> = out.lines().collect();
        got.sort();
        assert_eq!(got, vec!["FOO=bar", "PATH=/usr/bin:/bin"]);
    }

    #[test]
    fn a_replaced_socket_is_not_unlinked_by_the_old_relay() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("host.sock");
        std::fs::write(&p, b"old").unwrap();
        let mine = ident(&p).unwrap();
        // Create the replacement while the old file still exists, then rename over it:
        // a remove-then-create can reuse the freed inode on Linux (same ident).
        let q = d.path().join("host.sock.new");
        std::fs::write(&q, b"new").unwrap();
        std::fs::rename(&q, &p).unwrap();
        unlink_if_mine(&p, mine);
        assert!(p.exists());
    }

    #[test]
    fn a_log_that_cannot_be_made_ends_before_the_adapter() {
        let d = tempfile::tempdir().unwrap();
        // A folder where stderr.log goes: opening it fails, as on a full disk.
        std::fs::create_dir(d.path().join("stderr.log")).unwrap();
        let ran = d.path().join("ran");
        let cmd = sh(&format!("touch '{}'", ran.display()));
        assert!(serve_with(d.path(), cmd, CLIENT_WRITE_TIMEOUT).is_err());
        assert!(!ran.exists(), "the adapter never started");
    }

    #[test]
    fn logs_both_directions_and_echoes_live() {
        let d = tempfile::tempdir().unwrap();
        let h = start(d.path(), sh(ECHO));
        let mut c = TestClient::connect(d.path());
        assert_eq!(c.line(), r#"{"live":true}"#);
        c.send(r#"{"a":1}"#);
        assert_eq!(c.line(), r#">{"a":1}"#);
        assert_eq!(
            std::fs::read_to_string(d.path().join("log.jsonl")).unwrap(),
            "<{\"a\":1}\n>{\"a\":1}\n"
        );
        kill_and_join(c.pid, h);
    }

    /// A disk with `room` bytes left; a write takes what fits, then fails.
    #[derive(Default)]
    struct Disk {
        data: Vec<u8>,
        room: usize,
    }

    impl Write for Disk {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            let n = b.len().min(self.room);
            if n == 0 {
                return Err(std::io::ErrorKind::StorageFull.into());
            }
            self.data.extend_from_slice(&b[..n]);
            self.room -= n;
            Ok(n)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn lines_a_full_disk_refused_are_written_in_order_once_there_is_room() {
        let mut log = Log::new(Disk::default(), 1000);
        log.file.room = 6;
        log.append(b">one\n");
        log.append(b">two\n"); // cut off after one byte
        log.append(b"<three\n");
        assert_eq!(log.file.data, b">one\n>");
        assert_eq!(log.unwritten(), b"two\n<three\n");
        log.file.room = 1000;
        log.append(b">four\n");
        assert_eq!(log.file.data, b">one\n>two\n<three\n>four\n");
        assert_eq!(log.unwritten(), b"");
    }

    #[test]
    fn lines_beyond_the_kept_ones_leave_one_gap_marker() {
        let mut log = Log::new(Disk::default(), 10);
        log.append(b">one\n");
        log.append(b">too long\n");
        log.append(b">x\n"); // would fit, but not after a lost line
        assert_eq!(log.unwritten(), b">one\n{\"gap\":true}\n");
        log.file.room = 1000;
        log.append(b">four\n");
        assert_eq!(log.file.data, b">one\n{\"gap\":true}\n>four\n");
        assert_eq!(log.unwritten(), b"");
    }

    #[test]
    fn a_second_client_gets_the_whole_log_then_live() {
        let d = tempfile::tempdir().unwrap();
        let h = start(d.path(), sh(ECHO));
        let mut c1 = TestClient::connect(d.path());
        assert_eq!(c1.line(), r#"{"live":true}"#);
        c1.send(r#"{"a":1}"#);
        assert_eq!(c1.line(), r#">{"a":1}"#);
        let pid = c1.pid;
        drop(c1);
        let mut c2 = TestClient::connect(d.path());
        assert_eq!(c2.line(), r#"<{"a":1}"#);
        assert_eq!(c2.line(), r#">{"a":1}"#);
        assert_eq!(c2.line(), r#"{"live":true}"#);
        c2.send(r#"{"b":2}"#);
        assert_eq!(c2.line(), r#">{"b":2}"#);
        kill_and_join(pid, h);
    }

    #[test]
    fn adapter_keeps_running_with_no_client() {
        let d = tempfile::tempdir().unwrap();
        let h = start(d.path(), sh(ECHO));
        let c = TestClient::connect(d.path());
        let pid = c.pid;
        drop(c);
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(
            unsafe { libc::kill(pid, 0) },
            0,
            "adapter died with the client"
        );
        kill_and_join(pid, h);
    }

    #[test]
    fn stderr_reaches_a_live_client() {
        let d = tempfile::tempdir().unwrap();
        // Gate on a client line so stderr is emitted only once we are live.
        let h = start(d.path(), sh("read a; echo oops >&2; read l"));
        let mut c = TestClient::connect(d.path());
        assert_eq!(c.line(), r#"{"live":true}"#);
        c.send("go");
        assert_eq!(c.line(), r#"!"oops\n""#);
        kill_and_join(c.pid, h);
    }

    #[test]
    fn adapter_exit_is_reported_and_serve_returns() {
        let d = tempfile::tempdir().unwrap();
        let h = start(d.path(), sh("read l; exit 3"));
        let mut c = TestClient::connect(d.path());
        assert_eq!(c.line(), r#"{"live":true}"#);
        c.send("bye");
        assert_eq!(c.line(), r#"{"exited":3}"#);
        assert_eq!(h.join().unwrap().unwrap(), 3);
    }

    #[test]
    fn boundary_line_arrives_once() {
        let d = tempfile::tempdir().unwrap();
        let h = start(
            d.path(),
            sh("i=1; while :; do echo $i; i=$((i+1)); sleep 0.002; done"),
        );
        // Let lines accumulate so some are replayed and more arrive live.
        std::thread::sleep(Duration::from_millis(100));
        let mut c = TestClient::connect(d.path());
        let (mut seen, mut replayed, mut live_after) = (Vec::new(), 0, None);
        while live_after.is_none_or(|at| seen.len() < at + 20) {
            let l = c.line();
            if let Some(n) = l.strip_prefix('>') {
                seen.push(n.parse::<u32>().unwrap());
            } else {
                assert_eq!(l, r#"{"live":true}"#);
                replayed = seen.len();
                live_after = Some(seen.len());
            }
        }
        assert!(replayed >= 1, "nothing was replayed before live");
        assert!(seen.len() > replayed, "nothing arrived after live");
        assert_eq!(seen, (1..=seen.len() as u32).collect::<Vec<_>>());
        kill_and_join(c.pid, h);
    }

    #[test]
    fn a_stalled_client_is_closed_after_the_write_timeout() {
        let d = tempfile::tempdir().unwrap();
        let h = start_with(
            d.path(),
            sh("yes xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx"),
            Duration::from_millis(300),
        );
        let mut c = TestClient::connect(d.path());
        // Stop reading until the buffers fill and the timeout trips, then
        // drain: the stream must end in EOF rather than hang open.
        std::thread::sleep(Duration::from_millis(1500));
        let mut s = String::new();
        loop {
            s.clear();
            match c.r.read_line(&mut s) {
                Ok(0) => break,
                Ok(_) => {}
                Err(e) => panic!("client never saw EOF: {e}"),
            }
        }
        kill_and_join(c.pid, h);
    }

    #[test]
    fn an_unsupported_hello_version_is_answered_with_ours_then_closed() {
        let d = tempfile::tempdir().unwrap();
        let h = start(d.path(), sh(ECHO));
        let mut w = UnixStream::connect(d.path().join("host.sock")).unwrap();
        w.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        w.write_all(b"{\"hello\":2}\n").unwrap();
        let mut r = BufReader::new(w.try_clone().unwrap());
        let mut l = String::new();
        r.read_line(&mut l).unwrap();
        let v: serde_json::Value = serde_json::from_str(&l).unwrap();
        assert_eq!(v["hello"], 1);
        let pid = v["pid"].as_i64().unwrap() as i32;
        l.clear();
        assert_eq!(r.read_line(&mut l).unwrap(), 0, "connection should close");
        kill_and_join(pid, h);
    }
}
