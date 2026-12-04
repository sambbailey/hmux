//! Claude Code agent teams: read `~/.claude/teams/<team>/config.json` (see
//! `docs/agent-teams-spike.md`). Read-only and tolerant: anything unexpected
//! yields `None` / skips the member, never a panic.

use std::path::Path;

use serde_json::Value;

/// A tmux-backed teammate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub name: String,
    pub color: Option<String>,
    /// tmux pane id, e.g. `%1`.
    pub pane_id: String,
    pub is_active: bool,
    pub agent_type: Option<String>,
    pub model: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Team {
    pub name: String,
    pub lead_session_id: String,
    /// `leadProcess.pid`: the lead's Claude process (its pane's process in hmux).
    pub lead_pid: Option<u32>,
    /// Only `backendType == "tmux"` members with a `%N` pane id.
    pub members: Vec<Member>,
}

fn str_of(v: &Value, key: &str) -> Option<String> {
    v.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(String::from)
}

fn is_pane_id(s: &str) -> bool {
    s.strip_prefix('%')
        .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
}

fn parse_member(v: &Value) -> Option<Member> {
    if v.get("backendType").and_then(Value::as_str) != Some("tmux") {
        return None;
    }
    let pane_id = str_of(v, "tmuxPaneId").filter(|p| is_pane_id(p))?;
    Some(Member {
        name: str_of(v, "name")?,
        color: str_of(v, "color"),
        pane_id,
        is_active: v.get("isActive").and_then(Value::as_bool).unwrap_or(false),
        agent_type: str_of(v, "agentType"),
        model: str_of(v, "model"),
    })
}

/// Parse a team `config.json`; `None` without a name and `leadSessionId`.
pub fn parse_team(json: &str) -> Option<Team> {
    let v: Value = serde_json::from_str(json).ok()?;
    let members = v
        .get("members")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(parse_member).collect())
        .unwrap_or_default();
    let lead_pid = v
        .get("leadProcess")
        .and_then(|p| p.get("pid"))
        .and_then(Value::as_u64)
        .and_then(|p| u32::try_from(p).ok());
    Some(Team {
        name: str_of(&v, "name")?,
        lead_session_id: str_of(&v, "leadSessionId")?,
        lead_pid,
        members,
    })
}

/// The team whose lead process is `pid`: how hmux finds a team when its stored
/// Claude session id is stale.
pub fn find_team_by_pid(teams_dir: &Path, pid: u32) -> Option<Team> {
    read_teams(teams_dir).find(|t| t.lead_pid == Some(pid))
}

fn read_teams(teams_dir: &Path) -> impl Iterator<Item = Team> {
    std::fs::read_dir(teams_dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| std::fs::read_to_string(e.path().join("config.json")).ok())
        .filter_map(|c| parse_team(&c))
}

/// The team led by `lead_session_id`, scanning `<teams_dir>/*/config.json`.
/// Unreadable or broken entries are skipped.
pub fn find_team(teams_dir: &Path, lead_session_id: &str) -> Option<Team> {
    read_teams(teams_dir).find(|t| t.lead_session_id == lead_session_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONFIG: &str = r#"{
      "name":"session-8914c97b","leadAgentId":"team-lead@session-8914c97b",
      "leadSessionId":"8914c97b-693a-41a1-8872-672f75721ebf",
      "members":[
        {"agentId":"team-lead@session-8914c97b","name":"team-lead","agentType":"team-lead","tmuxPaneId":"leader","backendType":"in-process"},
        {"agentId":"alpha@session-8914c97b","name":"alpha","color":"blue","tmuxPaneId":"%1","agentType":"general-purpose","model":"claude-sonnet-5-5","backendType":"tmux","isActive":false},
        {"agentId":"beta@session-8914c97b","name":"beta","color":"green","tmuxPaneId":"%2","agentType":"general-purpose","backendType":"tmux","isActive":true},
        {"name":"odd","tmuxPaneId":"not-a-pane","backendType":"tmux"},
        {"tmuxPaneId":"%9","backendType":"tmux"}
      ]}"#;

    #[test]
    fn parse_keeps_only_tmux_members_with_pane_ids() {
        let t = parse_team(CONFIG).unwrap();
        assert_eq!(t.name, "session-8914c97b");
        assert_eq!(t.lead_session_id, "8914c97b-693a-41a1-8872-672f75721ebf");
        let names: Vec<_> = t.members.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["alpha", "beta"]);
        assert_eq!(t.members[0].pane_id, "%1");
        assert_eq!(t.members[0].color.as_deref(), Some("blue"));
        assert_eq!(t.members[0].model.as_deref(), Some("claude-sonnet-5-5"));
        assert!(!t.members[0].is_active);
        assert!(t.members[1].is_active);
        assert_eq!(t.members[1].model, None);
    }

    #[test]
    fn parse_rejects_garbage_and_missing_fields() {
        assert!(parse_team("not json").is_none());
        assert!(parse_team("{}").is_none());
        assert!(
            parse_team(r#"{"name":"x","members":[]}"#).is_none(),
            "no leadSessionId"
        );
        let empty = parse_team(r#"{"name":"x","leadSessionId":"s","members":"nope"}"#).unwrap();
        assert!(empty.members.is_empty());
    }

    #[test]
    fn find_team_by_pid_matches_the_lead_process() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("session-aaaa1111");
        std::fs::create_dir_all(&p).unwrap();
        let c = CONFIG.replace(
            "\"members\"",
            "\"leadProcess\":{\"pid\":4242,\"x\":1},\"members\"",
        );
        std::fs::write(p.join("config.json"), &c).unwrap();
        assert_eq!(parse_team(&c).unwrap().lead_pid, Some(4242));
        assert_eq!(parse_team(CONFIG).unwrap().lead_pid, None);
        assert!(find_team_by_pid(dir.path(), 4242).is_some());
        assert!(find_team_by_pid(dir.path(), 1).is_none());
    }

    #[test]
    fn find_team_matches_lead_session_and_ignores_others() {
        let dir = tempfile::tempdir().unwrap();
        for (d, sess) in [
            ("session-aaaa1111", "aaaa1111-x"),
            ("session-bbbb2222", "bbbb2222-y"),
        ] {
            let p = dir.path().join(d);
            std::fs::create_dir_all(&p).unwrap();
            let c = CONFIG
                .replace("8914c97b-693a-41a1-8872-672f75721ebf", sess)
                .replace("session-8914c97b", d);
            std::fs::write(p.join("config.json"), c).unwrap();
        }
        std::fs::create_dir_all(dir.path().join("session-broken")).unwrap();
        std::fs::write(dir.path().join("session-broken/config.json"), "{").unwrap();
        let t = find_team(dir.path(), "bbbb2222-y").unwrap();
        assert_eq!(t.name, "session-bbbb2222");
        assert!(find_team(dir.path(), "nope").is_none());
        assert!(find_team(&dir.path().join("missing"), "bbbb2222-y").is_none());
    }
}
