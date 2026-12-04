//! The shared task list of a Claude tab's team: the lead and its teammates
//! add, claim and finish tasks. Stored on the lead (`AcpAgentInfo::team_tasks`).

use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Open,
    Claimed,
    Done,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamTask {
    pub id: u32,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub status: TaskStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskError {
    Unknown(u32),
    Taken { id: u32, owner: String },
    EmptyTitle,
}

impl fmt::Display for TaskError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TaskError::Unknown(id) => write!(f, "no task #{id}"),
            TaskError::Taken { id, owner } => write!(f, "task #{id} is already taken by {owner}"),
            TaskError::EmptyTitle => write!(f, "a task needs a title"),
        }
    }
}

impl std::error::Error for TaskError {}

/// Add an open task; ids count up from 1.
pub fn add(
    tasks: &mut Vec<TeamTask>,
    title: &str,
    detail: Option<&str>,
) -> Result<TeamTask, TaskError> {
    let title = title.trim();
    if title.is_empty() {
        return Err(TaskError::EmptyTitle);
    }
    let id = tasks.iter().map(|t| t.id).max().unwrap_or(0) + 1;
    let task = TeamTask {
        id,
        title: title.to_string(),
        detail: detail
            .map(str::trim)
            .filter(|d| !d.is_empty())
            .map(String::from),
        status: TaskStatus::Open,
        owner: None,
        note: None,
    };
    tasks.push(task.clone());
    Ok(task)
}

fn find(tasks: &mut [TeamTask], id: u32) -> Result<&mut TeamTask, TaskError> {
    tasks
        .iter_mut()
        .find(|t| t.id == id)
        .ok_or(TaskError::Unknown(id))
}

/// `who` takes an open task; taking one they already hold is fine.
pub fn claim(tasks: &mut [TeamTask], id: u32, who: &str) -> Result<TeamTask, TaskError> {
    let t = find(tasks, id)?;
    match (t.status, t.owner.as_deref()) {
        (TaskStatus::Open, _) => {
            t.status = TaskStatus::Claimed;
            t.owner = Some(who.to_string());
        }
        (TaskStatus::Claimed, Some(o)) if o == who => {}
        (_, owner) => {
            return Err(TaskError::Taken {
                id,
                owner: owner.unwrap_or_default().to_string(),
            })
        }
    }
    Ok(t.clone())
}

/// Finish a task in any state; it gets `who` as owner when it had none.
pub fn done(
    tasks: &mut [TeamTask],
    id: u32,
    who: &str,
    note: Option<&str>,
) -> Result<TeamTask, TaskError> {
    let t = find(tasks, id)?;
    t.status = TaskStatus::Done;
    if t.owner.is_none() {
        t.owner = Some(who.to_string());
    }
    t.note = note
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(String::from);
    Ok(t.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_numbers_from_one_and_rejects_empty_title() {
        let mut v = Vec::new();
        assert_eq!(add(&mut v, "a", None).unwrap().id, 1);
        assert_eq!(add(&mut v, "b", None).unwrap().id, 2);
        assert_eq!(add(&mut v, "  ", None), Err(TaskError::EmptyTitle));
    }

    #[test]
    fn claim_by_other_is_taken() {
        let mut v = Vec::new();
        add(&mut v, "a", None).unwrap();
        claim(&mut v, 1, "alpha").unwrap();
        assert_eq!(
            claim(&mut v, 1, "beta"),
            Err(TaskError::Taken {
                id: 1,
                owner: "alpha".into()
            })
        );
        assert!(claim(&mut v, 1, "alpha").is_ok());
    }

    #[test]
    fn done_sets_owner_when_unclaimed() {
        let mut v = Vec::new();
        add(&mut v, "a", None).unwrap();
        let t = done(&mut v, 1, "beta", Some("ok")).unwrap();
        assert_eq!(t.status, TaskStatus::Done);
        assert_eq!(t.owner.as_deref(), Some("beta"));
        assert_eq!(t.note.as_deref(), Some("ok"));
    }

    #[test]
    fn unknown_id() {
        let mut v = Vec::new();
        assert_eq!(claim(&mut v, 9, "a"), Err(TaskError::Unknown(9)));
    }
}
