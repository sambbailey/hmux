//! Tauri commands behind the board UI. Logic lives in plain fns over
//! `&TicketEngine` so tests call them without Tauri; the `#[tauri::command]`
//! wrappers are thin. Nothing here waits on agent work: approve and start only
//! kick work off, and results arrive through `board-changed`.

use super::merger::MergeView;
use std::path::{Path, PathBuf};

use super::autoplan::{self, AutoPlan, PlanQuestion};
use super::config::{self, PermissionMode, SaveError};
use super::confirm::{ConfirmAction, ConfirmRequest};
use super::db::Db;
use super::engine::{parent_ready, snapshot, StartOutcome, TicketEngine};
use super::git::{self, FileChange};
use super::live_checks::ChecksDto;
use super::machine::{block_kind, Input, BLOCK_ASK, SUB_PROVING};
use super::proof::{Criterion, CriterionResult, Finding, ProofOutcome};
use super::proof_browser::{self, BrowserState};
use super::review::STARTING;
use super::screenshots;
use super::stops::Stop;
use super::trigger::{next_due, Schedule, Trigger, TriggerInput};
use super::{
    is_waiting, plan_stage, wait_done, BranchState, CheckRecord, CreatedBy, EventRow, ModelTier,
    NewTicket, PickedBy, PlanChange, PlanStep, Run, StepStatus, Ticket, TicketKind, TicketState,
    Wait,
};
use crate::acp_runtime::worktree;
use anyhow::{anyhow, bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// The model choice of a ticket that hasn't started, while the planner picks.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelPickDto {
    /// `base` or `stronger`.
    pub tier: String,
    /// `planner` or `owner`; `None` without a pick.
    pub by: Option<String>,
    pub reason: String,
    pub base: String,
    pub stronger: String,
}

fn model_pick_dto(cfg: &config::BoardConfig, t: &Ticket) -> Option<ModelPickDto> {
    let choice = cfg.advisor_enabled
        && cfg.advisor_planner_picks
        && cfg.advisor_base_model != cfg.advisor_model
        && t.kind == TicketKind::Task
        && t.state == TicketState::Backlog;
    choice.then(|| {
        let pick = t.model_pick.as_ref();
        ModelPickDto {
            tier: match pick.map(|p| p.tier) {
                Some(ModelTier::Stronger) => "stronger",
                _ => "base",
            }
            .into(),
            by: pick.map(|p| {
                match p.by {
                    PickedBy::Planner => "planner",
                    PickedBy::Owner => "owner",
                }
                .into()
            }),
            reason: pick.map(|p| p.reason.clone()).unwrap_or_default(),
            base: cfg.advisor_base_model.clone(),
            stronger: cfg.advisor_model.clone(),
        }
    })
}

/// One thing a ticket starts after, ready to show.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WaitDto {
    /// `T-5`, `T-18.1` or the branch's name.
    pub label: String,
    /// None for a branch.
    pub ticket_id: Option<u32>,
    /// Where it stands, in words.
    pub status: String,
    pub done: bool,
    /// Why the owner is needed, if they are.
    pub problem: Option<String>,
}

/// What `t` of the board's tickets `all` starts after. `base` names the base
/// branch in a problem.
fn waits_of(db: &Db, t: &Ticket, all: &[Ticket], base: &str) -> anyhow::Result<Vec<WaitDto>> {
    if t.state != TicketState::Backlog {
        return Ok(Vec::new());
    }
    t.starts_after
        .iter()
        .map(|w| {
            let done = wait_done(w, &t.project_id, all);
            Ok(match w {
                Wait::Ticket(n) => {
                    // An archived ticket still has its own label.
                    let found = db.ticket(&t.project_id, *n)?;
                    let listed = all.iter().find(|p| p.id == *n);
                    WaitDto {
                        label: found.map_or_else(|| format!("T-{n}"), |f| f.label()),
                        ticket_id: Some(*n),
                        status: listed
                            .map_or("Done", |p| super::overview::state_word(p.state))
                            .to_string(),
                        done,
                        problem: None,
                    }
                }
                Wait::Branch(b) => WaitDto {
                    label: b.name.clone(),
                    ticket_id: None,
                    status: match b.state {
                        BranchState::Merged => "Merged",
                        BranchState::Gone => "Needs you",
                        BranchState::Open if !b.own => "No commits yet",
                        BranchState::Open => "Not merged yet",
                    }
                    .to_string(),
                    done,
                    problem: b.problem(base),
                },
            })
        })
        .collect()
}

fn base_name(cfg: &config::BoardConfig) -> &str {
    cfg.base_branch.as_deref().unwrap_or("the base branch")
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TicketDto {
    pub id: u32,
    pub title: String,
    pub description: String,
    pub acceptance: String,
    /// snake_case: `backlog`, `in_progress`, `blocked`, `review`, `done`.
    pub state: String,
    pub sub_status: Option<String>,
    pub position: i64,
    pub blocked_kind: Option<String>,
    pub blocked_detail: Option<String>,
    /// `"T-n"` when an agent working on ticket n created it.
    pub created_by_label: Option<String>,
    pub proposed: bool,
    /// Ticket this one starts after (see `Ticket::starts_after`).
    pub starts_after: Option<u32>,
    /// Something in `waits_for` is unfinished.
    pub waiting: bool,
    /// Backlog only: everything it starts after, finished or not.
    pub waits_for: Vec<WaitDto>,
    pub progress: Option<String>,
    /// The branch lacks the base tip. Quiet: the board catches up on approve.
    pub behind_base: bool,
    /// Paths that conflict with the base; only these need the agent.
    pub base_conflicts: Vec<String>,
    /// Whether the agent has been told to rebase: `queued` (waiting for it to
    /// go idle or for the steer timeout) or `sent`. None: nothing pending.
    pub rebase_status: Option<String>,
    /// The run's base branch, set when `base_conflicts` is non-empty.
    pub base_branch: Option<String>,
    pub created_ms: u64,
    pub updated_ms: u64,
    pub agent_id: Option<String>,
    pub branch: Option<String>,
    /// `[files, additions, deletions]`.
    pub diff_stat: Option<[u32; 3]>,
    pub checks_failing: bool,
    pub retries: u32,
    /// Review only: why the last approve's merge failed (cleared by the next approve).
    pub last_error: Option<String>,
    /// Absolute paths of the ticket's stored screenshots.
    pub screenshots: Vec<String>,
    /// Done only: total time spent `in_progress` across all rounds. `None` when
    /// not Done or when no working time was recorded.
    pub active_ms: Option<u64>,
    /// Times the reviewer has sent this run back to its agent.
    pub review_round: u32,
    /// `reviewer_max_rounds` of the run's config (0 without a run).
    pub review_max_rounds: u32,
    /// Review only: how the reviewer ended its last review of this submit:
    /// `pass`, `gave_up` or `failed`. `None` while reviewing or no reviewer ran.
    pub review_verdict: Option<String>,
    /// Review only: 1-based place in the reviewer queue while the ticket waits
    /// for a free reviewer slot. `None` when not queued (reviewing or not in review).
    pub review_queue_position: Option<u32>,
    /// Its checks wait for another ticket's to finish.
    pub checks_queued: bool,
    /// Its checks, while they wait for a turn or run.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checks: Option<ChecksDto>,
    /// Backlog only: held by the plan's usage limit until then (Unix seconds).
    pub limited_until: Option<u64>,
    /// Backlog only: it would start by itself but for a low disk.
    pub waiting_for_disk: bool,
    /// Where Proof stands: `queued`, `proving`, or in Review and Done how the
    /// last one ended (`proved`, `partly`, `held`, `failed`, `gave_up`,
    /// `nothing_to_run`).
    pub proof: Option<String>,
    /// While proving: criteria shown so far, of how many the ticket lists.
    pub proof_progress: Option<[u32; 2]>,
    /// `task` or `epic`.
    pub kind: String,
    /// The epic this sub-task belongs to.
    pub parent_id: Option<u32>,
    /// Epics: sub-task ids in id order (archived ones included).
    pub subtask_ids: Vec<u32>,
    /// Epics: how many of those sub-tasks are Done (merged into the epic).
    pub subtasks_merged: u32,
    /// Sub-tasks: 1-based place among the parent's sub-tasks, for the `T-90.1` label.
    pub subtask_index: Option<u32>,
    /// The planner's design (markdown); empty before planning.
    pub design: String,
    /// The planner's saved UI mock; set only when its file exists (detail only).
    pub mock_path: Option<String>,
    pub plan: Vec<PlanStep>,
    /// When the owner approved the plan; `None` until then.
    pub plan_approved_ms: Option<u64>,
    /// A building agent's open request to change a step.
    pub plan_change: Option<PlanChange>,
    /// `talk`, `design`, `plan` or `approved` (see `plan_stage`).
    pub plan_stage: String,
    /// Made by "Plan it with Claude" and not renamed yet: the title is a
    /// stopgap the UI hides.
    pub naming: bool,
    /// Backlog only: where hmux's own planning stands (see `autoplan::shown`).
    pub auto_plan: Option<String>,
    /// What the planner asked, while `auto_plan` is `asking`.
    pub auto_plan_question: Option<String>,
    /// Set only while the owner can still change the pick.
    pub model_pick: Option<ModelPickDto>,
    /// Why the plan waits for the owner, while `auto_plan` is `ready`.
    pub auto_plan_why: Option<String>,
    /// Held while it moves between the two machines of a linked workspace.
    pub moving: Option<MovingDto>,
}

impl TicketDto {
    fn set_auto_plan(&mut self, t: &Ticket, a: Option<&AutoPlan>) {
        self.auto_plan = autoplan::shown(t, a).map(String::from);
        self.auto_plan_question = a
            .filter(|_| self.auto_plan.as_deref() == Some("asking"))
            .and_then(|a| a.question.clone());
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardDto {
    pub is_git: bool,
    pub columns: Vec<String>,
    pub tickets: Vec<TicketDto>,
    pub running: u32,
    pub max_concurrent: u32,
}

/// A ticket held by a move under way.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MovingDto {
    /// The other machine.
    pub machine: String,
    /// Leaving this one.
    pub out: bool,
}

fn moving_of(rows: &[super::db::MoveRow], t: &Ticket) -> Option<MovingDto> {
    let row = rows.iter().find(|m| {
        m.status == "held"
            && m.ticket_id
                .is_some_and(|id| id == t.id || Some(id) == t.parent_id)
    })?;
    Some(MovingDto {
        machine: row.machine.clone(),
        out: row.dir == "out",
    })
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunDto {
    pub agent_id: String,
    pub branch: String,
    pub worktree_path: String,
    pub base_sha: String,
    pub started_ms: u64,
    pub ended_ms: Option<u64>,
    pub outcome: Option<String>,
    pub nudges: u32,
    pub check_failures: u32,
    pub reviewed_sha: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckDto {
    pub command: String,
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub output_tail: String,
    pub started_ms: u64,
    pub ended_ms: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EventDto {
    pub id: i64,
    pub ms: u64,
    pub kind: String,
    pub payload: Value,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TicketDetailDto {
    pub ticket: TicketDto,
    pub run: Option<RunDto>,
    pub checks: Vec<CheckDto>,
    pub events: Vec<EventDto>,
    /// The ticket's planning chat (agent id), if it was ever planned with Claude.
    pub plan_agent: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileChangeDto {
    pub path: String,
    /// `A`, `M`, `D` or `R`.
    pub status: String,
    pub old: Option<String>,
    pub new: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TicketCommitDto {
    pub hash: String,
    pub short: String,
    pub subject: String,
    pub time_secs: i64,
    pub files: u32,
    pub additions: u32,
    pub deletions: u32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TicketCommitsDto {
    pub base_short: Option<String>,
    pub commits: Vec<TicketCommitDto>,
    /// `[files, additions, deletions]`; `None` when clean or no worktree.
    pub uncommitted: Option<[u32; 3]>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardConfigDto {
    /// The merged config; keys are the config's own snake_case names.
    pub effective: Value,
    /// Keys set at this level (the rest are inherited).
    pub overridden: Vec<String>,
    /// Which questions always come to the owner, to show under the setting.
    #[serde(rename = "mustAskNote")]
    pub must_ask_note: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FieldError {
    pub key: String,
    pub message: String,
}

/// Error payload of `board_config_set`: `{ errors: [{ key, message }] }`.
/// Non-field failures (bad shape, storage) come back with an empty key.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ValidationErrors {
    pub errors: Vec<FieldError>,
}

impl ValidationErrors {
    pub fn general(message: String) -> Self {
        ValidationErrors {
            errors: vec![FieldError {
                key: String::new(),
                message,
            }],
        }
    }
}

fn ticket_dto(
    t: &Ticket,
    run: Option<&Run>,
    checks_failing: bool,
    diff_stat: Option<(u32, u32, u32)>,
) -> TicketDto {
    let (blocked_kind, blocked_detail) = match t.blocked_reason.as_deref() {
        Some(r) => (
            Some(block_kind(r).to_string()),
            Some(r.split_once(':').map_or("", |(_, d)| d).trim().to_string()),
        ),
        None => (None, None),
    };
    TicketDto {
        id: t.id,
        title: t.title.clone(),
        description: t.description.clone(),
        acceptance: t.acceptance.clone(),
        state: t.state.as_str().to_string(),
        sub_status: t.sub_status.clone(),
        position: t.position,
        blocked_kind,
        blocked_detail,
        created_by_label: match t.created_by {
            CreatedBy::User => None,
            CreatedBy::Ticket(n) => Some(format!("T-{n}")),
            CreatedBy::Chat => Some("chat".to_string()),
            CreatedBy::Reviewer(n) => Some(format!("review of T-{n}")),
            CreatedBy::Trigger(_) => Some("schedule".to_string()),
        },
        proposed: t.proposed,
        starts_after: t.starts_after.iter().find_map(Wait::ticket),
        waiting: false,
        waits_for: Vec::new(),
        progress: t.progress.clone(),
        behind_base: t.behind_base,
        base_conflicts: t.base_conflicts.clone(),
        rebase_status: t.rebase_status.clone(),
        base_branch: if t.base_conflicts.is_empty() {
            None
        } else {
            run.and_then(snapshot).and_then(|c| c.base_branch)
        },
        created_ms: t.created_ms,
        updated_ms: t.updated_ms,
        agent_id: run.map(|r| r.agent_id.clone()),
        branch: run.map(|r| r.branch.clone()),
        diff_stat: diff_stat.map(|(f, a, d)| [f, a, d]),
        checks_failing,
        retries: run.map_or(0, |r| r.check_failures),
        last_error: None,
        screenshots: t.screenshots.clone(),
        active_ms: None,
        review_round: run.map_or(0, |r| r.review_rounds),
        review_max_rounds: run.and_then(snapshot).map_or(0, |c| c.reviewer_max_rounds),
        review_verdict: None,
        review_queue_position: None,
        proof: None,
        proof_progress: None,
        checks_queued: false,
        checks: None,
        limited_until: None,
        waiting_for_disk: false,
        kind: t.kind.as_str().to_string(),
        parent_id: t.parent_id,
        subtask_ids: Vec::new(),
        subtasks_merged: 0,
        subtask_index: t.sub_no,
        design: t.design.clone(),
        mock_path: None,
        plan: t.plan.clone(),
        plan_approved_ms: t.plan_approved_ms,
        plan_change: t.plan_change.clone(),
        // Callers that know the ticket's events refine this (`planner_edited`).
        plan_stage: plan_stage(t, false).to_string(),
        naming: false,
        auto_plan: None,
        auto_plan_question: None,
        // Needs the board's current settings: see `model_pick_dto`.
        model_pick: None,
        auto_plan_why: None,
        moving: None,
    }
}

/// Still waiting for a real name: a `naming` event recorded the current title,
/// nobody has edited the ticket since, and it is an unapproved Backlog ticket.
fn is_naming(t: &Ticket, naming_title: Option<&str>, planner_edited: bool) -> bool {
    naming_title == Some(t.title.as_str())
        && !planner_edited
        && t.state == TicketState::Backlog
        && t.plan_approved_ms.is_none()
}

/// The ticket's title is a stopgap its planner should replace, not the owner's.
pub(super) fn title_is_stopgap(eng: &TicketEngine, project: &str, t: &Ticket) -> Result<bool> {
    let events = eng.with_db(|db| db.events(project, t.id))?;
    Ok(naming_from(t, &events))
}

fn naming_from(t: &Ticket, events: &[super::EventRow]) -> bool {
    let title = events
        .iter()
        .rev()
        .find(|e| e.kind == "naming")
        .and_then(|e| e.payload["title"].as_str());
    is_naming(t, title, events.iter().any(|e| e.kind == "plan_edit"))
}

/// Record that the ticket's current title is a stopgap to be replaced.
pub fn mark_naming(eng: &TicketEngine, project: &str, id: u32) -> Result<()> {
    let now = eng.host().now_ms();
    eng.with_db(|db| {
        let t = db
            .ticket(project, id)?
            .ok_or_else(|| anyhow!("no ticket T-{id}"))?;
        db.add_event(project, id, "naming", &json!({"title": t.title}), now)
    })
}

/// Epic/sub-task numbers of one ticket, read from the db (archived siblings
/// count, so labels stay stable when Done tickets are archived).
#[derive(Debug, Clone, Default)]
struct Family {
    subtask_ids: Vec<u32>,
    subtasks_merged: u32,
    subtask_index: Option<u32>,
    /// "T-18.1" / "review of T-18.1" when the creating ticket is a sub-task
    /// (its label needs a db lookup); None keeps the id-based default.
    created_by_label: Option<String>,
}

/// How the ticket that created `t` is named: its label, or `T-n` if it is gone.
fn creator_label(db: &Db, t: &Ticket) -> Result<Option<String>> {
    Ok(match t.created_by {
        CreatedBy::Ticket(n) => Some(creator_name(db, &t.project_id, n)?),
        CreatedBy::Reviewer(n) => {
            Some(format!("review of {}", creator_name(db, &t.project_id, n)?))
        }
        _ => None,
    })
}

fn creator_name(db: &Db, project: &str, n: u32) -> Result<String> {
    Ok(db
        .ticket(project, n)?
        .map_or_else(|| format!("T-{n}"), |c| c.label()))
}

fn family(db: &Db, t: &Ticket) -> Result<Family> {
    let created_by_label = creator_label(db, t)?;
    if t.kind == TicketKind::Epic {
        let kids = db.children(&t.project_id, t.id)?;
        return Ok(Family {
            subtasks_merged: kids.iter().filter(|k| k.state == TicketState::Done).count() as u32,
            subtask_ids: kids.iter().map(|k| k.id).collect(),
            subtask_index: None,
            created_by_label,
        });
    }
    Ok(Family {
        subtask_index: t.sub_no,
        created_by_label,
        ..Family::default()
    })
}

impl Family {
    fn apply(self, dto: &mut TicketDto) {
        dto.subtask_ids = self.subtask_ids;
        dto.subtasks_merged = self.subtasks_merged;
        dto.subtask_index = self.subtask_index;
        if self.created_by_label.is_some() {
            dto.created_by_label = self.created_by_label;
        }
    }
}

/// 1-based queue place of `id` among runs waiting for a reviewer slot
/// (`runs` in claim order, as `reviewing_runs` returns them).
fn review_queue_position(runs: &[Run], id: u32) -> Option<u32> {
    runs.iter()
        .filter(|r| r.review_agent_id.is_none())
        .position(|r| r.ticket_id == id)
        .map(|i| i as u32 + 1)
}

fn run_dto(r: &Run) -> RunDto {
    RunDto {
        agent_id: r.agent_id.clone(),
        branch: r.branch.clone(),
        worktree_path: r.worktree_path.display().to_string(),
        base_sha: r.base_sha.clone(),
        started_ms: r.started_ms,
        ended_ms: r.ended_ms,
        outcome: r.outcome.clone(),
        nudges: r.nudges,
        check_failures: r.check_failures,
        reviewed_sha: r.reviewed_sha.clone(),
    }
}

fn check_dto(c: &CheckRecord) -> CheckDto {
    CheckDto {
        command: c.command.clone(),
        exit_code: c.exit_code,
        timed_out: c.timed_out,
        output_tail: c.output_tail.clone(),
        started_ms: c.started_ms,
        ended_ms: c.ended_ms,
    }
}

fn event_dto(e: &EventRow) -> EventDto {
    EventDto {
        id: e.id,
        ms: e.ms,
        kind: e.kind.clone(),
        payload: e.payload.clone(),
    }
}

fn change_dto(c: FileChange) -> FileChangeDto {
    FileChangeDto {
        path: c.path,
        status: c.status.to_string(),
        old: c.old,
        new: c.new,
    }
}

fn last_check_failed(checks: &[CheckRecord]) -> bool {
    checks
        .last()
        .is_some_and(|c| c.timed_out || c.exit_code != Some(0))
}

/// How the reviewer ended its review of the latest submit, if it did: the
/// newest verdict event, unless a newer submit, send-back or approve came after.
pub(super) fn last_review_verdict(events: &[EventRow]) -> Option<String> {
    for e in events.iter().rev() {
        match e.kind.as_str() {
            "review_pass" => return Some("pass".into()),
            "review_gave_up" => return Some("gave_up".into()),
            "reviewer_failed" => return Some("failed".into()),
            "submit" | "send_back" | "review_send_back" | "approve" => return None,
            _ => {}
        }
    }
    None
}

/// Why the newest approve's merge failed: the last `merge_error` unless an
/// `approve` came after it (a retry in flight or a conflict sent back).
pub(super) fn last_merge_error(events: &[EventRow]) -> Option<String> {
    for e in events.iter().rev() {
        match e.kind.as_str() {
            "approve" => return None,
            "merge_error" => {
                return e
                    .payload
                    .get("error")
                    .and_then(Value::as_str)
                    .map(String::from);
            }
            _ => {}
        }
    }
    None
}

/// Total time spent `in_progress`, summed over every round (send-backs included),
/// from the `state` events. Review and Blocked time is excluded. `None` when
/// nothing was recorded. An interval still open at the end is not counted.
pub(crate) fn active_ms(events: &[EventRow]) -> Option<u64> {
    let mut since: Option<u64> = None;
    let mut total = 0u64;
    for e in events.iter().filter(|e| e.kind == "state") {
        if let Some(start) = since.take() {
            total += e.ms.saturating_sub(start);
        }
        if e.payload.get("to").and_then(Value::as_str) == Some("in_progress") {
            since = Some(e.ms);
        }
    }
    (total > 0).then_some(total)
}

/// The ticket's own base: merge-base of its branch and the *current* base
/// branch, so a base that moved (or was merged into the branch) never counts
/// as ticket work. Falls back to the run's recorded `base_sha` when the base
/// branch is unknown/gone, or the branch is already merged into it.
pub(super) fn effective_base(repo: &Path, run: &Run) -> String {
    let Some(base) = snapshot(run).and_then(|c| c.base_branch) else {
        return run.base_sha.clone();
    };
    let base_ref = format!("refs/heads/{base}");
    let branch_ref = format!("refs/heads/{}", run.branch);
    match (
        git::merge_base(repo, &base_ref, &branch_ref),
        git::rev(repo, &branch_ref),
    ) {
        (Some(mb), Ok(tip)) if mb != tip => mb,
        _ => run.base_sha.clone(),
    }
}

/// Repo root of the project's folder, `None` when it is not a git repo.
pub(super) fn project_repo(eng: &TicketEngine, project: &str) -> Option<PathBuf> {
    eng.host()
        .project_dir(project)
        .and_then(|d| worktree::repo_root(&d))
}

pub fn board_state(eng: &TicketEngine, project: &str) -> Result<BoardDto> {
    let is_git = eng
        .host()
        .project_dir(project)
        .is_some_and(|d| worktree::in_repo(&d));
    let (cfg, rows, mut waits) = eng.with_db(|db| -> Result<_> {
        let cfg = config::load(db, project)?;
        let mut rows = Vec::new();
        let all = db.tickets(project)?;
        let reviewing = db.reviewing_runs(project)?;
        let edited = db.planner_edited_ids(project)?;
        let namings = db.naming_titles(project)?;
        let mut autos = db.auto_plans(project)?;
        let mut waits = std::collections::HashMap::new();
        for t in all.iter().cloned() {
            let waiting = is_waiting(&t, &all);
            waits.insert(t.id, waits_of(db, &t, &all, base_name(&cfg))?);
            let run = db.active_run(project, t.id)?;
            let failing = match &run {
                Some(r) => last_check_failed(&db.checks(r.id)?),
                None => false,
            };
            let (last_error, verdict) = if t.state == TicketState::Review {
                let ev = db.events(project, t.id)?;
                (last_merge_error(&ev), last_review_verdict(&ev))
            } else {
                (None, None)
            };
            let proof = proof_state(db, &t, run.as_ref())?;
            let diff = match &run {
                Some(r) if t.state == TicketState::Review => db.run_diff(r.id)?,
                _ => None,
            };
            let active = if t.state == TicketState::Done {
                active_ms(&db.events(project, t.id)?)
            } else {
                None
            };
            let queue = review_queue_position(&reviewing, t.id);
            let fam = family(db, &t)?;
            let is_edited = edited.contains(&t.id);
            let stage = (
                plan_stage(&t, is_edited),
                is_naming(&t, namings.get(&t.id).map(String::as_str), is_edited),
            );
            let auto = autos.remove(&t.id);
            let why = if autoplan::shown(&t, auto.as_ref()) == Some("ready") {
                let events = db.events(project, t.id)?;
                autoplan::ready_why(&t, auto.as_ref(), &events, cfg.agent_ticket_mode)
            } else {
                None
            };
            rows.push((
                t,
                run,
                failing,
                (last_error, verdict),
                active,
                waiting,
                queue,
                fam,
                stage,
                auto,
                why,
                proof,
                diff,
            ));
        }
        Ok((cfg, rows, waits))
    })?;
    let limited = eng.host().limited_until();
    let disk_low = eng.disk_low_now(project);
    let moving = eng.with_db(|db| db.moves(project))?;
    // No git here: it would hold back every board. Diffs are stored ones, kept fresh behind.
    eng.refresh_diffs(project);
    let tickets: Vec<TicketDto> = rows
        .iter()
        .map(
            |(
                t,
                run,
                failing,
                last_error,
                active,
                waiting,
                queue,
                fam,
                stage,
                auto,
                why,
                proof,
                diff,
            )| {
                let mut dto = ticket_dto(t, run.as_ref(), *failing, None);
                dto.diff_stat = diff.as_ref().map(|(_, stat)| *stat);
                dto.last_error = last_error.0.clone();
                dto.review_verdict = last_error.1.clone();
                dto.active_ms = *active;
                dto.waiting = *waiting;
                dto.waits_for = waits.remove(&t.id).unwrap_or_default();
                dto.review_queue_position = *queue;
                dto.proof = proof.clone();
                dto.proof_progress = proof_progress(eng, t);
                dto.checks_queued = eng.checks_queued(project, t.id);
                dto.checks = eng.checks_of(project, t.id);
                let unapproved = !t.plan.is_empty() && t.plan_approved_ms.is_none();
                let would_start = cfg.auto_start
                    && t.state == TicketState::Backlog
                    && !(t.proposed || unapproved || *waiting)
                    && !autoplan::unplanned(t, auto.as_ref());
                dto.limited_until = limited.filter(|_| would_start);
                dto.waiting_for_disk = disk_low && would_start;
                dto.plan_stage = stage.0.to_string();
                dto.naming = stage.1;
                dto.model_pick = model_pick_dto(&cfg, t);
                dto.set_auto_plan(t, auto.as_ref());
                dto.auto_plan_why = why.clone();
                fam.clone().apply(&mut dto);
                dto.moving = moving_of(&moving, t);
                dto
            },
        )
        .collect();
    let running = tickets
        .iter()
        .filter(|t| {
            t.state == TicketState::InProgress.as_str()
                && t.sub_status.as_deref() != Some(super::machine::SUB_WAITING_SLOT)
        })
        .count() as u32;
    Ok(BoardDto {
        is_git,
        columns: cfg.columns,
        tickets,
        running,
        max_concurrent: cfg.max_concurrent,
    })
}

#[allow(clippy::too_many_arguments)]
pub fn ticket_create(
    eng: &TicketEngine,
    project: &str,
    title: &str,
    description: &str,
    acceptance: &str,
    screenshots: &[String],
    draft: bool,
    kind: &str,
    parent_id: Option<u32>,
) -> Result<TicketDto> {
    if title.trim().is_empty() {
        bail!("a ticket needs a title");
    }
    let kind = TicketKind::parse(kind).ok_or_else(|| anyhow!("unknown ticket kind {kind:?}"))?;
    // Copied before the ticket exists: auto-start may hand it to an agent
    // the moment it is created, and the first prompt carries them.
    let root = eng.host().screenshots_root();
    let stored = screenshots::store(&root, project, eng.host().now_ms(), screenshots)?;
    let t = eng
        .create(
            project,
            NewTicket {
                title: title.trim().to_string(),
                description: description.to_string(),
                acceptance: acceptance.to_string(),
                created_by: CreatedBy::User,
                // A draft is parked (`proposed`): never auto-started until
                // `ticket_ready` or Start.
                proposed: draft,
                screenshots: stored.clone(),
                starts_after: Vec::new(),
                kind,
                parent_id,
            },
        )
        .inspect_err(|_| screenshots::remove(&root, &stored))?;
    // Auto-start may have picked it up already.
    let t = eng.with_db(|db| db.ticket(project, t.id))?.unwrap_or(t);
    let fam = eng.with_db(|db| family(db, &t))?;
    let mut dto = ticket_dto(&t, None, false, None);
    dto.model_pick = model_pick_dto(&eng.with_db(|db| config::load(db, project))?, &t);
    fam.apply(&mut dto);
    Ok(dto)
}

/// The event of an owner taking a ticket out of the queue. It holds a
/// chat-created ticket too, which auto mode would otherwise release.
pub(super) const PARKED_EVENT: &str = "parked";

/// Edit a ticket's text. Only Backlog tickets are editable: once an agent has
/// the ticket, its prompt is fixed.
pub fn ticket_update(
    eng: &TicketEngine,
    project: &str,
    id: u32,
    title: Option<String>,
    description: Option<String>,
    acceptance: Option<String>,
) -> Result<()> {
    ticket_edit(eng, project, id, title, description, acceptance, None, None)
}

/// Replace a Backlog ticket's screenshots. `paths` mixes ones the ticket
/// already has (kept as they are) and newly picked files (copied in); stored
/// files left out of it are deleted.
pub fn ticket_set_screenshots(
    eng: &TicketEngine,
    project: &str,
    id: u32,
    paths: &[String],
) -> Result<()> {
    ticket_edit(eng, project, id, None, None, None, Some(paths), None)
}

/// `ticket_update`, `ticket_set_screenshots` and a new `order` as one change:
/// all or nothing.
#[allow(clippy::too_many_arguments)]
pub(crate) fn ticket_edit(
    eng: &TicketEngine,
    project: &str,
    id: u32,
    title: Option<String>,
    description: Option<String>,
    acceptance: Option<String>,
    shots: Option<&[String]>,
    order: Option<&super::board_tools::Order>,
) -> Result<()> {
    if title.as_deref().is_some_and(|t| t.trim().is_empty()) {
        bail!("a ticket needs a title");
    }
    let root = eng.host().screenshots_root();
    let now = eng.host().now_ms();
    let editable = |t: &Ticket| {
        if t.state != TicketState::Backlog {
            bail!(
                "{} is {}; only backlog tickets can be edited",
                t.label(),
                t.state.as_str()
            );
        }
        Ok(())
    };
    // New files are copied before the database lock and undone if it refuses.
    let mut added = Vec::new();
    let mut next = None;
    if let Some(paths) = shots {
        let t = eng
            .with_db(|db| db.ticket(project, id))?
            .ok_or_else(|| anyhow!("no ticket T-{id}"))?;
        editable(&t)?;
        screenshots::check_count(paths.len())?;
        let is_new = |p: &&String| !t.screenshots.contains(p);
        let new: Vec<String> = paths.iter().filter(is_new).cloned().collect();
        added = screenshots::store(&root, project, now, &new)?;
        let mut copies = added.iter();
        next = Some(
            paths
                .iter()
                .map(|p| {
                    if is_new(&p) {
                        copies.next().unwrap_or(p).clone()
                    } else {
                        p.clone()
                    }
                })
                .collect::<Vec<_>>(),
        );
    }
    let mut dropped = Vec::new();
    eng.with_db(|db| {
        super::moves::not_moving(db, project, id)?;
        let after = order.map(|o| o.resolve_edit(db, project, id)).transpose()?;
        db.transition(project, id, |t| {
            editable(t)?;
            if let Some(after) = after {
                t.starts_after = after;
            }
            if let Some(next) = next {
                if next
                    .iter()
                    .any(|p| !added.contains(p) && !t.screenshots.contains(p))
                {
                    bail!("{}'s screenshots changed meanwhile; try again", t.label());
                }
                dropped = std::mem::replace(&mut t.screenshots, next);
                dropped.retain(|p| !t.screenshots.contains(p));
            }
            if let Some(v) = title {
                t.title = v.trim().to_string();
            }
            if let Some(v) = description {
                t.description = v;
            }
            if let Some(v) = acceptance {
                t.acceptance = v;
            }
            t.updated_ms = now;
            Ok(vec![("edited".to_string(), json!({}))])
        })
    })
    .inspect_err(|_| screenshots::remove(&root, &added))?;
    screenshots::remove_files(&root, &dropped);
    eng.after(project);
    Ok(())
}

/// Make the project's folder a git repo (first commit = its current files).
pub fn board_git_init(eng: &TicketEngine, project: &str) -> Result<()> {
    let dir = eng
        .host()
        .project_dir(project)
        .ok_or_else(|| anyhow!("workspace folder not found, or not trusted yet"))?;
    super::git::init_repo(&dir)?;
    eng.after(project);
    Ok(())
}

/// Mark a draft ready: it joins the queue (auto-start may pick it up) without
/// being started by hand. Only a parked Backlog ticket can be marked ready.
pub fn ticket_ready(eng: &TicketEngine, project: &str, id: u32) -> Result<()> {
    let now = eng.host().now_ms();
    eng.with_db(|db| {
        super::moves::not_moving(db, project, id)?;
        db.transition(project, id, |t| {
            if t.state != TicketState::Backlog || !t.proposed {
                bail!("{} is not a draft", t.label());
            }
            t.proposed = false;
            t.updated_ms = now;
            Ok(vec![("marked_ready".to_string(), json!({}))])
        })
    })?;
    eng.after(project);
    Ok(())
}

/// Take a queued ticket out of the queue: it waits in Backlog until marked
/// ready or started by hand. A parked ticket stays parked.
pub fn ticket_park(eng: &TicketEngine, project: &str, id: u32) -> Result<()> {
    let now = eng.host().now_ms();
    eng.with_db(|db| {
        super::moves::not_moving(db, project, id)?;
        // A sub-task can't start before its epic does, and parked it would not
        // start with it either.
        let held_by_epic = match db.ticket(project, id)?.and_then(|t| t.parent_id) {
            Some(epic) => !parent_ready(db, project, epic)?,
            None => false,
        };
        // Answering from the ticket page parks first; the plan still approves itself.
        if super::autoplan::in_hand(db.auto_plan(project, id)?.as_ref()) {
            return db
                .ticket(project, id)?
                .ok_or_else(|| anyhow!("no ticket T-{id}"));
        }
        db.transition(project, id, |t| {
            if t.state != TicketState::Backlog || super::machine::busy(t) {
                bail!("{} has already started", t.label());
            }
            if t.plan_approved_ms.is_some() {
                bail!("{}'s plan is approved; it starts when it can", t.label());
            }
            if t.proposed || held_by_epic {
                return Ok(vec![]);
            }
            t.proposed = true;
            t.updated_ms = now;
            Ok(vec![(PARKED_EVENT.to_string(), json!({}))])
        })
    })?;
    eng.after(project);
    Ok(())
}

pub fn ticket_reorder(eng: &TicketEngine, project: &str, ids: &[u32]) -> Result<()> {
    eng.with_db(|db| db.reorder_backlog(project, ids))?;
    eng.after(project);
    Ok(())
}

/// Manual start: also accepts a `proposed` ticket (the owner vouches for it).
/// The flag is cleared only once Start succeeds, so a failed start leaves the
/// ticket as proposed as before.
///
/// A full board leaves the ticket in Backlog (queued) and returns the message
/// to show; the scheduler starts it when a slot frees. Proposed/wait flags are
/// cleared on `Started` and `Queued` so the scheduler will pick it up.
///
/// `Held` (the epic is not running) changes nothing, except that a parked
/// sub-task with an approved plan is un-parked: plan approval starts it through
/// here, and it must be able to start with its epic. Its wait stays.
pub fn ticket_start(eng: &TicketEngine, project: &str, id: u32) -> Result<StartOutcome> {
    // A planned ticket starts through plan approval, which records it first.
    if let Some(t) = eng.with_db(|db| db.ticket(project, id))? {
        if !t.plan.is_empty() && t.plan_approved_ms.is_none() {
            bail!("{} has a plan; approve it to start", t.label());
        }
    }
    // A ticket waiting to go on after a send-back: the owner does not wait.
    let waiting = eng.with_db(|db| db.ticket(project, id))?;
    if waiting.is_some_and(|t| super::machine::waiting_for_slot(&t)) {
        eng.start_waiting(project, id)?;
        return Ok(StartOutcome::Started);
    }
    let before = eng.with_db(|db| {
        let t = db.ticket(project, id)?;
        Ok::<_, anyhow::Error>((t, db.auto_plan(project, id)?))
    })?;
    let outcome = eng.start_if_free(project, id)?;
    if matches!(outcome, StartOutcome::Held(_)) {
        if let (Some(t), _) = before {
            if t.proposed && t.plan_approved_ms.is_some() {
                let now = eng.host().now_ms();
                eng.with_db(|db| {
                    db.transition(project, id, |t| {
                        t.proposed = false;
                        t.updated_ms = now;
                        Ok(vec![])
                    })
                })?;
                eng.after(project);
            }
        }
        return Ok(outcome);
    }
    // Started by hand: the ticket needs no plan any more, so it can wait for
    // a slot without the scheduler refusing it.
    if let (Some(t), plan) = before {
        if super::autoplan::unplanned(&t, plan.as_ref()) {
            eng.skip_auto_plan(project, id)?;
        }
    }
    let now = eng.host().now_ms();
    eng.with_db(|db| {
        let all = db.tickets(project)?;
        let label = |n: u32| {
            all.iter()
                .find(|t| t.id == n)
                .map_or_else(|| format!("T-{n}"), Ticket::label)
        };
        db.transition(project, id, |t| {
            let mut events = vec![];
            if t.proposed {
                t.proposed = false;
                t.updated_ms = now;
            }
            let waited: Vec<String> = std::mem::take(&mut t.starts_after)
                .iter()
                .map(|w| match w {
                    Wait::Ticket(n) => label(*n),
                    Wait::Branch(b) => b.name.clone(),
                })
                .collect();
            if !waited.is_empty() {
                t.updated_ms = now;
                events.push((
                    "start_after_cleared".to_string(),
                    serde_json::json!({"after": waited}),
                ));
            }
            Ok(events)
        })
    })?;
    eng.after(project);
    Ok(outcome)
}

pub fn ticket_move(eng: &TicketEngine, project: &str, id: u32, to: &str) -> Result<()> {
    let to = TicketState::parse(to).ok_or_else(|| anyhow!("unknown state {to:?}"))?;
    match to {
        TicketState::Done => eng.approve(project, id).map(|_| ()),
        TicketState::Backlog => eng.input(project, id, Input::ResetToBacklog).map(|_| ()),
        to => eng.input(project, id, Input::ManualMove { to }).map(|_| ()),
    }
}

/// The workspace's stops, open first.
pub fn ticket_stops(eng: &TicketEngine, project: &str) -> Result<Vec<Stop>> {
    eng.with_db(|db| db.stops(project))
}

/// One ticket's whole history as text.
pub fn ticket_debug_report(eng: &TicketEngine, project: &str, id: u32) -> Result<String> {
    super::stops::debug_report(eng, project, id)
}

pub fn ticket_merge_get(eng: &TicketEngine, project: &str, id: u32) -> Result<Option<MergeView>> {
    eng.merge_view(project, id)
}

pub fn ticket_merge_accept(eng: &TicketEngine, project: &str, id: u32) -> Result<()> {
    eng.merge_accept(project, id)
}

pub fn ticket_merge_send_back(
    eng: &TicketEngine,
    project: &str,
    id: u32,
    notes: &str,
) -> Result<()> {
    eng.merge_send_back(project, id, notes)
}

pub fn ticket_merge_undo(eng: &TicketEngine, project: &str, merge_id: i64) -> Result<()> {
    eng.merge_undo(project, merge_id)
}

pub fn ticket_answer(eng: &TicketEngine, project: &str, id: u32, text: &str) -> Result<()> {
    eng.answer(project, id, text)
}

/// One design a question offers: the owner picks it by name.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AskOption {
    pub name: String,
    /// How it differs from the others, in one line.
    #[serde(default)]
    pub line: String,
    /// An image, as a path inside the ticket's worktree.
    pub picture: String,
}

/// The `ticket_ask` an agent is waiting on, for its own tab.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OpenAskDto {
    pub workspace_id: String,
    pub id: u32,
    pub question: String,
    pub detail: Option<String>,
    pub file: Option<String>,
    pub approval: bool,
    pub options: Vec<AskOption>,
    /// The label of why it must reach the owner.
    #[serde(rename = "mustAsk")]
    pub must_ask: Option<String>,
    /// A planner's questions, for its card. Empty for a building agent's.
    pub plan: Vec<PlanQuestion>,
}

/// The file an agent's question points at, as an absolute path inside the
/// ticket's worktree. Refuses anything that resolves outside it.
pub fn ticket_file_path(eng: &TicketEngine, project: &str, id: u32, file: &str) -> Result<PathBuf> {
    let run = eng
        .with_db(|db| db.active_run(project, id))?
        .ok_or_else(|| anyhow!("T-{id} has no running work"))?;
    let root = run.worktree_path.canonicalize()?;
    let path = root
        .join(file.trim())
        .canonicalize()
        .map_err(|_| anyhow!("no such file: {file}"))?;
    if !path.starts_with(&root) {
        bail!("{file} is outside the ticket's worktree");
    }
    Ok(path)
}

/// A typed message that can only be `ask`'s answer: an option's name or letter,
/// or a yes to an approval. Anything else is for the agent to judge. A plan
/// change is only decided by the owner's buttons, so nothing typed answers it.
pub(super) fn plain_answer(ask: &OwnerAsk, text: &str) -> Option<String> {
    if ask.plan_change {
        return None;
    }
    let said = text
        .trim()
        .trim_end_matches(['.', '!'])
        .to_lowercase()
        .replace(',', "");
    if ask.approval {
        const YES: [&str; 11] = [
            "yes",
            "yes ok",
            "yes please",
            "ok",
            "okay",
            "approve",
            "approved",
            "yes approved",
            "go ahead",
            "lgtm",
            "looks good",
        ];
        return YES
            .contains(&said.as_str())
            .then(|| text.trim().to_string());
    }
    picked_option(&ask.options, &said)
}

/// The option `said` (lower case) names: its whole name first, then without a
/// leading "pick" or "option", then its place as a letter, unless the names
/// carry letters of their own ("Option B", "B · List").
fn picked_option(options: &[AskOption], said: &str) -> Option<String> {
    let bare = |s: &str| -> String {
        let mut s = s.trim();
        for p in ["pick ", "go with ", "option "] {
            s = s.strip_prefix(p).unwrap_or(s).trim_start();
        }
        s.to_string()
    };
    let names: Vec<String> = options.iter().map(|o| o.name.to_lowercase()).collect();
    let by = |f: &dyn Fn(&str) -> bool| names.iter().position(|n| f(n));
    let stripped = bare(said);
    let found = by(&|n| n == said)
        .or_else(|| by(&|n| n == stripped))
        .or_else(|| by(&|n| bare(n) == stripped));
    if let Some(i) = found {
        return Some(options[i].name.clone());
    }
    // A name that starts with a letter on its own ("b", "b · list") is lettered.
    let lettered = names.iter().any(|n| {
        let b = bare(n);
        let mut c = b.chars();
        c.next().is_some_and(|l| l.is_ascii_alphabetic())
            && c.next().is_none_or(|n| !n.is_alphanumeric())
    });
    if lettered {
        return None;
    }
    let mut l = stripped.chars();
    match (l.next(), l.next()) {
        (Some(c @ 'a'..='z'), None) => options
            .get((c as u8 - b'a') as usize)
            .map(|o| o.name.clone()),
        _ => None,
    }
}

#[cfg(test)]
mod picked_option_tests {
    use super::*;

    fn opts(names: &[&str]) -> Vec<AskOption> {
        names
            .iter()
            .map(|n| AskOption {
                name: n.to_string(),
                line: "x".into(),
                picture: "p.png".into(),
            })
            .collect()
    }

    fn pick(names: &[&str], said: &str) -> Option<String> {
        picked_option(&opts(names), &said.to_lowercase())
    }

    #[test]
    fn a_name_wins_over_a_place() {
        let n = ["Option B", "Option C"];
        assert_eq!(pick(&n, "B").as_deref(), Some("Option B"));
        assert_eq!(pick(&n, "option b").as_deref(), Some("Option B"));
        assert_eq!(pick(&n, "pick option c").as_deref(), Some("Option C"));
        assert_eq!(pick(&n, "A"), None);
        let n = ["C", "A"];
        assert_eq!(pick(&n, "a").as_deref(), Some("A"));
        assert_eq!(pick(&n, "option c").as_deref(), Some("C"));
        assert_eq!(pick(&n, "b"), None);
        let n = ["A · Cards", "B · List"];
        assert_eq!(pick(&n, "b · list").as_deref(), Some("B · List"));
        assert_eq!(pick(&n, "b"), None);
    }

    #[test]
    fn plain_names_take_a_letter_by_place() {
        let n = ["Cards", "List"];
        assert_eq!(pick(&n, "b").as_deref(), Some("List"));
        assert_eq!(pick(&n, "option a").as_deref(), Some("Cards"));
        assert_eq!(pick(&n, "go with list").as_deref(), Some("List"));
        assert_eq!(pick(&n, "c"), None);
        assert_eq!(pick(&n, "list but smaller"), None);
    }
}

/// A question's picture, as a data URL the app can show.
pub fn ticket_ask_picture(
    eng: &TicketEngine,
    project: &str,
    id: u32,
    file: &str,
) -> Result<String> {
    crate::api::misc::preview_data_url(&ticket_file_path(eng, project, id, file)?)
}

/// See `TicketDto::proof`. A sent-back ticket shows nothing until it is
/// submitted again.
fn proof_state(db: &Db, t: &Ticket, run: Option<&Run>) -> Result<Option<String>> {
    if !matches!(t.state, TicketState::Review | TicketState::Done) {
        return Ok(None);
    }
    if t.sub_status.as_deref() == Some(SUB_PROVING) {
        let started = run
            .and_then(|r| r.proof_agent_id.as_deref())
            .is_some_and(|a| a != STARTING);
        return Ok(Some(if started { "proving" } else { "queued" }.into()));
    }
    Ok(last_proof_word(&db.events(&t.project_id, t.id)?))
}

fn last_proof_word(events: &[EventRow]) -> Option<String> {
    for e in events.iter().rev() {
        let word = match e.kind.as_str() {
            "proof_pass" => return e.payload["outcome"].as_str().map(String::from),
            "proof_held" => "held",
            "proof_failed" => "failed",
            "proof_gave_up" => "gave_up",
            "submit" | "send_back" | "review_send_back" => return None,
            "approve" if e.payload["without_proof"] == json!(true) => return None,
            _ => continue,
        };
        return Some(word.into());
    }
    None
}

/// Criteria listed one per line, as a checklist or numbered.
fn listed_criteria(acceptance: &str) -> u32 {
    acceptance
        .lines()
        .map(str::trim_start)
        .filter(|l| {
            let numbered = l.trim_start_matches(|c: char| c.is_ascii_digit());
            l.starts_with("- ")
                || l.starts_with("* ")
                || (numbered.len() < l.len()
                    && (numbered.starts_with(". ") || numbered.starts_with(") ")))
        })
        .count() as u32
}

fn proof_progress(eng: &TicketEngine, t: &Ticket) -> Option<[u32; 2]> {
    if t.sub_status.as_deref() != Some(SUB_PROVING) {
        return None;
    }
    let total = listed_criteria(&t.acceptance);
    let shown = eng.proof_shown(&t.project_id, t.id)?;
    (total > 0).then(|| [shown.min(total), total])
}

/// A ticket's last Proof run as the app shows it. A criterion's `script` is the
/// script's text.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProofView {
    pub proof_id: i64,
    pub sha: String,
    pub started_ms: u64,
    pub ended_ms: u64,
    /// Times Proof has sent the ticket back, of how many before it gives up.
    pub round: u32,
    pub max_rounds: u32,
    pub outcome: ProofOutcome,
    pub reason: Option<String>,
    pub criteria: Vec<Criterion>,
    pub findings: Vec<Finding>,
    pub notes: Vec<String>,
}

pub fn ticket_proof_get(eng: &TicketEngine, project: &str, id: u32) -> Result<Option<ProofView>> {
    let (last, run) = eng.with_db(|db| {
        Ok::<_, anyhow::Error>((db.last_proof(project, id)?, db.active_run(project, id)?))
    })?;
    let Some(p) = last else {
        return Ok(None);
    };
    let run = run.filter(|r| r.id == p.run_id);
    let max_rounds = run
        .as_ref()
        .and_then(snapshot)
        .map_or(0, |c| c.proof_max_rounds);
    let mut criteria = p.report.criteria;
    for c in &mut criteria {
        c.script = c.script.as_ref().and_then(|id| {
            let found = p.submission.scripts.iter().find(|s| &s.id == id);
            found.map(|s| s.body.clone())
        });
    }
    Ok(Some(ProofView {
        proof_id: p.id,
        sha: p.sha,
        started_ms: p.started_ms,
        ended_ms: p.ended_ms,
        round: run.map_or(0, |r| r.proof_rounds),
        max_rounds,
        outcome: p.report.outcome,
        reason: p.report.reason,
        criteria,
        findings: p.report.findings,
        notes: p.report.notes,
    }))
}

/// A picture from the ticket's last Proof run, as a data URL.
pub fn ticket_proof_picture(
    eng: &TicketEngine,
    project: &str,
    id: u32,
    file: &str,
) -> Result<String> {
    if file.is_empty() || file.contains(['/', '\\']) || file.contains("..") {
        bail!("not a picture of this proof");
    }
    let p = eng
        .with_db(|db| db.last_proof(project, id))?
        .ok_or_else(|| anyhow!("T-{id} has no proof"))?;
    // The scripts ran code: a link in the folder must not lead out of it.
    let dir = p.dir.canonicalize()?;
    let path = dir.join(file).canonicalize()?;
    if !path.starts_with(&dir) {
        bail!("not a picture of this proof");
    }
    crate::api::misc::preview_data_url(&path)
}

/// Something only the owner or a Mac can tell, not yet looked at.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProofCheck {
    pub proof_id: i64,
    pub index: usize,
    pub ticket_id: u32,
    pub title: String,
    pub text: String,
    pub result: CriterionResult,
    pub saw: String,
    pub ended_ms: u64,
    pub deleted: bool,
}

/// What waits for a look, newest first. A failed proof's ticket went back, so
/// its criteria wait for nobody.
pub fn ticket_proof_checks(eng: &TicketEngine, project: &str) -> Result<Vec<ProofCheck>> {
    eng.with_db(|db| {
        let mut out = Vec::new();
        for p in db.open_looks(project)? {
            if p.report.outcome == ProofOutcome::Failed {
                continue;
            }
            let deleted = db.ticket(project, p.ticket_id)?.is_none();
            let waiting = p.report.criteria.iter().enumerate();
            for (index, c) in waiting.filter(|(_, c)| c.waits_for_a_look()) {
                out.push(ProofCheck {
                    proof_id: p.id,
                    index,
                    ticket_id: p.ticket_id,
                    title: p.title.clone(),
                    text: c.text.clone(),
                    result: c.result,
                    saw: c.saw.clone(),
                    ended_ms: p.ended_ms,
                    deleted,
                });
            }
        }
        Ok(out)
    })
}

/// The owner says criterion `index` of `proof_id` looks right.
pub fn ticket_proof_looked(
    eng: &TicketEngine,
    project: &str,
    proof_id: i64,
    index: usize,
) -> Result<()> {
    let waiting = ticket_proof_checks(eng, project)?;
    if !waiting
        .iter()
        .any(|c| c.proof_id == proof_id && c.index == index)
    {
        bail!("that is not waiting for a look");
    }
    let now = eng.host().now_ms();
    eng.with_db(|db| db.set_looked(proof_id, index, now))?;
    eng.host().board_changed(project);
    Ok(())
}

pub fn proof_browser_state(eng: &TicketEngine) -> BrowserState {
    proof_browser::state(&eng.host().proofs_root())
}

/// Start the download and return; `proof_browser_state` says how it goes.
pub fn proof_browser_install(eng: &TicketEngine) -> Result<()> {
    let root = eng.host().proofs_root();
    std::thread::Builder::new()
        .name("proof-browser".into())
        .spawn(move || {
            if let Err(e) = proof_browser::install(&root) {
                crate::eventlog::log(format!("proof browser install failed: {e}"));
            }
        })?;
    Ok(())
}

/// The ticket's saved mock, if its file is still there.
pub fn existing_mock(eng: &TicketEngine, project: &str, id: u32) -> Option<PathBuf> {
    let p = super::plan::mock_path(&eng.host().mocks_root(), project, id);
    p.is_file().then_some(p)
}

/// The mock to open for a ticket. Errs when there is none.
pub fn ticket_mock_path(eng: &TicketEngine, project: &str, id: u32) -> Result<PathBuf> {
    existing_mock(eng, project, id).ok_or_else(|| anyhow!("T-{id} has no mock"))
}

/// The most of a mock that is sent to be opened elsewhere.
pub const MOCK_HTML_LIMIT: u64 = 10_000_000;

/// The ticket's saved mock as text, for a Mac that cannot read this machine's files.
pub fn ticket_mock_html(eng: &TicketEngine, project: &str, id: u32) -> Result<String> {
    let path = ticket_mock_path(eng, project, id)?;
    if std::fs::metadata(&path)?.len() > MOCK_HTML_LIMIT {
        return Err(anyhow!("the mock is too large to open"));
    }
    Ok(std::fs::read_to_string(&path)?)
}

/// `detail` and `file` of the latest `ask` event among `events` (kind, payload).
pub fn ask_extras<'a>(
    events: impl DoubleEndedIterator<Item = (&'a str, &'a Value)>,
) -> (Option<String>, Option<String>) {
    let p = events.rev().find(|(k, _)| *k == "ask").map(|(_, p)| p);
    let text = |k: &str| {
        p.and_then(|p| p.get(k))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    (text("detail"), text("file"))
}

/// A question a ticket is blocked on, for the owner wherever they are.
#[derive(Debug, Clone, PartialEq)]
pub struct OwnerAsk {
    pub project: String,
    pub ticket: u32,
    /// Its `ask` event: no two questions share one.
    pub ask_id: i64,
    pub asked_ms: u64,
    pub question: String,
    pub detail: Option<String>,
    pub file: Option<String>,
    /// Answered with yes or what to change.
    pub approval: bool,
    /// Approving it also changes the plan.
    pub plan_change: bool,
    pub options: Vec<AskOption>,
    /// The label of why it must reach the owner.
    pub must_ask: Option<String>,
}

/// What the owner answers an [`OwnerAsk`] with.
#[derive(Debug, Clone, PartialEq)]
pub enum AskReply {
    Text(String),
    Approve,
    Changes(String),
}

/// What the agent reads when the owner approves (the UI's `APPROVED_TEXT`).
const APPROVED_TEXT: &str = "Approved. Go ahead.";

/// The question ticket `id` is blocked on, whoever it is for.
pub(super) fn open_ask(db: &Db, project: &str, id: u32) -> Result<Option<OwnerAsk>> {
    Ok(match db.ticket(project, id)? {
        Some(t) => ask_of(db, project, &t)?.map(|(a, _)| a),
        None => None,
    })
}

/// `t`'s open question, and whether it is for the epic's lead.
fn ask_of(db: &Db, project: &str, t: &Ticket) -> Result<Option<(OwnerAsk, bool)>> {
    let reason = t.blocked_reason.as_deref();
    if t.state != TicketState::Blocked || reason.map(block_kind) != Some(BLOCK_ASK) {
        return Ok(None);
    }
    let events = db.events(project, t.id)?;
    let Some(e) = events.iter().rev().find(|e| e.kind == "ask") else {
        return Ok(None);
    };
    let text = |k: &str| e.payload.get(k).and_then(Value::as_str).map(str::to_string);
    let flag = |k: &str| e.payload.get(k).and_then(Value::as_bool).unwrap_or(false);
    let ask = OwnerAsk {
        project: project.to_string(),
        ticket: t.id,
        ask_id: e.id,
        asked_ms: e.ms,
        question: text("question")
            .or_else(|| {
                reason
                    .and_then(|r| r.split_once(':'))
                    .map(|(_, d)| d.trim().to_string())
            })
            .unwrap_or_default(),
        detail: text("detail"),
        file: text("file"),
        approval: flag("approval") || t.plan_change.is_some(),
        plan_change: t.plan_change.is_some(),
        options: (e.payload.get("options"))
            .and_then(|o| serde_json::from_value(o.clone()).ok())
            .unwrap_or_default(),
        must_ask: text("must_ask_label"),
    };
    Ok(Some((ask, flag("lead"))))
}

/// Every field `t`'s open plan change rewrites, as the board shows them, so the
/// owner sees all of what they approve.
fn plan_change_text(t: &Ticket) -> Option<String> {
    let c = t.plan_change.as_ref()?;
    let old = t.plan.iter().find(|s| s.n == c.n)?;
    let files = |s: &PlanStep| {
        let name = |f: &String| match s.new_files.contains(f) {
            true => format!("{f} · new"),
            false => f.clone(),
        };
        s.files.iter().map(name).collect::<Vec<_>>().join(", ")
    };
    let row = |label: &str, was: &str, now: &str| {
        (was != now).then(|| format!("{label}\nWas: {was}\nNow: {now}"))
    };
    let rows: Vec<String> = [
        row("title", &old.title, &c.after.title),
        row("change", &old.change, &c.after.change),
        row("check", &old.check, &c.after.check),
        row("files", &files(old), &files(&c.after)),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!rows.is_empty()).then(|| rows.join("\n\n"))
}

/// Every question in `project` that waits on the owner. One a sub-task put to
/// its epic's lead does not.
pub fn owner_asks(eng: &TicketEngine, project: &str) -> Result<Vec<OwnerAsk>> {
    eng.with_db(|db| {
        let mut out = vec![];
        for t in db.tickets(project)? {
            if let Some((mut ask, false)) = ask_of(db, project, &t)? {
                ask.detail = plan_change_text(&t).or(ask.detail);
                out.push(ask);
            }
        }
        Ok(out)
    })
}

/// Answer the question `ask_id`. `Ok(false)`: it is no longer open, and
/// nothing was sent.
pub fn answer_owner_ask(
    eng: &TicketEngine,
    project: &str,
    ticket: u32,
    ask_id: i64,
    reply: AskReply,
) -> Result<bool> {
    eng.answer_ask(project, ticket, ask_id, || {
        Ok(match reply {
            AskReply::Text(t) => t,
            AskReply::Changes(t) => format!("Changes requested: {t}"),
            AskReply::Approve => {
                let changes_plan = eng
                    .with_db(|db| db.ticket(project, ticket))?
                    .is_some_and(|t| t.plan_change.is_some());
                if changes_plan {
                    apply_plan_change(eng, project, ticket)?
                } else {
                    APPROVED_TEXT.to_string()
                }
            }
        })
    })
}

/// What the planner `agent_id` is waiting on the owner for.
fn plan_open_ask(db: &Db, agent_id: &str) -> Result<Option<OpenAskDto>> {
    let Some((project, id)) = db.plan_by_agent(agent_id)? else {
        return Ok(None);
    };
    let Some(a) = db.auto_plan(&project, id)? else {
        return Ok(None);
    };
    let plan = a.open_questions();
    if plan.is_empty() {
        return Ok(None);
    }
    let events = db.events(&project, id)?;
    let must_ask = super::waiting::must_ask_of(&events, &plan);
    Ok(Some(OpenAskDto {
        workspace_id: project,
        id,
        question: a.question.unwrap_or_default(),
        detail: None,
        file: None,
        approval: false,
        options: Vec::new(),
        must_ask,
        plan,
    }))
}

/// `agent_id`'s open question: its ticket is blocked on it, or its plan is.
pub fn ticket_open_ask(eng: &TicketEngine, agent_id: &str) -> Result<Option<OpenAskDto>> {
    eng.with_db(|db| {
        let Some(run) = db.run_by_agent(agent_id)? else {
            return plan_open_ask(db, agent_id);
        };
        Ok(
            open_ask(db, &run.project_id, run.ticket_id)?.map(|a| OpenAskDto {
                workspace_id: a.project,
                id: a.ticket,
                question: a.question,
                detail: a.detail,
                file: a.file,
                options: a.options,
                must_ask: a.must_ask,
                // A plan change has its own card there.
                approval: a.approval && !a.plan_change,
                plan: Vec::new(),
            }),
        )
    })
}

/// Approve the open plan change: the step becomes the agent's proposal and
/// the agent's `ticket_plan_change` call is answered.
pub fn ticket_plan_change_approve(eng: &TicketEngine, project: &str, id: u32) -> Result<()> {
    let told = apply_plan_change(eng, project, id)?;
    eng.answer(project, id, &told)
}

/// The step becomes the agent's proposal. Returns what the agent is told.
fn apply_plan_change(eng: &TicketEngine, project: &str, id: u32) -> Result<String> {
    eng.needs_agent()?;
    let now = eng.host().now_ms();
    let n = eng.with_db(|db| {
        let t = db
            .ticket(project, id)?
            .ok_or_else(|| anyhow!("no ticket T-{id}"))?;
        let asking = t.state == TicketState::Blocked
            && t.blocked_reason.as_deref().map(block_kind) == Some(BLOCK_ASK);
        if !asking {
            bail!("{} is not waiting on a plan change", t.label());
        }
        let c = t
            .plan_change
            .clone()
            .ok_or_else(|| anyhow!("{} has no plan change to approve", t.label()))?;
        let mut plan = t.plan.clone();
        let step = plan
            .iter_mut()
            .find(|s| s.n == c.n)
            .ok_or_else(|| anyhow!("no step {}; the plan has {} steps", c.n, t.plan.len()))?;
        *step = c.after.clone();
        step.status = StepStatus::Changed;
        db.set_plan(project, id, &plan)?;
        db.set_plan_change(project, id, None)?;
        db.transition(project, id, |t| {
            t.updated_ms = now;
            Ok(vec![(
                "plan_change_approved".to_string(),
                json!({"n": c.n}),
            )])
        })?;
        Ok::<_, anyhow::Error>((c.n, c.after.title))
    })?;
    eng.host().board_changed(project);
    Ok(format!(
        "Plan change approved: step {} is now \"{}\". Carry on from step {}.",
        n.0, n.1, n.0
    ))
}

/// Carry on after a block (the agent's tab is told, with the optional note).
pub fn ticket_resume(
    eng: &TicketEngine,
    project: &str,
    id: u32,
    note: Option<String>,
) -> Result<()> {
    let note = note.map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
    eng.input(project, id, Input::Resume { note })?;
    Ok(())
}

pub fn ticket_send_back(eng: &TicketEngine, project: &str, id: u32, notes: &str) -> Result<()> {
    if notes.trim().is_empty() {
        bail!("say what needs changing");
    }
    eng.input(
        project,
        id,
        Input::SendBack {
            notes: notes.to_string(),
        },
    )?;
    Ok(())
}

pub fn ticket_approve(eng: &TicketEngine, project: &str, id: u32) -> Result<()> {
    eng.approve(project, id)?;
    Ok(())
}

pub fn ticket_reset(eng: &TicketEngine, project: &str, id: u32) -> Result<()> {
    eng.input(project, id, Input::ResetToBacklog)?;
    Ok(())
}

/// Remove a ticket in any state; a running one loses its agent, worktree and
/// branch (see `TicketEngine::delete`).
pub fn ticket_delete(eng: &TicketEngine, project: &str, id: u32) -> Result<()> {
    eng.with_db(|db| super::moves::not_moving(db, project, id))?;
    eng.delete(project, id)
}

/// Archive every Done ticket (hidden from the board, kept in storage).
pub fn ticket_archive_done(eng: &TicketEngine, project: &str) -> Result<usize> {
    eng.archive_done(project)
}

pub fn ticket_detail(eng: &TicketEngine, project: &str, id: u32) -> Result<TicketDetailDto> {
    let d = eng.detail(project, id)?;
    let stat = match (&d.run, project_repo(eng, project)) {
        (Some(r), Some(repo)) if d.ticket.state != TicketState::Backlog => {
            git::diff_stat(&repo, &effective_base(&repo, r), &r.branch).ok()
        }
        _ => None,
    };
    let mut ticket = ticket_dto(
        &d.ticket,
        d.run.as_ref(),
        last_check_failed(&d.checks),
        stat,
    );
    ticket.model_pick = model_pick_dto(&eng.with_db(|db| config::load(db, project))?, &d.ticket);
    ticket.moving = moving_of(&eng.with_db(|db| db.moves(project))?, &d.ticket);
    ticket.checks_queued = eng.checks_queued(project, id);
    ticket.checks = eng.checks_of(project, id);
    let auto = eng.with_db(|db| db.auto_plan(project, id))?;
    ticket.set_auto_plan(&d.ticket, auto.as_ref());
    let cfg = eng.with_db(|db| config::load(db, project))?;
    ticket.auto_plan_why =
        autoplan::ready_why(&d.ticket, auto.as_ref(), &d.events, cfg.agent_ticket_mode);
    if d.ticket.state == TicketState::Review {
        ticket.last_error = last_merge_error(&d.events);
        ticket.review_verdict = last_review_verdict(&d.events);
        let runs = eng.with_db(|db| db.reviewing_runs(project))?;
        ticket.review_queue_position = review_queue_position(&runs, d.ticket.id);
    }
    ticket.proof = eng.with_db(|db| proof_state(db, &d.ticket, d.run.as_ref()))?;
    ticket.proof_progress = proof_progress(eng, &d.ticket);
    eng.with_db(|db| family(db, &d.ticket))?.apply(&mut ticket);
    ticket.mock_path = existing_mock(eng, project, id).map(|p| p.to_string_lossy().into_owned());
    let edited = d.events.iter().any(|e| e.kind == "plan_edit");
    ticket.plan_stage = plan_stage(&d.ticket, edited).to_string();
    ticket.naming = naming_from(&d.ticket, &d.events);
    if !d.ticket.starts_after.is_empty() {
        let (all, waits) = eng.with_db(|db| {
            let all = db.tickets(project)?;
            let waits = waits_of(db, &d.ticket, &all, base_name(&cfg))?;
            Ok::<_, anyhow::Error>((all, waits))
        })?;
        ticket.waiting = is_waiting(&d.ticket, &all);
        ticket.waits_for = waits;
    }
    Ok(TicketDetailDto {
        ticket,
        run: d.run.as_ref().map(run_dto),
        checks: d.checks.iter().map(check_dto).collect(),
        events: d.events.iter().map(event_dto).collect(),
        plan_agent: eng.with_db(|db| db.plan_agent(project, id))?,
    })
}

/// Files changed on the ticket's branch: `base..tip`, or with `since_review`
/// `reviewed_sha..tip` (nothing when the owner has not reviewed yet).
pub fn ticket_changes(
    eng: &TicketEngine,
    project: &str,
    id: u32,
    since_review: bool,
) -> Result<Vec<FileChangeDto>> {
    let Some(run) = eng.with_db(|db| db.active_run(project, id))? else {
        return Ok(Vec::new());
    };
    let (dir, from) = if since_review {
        match &run.reviewed_sha {
            Some(sha) => (run_dir(eng, project, &run)?, sha.clone()),
            None => return Ok(Vec::new()),
        }
    } else {
        let dir = run_dir(eng, project, &run)?;
        let base = effective_base(&dir, &run);
        (dir, base)
    };
    Ok(git::changes(&dir, &from, &run.branch)?
        .into_iter()
        .map(change_dto)
        .collect())
}

const MAX_COMMITS: usize = 200;

fn run_dir(eng: &TicketEngine, project: &str, run: &Run) -> Result<std::path::PathBuf> {
    if run.worktree_path.is_dir() {
        Ok(run.worktree_path.clone())
    } else {
        project_repo(eng, project).ok_or_else(|| anyhow!("workspace is not a git repository"))
    }
}

/// Commits on the ticket's branch (`base..branch`, newest first) plus the
/// worktree's uncommitted stats.
pub fn ticket_commits(eng: &TicketEngine, project: &str, id: u32) -> Result<TicketCommitsDto> {
    let Some(run) = eng.with_db(|db| db.active_run(project, id))? else {
        return Ok(TicketCommitsDto {
            base_short: None,
            commits: Vec::new(),
            uncommitted: None,
        });
    };
    let dir = run_dir(eng, project, &run)?;
    let base = effective_base(&dir, &run);
    let commits = git::log_range(&dir, &base, &run.branch, MAX_COMMITS)?
        .into_iter()
        .map(|c| TicketCommitDto {
            hash: c.hash,
            short: c.short,
            subject: c.subject,
            time_secs: c.time_secs,
            files: c.files,
            additions: c.additions,
            deletions: c.deletions,
        })
        .collect();
    let uncommitted = if run.worktree_path.is_dir() {
        git::uncommitted_stat(&run.worktree_path)
            .ok()
            .filter(|s| s.0 > 0)
            .map(|(f, a, d)| [f, a, d])
    } else {
        None
    };
    Ok(TicketCommitsDto {
        base_short: Some(base.chars().take(7).collect()),
        commits,
        uncommitted,
    })
}

/// Files changed by one commit on the ticket's branch.
pub fn ticket_commit_changes(
    eng: &TicketEngine,
    project: &str,
    id: u32,
    hash: &str,
) -> Result<Vec<FileChangeDto>> {
    if !(7..=40).contains(&hash.len()) || !hash.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(anyhow!("invalid commit hash"));
    }
    let Some(run) = eng.with_db(|db| db.active_run(project, id))? else {
        return Err(anyhow!("ticket has no active run"));
    };
    let dir = run_dir(eng, project, &run)?;
    // On the branch but not already in the base: one of the ticket's own commits.
    let full =
        git::rev(&dir, hash).map_err(|_| anyhow!("commit is not on this ticket's branch"))?;
    if !git::contains(&dir, &run.branch, &full)
        || git::contains(&dir, &effective_base(&dir, &run), &full)
    {
        return Err(anyhow!("commit is not on this ticket's branch"));
    }
    Ok(git::changes(&dir, &format!("{full}^"), &full)?
        .into_iter()
        .map(change_dto)
        .collect())
}

pub fn board_config_get(eng: &TicketEngine, project: Option<&str>) -> Result<BoardConfigDto> {
    eng.with_db(|db| {
        let global = db.config_raw(None)?;
        let (cfg, raw) = match project {
            None => (config::effective(global.as_ref(), None)?, global),
            Some(p) => {
                let raw = db.config_raw(Some(p))?;
                (config::effective(global.as_ref(), raw.as_ref())?, raw)
            }
        };
        Ok(BoardConfigDto {
            effective: serde_json::to_value(cfg)?,
            overridden: config::overridden_keys(raw.as_ref()),
            must_ask_note: hmux_core::must_ask::settings_note(),
        })
    })
}

pub fn board_config_set(
    eng: &TicketEngine,
    project: Option<&str>,
    partial: &Value,
) -> Result<BoardConfigDto, ValidationErrors> {
    eng.with_db(|db| config::save_override_checked(db, project, partial))
        .map_err(|e| match e {
            SaveError::Invalid(errs) => ValidationErrors {
                errors: errs
                    .into_iter()
                    .map(|(key, message)| FieldError { key, message })
                    .collect(),
            },
            SaveError::Other(e) => ValidationErrors::general(format!("{e:#}")),
        })?;
    // A changed cap or auto-start may let queued tickets run: the project
    // itself, or every project with tickets for a global change.
    // Open questions now within the level are settled first.
    let projects = match project {
        Some(p) => vec![p.to_string()],
        None => eng.with_db(|db| db.projects()).unwrap_or_default(),
    };
    for p in projects {
        eng.settle_open_asks(&p);
        eng.schedule(&p);
    }
    board_config_get(eng, project).map_err(|e| ValidationErrors::general(format!("{e:#}")))
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TriggersDto {
    pub triggers: Vec<TriggerDto>,
    /// The host's zone, which times of day are read in.
    pub time_zone: Option<String>,
    /// A schedule's ticket can reach the base branch with nobody watching.
    pub unattended: bool,
    pub auto_start: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TriggerDto {
    pub id: u32,
    pub name: String,
    pub schedule: Schedule,
    pub description: String,
    pub acceptance: String,
    pub enabled: bool,
    pub next_run_ms: Option<u64>,
    pub skipped_ms: Option<u64>,
    pub last: Option<TriggerLastDto>,
}

/// The schedule's last ticket, while it exists.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TriggerLastDto {
    pub ticket_id: u32,
    pub label: String,
    /// `waiting`, `running`, `needs_you`, `review` (in flight), `your_review`,
    /// `merge_failed`, `merged` or `nothing_to_do`.
    pub result: String,
    /// When the ticket last changed.
    pub ms: u64,
    /// `nothing_to_do` only: what the agent said it checked.
    pub reason: Option<String>,
}

fn trigger_last(db: &Db, project: &str, id: u32) -> Result<Option<TriggerLastDto>> {
    // By id, so an archived ticket is found too.
    let Some(t) = db.ticket(project, id)? else {
        return Ok(None);
    };
    let mut reason = None;
    let result = match t.state {
        TicketState::Backlog => "waiting",
        TicketState::InProgress => "running",
        TicketState::Blocked => "needs_you",
        // Reviewing, merging or waiting to merge by itself.
        TicketState::Review if t.sub_status.is_some() => "review",
        TicketState::Review => match last_merge_error(&db.events(project, id)?) {
            Some(_) => "merge_failed",
            None => "your_review",
        },
        TicketState::Done => {
            let ended = db.last_run(project, id)?.and_then(|r| r.outcome);
            if ended.as_deref() == Some("nothing_to_do") {
                reason = db
                    .events(project, id)?
                    .iter()
                    .rev()
                    .find(|e| e.kind == "nothing_to_do")
                    .and_then(|e| e.payload.get("reason")?.as_str().map(String::from));
                "nothing_to_do"
            } else {
                "merged"
            }
        }
    };
    Ok(Some(TriggerLastDto {
        ticket_id: id,
        label: t.label(),
        result: result.into(),
        ms: t.updated_ms,
        reason,
    }))
}

fn trigger_dto(db: &Db, t: Trigger) -> Result<TriggerDto> {
    let last = match t.last_ticket_id {
        Some(n) => trigger_last(db, &t.project_id, n)?,
        None => None,
    };
    Ok(TriggerDto {
        id: t.id,
        name: t.name,
        schedule: t.schedule,
        description: t.description,
        acceptance: t.acceptance,
        enabled: t.enabled,
        next_run_ms: t.next_run_ms,
        skipped_ms: t.skipped_ms,
        last,
    })
}

pub fn trigger_list(eng: &TicketEngine, project: &str) -> Result<TriggersDto> {
    let tz = eng.host().time_zone();
    // A zone that cannot be read behaves as UTC. Any other nameless zone has
    // offsets of its own, which the UI cannot be told.
    let time_zone = if tz.is_unknown() {
        Some("UTC".into())
    } else {
        tz.iana_name().map(String::from)
    };
    eng.with_db(|db| {
        let cfg = config::load(db, project)?.resolved();
        let triggers = db
            .triggers(project)?
            .into_iter()
            .map(|t| trigger_dto(db, t))
            .collect::<Result<_>>()?;
        Ok(TriggersDto {
            triggers,
            time_zone,
            unattended: cfg.permission_mode == PermissionMode::BypassPermissions
                && cfg.reviewer_enabled
                && cfg.reviewer_auto_merge,
            auto_start: cfg.auto_start,
        })
    })
}

pub fn trigger_create(
    eng: &TicketEngine,
    project: &str,
    input: TriggerInput,
) -> Result<TriggerDto> {
    let t = eng.trigger_create(project, input)?;
    eng.with_db(|db| trigger_dto(db, t))
}

pub fn trigger_update(
    eng: &TicketEngine,
    project: &str,
    id: u32,
    input: TriggerInput,
) -> Result<TriggerDto> {
    let t = eng.trigger_update(project, id, input)?;
    eng.with_db(|db| trigger_dto(db, t))
}

pub fn trigger_delete(eng: &TicketEngine, project: &str, id: u32) -> Result<()> {
    eng.trigger_delete(project, id)
}

pub fn trigger_run_now(eng: &TicketEngine, project: &str, id: u32) -> Result<()> {
    eng.trigger_run_now(project, id).map(drop)
}

/// When a schedule saved now would first be due, or why it cannot be.
pub fn trigger_preview(eng: &TicketEngine, schedule: &Schedule) -> Result<u64> {
    let tz = eng.host().time_zone();
    next_due(schedule, None, eng.host().now_ms(), &tz)
}

/// A chat tab's board action waiting for the owner's Allow (`board-confirms`).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardConfirmDto {
    pub id: u64,
    pub agent_id: String,
    pub workspace_id: String,
    pub ticket_id: u32,
    pub ticket_label: String,
    pub ticket_title: String,
    /// `start`, `resume`, `move`, `send_back`, `approve`, `reset` or `delete`;
    /// for a schedule (`ticket_id` 0) `create`, `update`, `run` or `delete`.
    pub action: String,
    /// Move only: the target state (`backlog`, `in_progress`, `review`).
    pub to: Option<String>,
    /// Send back: the notes; resume: the note, if any; a schedule: what changes.
    pub notes: Option<String>,
    pub expires_ms: u64,
}

pub fn confirm_dto(r: &ConfirmRequest) -> BoardConfirmDto {
    let (to, notes) = match &r.action {
        ConfirmAction::Move { to } => (Some(to.as_str().to_string()), None),
        ConfirmAction::SendBack { notes } => (None, Some(notes.clone())),
        ConfirmAction::Resume { note } => (None, note.clone()),
        ConfirmAction::Schedule { detail, .. } => (None, Some(detail.clone())),
        _ => (None, None),
    };
    BoardConfirmDto {
        id: r.id,
        agent_id: r.agent_id.clone(),
        workspace_id: r.project.clone(),
        ticket_id: r.ticket_id,
        ticket_label: r.ticket_label.clone(),
        ticket_title: r.ticket_title.clone(),
        action: r.action.kind().to_string(),
        to,
        notes,
        expires_ms: r.expires_ms,
    }
}

pub fn board_confirms(eng: &TicketEngine) -> Vec<BoardConfirmDto> {
    eng.pending_confirms().iter().map(confirm_dto).collect()
}

pub fn board_confirm_respond(eng: &TicketEngine, id: u64, allow: bool) -> Result<()> {
    eng.respond_confirm(id, allow)
}

#[cfg(test)]
#[path = "commands_tests.rs"]
mod tests;
