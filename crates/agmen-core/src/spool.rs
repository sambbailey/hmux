//! Append-only spool for hook messages while the app is down. Implemented in Task 5.

use std::path::Path;

use crate::hook_event::HookMessage;

pub fn append(_path: &Path, _msg: &HookMessage) -> std::io::Result<()> {
    todo!("Task 5: spool::append")
}

pub fn drain(_path: &Path) -> std::io::Result<Vec<HookMessage>> {
    todo!("Task 5: spool::drain")
}
