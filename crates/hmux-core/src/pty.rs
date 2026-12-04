//! PTY bridge running `tmux attach` for a pane.

use std::io::{Read, Write};
use std::sync::Mutex;
use std::thread::JoinHandle;

use anyhow::{anyhow, Context};
use portable_pty::{native_pty_system, ChildKiller, CommandBuilder, MasterPty, PtySize};

/// Owns the PTY master, writer, attach-client killer and reader thread.
pub struct PtySession {
    master: Mutex<Box<dyn MasterPty + Send>>,
    writer: Mutex<Box<dyn Write + Send>>,
    killer: Mutex<Box<dyn ChildKiller + Send + Sync>>,
    reader: Option<JoinHandle<()>>,
}

fn size(cols: u16, rows: u16) -> PtySize {
    PtySize {
        rows,
        cols,
        pixel_width: 0,
        pixel_height: 0,
    }
}

/// Spawn `argv` on a new PTY. `on_data` receives output chunks (up to 16 KiB);
/// `on_exit` is called once when the output stream ends.
pub fn spawn(
    argv: &[String],
    env: &[(String, String)],
    cols: u16,
    rows: u16,
    mut on_data: impl FnMut(&[u8]) + Send + 'static,
    on_exit: impl FnOnce() + Send + 'static,
) -> anyhow::Result<PtySession> {
    let (prog, args) = argv.split_first().ok_or_else(|| anyhow!("empty argv"))?;
    let pair = native_pty_system()
        .openpty(size(cols, rows))
        .context("openpty failed")?;

    let mut cmd = CommandBuilder::new(prog);
    cmd.args(args);
    cmd.env("TERM", "xterm-256color");
    for (k, v) in env {
        cmd.env(k, v);
    }

    let mut child = pair
        .slave
        .spawn_command(cmd)
        .context("spawning attach client")?;
    let killer = child.clone_killer();
    // Release our copy of the slave so EOF is seen when the child exits.
    drop(pair.slave);

    let mut reader = pair.master.try_clone_reader().context("clone pty reader")?;
    let writer = pair.master.take_writer().context("take pty writer")?;

    let handle = std::thread::Builder::new()
        .name("hmux-pty-reader".into())
        .spawn(move || {
            let mut buf = vec![0u8; 16 * 1024];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => on_data(&buf[..n]),
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
            // Reap the child so it does not linger as a zombie.
            let _ = child.wait();
            on_exit();
        })
        .context("spawning reader thread")?;

    Ok(PtySession {
        master: Mutex::new(pair.master),
        writer: Mutex::new(writer),
        killer: Mutex::new(killer),
        reader: Some(handle),
    })
}

impl PtySession {
    pub fn write(&self, data: &[u8]) -> anyhow::Result<()> {
        let mut w = self
            .writer
            .lock()
            .map_err(|_| anyhow!("pty writer poisoned"))?;
        w.write_all(data)?;
        w.flush()?;
        Ok(())
    }

    pub fn resize(&self, cols: u16, rows: u16) -> anyhow::Result<()> {
        let m = self
            .master
            .lock()
            .map_err(|_| anyhow!("pty master poisoned"))?;
        m.resize(size(cols, rows))?;
        Ok(())
    }

    /// Kills the attach client only; the tmux session keeps running.
    /// (All the work happens in `Drop`, so dropping is equally safe.)
    pub fn close(self) {}
}

impl Drop for PtySession {
    fn drop(&mut self) {
        // portable-pty's writer sends "\n" + VEOF to the PTY when dropped.
        // The tmux client would forward both to the agent as keystrokes: a
        // stray newline in Claude's prompt on every detach, and a Ctrl-D
        // (two of those exit Claude). Disable VEOF first so it sends nothing.
        if let Ok(m) = self.master.lock() {
            if let Some(fd) = m.as_raw_fd() {
                disable_veof(fd);
            }
        }
        if let Ok(mut k) = self.killer.lock() {
            let _ = k.kill();
        }
        // Reader thread ends on EOF after the client dies; don't join it from
        // a UI thread.
        drop(self.reader.take());
    }
}

fn disable_veof(fd: std::os::fd::RawFd) {
    // SAFETY: plain termios get/set on a PTY master fd we own.
    unsafe {
        let mut t: libc::termios = std::mem::zeroed();
        if libc::tcgetattr(fd, &mut t) == 0 {
            t.c_cc[libc::VEOF] = 0;
            let _ = libc::tcsetattr(fd, libc::TCSANOW, &t);
        }
    }
}
