//! The heartbeat of the two ssh links to a Claude on the user's Mac.
//!
//! A Mac that sleeps or loses its network closes nothing: sshd on the remote
//! may hold the session open for hours. So the Mac's side sends a [`BEAT`]
//! every [`EVERY`], and the remote's side takes [`SILENCE`] without a byte as
//! the end of its input.
//!
//! The time is counted with `Instant`, and only while waiting for input. That
//! clock stands still while this machine sleeps, on macOS and Linux both, so
//! waking up finds the link as old as it was: at least two beats' time is left
//! for the next one to arrive. The wall clock would call every link dead then.

use std::io::{Read, Write};
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError};
use std::time::Duration;

/// Never part of JSON, whose strings escape it: it can stand anywhere in the
/// stream and be taken out again. The app sends the same (`hmux-remotes`).
pub const BEAT: u8 = 0;
const EVERY: Duration = Duration::from_secs(15);
/// Beats that may be missed.
const MISSED: u32 = 3;

/// How often the Mac's side beats. A debug build's tests can shorten it.
pub fn every() -> Duration {
    if cfg!(debug_assertions) {
        let ms = std::env::var("HMUX_TEST_BEAT_MS").ok();
        if let Some(ms) = ms.and_then(|v| v.parse().ok()) {
            return Duration::from_millis(ms);
        }
    }
    EVERY
}

/// How long the remote's side waits for a sign of life.
pub fn silence() -> Duration {
    every() * MISSED
}

/// Input from the Mac without its beats, at its end once nothing at all has
/// come for `silence`.
pub struct Beating {
    chunks: Receiver<Vec<u8>>,
    chunk: std::io::Cursor<Vec<u8>>,
    silence: Duration,
    ended: bool,
}

impl Beating {
    pub fn new(mut input: impl Read + Send + 'static, silence: Duration) -> Beating {
        let (tx, chunks) = sync_channel(16);
        // Stays blocked in a read of a silent link until the process exits.
        std::thread::spawn(move || {
            let mut buf = [0u8; 64 * 1024];
            loop {
                match input.read(&mut buf) {
                    Ok(0) => return,
                    Ok(n) => {
                        if tx.send(buf[..n].to_vec()).is_err() {
                            return;
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(_) => return,
                }
            }
        });
        Beating {
            chunks,
            chunk: Default::default(),
            silence,
            ended: false,
        }
    }
}

impl Read for Beating {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        loop {
            let n = self.chunk.read(buf)?;
            if n > 0 || self.ended {
                return Ok(n);
            }
            match self.chunks.recv_timeout(self.silence) {
                Ok(mut chunk) => {
                    chunk.retain(|b| *b != BEAT);
                    self.chunk = std::io::Cursor::new(chunk);
                }
                // The end, or silence: either way for good.
                Err(RecvTimeoutError::Disconnected) => self.ended = true,
                Err(RecvTimeoutError::Timeout) => {
                    // Not eprintln!, which panics when stderr is closed, as
                    // it may be with the link gone.
                    let silence = self.silence;
                    let _ = writeln!(
                        std::io::stderr(),
                        "hmux-hook: nothing from the Mac for {silence:?}, ending"
                    );
                    self.ended = true;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixStream;
    use std::time::Instant;

    const MS: fn(u64) -> Duration = Duration::from_millis;

    #[test]
    fn beats_are_taken_out_wherever_they_stand() {
        let (mut mac, input) = UnixStream::pair().unwrap();
        mac.write_all(b"\0{\"a\":\0 \"b\xc3\0\xa9\"}\0\n\0\0")
            .unwrap();
        drop(mac);
        let mut got = Vec::new();
        Beating::new(input, MS(5_000))
            .read_to_end(&mut got)
            .unwrap();
        assert_eq!(got, "{\"a\": \"bé\"}\n".as_bytes());
    }

    #[test]
    fn a_link_lives_as_long_as_it_beats_and_ends_in_silence() {
        let (mut mac, input) = UnixStream::pair().unwrap();
        let mut link = Beating::new(input, MS(600));
        let beating = std::thread::spawn(move || {
            for _ in 0..10 {
                std::thread::sleep(MS(150));
                mac.write_all(&[BEAT]).unwrap();
            }
            mac.write_all(b"x").unwrap();
            mac // Kept open.
        });
        let mut buf = [0; 8];
        let began = Instant::now();
        assert_eq!(link.read(&mut buf).unwrap(), 1, "ended while it beat");
        assert!(began.elapsed() >= MS(1_400));
        let quiet = Instant::now();
        assert_eq!(link.read(&mut buf).unwrap(), 0);
        assert!(quiet.elapsed() >= MS(550));
        // And stays ended.
        let mut mac = beating.join().unwrap();
        mac.write_all(b"late").unwrap();
        std::thread::sleep(MS(50));
        assert_eq!(link.read(&mut buf).unwrap(), 0);
    }
}
