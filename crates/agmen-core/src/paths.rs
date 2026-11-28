//! Data-dir layout and the user's login-shell PATH. Implemented in Task 2.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    pub data_dir: PathBuf,
    pub store: PathBuf,
    pub socket: PathBuf,
    pub spool: PathBuf,
    pub tmux_conf: PathBuf,
    pub event_log: PathBuf,
}

impl Paths {
    pub fn from_env() -> anyhow::Result<Paths> {
        todo!("Task 2: Paths::from_env")
    }
    pub fn at(_dir: &Path) -> Paths {
        todo!("Task 2: Paths::at")
    }
    pub fn ensure(&self) -> anyhow::Result<()> {
        todo!("Task 2: Paths::ensure")
    }
}

pub fn login_path() -> String {
    todo!("Task 2: login_path")
}
