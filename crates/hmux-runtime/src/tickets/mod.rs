//! Ticket board: persistent tickets that agents work in their own worktrees.
//! Types live here; storage is in `db`.

pub mod autoplan;
pub mod awake;
pub mod board_tools;
mod branch_watch;
pub mod checks;
pub mod combine;
pub mod commands;
pub mod config;
pub mod confirm;
pub mod db;
mod diff_stats;
mod disk_guard;
mod earlier_answers;
pub mod effects;
pub mod engine;
pub mod git;
pub mod host;
pub mod live_checks;
pub mod machine;
pub mod merge;
mod merge_turn;
pub mod merger;
pub mod moves;
pub mod open_tickets;
pub mod overview;
pub mod plan;
pub mod plan_check;
pub mod prompt;
pub mod proof;
pub(crate) mod proof_agent;
pub mod proof_browser;
pub mod proof_diff;
pub mod proof_env;
pub mod proof_replay;
pub mod reconcile;
pub mod recover;
pub mod review;
mod schedule_tools;
pub mod screenshots;
pub mod stops;
pub mod tools;
pub mod trigger;
mod trigger_run;
pub(crate) mod waiting;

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

/// What a ticket is: a plain task, or an epic that groups sub-tasks (tasks
/// whose `parent_id` names it).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TicketKind {
    #[default]
    Task,
    Epic,
}

impl TicketKind {
    pub fn as_str(self) -> &'static str {
        match self {
            TicketKind::Task => "task",
            TicketKind::Epic => "epic",
        }
    }

    pub fn parse(s: &str) -> Option<TicketKind> {
        Some(match s {
            "task" => TicketKind::Task,
            "epic" => TicketKind::Epic,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CreatedBy {
    User,
    /// Created by the agent working on this ticket id.
    Ticket(u32),
    /// Created by Claude in one of the owner's chat tabs (`board_create`).
    Chat,
    /// Raised by the reviewer of this ticket id (`review_raise_ticket`).
    Reviewer(u32),
    /// Created by this schedule id.
    Trigger(u32),
}

impl CreatedBy {
    /// Stored form: `"user"`, `"chat"`, `"ticket:<n>"`, `"review:<n>"`
    /// or `"trigger:<n>"`.
    pub fn to_db(self) -> String {
        match self {
            CreatedBy::User => "user".to_string(),
            CreatedBy::Ticket(n) => format!("ticket:{n}"),
            CreatedBy::Chat => "chat".to_string(),
            CreatedBy::Reviewer(n) => format!("review:{n}"),
            CreatedBy::Trigger(n) => format!("trigger:{n}"),
        }
    }

    /// Unknown values read as `User`, so a board written by a newer build
    /// still loads.
    pub fn from_db(s: &str) -> CreatedBy {
        match s {
            "chat" => CreatedBy::Chat,
            _ => match s.split_once(':') {
                Some(("ticket", n)) => n.parse().map(CreatedBy::Ticket).unwrap_or(CreatedBy::User),
                Some(("review", n)) => n
                    .parse()
                    .map(CreatedBy::Reviewer)
                    .unwrap_or(CreatedBy::User),
                Some(("trigger", n)) => {
                    n.parse().map(CreatedBy::Trigger).unwrap_or(CreatedBy::User)
                }
                _ => CreatedBy::User,
            },
        }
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
    /// When `progress` was last set (ms).
    #[serde(default)]
    pub progress_ms: Option<u64>,
    /// The branch's commit then.
    #[serde(default)]
    pub progress_tip: Option<String>,
    /// The subject of a commit made since: what to show instead (see
    /// [`Ticket::progress_line`]).
    #[serde(default)]
    pub progress_commit: Option<String>,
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
    /// What must be finished before the scheduler auto-starts this one: other
    /// tickets of the project, and local branches. Cleared by a manual start.
    #[serde(default)]
    pub starts_after: Vec<Wait>,
    /// Delivery of the "base moved, rebase" message to the agent: `queued`
    /// (waiting for the agent to be idle or for the steer timeout) or `sent`.
    /// None when there is nothing to deliver (no conflict, or not in progress).
    #[serde(default)]
    pub rebase_status: Option<String>,
    /// When `rebase_status` last changed (ms).
    #[serde(default)]
    pub rebase_at: Option<u64>,
    /// Task (default) or epic. Fixed at creation.
    #[serde(default)]
    pub kind: TicketKind,
    /// The epic this is a sub-task of. Only tasks have one; epics never do.
    #[serde(default)]
    pub parent_id: Option<u32>,
    /// Stable number among the epic's sub-tasks (the `.n` of `T-18.n`); never
    /// reused after a delete. None for tickets that are not sub-tasks.
    #[serde(default)]
    pub sub_no: Option<u32>,
    /// The agreed design (markdown). Empty until planning writes one.
    #[serde(default)]
    pub design: String,
    /// Ordered step plan; empty until planning writes one.
    #[serde(default)]
    pub plan: Vec<PlanStep>,
    /// When the owner approved the plan (ms). None until approved.
    #[serde(default)]
    pub plan_approved_ms: Option<u64>,
    /// A step change the building agent asked for, awaiting the owner.
    #[serde(default)]
    pub plan_change: Option<PlanChange>,
    /// The base's tip right after this ticket merged into it; tells a linked
    /// Mac whether it has the ticket. None for sub-tasks and older tickets.
    #[serde(default)]
    pub merge_sha: Option<String>,
    /// A linked remote's commit this ticket's branch must merge in; it always
    /// lands as a merge commit.
    #[serde(default)]
    pub merge_in: Option<String>,
    /// Which advisor model this ticket starts on. Not part of the plan, so a
    /// new plan or a reset leaves it.
    #[serde(default)]
    pub model_pick: Option<ModelPick>,
}

/// The advisor's base model, or its escalation model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelTier {
    Base,
    Stronger,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PickedBy {
    Planner,
    Owner,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelPick {
    pub tier: ModelTier,
    /// The planner's one line; empty for the owner's pick.
    pub reason: String,
    pub by: PickedBy,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StepStatus {
    #[default]
    Todo,
    Done,
    Changed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanStep {
    /// 1-based, numbered across the whole plan.
    pub n: u32,
    pub title: String,
    /// Project-relative paths.
    #[serde(default)]
    pub files: Vec<String>,
    /// Subset of `files` that the step creates.
    #[serde(default)]
    pub new_files: Vec<String>,
    pub change: String,
    pub check: String,
    /// Sub-task id this step belongs to (epics).
    #[serde(default)]
    pub sub: Option<u32>,
    #[serde(default)]
    pub status: StepStatus,
    /// The agent's note on done / change.
    #[serde(default)]
    pub note: String,
}

/// A building agent's request to change step `n`, awaiting the owner.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanChange {
    pub n: u32,
    pub reason: String,
    pub after: PlanStep,
}

/// Where planning stands: `approved` once the owner approved; `approve` once
/// steps exist and await approval; `plan` once a design exists; `design` once
/// the planner has edited the ticket; else `talk`.
pub fn plan_stage(t: &Ticket, planner_edited: bool) -> &'static str {
    if t.plan_approved_ms.is_some() {
        "approved"
    } else if !t.plan.is_empty() {
        "approve"
    } else if !t.design.is_empty() {
        "plan"
    } else if planner_edited {
        "design"
    } else {
        "talk"
    }
}

impl Ticket {
    /// The name the owner and agents see: `T-18.1` for a sub-task, `T-<id>`
    /// otherwise. Branch names keep the real id.
    pub fn label(&self) -> String {
        label_of(self.id, self.parent_id, self.sub_no)
    }
}

fn label_of(id: u32, parent: Option<u32>, sub_no: Option<u32>) -> String {
    match (parent, sub_no) {
        (Some(p), Some(n)) => format!("T-{p}.{n}"),
        _ => format!("T-{id}"),
    }
}

pub const REBASE_QUEUED: &str = "queued";
pub const REBASE_SENT: &str = "sent";

impl Ticket {
    /// The line that says where the work stands: the agent's last note, or the
    /// newest commit when that is newer, led by the count of finished steps.
    pub fn progress_line(&self) -> Option<String> {
        let Some(subject) = &self.progress_commit else {
            return self.progress.clone();
        };
        // An epic's copy of its sub-tasks' steps is never marked done.
        let own = || self.plan.iter().filter(|s| s.sub.is_none());
        let total = own().count();
        if total == 0 {
            return Some(subject.clone());
        }
        let done = own().filter(|s| s.status == StepStatus::Done).count();
        Some(format!("{done}/{total} · {subject}"))
    }
}

/// An epic whose lead is on the job: In Progress, Blocked or Review.
pub fn is_open_epic(t: &Ticket) -> bool {
    t.kind == TicketKind::Epic
        && matches!(
            t.state,
            TicketState::InProgress | TicketState::Blocked | TicketState::Review
        )
}

/// One thing a ticket starts after.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Wait {
    /// A ticket of the same project, finished when Done.
    Ticket(u32),
    /// A local git branch, finished when merged into the base branch.
    Branch(BranchWait),
}

/// A waited-for branch and what hmux has seen of it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BranchWait {
    pub name: String,
    /// The last commit seen on it: what is checked once it is deleted.
    pub tip: Option<String>,
    /// It has been seen with commits of its own.
    pub own: bool,
    pub state: BranchState,
}

impl BranchWait {
    /// Why the owner is needed, if they are.
    pub fn problem(&self, base: &str) -> Option<String> {
        (self.state == BranchState::Gone).then(|| {
            format!(
                "{} was deleted without being merged into {base}.",
                self.name
            )
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BranchState {
    Open,
    Merged,
    /// Deleted without being merged.
    Gone,
}

impl Wait {
    /// The same ticket or branch, whatever is known about the branch.
    pub fn same(&self, other: &Wait) -> bool {
        match (self, other) {
            (Wait::Ticket(a), Wait::Ticket(b)) => a == b,
            (Wait::Branch(a), Wait::Branch(b)) => a.name == b.name,
            _ => false,
        }
    }

    pub fn ticket(&self) -> Option<u32> {
        match self {
            Wait::Ticket(n) => Some(*n),
            Wait::Branch(_) => None,
        }
    }
}

/// `w` of a ticket in `project` is finished. A ticket that is no longer on the
/// board (archived Done tickets are not listed) leaves nothing to wait for.
pub fn wait_done(w: &Wait, project: &str, all: &[Ticket]) -> bool {
    match w {
        Wait::Ticket(n) => !all
            .iter()
            .any(|p| p.id == *n && p.project_id == project && p.state != TicketState::Done),
        Wait::Branch(b) => b.state == BranchState::Merged,
    }
}

/// True while anything `t` starts after is unfinished.
pub fn is_waiting(t: &Ticket, all: &[Ticket]) -> bool {
    t.starts_after
        .iter()
        .any(|w| !wait_done(w, &t.project_id, all))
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
    /// Times the reviewer sent this run back to its agent.
    #[serde(default)]
    pub review_rounds: u32,
    /// Tab id of the live reviewer, while the ticket is `reviewing`.
    #[serde(default)]
    pub review_agent_id: Option<String>,
    /// Follow-up tickets this run's reviews have raised.
    #[serde(default)]
    pub review_raised: u32,
    /// Tab id of the live Proof agent, while the ticket is `proving`.
    #[serde(default)]
    pub proof_agent_id: Option<String>,
    /// Times Proof sent this run back to its agent.
    #[serde(default)]
    pub proof_rounds: u32,
    /// The commit that passed Proof: with Proof on, the only one a merge may land.
    #[serde(default)]
    pub proved_sha: Option<String>,
    /// Merge-conflict hand-offs to the lead in this run (epic sub-tasks).
    #[serde(default)]
    pub conflict_attempts: u32,
    /// The branch tip the agent submitted: what was checked and reviewed, and
    /// the only commit an approve may land. `None` for a run submitted before
    /// hmux recorded it.
    #[serde(default)]
    pub submitted_sha: Option<String>,
    /// Retries used in this run while unattended.
    #[serde(default)]
    pub recoveries: recover::Recoveries,
    /// The highest level in the text the run's agent was started with.
    #[serde(default = "old_level_scale")]
    pub level_scale: u32,
}

fn old_level_scale() -> u32 {
    hmux_core::must_ask::OLD_LEVEL_SCALE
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
    /// See [`Ticket::starts_after`].
    #[serde(default)]
    pub starts_after: Vec<Wait>,
    /// See [`Ticket::kind`].
    #[serde(default)]
    pub kind: TicketKind,
    /// See [`Ticket::parent_id`].
    #[serde(default)]
    pub parent_id: Option<u32>,
}

#[cfg(test)]
mod tests {
    use super::CreatedBy;

    #[test]
    fn created_by_chat_round_trips_and_unknown_is_user() {
        for c in [
            CreatedBy::User,
            CreatedBy::Chat,
            CreatedBy::Ticket(7),
            CreatedBy::Reviewer(3),
            CreatedBy::Trigger(4),
        ] {
            assert_eq!(CreatedBy::from_db(&c.to_db()), c);
        }
        assert_eq!(CreatedBy::from_db("robot"), CreatedBy::User);
        assert_eq!(CreatedBy::from_db("ticket:x"), CreatedBy::User);
        assert_eq!(CreatedBy::from_db("review:x"), CreatedBy::User);
        assert_eq!(CreatedBy::from_db("trigger:x"), CreatedBy::User);
    }
}
