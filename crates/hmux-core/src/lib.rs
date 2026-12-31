//! hmux-core: tmux control, store, hook protocol, status state machine,
//! IPC, spool, hook installer and PTY bridge. No Tauri dependency.

pub mod atomic;
pub mod build_id;
pub mod check_cache;
pub mod claude_sessions;
pub mod claude_window;
pub mod control;
pub mod data_lock;
pub mod disk;
pub mod env;
pub mod flavor;
pub mod full_run;
pub mod hook_event;
pub mod ids;
pub mod installer;
pub mod ipc;
pub mod job;
pub mod link_board;
pub mod look;
pub mod machine_conf;
pub mod migrate;
pub mod models;
pub mod must_ask;
pub mod notes_model;
pub mod paths;
pub mod pty;
pub mod settings;
pub mod spool;
pub mod status;
pub mod store;
pub mod team_tasks;
pub mod teams;
pub mod tmux;
pub mod trust;
pub mod usage;
pub mod usage_alert;
pub mod usage_desktop;
pub mod usage_policy;
pub mod usage_probe;

/// Crate version.
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}
