//! A socket whose read ends early when there is something to send: one thread
//! per connection both reads and writes, and must not sit in a read while
//! output waits.

use std::io::{self, ErrorKind, Read, Write};
use std::net::TcpStream;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::sync::Arc;
use std::time::Duration;

/// Ends the read of the [`WakeStream`] that has the other half. Never waits.
#[derive(Clone)]
pub struct Waker(Arc<OwnedFd>);

/// The half a [`WakeStream`] listens to. `None` once every waker is gone.
pub struct Wakes(Option<OwnedFd>);

pub fn pair() -> io::Result<(Waker, Wakes)> {
    let mut fds = [0; 2];
    // SAFETY: `fds` has room for the two descriptors `pipe` writes.
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: both were just made and nothing else owns them.
    let [rx, tx] = fds.map(|fd| unsafe { OwnedFd::from_raw_fd(fd) });
    for fd in fds {
        // SAFETY: `fd` is open. A child process must not inherit it.
        let ok = unsafe {
            libc::fcntl(fd, libc::F_SETFL, libc::O_NONBLOCK) != -1
                && libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) != -1
        };
        if !ok {
            return Err(io::Error::last_os_error());
        }
    }
    Ok((Waker(Arc::new(tx)), Wakes(Some(rx))))
}

impl Waker {
    pub fn wake(&self) {
        // SAFETY: one byte from a live buffer. A full pipe refuses it, and
        // then the reader has a wake to find anyway.
        unsafe { libc::write(self.0.as_raw_fd(), [1u8].as_ptr().cast(), 1) };
    }
}

impl Wakes {
    /// Takes every wake there is. True if there was one.
    fn take(&mut self) -> bool {
        let mut woken = false;
        let mut b = [0u8; 4096];
        while let Some(fd) = &self.0 {
            // SAFETY: `b` has room for what is asked for.
            let n = unsafe { libc::read(fd.as_raw_fd(), b.as_mut_ptr().cast(), b.len()) };
            match n {
                0 => self.0 = None,
                n if n > 0 => woken = true,
                _ => break,
            }
        }
        woken
    }
}

/// A connected socket whose `read` gives `WouldBlock` when woken, or when
/// nothing came for `wait`.
pub struct WakeStream {
    tcp: TcpStream,
    wakes: Wakes,
    wait: Duration,
}

impl WakeStream {
    pub fn new(tcp: TcpStream, wakes: Wakes, wait: Duration) -> WakeStream {
        WakeStream { tcp, wakes, wait }
    }

    pub fn set_wait(&mut self, wait: Duration) {
        self.wait = wait;
    }
}

impl Read for WakeStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let on = |fd| libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        // poll skips a negative descriptor.
        let wakes = self.wakes.0.as_ref().map_or(-1, |fd| fd.as_raw_fd());
        let mut fds = [on(self.tcp.as_raw_fd()), on(wakes)];
        let wait = self.wait.as_millis() as libc::c_int;
        // SAFETY: `fds` holds as many entries as it says.
        if unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, wait) } < 0 {
            let e = io::Error::last_os_error();
            // Interrupted by a signal: like a wait that is over.
            return Err(match e.kind() {
                ErrorKind::Interrupted => ErrorKind::WouldBlock.into(),
                _ => e,
            });
        }
        if fds[0].revents != 0 {
            return self.tcp.read(buf);
        }
        if fds[1].revents != 0 && !self.wakes.take() {
            // Every waker is gone: from now on only the socket ends a read.
            return self.read(buf);
        }
        Err(ErrorKind::WouldBlock.into())
    }
}

impl Write for WakeStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.tcp.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.tcp.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::time::Instant;

    const LONG: Duration = Duration::from_secs(5);

    fn stream(wait: Duration) -> (WakeStream, Waker, TcpStream) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let far = TcpStream::connect(l.local_addr().unwrap()).unwrap();
        let (waker, wakes) = pair().unwrap();
        (
            WakeStream::new(l.accept().unwrap().0, wakes, wait),
            waker,
            far,
        )
    }

    fn blocked(s: &mut WakeStream) -> Duration {
        let t = Instant::now();
        let e = s.read(&mut [0; 8]).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::WouldBlock);
        t.elapsed()
    }

    #[test]
    fn a_wake_ends_the_read_early() {
        let (mut s, w, _far) = stream(LONG);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            w.wake();
            std::thread::sleep(LONG);
        });
        assert!(blocked(&mut s) < Duration::from_secs(1));
    }

    #[test]
    fn a_wake_before_the_read_counts_too() {
        let (mut s, w, _far) = stream(LONG);
        w.wake();
        assert!(blocked(&mut s) < Duration::from_secs(1));
    }

    #[test]
    fn bytes_are_read_even_when_woken_too() {
        let (mut s, w, mut far) = stream(LONG);
        far.write_all(b"hi").unwrap();
        std::thread::sleep(Duration::from_millis(20));
        w.wake();
        let mut b = [0; 8];
        assert_eq!(s.read(&mut b).unwrap(), 2);
        assert_eq!(&b[..2], b"hi");
    }

    #[test]
    fn many_wakes_never_block_and_end_one_read() {
        let (mut s, w, _far) = stream(Duration::from_millis(50));
        for _ in 0..100_000 {
            w.wake();
        }
        assert!(blocked(&mut s) < Duration::from_millis(40));
        assert!(blocked(&mut s) >= Duration::from_millis(45));
    }

    #[test]
    fn a_closed_socket_reads_zero() {
        let (mut s, _w, far) = stream(LONG);
        drop(far);
        assert_eq!(s.read(&mut [0; 8]).unwrap(), 0);
    }

    #[test]
    fn a_waker_that_is_gone_does_not_make_the_read_spin() {
        let (mut s, w, _far) = stream(Duration::from_millis(50));
        drop(w);
        assert!(blocked(&mut s) >= Duration::from_millis(45));
        assert!(blocked(&mut s) >= Duration::from_millis(45));
    }
}
