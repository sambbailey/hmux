//! What the ticket engine needs from the app: tabs, prompts, notifications.
//! Everything that touches git or checks goes straight to `git.rs` /
//! `checks.rs`; only tab and UI work crosses this trait.

use std::path::{Path, PathBuf};

use super::config::BoardConfig;
use super::{Ticket, TicketState};

pub trait TicketHost: Send + Sync {
    fn project_dir(&self, project: &str) -> Option<PathBuf>;
    fn worktree_root(&self, project: &str) -> PathBuf;
    /// Create an ACP tab in `cwd` and apply the model, effort and permission
    /// mode from `cfg`. Returns the agent (tab) id.
    fn create_ticket_tab(
        &self,
        project: &str,
        name: &str,
        cwd: &Path,
        cfg: &BoardConfig,
    ) -> anyhow::Result<String>;
    fn prompt(&self, agent_id: &str, text: &str) -> anyhow::Result<()>;
    /// Delivered at the agent's next idle point.
    fn queue_prompt(&self, agent_id: &str, text: &str) -> anyhow::Result<()>;
    fn stop_agent(&self, agent_id: &str);
    fn archive_tab(&self, agent_id: &str);
    fn tab_alive(&self, agent_id: &str) -> bool;
    fn resume(&self, agent_id: &str) -> bool;
    fn notify(&self, project: &str, ticket: &Ticket, state: TicketState);
    fn board_changed(&self, project: &str);
    /// Mark the tab as needing the user (on) or not (off).
    fn set_needs_you(&self, agent_id: &str, on: bool);
    fn now_ms(&self) -> u64;
}
