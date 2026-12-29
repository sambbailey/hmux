//! `hmux-hook acp-bridge --dir <dir>` and `acp-join --dir <dir>`, both on the
//! remote, for a Claude that runs on the user's Mac.
//!
//! The relay ([`crate::acp_host`]) starts the bridge in place of the adapter.
//! It listens on `<dir>/bridge.sock` and copies its stdio to the one client
//! that joins. The Mac runs the join over ssh, its stdio wired to the adapter:
//! relay <-> bridge <-> bridge.sock <-> join <-> ssh <-> adapter.
//!
//! The bridge first sends one byte, [`ACCEPTED`] or [`REFUSED`]; the join
//! keeps it to itself. Everything after it is copied unchanged, never logged;
//! only the Mac's beats end at the join, which leaves when they stop (see
//! [`crate::beat`]).

use std::io::{Read, Write};
use std::net::Shutdown;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use crate::acp_host::{ident, unlink_if_mine};
use crate::beat::{self, Beating};

pub const BRIDGE_ARG: &str = "acp-bridge";
pub const JOIN_ARG: &str = "acp-join";

/// How long the bridge waits for the Mac to join.
const JOIN_WAIT: Duration = Duration::from_secs(20);
const NO_APP_EXIT: i32 = 75;
const ACCEPTED: u8 = b'+';
const REFUSED: u8 = b'-';
const SOCK: &str = "bridge.sock";
const JOINED: &str = "joined";

/// Entry point for both commands; returns the process exit code.
pub fn run(name: &str) -> i32 {
    let args: Vec<String> = std::env::args().skip(2).collect();
    match args.as_slice() {
        [flag, dir] if flag == "--dir" => {
            let dir = PathBuf::from(dir);
            if name == BRIDGE_ARG {
                run_bridge(&dir, JOIN_WAIT)
            } else {
                run_join(&dir)
            }
        }
        _ => {
            eprintln!("usage: hmux-hook {name} --dir <dir>");
            2
        }
    }
}

pub fn run_bridge(dir: &Path, wait: Duration) -> i32 {
    bridge(dir, wait, std::io::stdin(), std::io::stdout())
}

pub fn run_join(dir: &Path) -> i32 {
    let input = Beating::new(std::io::stdin(), beat::silence());
    join(dir, input, std::io::stdout())
}

enum Event {
    Joined(UnixStream),
    InputEnded,
    Done,
}

/// Copy until either end gives out, flushing every chunk.
fn copy(mut from: impl Read, mut to: impl Write) {
    let mut buf = [0u8; 64 * 1024];
    loop {
        match from.read(&mut buf) {
            Ok(0) => return,
            Ok(n) => {
                if to.write_all(&buf[..n]).and_then(|_| to.flush()).is_err() {
                    return;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return,
        }
    }
}

/// The relay's input, read from the start so that its end is noticed even
/// before anyone joins; what was read waits in the channel.
fn read_ahead(
    mut input: impl Read + Send + 'static,
    events: mpsc::Sender<Event>,
) -> mpsc::Receiver<Vec<u8>> {
    let (tx, rx) = mpsc::sync_channel(64);
    std::thread::spawn(move || {
        let mut buf = [0u8; 64 * 1024];
        loop {
            match input.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if tx.send(buf[..n].to_vec()).is_err() {
                        return;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
        drop(tx);
        let _ = events.send(Event::InputEnded);
    });
    rx
}

/// Hand the first client over; refuse the rest. `joined` is left behind then:
/// hmux stops asking the app for one.
fn accept(listener: UnixListener, joined: PathBuf, events: mpsc::Sender<Event>) {
    let mut taken = false;
    for conn in listener.incoming() {
        let Ok(mut stream) = conn else { continue };
        let answer = if taken { REFUSED } else { ACCEPTED };
        if stream.write_all(&[answer]).is_ok() && !taken {
            taken = true;
            // Before anything of the client's is read, so before any answer.
            let _ = std::fs::write(&joined, "");
            let _ = events.send(Event::Joined(stream));
        }
    }
}

fn listen(path: &Path) -> std::io::Result<UnixListener> {
    let _ = std::fs::remove_file(path);
    let listener = UnixListener::bind(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}

fn bridge(
    dir: &Path,
    wait: Duration,
    input: impl Read + Send + 'static,
    output: impl Write + Send + 'static,
) -> i32 {
    let path = dir.join(SOCK);
    let listener = match listen(&path) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("hmux-hook acp-bridge: {e}");
            return 1;
        }
    };
    let mine = ident(&path).unwrap_or((0, 0));
    let (events, rx) = mpsc::channel();
    let pending = read_ahead(input, events.clone());
    let accepting = events.clone();
    let joined = dir.join(JOINED);
    let _ = std::fs::remove_file(&joined);
    std::thread::spawn(move || accept(listener, joined, accepting));
    let code = relay(&rx, wait, pending, output, events);
    unlink_if_mine(&path, mine);
    code
}

/// Wait for the client, then copy both ways until one way ends.
fn relay(
    rx: &mpsc::Receiver<Event>,
    wait: Duration,
    pending: mpsc::Receiver<Vec<u8>>,
    output: impl Write + Send + 'static,
    events: mpsc::Sender<Event>,
) -> i32 {
    let client = match rx.recv_timeout(wait) {
        Ok(Event::Joined(s)) => s,
        Ok(_) => return 0,
        Err(_) => {
            eprintln!("no-app");
            return NO_APP_EXIT;
        }
    };
    let (Ok(from_client), Ok(mut to_client)) = (client.try_clone(), client.try_clone()) else {
        return 1;
    };
    let done = events.clone();
    std::thread::spawn(move || {
        for chunk in pending {
            // A client that has gone is the other direction's to report,
            // once it has copied all the client sent.
            if to_client.write_all(&chunk).is_err() {
                return;
            }
        }
        let _ = done.send(Event::Done);
    });
    std::thread::spawn(move || {
        copy(from_client, output);
        let _ = events.send(Event::Done);
    });
    while !matches!(rx.recv(), Ok(Event::Done) | Err(_)) {}
    let _ = client.shutdown(Shutdown::Both);
    0
}

fn join(dir: &Path, input: impl Read + Send + 'static, output: impl Write + Send + 'static) -> i32 {
    let Ok(mut bridge) = UnixStream::connect(dir.join(SOCK)) else {
        eprintln!("hmux-hook acp-join: no bridge is listening");
        return 1;
    };
    let mut answer = [0];
    let answered = bridge.read_exact(&mut answer);
    if answered.is_err() || answer[0] != ACCEPTED {
        eprintln!("hmux-hook acp-join: the bridge refused the join");
        return 1;
    }
    let (Ok(from_bridge), Ok(to_bridge)) = (bridge.try_clone(), bridge.try_clone()) else {
        return 1;
    };
    // Whichever way ends first ends the join; the other thread may stay
    // blocked in a read until the process exits.
    let (tx, done) = mpsc::channel();
    let ended = tx.clone();
    std::thread::spawn(move || {
        copy(input, to_bridge);
        let _ = ended.send(());
    });
    std::thread::spawn(move || {
        copy(from_bridge, output);
        let _ = tx.send(());
    });
    let _ = done.recv();
    let _ = bridge.shutdown(Shutdown::Both);
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread::JoinHandle;
    use std::time::Instant;

    const PATIENCE: Duration = Duration::from_secs(10);

    /// One side of a bridge or join: what it is fed, what it puts out, its exit.
    struct Side {
        stdin: Option<UnixStream>,
        stdout: UnixStream,
        code: mpsc::Receiver<i32>,
        thread: JoinHandle<()>,
    }

    impl Side {
        fn start(f: impl FnOnce(UnixStream, UnixStream) -> i32 + Send + 'static) -> Side {
            let (stdin, input) = UnixStream::pair().unwrap();
            let (output, stdout) = UnixStream::pair().unwrap();
            stdout.set_read_timeout(Some(PATIENCE)).unwrap();
            let (tx, code) = mpsc::channel();
            let thread = std::thread::spawn(move || {
                let _ = tx.send(f(input, output));
            });
            Side {
                stdin: Some(stdin),
                stdout,
                code,
                thread,
            }
        }
        fn send(&mut self, bytes: &[u8]) {
            self.stdin.as_mut().unwrap().write_all(bytes).unwrap();
        }
        fn expect(&mut self, bytes: &[u8]) {
            let mut got = vec![0; bytes.len()];
            self.stdout.read_exact(&mut got).unwrap();
            assert!(got == bytes, "bytes changed on the way");
        }
        fn code(self) -> i32 {
            let code = self.code.recv_timeout(PATIENCE).expect("did not exit");
            self.thread.join().unwrap();
            code
        }
    }

    /// A bridge that is listening.
    fn bridge_in(dir: &Path, wait: Duration) -> Side {
        let old = ident(&dir.join(SOCK));
        let d = dir.to_path_buf();
        let side = Side::start(move |i, o| bridge(&d, wait, i, o));
        let t = Instant::now();
        // Connecting would be a join, so watch the file instead.
        while ident(&dir.join(SOCK)).is_none_or(|now| Some(now) == old) {
            assert!(t.elapsed() < PATIENCE, "bridge.sock never appeared");
            std::thread::sleep(Duration::from_millis(5));
        }
        // bind makes the file just before listen.
        std::thread::sleep(Duration::from_millis(20));
        side
    }

    fn join_in(dir: &Path) -> Side {
        let d = dir.to_path_buf();
        Side::start(move |i, o| join(&d, i, o))
    }

    /// Both sides, with a line through each way so the join has happened.
    fn joined(dir: &Path) -> (Side, Side) {
        let mut b = bridge_in(dir, PATIENCE);
        let mut j = join_in(dir);
        b.send(b"to mac\n");
        j.expect(b"to mac\n");
        j.send(b"to relay\n");
        b.expect(b"to relay\n");
        (b, j)
    }

    #[test]
    fn lines_sent_before_the_join_arrive_in_order() {
        let d = tempfile::tempdir().unwrap();
        let mut b = bridge_in(d.path(), PATIENCE);
        b.send(b"one\ntwo\n");
        std::thread::sleep(Duration::from_millis(100));
        b.send(b"three\n");
        let mut j = join_in(d.path());
        b.send(b"four\n\xff\0 no newline");
        j.expect(b"one\ntwo\nthree\nfour\n\xff\0 no newline");
    }

    #[test]
    fn a_client_that_reads_late_loses_nothing() {
        let d = tempfile::tempdir().unwrap();
        let mut b = bridge_in(d.path(), PATIENCE);
        let big: Vec<u8> = (0..8 << 20).map(|i| (i % 251) as u8).collect();
        let mut w = b.stdin.take().unwrap();
        let sent = big.clone();
        let writer = std::thread::spawn(move || {
            w.write_all(&sent).unwrap();
            w
        });
        let mut j = join_in(d.path());
        std::thread::sleep(Duration::from_millis(300));
        j.expect(&big);
        drop(writer.join().unwrap());
    }

    #[test]
    fn a_second_join_is_refused() {
        let d = tempfile::tempdir().unwrap();
        let (mut b, mut j) = joined(d.path());
        assert_ne!(join_in(d.path()).code(), 0);
        b.send(b"still\n");
        j.expect(b"still\n");
        j.send(b"here\n");
        b.expect(b"here\n");
    }

    #[test]
    fn the_bridge_exits_when_the_client_leaves() {
        let d = tempfile::tempdir().unwrap();
        let (b, mut j) = joined(d.path());
        // The relay's side of the bridge's stdin stays open.
        j.stdin = None;
        assert_eq!(j.code(), 0);
        let Side { stdin, code, .. } = b;
        assert_eq!(code.recv_timeout(PATIENCE), Ok(0));
        assert!(stdin.is_some());
        assert!(!d.path().join(SOCK).exists());
    }

    #[test]
    fn stdin_ending_ends_the_join_while_the_bridge_is_idle() {
        let d = tempfile::tempdir().unwrap();
        let (b, mut j) = joined(d.path());
        j.send(b"last words\n");
        j.stdin = None;
        assert_eq!(j.code(), 0);
        let mut got = Vec::new();
        let mut b = b;
        b.stdout.read_to_end(&mut got).unwrap();
        assert_eq!(got, b"last words\n");
    }

    #[test]
    fn closing_the_bridges_stdin_ends_both() {
        let d = tempfile::tempdir().unwrap();
        let (mut b, j) = joined(d.path());
        b.stdin = None;
        assert_eq!(b.code(), 0);
        // The join's stdin stays open.
        let Side { stdin, code, .. } = j;
        assert_eq!(code.recv_timeout(PATIENCE), Ok(0));
        assert!(stdin.is_some());
    }

    #[test]
    fn closing_the_bridges_stdin_before_a_join_ends_it() {
        let d = tempfile::tempdir().unwrap();
        let mut b = bridge_in(d.path(), Duration::from_secs(60));
        b.stdin = None;
        assert_eq!(b.code(), 0);
        assert!(!d.path().join(SOCK).exists());
    }

    #[test]
    fn a_join_leaves_word_and_a_new_bridge_takes_it_away() {
        let d = tempfile::tempdir().unwrap();
        let mark = d.path().join(JOINED);
        std::fs::write(&mark, "").unwrap();
        let mut b = bridge_in(d.path(), PATIENCE);
        assert!(!mark.exists(), "left by the bridge before");
        let mut j = join_in(d.path());
        b.send(b"to mac\n");
        j.expect(b"to mac\n");
        assert!(mark.exists());
    }

    #[test]
    fn no_client_in_time_exits_75() {
        let d = tempfile::tempdir().unwrap();
        let b = bridge_in(d.path(), Duration::from_millis(200));
        assert_eq!(b.code(), NO_APP_EXIT);
        assert!(!d.path().join(SOCK).exists());
    }

    #[test]
    fn join_with_no_bridge_fails_at_once() {
        let d = tempfile::tempdir().unwrap();
        assert_ne!(join_in(d.path()).code(), 0);
    }

    #[test]
    fn a_stale_socket_is_replaced_and_is_private() {
        let d = tempfile::tempdir().unwrap();
        // Held open so that its inode cannot be handed to the new socket.
        let _old = UnixListener::bind(d.path().join(SOCK)).unwrap();
        let (_b, _j) = joined(d.path());
        let mode = std::fs::metadata(d.path().join(SOCK))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn a_mac_that_goes_silent_ends_the_join_and_the_bridge() {
        let d = tempfile::tempdir().unwrap();
        let mut b = bridge_in(d.path(), PATIENCE);
        let dir = d.path().to_path_buf();
        let silence = Duration::from_millis(600);
        let mut j = Side::start(move |i, o| join(&dir, Beating::new(i, silence), o));
        for _ in 0..8 {
            std::thread::sleep(Duration::from_millis(150));
            j.send(&[beat::BEAT]);
        }
        // Alive past the silence allowed, and the beats went no further.
        j.send(b"to relay\n");
        b.expect(b"to relay\n");
        // Frozen: nothing is closed.
        let Side { stdin, code, .. } = j;
        assert_eq!(code.recv_timeout(PATIENCE), Ok(0));
        assert!(stdin.is_some());
        let Side { stdin, code, .. } = b;
        assert_eq!(code.recv_timeout(PATIENCE), Ok(0));
        assert!(stdin.is_some());
    }
}
