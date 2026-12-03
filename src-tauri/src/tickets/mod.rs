//! Ticket board: persistent tickets that agents work in their own worktrees.
//! Types live here; storage is in `db`.

pub mod checks;
pub mod commands;
pub mod config;
pub mod db;
pub mod effects;
pub mod engine;
pub mod git;
pub mod host;
pub mod machine;
pub mod merge;
pub mod prompt;
pub mod reconcile;
pub mod screenshots;
pub mod tools;

#[cfg(test)]
#[path = "tests/fake_host.rs"]
pub mod fake_host;

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TicketState {
    Backlog,
    InProgress,
    Blocked,
    Review,
    Done,
}

impl TicketState {
    pub fn as_str(self) -> &'static str {
        match self {
            TicketState::Backlog => "backlog",
            TicketState::InProgress => "in_progress",
            TicketState::Blocked => "blocked",
            TicketState::Review => "review",
            TicketState::Done => "done",
        }
    }

    pub fn parse(s: &str) -> Option<TicketState> {
        Some(match s {
            "backlog" => TicketState::Backlog,
            "in_progress" => TicketState::InProgress,
            "blocked" => TicketState::Blocked,
            "review" => TicketState::Review,
            "done" => TicketState::Done,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CreatedBy {
    User,
    /// Created by the agent working on this ticket id.
    Ticket(u32),
}

impl CreatedBy {
    /// Stored form: `"user"` or `"ticket:<n>"`.
    pub fn to_db(self) -> String {
        match self {
            CreatedBy::User => "user".to_string(),
            CreatedBy::Ticket(n) => format!("ticket:{n}"),
        }
    }

    pub fn from_db(s: &str) -> Option<CreatedBy> {
        if s == "user" {
            return Some(CreatedBy::User);
        }
        s.strip_prefix("ticket:")?
            .parse()
            .ok()
            .map(CreatedBy::Ticket)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ticket {
    pub id: u32,
    pub project_id: String,
    pub title: String,
    pub description: String,
    pub acceptance: String,
    pub state: TicketState,
    pub sub_status: Option<String>,
    pub position: i64,
    pub blocked_reason: Option<String>,
    pub created_by: CreatedBy,
    pub proposed: bool,
    pub progress: Option<String>,
    pub behind_base: bool,
    pub created_ms: u64,
    pub updated_ms: u64,
    /// Absolute paths of the owner's screenshots, copied into hmux's data dir
    /// (see `screenshots`). Attached to the agent's first prompt.
    #[serde(default)]
    pub screenshots: Vec<String>,
    /// Paths that conflict when the base is merged into the branch (from
    /// `git merge-tree`). Empty when the branch is up to date or merges cleanly.
    #[serde(default)]
    pub base_conflicts: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Run {
    pub id: i64,
    pub ticket_id: u32,
    pub project_id: String,
    pub agent_id: String,
    pub branch: String,
    pub worktree_path: PathBuf,
    pub base_sha: String,
    pub config_json: String,
    pub started_ms: u64,
    pub ended_ms: Option<u64>,
    pub outcome: Option<String>,
    pub nudges: u32,
    pub check_failures: u32,
    pub created_count: u32,
    pub reviewed_sha: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CheckRecord {
    pub run_id: i64,
    pub command: String,
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub output_tail: String,
    pub started_ms: u64,
    pub ended_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EventRow {
    pub id: i64,
    pub ticket_id: u32,
    pub run_id: Option<i64>,
    pub ms: u64,
    pub kind: String,
    pub payload: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NewTicket {
    pub title: String,
    pub description: String,
    pub acceptance: String,
    pub created_by: CreatedBy,
    pub proposed: bool,
    /// Stored screenshot paths (already copied by `screenshots::store`).
    #[serde(default)]
    pub screenshots: Vec<String>,
}
