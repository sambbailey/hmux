//! Tauri commands behind the board UI. Logic lives in plain fns over
//! `&TicketEngine` so tests call them without Tauri; the `#[tauri::command]`
//! wrappers are thin. Nothing here waits on agent work: approve and start only
//! kick work off, and results arrive through `board-changed`.

use std::path::{Path, PathBuf};

use super::config::{self, SaveError};
use super::confirm::{ConfirmAction, ConfirmRequest};
use super::engine::{snapshot, StartOutcome, TicketEngine};
use super::git::{self, FileChange};
use super::machine::{block_kind, Input};
use super::screenshots;
use super::{is_waiting, CheckRecord, CreatedBy, EventRow, NewTicket, Run, Ticket, TicketState};
use crate::acp_runtime::worktree;
use anyhow::{anyhow, bail, Result};
use serde::Serialize;
use serde_json::{json, Value};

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
    /// `starts_after` is set and that ticket is not Done yet.
    pub waiting: bool,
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
    fn general(message: String) -> Self {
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
        },
        proposed: t.proposed,
        starts_after: t.starts_after,
        waiting: false,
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
fn last_review_verdict(events: &[EventRow]) -> Option<String> {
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
fn last_merge_error(events: &[EventRow]) -> Option<String> {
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
fn effective_base(repo: &Path, run: &Run) -> String {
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
fn project_repo(eng: &TicketEngine, project: &str) -> Option<PathBuf> {
    eng.host()
        .project_dir(project)
        .and_then(|d| worktree::repo_root(&d))
}

pub fn board_state(eng: &TicketEngine, project: &str) -> Result<BoardDto> {
    let repo = project_repo(eng, project);
    let (cfg, rows) = eng.with_db(|db| -> Result<_> {
        let cfg = config::load(db, project)?;
        let mut rows = Vec::new();
        let all = db.tickets(project)?;
        let reviewing = db.reviewing_runs(project)?;
        for t in all.iter().cloned() {
            let waiting = is_waiting(&t, &all);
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
            let active = if t.state == TicketState::Done {
                active_ms(&db.events(project, t.id)?)
            } else {
                None
            };
            let queue = review_queue_position(&reviewing, t.id);
            rows.push((
                t,
                run,
                failing,
                (last_error, verdict),
                active,
                waiting,
                queue,
            ));
        }
        Ok((cfg, rows))
    })?;
    // Git runs outside the db lock.
    let tickets: Vec<TicketDto> = rows
        .iter()
        .map(|(t, run, failing, last_error, active, waiting, queue)| {
            let stat = match (&repo, run) {
                (Some(repo), Some(r)) if t.state != TicketState::Backlog => {
                    git::diff_stat(repo, &effective_base(repo, r), &r.branch).ok()
                }
                _ => None,
            };
            let mut dto = ticket_dto(t, run.as_ref(), *failing, stat);
            dto.last_error = last_error.0.clone();
            dto.review_verdict = last_error.1.clone();
            dto.active_ms = *active;
            dto.waiting = *waiting;
            dto.review_queue_position = *queue;
            dto
        })
        .collect();
    let running = tickets
        .iter()
        .filter(|t| t.state == TicketState::InProgress.as_str())
        .count() as u32;
    Ok(BoardDto {
        is_git: repo.is_some(),
        columns: cfg.columns,
        tickets,
        running,
        max_concurrent: cfg.max_concurrent,
    })
}

pub fn ticket_create(
    eng: &TicketEngine,
    project: &str,
    title: &str,
    description: &str,
    acceptance: &str,
    screenshots: &[String],
    draft: bool,
) -> Result<TicketDto> {
    if title.trim().is_empty() {
        bail!("a ticket needs a title");
    }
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
                starts_after: None,
            },
        )
        .inspect_err(|_| screenshots::remove(&root, &stored))?;
    // Auto-start may have picked it up already.
    let t = eng.with_db(|db| db.ticket(project, t.id))?.unwrap_or(t);
    Ok(ticket_dto(&t, None, false, None))
}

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
    if title.as_deref().is_some_and(|t| t.trim().is_empty()) {
        bail!("a ticket needs a title");
    }
    let now = eng.host().now_ms();
    eng.with_db(|db| {
        db.transition(project, id, |t| {
            if t.state != TicketState::Backlog {
                bail!(
                    "T-{id} is {}; only backlog tickets can be edited",
                    t.state.as_str()
                );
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
    })?;
    eng.after(project);
    Ok(())
}

/// Make the project's folder a git repo (first commit = its current files).
pub fn board_git_init(eng: &TicketEngine, project: &str) -> Result<()> {
    let dir = eng
        .host()
        .project_dir(project)
        .ok_or_else(|| anyhow!("project folder not found"))?;
    super::git::init_repo(&dir)?;
    eng.after(project);
    Ok(())
}

/// Mark a draft ready: it joins the queue (auto-start may pick it up) without
/// being started by hand. Only a parked Backlog ticket can be marked ready.
pub fn ticket_ready(eng: &TicketEngine, project: &str, id: u32) -> Result<()> {
    let now = eng.host().now_ms();
    eng.with_db(|db| {
        db.transition(project, id, |t| {
            if t.state != TicketState::Backlog || !t.proposed {
                bail!("T-{id} is not a draft");
            }
            t.proposed = false;
            t.updated_ms = now;
            Ok(vec![("marked_ready".to_string(), json!({}))])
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
/// cleared either way so the scheduler will pick it up.
pub fn ticket_start(eng: &TicketEngine, project: &str, id: u32) -> Result<StartOutcome> {
    let outcome = eng.start_if_free(project, id)?;
    let now = eng.host().now_ms();
    eng.with_db(|db| {
        db.transition(project, id, |t| {
            let mut events = vec![];
            if t.proposed {
                t.proposed = false;
                t.updated_ms = now;
            }
            if let Some(parent) = t.starts_after.take() {
                t.updated_ms = now;
                events.push((
                    "start_after_cleared".to_string(),
                    serde_json::json!({"after": parent}),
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

pub fn ticket_answer(eng: &TicketEngine, project: &str, id: u32, text: &str) -> Result<()> {
    eng.answer(project, id, text)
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
    if d.ticket.state == TicketState::Review {
        ticket.last_error = last_merge_error(&d.events);
        ticket.review_verdict = last_review_verdict(&d.events);
        let runs = eng.with_db(|db| db.reviewing_runs(project))?;
        ticket.review_queue_position = review_queue_position(&runs, d.ticket.id);
    }
    if d.ticket.starts_after.is_some() {
        let all = eng.with_db(|db| db.tickets(project))?;
        ticket.waiting = is_waiting(&d.ticket, &all);
    }
    Ok(TicketDetailDto {
        ticket,
        run: d.run.as_ref().map(run_dto),
        checks: d.checks.iter().map(check_dto).collect(),
        events: d.events.iter().map(event_dto).collect(),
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
        project_repo(eng, project).ok_or_else(|| anyhow!("project is not a git repository"))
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
    match project {
        Some(p) => eng.schedule(p),
        None => {
            for p in eng.with_db(|db| db.projects()).unwrap_or_default() {
                eng.schedule(&p);
            }
        }
    }
    board_config_get(eng, project).map_err(|e| ValidationErrors::general(format!("{e:#}")))
}

/// A chat tab's board action waiting for the owner's Allow (`board-confirms`).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardConfirmDto {
    pub id: u64,
    pub agent_id: String,
    pub workspace_id: String,
    pub ticket_id: u32,
    pub ticket_title: String,
    /// `start`, `resume`, `move`, `send_back`, `reset` or `delete`.
    pub action: String,
    /// Move only: the target state (`backlog`, `in_progress`, `review`).
    pub to: Option<String>,
    /// Send back: the notes; resume: the note, if any.
    pub notes: Option<String>,
    pub expires_ms: u64,
}

pub fn confirm_dto(r: &ConfirmRequest) -> BoardConfirmDto {
    let (to, notes) = match &r.action {
        ConfirmAction::Move { to } => (Some(to.as_str().to_string()), None),
        ConfirmAction::SendBack { notes } => (None, Some(notes.clone())),
        ConfirmAction::Resume { note } => (None, note.clone()),
        _ => (None, None),
    };
    BoardConfirmDto {
        id: r.id,
        agent_id: r.agent_id.clone(),
        workspace_id: r.project.clone(),
        ticket_id: r.ticket_id,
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

/// The `#[tauri::command]` wrappers, named as the UI invokes them.
pub mod cmds {
    use anyhow::Result;
    use serde_json::Value;
    use tauri::{AppHandle, Manager};

    use super::*;

    fn engine(app: &AppHandle) -> Result<TicketEngine, String> {
        app.try_state::<TicketEngine>()
            .map(|s| s.inner().clone())
            .ok_or_else(|| "the ticket board is not available".to_string())
    }

    fn cmd<T>(r: Result<T>) -> Result<T, String> {
        r.map_err(|e| format!("{e:#}"))
    }

    #[tauri::command(async)]
    pub fn board_state(app: AppHandle, workspace_id: String) -> Result<BoardDto, String> {
        cmd(super::board_state(&engine(&app)?, &workspace_id))
    }

    #[tauri::command(async)]
    pub fn board_git_init(app: AppHandle, workspace_id: String) -> Result<(), String> {
        cmd(super::board_git_init(&engine(&app)?, &workspace_id))
    }

    #[tauri::command(async)]
    pub fn ticket_create(
        app: AppHandle,
        workspace_id: String,
        title: String,
        description: String,
        acceptance: String,
        screenshots: Option<Vec<String>>,
        draft: Option<bool>,
    ) -> Result<TicketDto, String> {
        cmd(super::ticket_create(
            &engine(&app)?,
            &workspace_id,
            &title,
            &description,
            &acceptance,
            &screenshots.unwrap_or_default(),
            draft.unwrap_or(false),
        ))
    }

    #[tauri::command(async)]
    pub fn ticket_ready(app: AppHandle, workspace_id: String, id: u32) -> Result<(), String> {
        cmd(super::ticket_ready(&engine(&app)?, &workspace_id, id))
    }

    #[tauri::command(async)]
    pub fn ticket_update(
        app: AppHandle,
        workspace_id: String,
        id: u32,
        title: Option<String>,
        description: Option<String>,
        acceptance: Option<String>,
    ) -> Result<(), String> {
        cmd(super::ticket_update(
            &engine(&app)?,
            &workspace_id,
            id,
            title,
            description,
            acceptance,
        ))
    }

    #[tauri::command(async)]
    pub fn ticket_reorder(
        app: AppHandle,
        workspace_id: String,
        ids: Vec<u32>,
    ) -> Result<(), String> {
        cmd(super::ticket_reorder(&engine(&app)?, &workspace_id, &ids))
    }

    #[tauri::command(async)]
    pub fn ticket_start(
        app: AppHandle,
        workspace_id: String,
        id: u32,
    ) -> Result<Option<String>, String> {
        cmd(
            super::ticket_start(&engine(&app)?, &workspace_id, id).map(|o| match o {
                StartOutcome::Started => None,
                StartOutcome::Queued(m) => Some(m),
            }),
        )
    }

    #[tauri::command(async)]
    pub fn ticket_move(
        app: AppHandle,
        workspace_id: String,
        id: u32,
        to: String,
    ) -> Result<(), String> {
        cmd(super::ticket_move(&engine(&app)?, &workspace_id, id, &to))
    }

    #[tauri::command(async)]
    pub fn ticket_answer(
        app: AppHandle,
        workspace_id: String,
        id: u32,
        text: String,
    ) -> Result<(), String> {
        cmd(super::ticket_answer(
            &engine(&app)?,
            &workspace_id,
            id,
            &text,
        ))
    }

    #[tauri::command(async)]
    pub fn ticket_resume(
        app: AppHandle,
        workspace_id: String,
        id: u32,
        note: Option<String>,
    ) -> Result<(), String> {
        cmd(super::ticket_resume(
            &engine(&app)?,
            &workspace_id,
            id,
            note,
        ))
    }

    #[tauri::command(async)]
    pub fn ticket_send_back(
        app: AppHandle,
        workspace_id: String,
        id: u32,
        notes: String,
    ) -> Result<(), String> {
        cmd(super::ticket_send_back(
            &engine(&app)?,
            &workspace_id,
            id,
            &notes,
        ))
    }

    #[tauri::command(async)]
    pub fn ticket_approve(app: AppHandle, workspace_id: String, id: u32) -> Result<(), String> {
        cmd(super::ticket_approve(&engine(&app)?, &workspace_id, id))
    }

    #[tauri::command(async)]
    pub fn ticket_reset(app: AppHandle, workspace_id: String, id: u32) -> Result<(), String> {
        cmd(super::ticket_reset(&engine(&app)?, &workspace_id, id))
    }

    #[tauri::command(async)]
    pub fn ticket_archive_done(app: AppHandle, workspace_id: String) -> Result<usize, String> {
        cmd(super::ticket_archive_done(&engine(&app)?, &workspace_id))
    }

    #[tauri::command(async)]
    pub fn ticket_delete(app: AppHandle, workspace_id: String, id: u32) -> Result<(), String> {
        cmd(super::ticket_delete(&engine(&app)?, &workspace_id, id))
    }

    #[tauri::command(async)]
    pub fn ticket_detail(
        app: AppHandle,
        workspace_id: String,
        id: u32,
    ) -> Result<TicketDetailDto, String> {
        cmd(super::ticket_detail(&engine(&app)?, &workspace_id, id))
    }

    #[tauri::command(async)]
    pub fn ticket_changes(
        app: AppHandle,
        workspace_id: String,
        id: u32,
        since_review: bool,
    ) -> Result<Vec<FileChangeDto>, String> {
        cmd(super::ticket_changes(
            &engine(&app)?,
            &workspace_id,
            id,
            since_review,
        ))
    }

    #[tauri::command(async)]
    pub fn ticket_commits(
        app: AppHandle,
        workspace_id: String,
        id: u32,
    ) -> Result<TicketCommitsDto, String> {
        cmd(super::ticket_commits(&engine(&app)?, &workspace_id, id))
    }

    #[tauri::command(async)]
    pub fn ticket_commit_changes(
        app: AppHandle,
        workspace_id: String,
        id: u32,
        hash: String,
    ) -> Result<Vec<FileChangeDto>, String> {
        cmd(super::ticket_commit_changes(
            &engine(&app)?,
            &workspace_id,
            id,
            &hash,
        ))
    }

    #[tauri::command(async)]
    pub fn board_config_get(
        app: AppHandle,
        workspace_id: Option<String>,
    ) -> Result<BoardConfigDto, String> {
        cmd(super::board_config_get(
            &engine(&app)?,
            workspace_id.as_deref(),
        ))
    }

    #[tauri::command(async)]
    pub fn board_config_set(
        app: AppHandle,
        workspace_id: Option<String>,
        partial: Value,
    ) -> Result<BoardConfigDto, ValidationErrors> {
        let eng = engine(&app).map_err(ValidationErrors::general)?;
        super::board_config_set(&eng, workspace_id.as_deref(), &partial)
    }

    #[tauri::command(async)]
    pub fn board_confirms(app: AppHandle) -> Result<Vec<BoardConfirmDto>, String> {
        Ok(super::board_confirms(&engine(&app)?))
    }

    #[tauri::command(async)]
    pub fn board_confirm_respond(app: AppHandle, id: u64, allow: bool) -> Result<(), String> {
        cmd(super::board_confirm_respond(&engine(&app)?, id, allow))
    }
}

#[cfg(test)]
#[path = "commands_tests.rs"]
mod tests;
