//! PTY bridge running `tmux attach` for a pane. Implemented in Task 8.

use std::io::Write;
use std::sync::Mutex;
use std::thread::JoinHandle;

use portable_pty::{ChildKiller, MasterPty};

/// Owns the PTY master, writer, attach-client killer and reader thread.
pub struct PtySession {
    #[allow(dead_code)]
    master: Mutex<Box<dyn MasterPty + Send>>,
    #[allow(dead_code)]
    writer: Mutex<Box<dyn Write + Send>>,
    #[allow(dead_code)]
    killer: Mutex<Box<dyn ChildKiller + Send + Sync>>,
    #[allow(dead_code)]
    reader: Option<JoinHandle<()>>,
}

pub fn spawn(
    _argv: &[String],
    _env: &[(String, String)],
    _cols: u16,
    _rows: u16,
    _on_data: impl FnMut(&[u8]) + Send + 'static,
    _on_exit: impl FnOnce() + Send + 'static,
) -> anyhow::Result<PtySession> {
    todo!("Task 8: pty::spawn")
}

impl PtySession {
    pub fn write(&self, _data: &[u8]) -> anyhow::Result<()> {
        todo!("Task 8: PtySession::write")
    }
    pub fn resize(&self, _cols: u16, _rows: u16) -> anyhow::Result<()> {
        todo!("Task 8: PtySession::resize")
    }
    /// Kills the attach client only; the tmux session keeps running.
    pub fn close(self) {
        todo!("Task 8: PtySession::close")
    }
}
