//! tmux manager on the private `agmen` socket. Implemented in Task 3.

use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSpec {
    pub name: String,
    pub cwd: PathBuf,
    pub env: Vec<(String, String)>,
    pub command: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Tmux {
    #[allow(dead_code)]
    socket_name: String,
    #[allow(dead_code)]
    conf: PathBuf,
    #[allow(dead_code)]
    bin: PathBuf,
}

impl Tmux {
    pub fn new(_socket_name: &str, _conf: PathBuf) -> anyhow::Result<Tmux> {
        todo!("Task 3: Tmux::new")
    }
    pub fn new_session(&self, _s: &SessionSpec) -> anyhow::Result<()> {
        todo!("Task 3: Tmux::new_session")
    }
    pub fn has_session(&self, _name: &str) -> anyhow::Result<bool> {
        todo!("Task 3: Tmux::has_session")
    }
    pub fn list_sessions(&self) -> anyhow::Result<Vec<String>> {
        todo!("Task 3: Tmux::list_sessions")
    }
    pub fn kill_session(&self, _name: &str) -> anyhow::Result<()> {
        todo!("Task 3: Tmux::kill_session")
    }
    pub fn attach_argv(&self, _name: &str) -> Vec<String> {
        todo!("Task 3: Tmux::attach_argv")
    }
    pub fn kill_server(&self) -> anyhow::Result<()> {
        todo!("Task 3: Tmux::kill_server")
    }
}

/// `[shell, "-l", "-c", "exec claude"]`
pub fn agent_command(_shell: &str) -> Vec<String> {
    todo!("Task 3: agent_command")
}
