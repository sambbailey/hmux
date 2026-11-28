//! Unix-socket IPC between `agmen-hook` and the app. Implemented in Task 5.

use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::hook_event::HookMessage;

/// Connect, write one JSON line, close.
pub fn send(_socket: &Path, _msg: &HookMessage, _timeout: Duration) -> std::io::Result<()> {
    todo!("Task 5: ipc::send")
}

#[derive(Debug)]
pub struct HookServer {
    #[allow(dead_code)]
    listener: UnixListener,
    #[allow(dead_code)]
    path: PathBuf,
}

impl HookServer {
    pub fn bind(_socket: &Path) -> anyhow::Result<HookServer> {
        todo!("Task 5: HookServer::bind")
    }

    pub fn spawn(
        self,
        _on_msg: impl Fn(HookMessage) + Send + Sync + 'static,
    ) -> std::thread::JoinHandle<()> {
        todo!("Task 5: HookServer::spawn")
    }
}
