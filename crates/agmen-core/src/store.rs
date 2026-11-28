//! JSON store of workspaces and agents. Implemented in Task 4.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::ids::{AgentId, WorkspaceId};
pub use crate::status::Status;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentKind {
    Claude,
    Shell,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Agent {
    pub id: AgentId,
    pub workspace_id: WorkspaceId,
    pub name: String,
    pub kind: AgentKind,
    pub session: String,
    pub claude_session_id: Option<String>,
    pub status: Status,
    pub status_changed_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Workspace {
    pub id: WorkspaceId,
    pub name: String,
    pub path: PathBuf,
    pub agents: Vec<Agent>,
}

#[derive(Debug, Clone)]
pub struct Store {
    #[allow(dead_code)]
    path: PathBuf,
    pub workspaces: Vec<Workspace>,
}

impl Store {
    pub fn load(_path: &Path) -> anyhow::Result<Store> {
        todo!("Task 4: Store::load")
    }
    pub fn save(&self) -> anyhow::Result<()> {
        todo!("Task 4: Store::save")
    }
    pub fn add_workspace(&mut self, _name: &str, _path: &Path) -> anyhow::Result<WorkspaceId> {
        todo!("Task 4: Store::add_workspace")
    }
    pub fn add_agent(
        &mut self,
        _ws: &WorkspaceId,
        _name: Option<&str>,
        _kind: AgentKind,
    ) -> anyhow::Result<AgentId> {
        todo!("Task 4: Store::add_agent")
    }
    pub fn agent(&self, _id: &AgentId) -> Option<&Agent> {
        todo!("Task 4: Store::agent")
    }
    pub fn agent_mut(&mut self, _id: &AgentId) -> Option<&mut Agent> {
        todo!("Task 4: Store::agent_mut")
    }
    pub fn workspace(&self, _id: &WorkspaceId) -> Option<&Workspace> {
        todo!("Task 4: Store::workspace")
    }
    pub fn remove_agent(&mut self, _id: &AgentId) -> Option<Agent> {
        todo!("Task 4: Store::remove_agent")
    }
    /// Marks agents whose session is not live as Stopped; returns orphan `agm-` sessions.
    pub fn reconcile(&mut self, _live_sessions: &[String]) -> Vec<String> {
        todo!("Task 4: Store::reconcile")
    }
}
