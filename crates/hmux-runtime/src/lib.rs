//! The hmux runtime: agents, Claude (ACP) tabs, tickets and the board, git,
//! usage. It has no UI toolkit dependency; the desktop app and the daemon
//! host it through the [`host::Host`] trait.

use hmux_core::flavor::Flavor;

#[cfg(all(feature = "dev", feature = "qa"))]
compile_error!("features `dev` and `qa` are mutually exclusive");

/// This build's flavour: cargo feature `dev` → hmux Dev, `qa` → hmux QA, else prod.
pub const FLAVOR: Flavor = if cfg!(feature = "qa") {
    Flavor::Qa
} else if cfg!(feature = "dev") {
    Flavor::Dev
} else {
    Flavor::Prod
};

pub mod about_you;
pub mod account_watch;
pub mod acp_runtime;
pub mod agent_limits;
pub mod agent_model;
pub mod agent_setup;
pub mod api;
pub mod app_state;
pub mod ask_usage;
pub mod boot;
pub mod chat_copy;
pub mod claude_skill_setup;
pub mod cli_link;
mod command_alert;
pub mod dto;
pub mod eventlog;
pub mod git_panel;
pub mod heat;
pub mod hooks_runtime;
pub mod hooks_setup;
pub mod host;
pub mod keep_awake;
pub mod link;
pub mod machine;
pub mod notify;
pub mod ollama;
pub mod phone_alerts;
pub mod project_commands;
pub mod pty_stream;
pub mod servers;
pub mod session_title;
pub mod sim_control;
mod sim_input;
pub mod sim_tools;
pub mod simctl;
pub mod simulators;
pub mod statusline_setup;
pub mod stop_all;
pub mod subagent_transcript;
pub mod subagents_runtime;
pub mod tab_mcp;
pub mod teams_runtime;
pub mod term_control;
pub mod term_ops;
mod term_screen;
pub mod term_tools;
pub mod term_wait;
#[cfg(test)]
mod test_tmux;
pub mod tickets;
pub mod tmux_recovery;
pub mod unsaved;
pub mod usage_history;
pub mod usage_poller;
