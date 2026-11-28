//! Workspace / agent identifiers. Implemented in Task 2.

use std::fmt;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct WorkspaceId(pub String);

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AgentId(pub String);

impl WorkspaceId {
    #[allow(clippy::new_without_default)]
    pub fn new() -> WorkspaceId {
        todo!("Task 2: WorkspaceId::new")
    }
}

impl AgentId {
    #[allow(clippy::new_without_default)]
    pub fn new() -> AgentId {
        todo!("Task 2: AgentId::new")
    }
}

impl fmt::Display for WorkspaceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl fmt::Display for AgentId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// `agm-{ws}-{a}`
pub fn session_name(_ws: &WorkspaceId, _a: &AgentId) -> String {
    todo!("Task 2: session_name")
}
