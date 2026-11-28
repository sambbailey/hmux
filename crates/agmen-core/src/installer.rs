//! Installs Agmen hooks into Claude Code's user settings. Implemented in Task 7.

use std::path::Path;

pub const HOOK_EVENTS: [&str; 8] = [
    "SessionStart",
    "UserPromptSubmit",
    "PreToolUse",
    "PostToolUse",
    "PermissionRequest",
    "Notification",
    "Stop",
    "SessionEnd",
];

/// Returns whether the file changed.
pub fn install_hooks(_settings: &Path, _hook_bin: &Path) -> anyhow::Result<bool> {
    todo!("Task 7: install_hooks")
}

/// Returns whether the file changed.
pub fn uninstall_hooks(_settings: &Path) -> anyhow::Result<bool> {
    todo!("Task 7: uninstall_hooks")
}

pub fn hooks_installed(_settings: &Path, _hook_bin: &Path) -> anyhow::Result<bool> {
    todo!("Task 7: hooks_installed")
}
