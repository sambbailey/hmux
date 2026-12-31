//! Workspace / agent identifiers: `w` / `a` + 6 lowercase hex digits.

use std::collections::HashSet;
use std::fmt;
use std::sync::{Mutex, OnceLock};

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
        WorkspaceId(unique_id('w'))
    }
}

impl AgentId {
    #[allow(clippy::new_without_default)]
    pub fn new() -> AgentId {
        AgentId(unique_id('a'))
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

/// Prefix of the tmux sessions hmux creates.
pub const SESSION_PREFIX: &str = "hmx-";
/// Prefixes of every tmux session hmux owns: its own, then Mavvy's and
/// Agmen's (pre-rename). Persisted `mvy-` / `agm-` sessions stay valid
/// indefinitely.
pub const SESSION_PREFIXES: [&str; 3] = [SESSION_PREFIX, "mvy-", "agm-"];

/// `hmx-{ws}-{a}`
pub fn session_name(ws: &WorkspaceId, a: &AgentId) -> String {
    format!("{SESSION_PREFIX}{ws}-{a}")
}

/// True for a tmux session name hmux (or Mavvy / Agmen before it) would
/// create.
pub fn is_session_name(name: &str) -> bool {
    SESSION_PREFIXES.iter().any(|p| name.starts_with(p))
}

/// `prefix` + 6 random lowercase hex digits. With only 24 bits of entropy,
/// collisions are plausible over a few thousand IDs, so every ID issued by
/// this process is remembered and never handed out twice. (Uniqueness
/// against persisted IDs is the store's job.)
pub fn unique_id(prefix: char) -> String {
    static ISSUED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let issued = ISSUED.get_or_init(|| Mutex::new(HashSet::new()));
    let mut issued = issued.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        let mut buf = [0u8; 3];
        getrandom::fill(&mut buf).expect("OS random source unavailable");
        let id = format!("{prefix}{:02x}{:02x}{:02x}", buf[0], buf[1], buf[2]);
        if issued.insert(id.clone()) {
            return id;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn session_name_format() {
        let re = regex::Regex::new(r"^hmx-w[0-9a-f]{6}-a[0-9a-f]{6}$").unwrap();
        for _ in 0..50 {
            let name = session_name(&WorkspaceId::new(), &AgentId::new());
            assert!(re.is_match(&name), "bad session name {name}");
        }
    }

    #[test]
    fn session_names_old_and_new() {
        assert!(is_session_name(&session_name(
            &WorkspaceId::new(),
            &AgentId::new()
        )));
        assert!(is_session_name("agm-wabc123-aabc123"));
        assert!(is_session_name("mvy-wabc123-aabc123"));
        assert!(!is_session_name("personal"));
        assert!(!is_session_name("agmen"));
        assert!(!is_session_name("mavvy"));
        assert!(!is_session_name("hmux"));
    }

    #[test]
    fn ids_unique() {
        let ids: HashSet<AgentId> = (0..1000).map(|_| AgentId::new()).collect();
        assert_eq!(ids.len(), 1000);
    }

    #[test]
    fn ids_serialize_transparent() {
        let id = AgentId("a0b12cd".into());
        assert_eq!(serde_json::to_string(&id).unwrap(), "\"a0b12cd\"");
        assert_eq!(id.to_string(), "a0b12cd");
    }
}
