//! JSON store of workspaces and agents.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, Context};
use serde::{Deserialize, Serialize};

use crate::ids::{session_name, AgentId, WorkspaceId};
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
    path: PathBuf,
    pub workspaces: Vec<Workspace>,
}

#[derive(Serialize, Deserialize, Default)]
struct StoreFile {
    #[serde(default)]
    workspaces: Vec<Workspace>,
}

/// Longest agent name accepted by [`Store::rename_agent`], in characters.
pub const MAX_AGENT_NAME: usize = 40;

/// Trimmed name, or an error when empty or longer than [`MAX_AGENT_NAME`].
pub fn validate_agent_name(name: &str) -> anyhow::Result<String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(anyhow!("agent name cannot be empty"));
    }
    if name.chars().count() > MAX_AGENT_NAME {
        return Err(anyhow!("agent name is longer than {MAX_AGENT_NAME} characters"));
    }
    Ok(name.to_string())
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

impl Store {
    /// Missing file -> empty store. Corrupt JSON -> renamed to
    /// `<file>.corrupt-<ms>` and an empty store is returned.
    pub fn load(path: &Path) -> anyhow::Result<Store> {
        let empty = || Store {
            path: path.to_path_buf(),
            workspaces: vec![],
        };
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(empty()),
            Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
        };
        match serde_json::from_str::<StoreFile>(&text) {
            Ok(f) => Ok(Store {
                path: path.to_path_buf(),
                workspaces: f.workspaces,
            }),
            Err(e) => {
                let mut name = path.as_os_str().to_owned();
                name.push(format!(".corrupt-{}", now_ms()));
                let dest = PathBuf::from(name);
                eprintln!(
                    "agmen: store {} is corrupt ({e}); moving to {} and starting empty",
                    path.display(),
                    dest.display()
                );
                if let Err(re) = std::fs::rename(path, &dest) {
                    eprintln!("agmen: could not move corrupt store aside: {re}");
                }
                Ok(empty())
            }
        }
    }

    /// Atomic: write `<file>.tmp` then rename over the target.
    pub fn save(&self) -> anyhow::Result<()> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let json = serde_json::to_string_pretty(&StoreFile {
            workspaces: self.workspaces.clone(),
        })?;
        let mut tmp = self.path.as_os_str().to_owned();
        tmp.push(".tmp");
        let tmp = PathBuf::from(tmp);
        std::fs::write(&tmp, json).with_context(|| format!("writing {}", tmp.display()))?;
        std::fs::rename(&tmp, &self.path)?;
        Ok(())
    }

    pub fn add_workspace(&mut self, name: &str, path: &Path) -> anyhow::Result<WorkspaceId> {
        if !path.is_dir() {
            return Err(anyhow!("{} is not an existing directory", path.display()));
        }
        let mut id = WorkspaceId::new();
        while self.workspace(&id).is_some() {
            id = WorkspaceId::new();
        }
        self.workspaces.push(Workspace {
            id: id.clone(),
            name: name.to_string(),
            path: path.to_path_buf(),
            agents: vec![],
        });
        Ok(id)
    }

    pub fn add_agent(
        &mut self,
        ws: &WorkspaceId,
        name: Option<&str>,
        kind: AgentKind,
    ) -> anyhow::Result<AgentId> {
        let mut id = AgentId::new();
        while self.agent(&id).is_some() {
            id = AgentId::new();
        }
        let w = self
            .workspaces
            .iter_mut()
            .find(|w| &w.id == ws)
            .ok_or_else(|| anyhow!("unknown workspace {ws}"))?;
        let name = match name {
            Some(n) => n.to_string(),
            None => {
                let n = (1..)
                    .find(|n| {
                        let cand = format!("agent {n}");
                        !w.agents.iter().any(|a| a.name == cand)
                    })
                    .unwrap();
                format!("agent {n}")
            }
        };
        w.agents.push(Agent {
            id: id.clone(),
            workspace_id: ws.clone(),
            name,
            kind,
            session: session_name(ws, &id),
            claude_session_id: None,
            status: Status::Idle,
            status_changed_ms: now_ms(),
        });
        Ok(id)
    }

    pub fn agent(&self, id: &AgentId) -> Option<&Agent> {
        self.workspaces
            .iter()
            .flat_map(|w| w.agents.iter())
            .find(|a| &a.id == id)
    }

    pub fn agent_mut(&mut self, id: &AgentId) -> Option<&mut Agent> {
        self.workspaces
            .iter_mut()
            .flat_map(|w| w.agents.iter_mut())
            .find(|a| &a.id == id)
    }

    pub fn workspace(&self, id: &WorkspaceId) -> Option<&Workspace> {
        self.workspaces.iter().find(|w| &w.id == id)
    }

    /// Rename an agent: trimmed, non-empty, at most [`MAX_AGENT_NAME`]
    /// characters. Returns the stored name.
    pub fn rename_agent(&mut self, id: &AgentId, name: &str) -> anyhow::Result<String> {
        let name = validate_agent_name(name)?;
        let a = self.agent_mut(id).ok_or_else(|| anyhow!("unknown agent {id}"))?;
        a.name = name.clone();
        Ok(name)
    }

    pub fn remove_agent(&mut self, id: &AgentId) -> Option<Agent> {
        for w in &mut self.workspaces {
            if let Some(i) = w.agents.iter().position(|a| &a.id == id) {
                return Some(w.agents.remove(i));
            }
        }
        None
    }

    /// Marks agents whose session is not live as Stopped; returns orphan `agm-` sessions.
    pub fn reconcile(&mut self, live_sessions: &[String]) -> Vec<String> {
        let now = now_ms();
        for a in self.workspaces.iter_mut().flat_map(|w| w.agents.iter_mut()) {
            if !live_sessions.contains(&a.session) && a.status != Status::Stopped {
                a.status = Status::Stopped;
                a.status_changed_ms = now;
            }
        }
        live_sessions
            .iter()
            .filter(|s| s.starts_with("agm-"))
            .filter(|s| {
                !self
                    .workspaces
                    .iter()
                    .flat_map(|w| w.agents.iter())
                    .any(|a| &a.session == *s)
            })
            .cloned()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store_in(dir: &tempfile::TempDir) -> Store {
        Store::load(&dir.path().join("store.json")).unwrap()
    }

    #[test]
    fn load_missing_is_empty() {
        let d = tempfile::tempdir().unwrap();
        assert!(store_in(&d).workspaces.is_empty());
    }

    #[test]
    fn roundtrip_save_load() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let ws = s.add_workspace("proj", d.path()).unwrap();
        let a = s.add_agent(&ws, None, AgentKind::Claude).unwrap();
        s.agent_mut(&a).unwrap().claude_session_id = Some("sid".into());
        s.save().unwrap();
        assert!(!d.path().join("store.json.tmp").exists());
        let s2 = Store::load(&d.path().join("store.json")).unwrap();
        assert_eq!(s2.workspaces, s.workspaces);
        assert_eq!(s2.agent(&a).unwrap().claude_session_id.as_deref(), Some("sid"));
    }

    #[test]
    fn corrupt_file_recovers() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("store.json");
        std::fs::write(&p, "{ not json").unwrap();
        let s = Store::load(&p).unwrap();
        assert!(s.workspaces.is_empty());
        assert!(!p.exists());
        let n = std::fs::read_dir(d.path())
            .unwrap()
            .filter(|e| {
                e.as_ref()
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with("store.json.corrupt-")
            })
            .count();
        assert_eq!(n, 1);
    }

    #[test]
    fn add_workspace_rejects_missing_dir() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        assert!(s.add_workspace("x", &d.path().join("nope")).is_err());
        assert!(s.workspaces.is_empty());
    }

    #[test]
    fn default_agent_names_increment() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let ws = s.add_workspace("p", d.path()).unwrap();
        let a1 = s.add_agent(&ws, None, AgentKind::Claude).unwrap();
        let a2 = s.add_agent(&ws, None, AgentKind::Shell).unwrap();
        assert_eq!(s.agent(&a1).unwrap().name, "agent 1");
        assert_eq!(s.agent(&a2).unwrap().name, "agent 2");
        s.remove_agent(&a1).unwrap();
        let a3 = s.add_agent(&ws, None, AgentKind::Claude).unwrap();
        assert_eq!(s.agent(&a3).unwrap().name, "agent 1");
        let a4 = s.add_agent(&ws, Some("custom"), AgentKind::Claude).unwrap();
        assert_eq!(s.agent(&a4).unwrap().name, "custom");
        assert!(s.agent(&a4).unwrap().session.starts_with("agm-"));
    }

    #[test]
    fn rename_agent_trims_and_validates() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let ws = s.add_workspace("p", d.path()).unwrap();
        let a = s.add_agent(&ws, None, AgentKind::Claude).unwrap();
        assert_eq!(s.rename_agent(&a, "  builder  ").unwrap(), "builder");
        assert_eq!(s.agent(&a).unwrap().name, "builder");
        assert!(s.rename_agent(&a, "   ").is_err());
        assert!(s.rename_agent(&a, &"x".repeat(41)).is_err());
        // 40 characters, not bytes.
        let max = "é".repeat(MAX_AGENT_NAME);
        assert_eq!(s.rename_agent(&a, &max).unwrap(), max);
        assert!(s.rename_agent(&AgentId("anope00".into()), "x").is_err());
        assert_eq!(s.agent(&a).unwrap().name, max, "failed renames change nothing");
    }

    #[test]
    fn reconcile_marks_missing_stopped() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let ws = s.add_workspace("p", d.path()).unwrap();
        let a = s.add_agent(&ws, None, AgentKind::Claude).unwrap();
        let b = s.add_agent(&ws, None, AgentKind::Claude).unwrap();
        s.agent_mut(&a).unwrap().status = Status::Running;
        s.agent_mut(&b).unwrap().status = Status::Running;
        let live = vec![s.agent(&b).unwrap().session.clone()];
        let orphans = s.reconcile(&live);
        assert!(orphans.is_empty());
        assert_eq!(s.agent(&a).unwrap().status, Status::Stopped);
        assert_eq!(s.agent(&b).unwrap().status, Status::Running);
    }

    #[test]
    fn reconcile_returns_orphans() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let live = vec!["agm-wxxxxxx-ayyyyyy".to_string(), "personal".to_string()];
        assert_eq!(s.reconcile(&live), vec!["agm-wxxxxxx-ayyyyyy".to_string()]);
    }

    #[test]
    fn status_serializes_snake() {
        assert_eq!(serde_json::to_string(&Status::NeedsYou).unwrap(), "\"needs_you\"");
        assert_eq!(serde_json::to_string(&Status::Idle).unwrap(), "\"idle\"");
    }
}
