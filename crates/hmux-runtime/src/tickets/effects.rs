//! Effect execution for the ticket engine: host calls inline, slow work
//! (worktree + setup + tab, checks) on worker threads that feed results back
//! through `TicketEngine::apply`.

/// The wait before an unattended merge is tried again (short in tests).
#[cfg(not(test))]
const MERGE_RETRY: std::time::Duration =
    std::time::Duration::from_secs(super::machine::MERGE_RETRY_SECS);
#[cfg(test)]
const MERGE_RETRY: std::time::Duration = std::time::Duration::from_millis(20);

use hmux_core::full_run::{self, Slot};
use std::cell::OnceCell;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::time::Duration;

/// How often a check waiting for disk space looks again.
#[cfg(not(test))]
const DISK_POLL: Duration = Duration::from_secs(2);
#[cfg(test)]
const DISK_POLL: Duration = Duration::from_millis(20);

use anyhow::{anyhow, bail, Result};
use hmux_core::store::AgentWorktree;
use serde_json::json;

use super::checks;
use super::config::{self, BoardConfig};
use super::engine::{is_at_checks, lock, snapshot, TicketEngine};
use super::git;
use super::live_checks::{self, ChecksDto, ChecksState, Entry, LiveCheck};
use super::machine::{self, Effect, Input};
use super::prompt::{self, PromptVars};
use super::ModelTier;
use super::{CheckRecord, Run, Ticket, TicketKind, TicketState};
use crate::acp_runtime::worktree;
use crate::eventlog;

const TAIL_BYTES: usize = 4000;
/// The most of a planning chat that goes into a ticket's first prompt.
const PLANNING_NOTES_CAP: usize = 8000;

pub(super) fn vars(
    t: &Ticket,
    run: Option<&Run>,
    cfg: &BoardConfig,
    notes: &str,
    output: &str,
) -> PromptVars {
    PromptVars {
        id: t.id,
        label: t.label(),
        title: t.title.clone(),
        description: t.description.clone(),
        acceptance: t.acceptance.clone(),
        notes: notes.to_string(),
        base_branch: cfg.base_branch.clone().unwrap_or_default(),
        check_command: cfg.check_command.clone(),
        branch: run.map(|r| r.branch.clone()).unwrap_or_default(),
        output: output.to_string(),
        allow_subagents: cfg.allow_subagents,
        allow_teams: cfg.allow_teams,
        screenshots: t.screenshots.clone(),
        subtasks: String::new(),
        parent: String::new(),
        epic_scope: String::new(),
        extra: Vec::new(),
    }
}

pub(super) fn template<'a>(cfg: &'a BoardConfig, key: &str) -> Result<&'a str> {
    Ok(match key {
        "prompt_template" => &cfg.prompt_template,
        "nudge_prompt" => &cfg.nudge_prompt,
        "checks_failed_prompt" => &cfg.checks_failed_prompt,
        "rebase_prompt" => &cfg.rebase_prompt,
        "send_back_prompt" => &cfg.send_back_prompt,
        "reviewer_prompt" => &cfg.reviewer_prompt,
        "proof_prompt" => &cfg.proof_prompt,
        "merger_prompt" => &cfg.merger_prompt,
        "epic_prompt" => &cfg.epic_prompt,
        "epic_ready_prompt" => &cfg.epic_ready_prompt,
        "epic_conflict_prompt" => &cfg.epic_conflict_prompt,
        "epic_question_prompt" => &cfg.epic_question_prompt,
        "epic_integrate_prompt" => &cfg.epic_integrate_prompt,
        "epic_taken_back" => prompt::DEFAULT_EPIC_TAKEN_BACK,
        "epic_merge_blocked" => prompt::DEFAULT_EPIC_MERGE_BLOCKED,
        other => bail!("unknown prompt template {other}"),
    })
}

/// Decrements the worker count (and wakes `idle()`) when dropped.
pub(super) struct WorkerGuard(pub(super) TicketEngine);

impl Drop for WorkerGuard {
    fn drop(&mut self) {
        let (m, cv) = &self.0.inner.workers;
        *lock(m) -= 1;
        cv.notify_all();
    }
}

impl TicketEngine {
    /// Tell a reviewer or merger what a restart cut off, and to finish.
    pub(super) fn tell_lost(&self, agent_id: &str, then: &str) {
        if let Err(e) = self.try_tell_lost(agent_id, then) {
            eventlog::log(format!("telling {agent_id} what it lost failed: {e:#}"));
        }
    }

    /// `tell_lost` for a caller that must know the prompt failed: every role
    /// without a run (reviewer, merger, planner, plan checker) comes here.
    pub(super) fn try_tell_lost(&self, agent_id: &str, then: &str) -> Result<()> {
        let Some(lost) = self.host().take_lost(agent_id) else {
            return Ok(());
        };
        self.host()
            .prompt(agent_id, &format!("{lost}\n\n{then}"), &[])
    }

    /// Execute effects in order; the first failure aborts the rest.
    pub(super) fn exec(
        &self,
        project: &str,
        ticket: &Ticket,
        run: Option<&Run>,
        effects: Vec<Effect>,
    ) -> Result<()> {
        for eff in effects {
            match eff {
                Effect::CreateWorktreeAndTab => {
                    let (p, id) = (project.to_string(), ticket.id);
                    self.spawn_worker(project, ticket.id, move |eng| {
                        eng.start_run(&p, id)
                            .or_else(|e| eng.start_failed_or(&p, id, e))
                    })?;
                }
                Effect::Prompt(key, extra) => {
                    let (r, mut text) = self.render_for(ticket, run, &key, extra.as_deref())?;
                    if let Some(lost) = self.host().take_lost(&r.agent_id) {
                        text = format!("{text}\n\n{lost}");
                    }
                    self.host().prompt(&r.agent_id, &text, &[])?;
                }
                Effect::SubtaskMerged => self.subtask_merged(project, ticket),
                Effect::TellLead { template, vars } => {
                    // A dead or missing lead must not wedge the sub-task.
                    if let Err(e) = self.tell_lead(ticket, run, &template, vars) {
                        eventlog::log(format!(
                            "ticket {project}/T-{} hand-off to the lead failed: {e:#}",
                            ticket.id
                        ));
                    }
                }
                Effect::DeliverRebase { reset, idle } => {
                    self.deliver_rebase(project, ticket.id, reset, idle, false)?;
                }
                Effect::SetModel { from, to, reason } => {
                    if let Some(r) = run {
                        self.switch_model(project, ticket.id, &r.agent_id, from, &to, &reason);
                    }
                }
                Effect::RunChecks => {
                    let (p, id) = (project.to_string(), ticket.id);
                    let turn = self.next_check_turn(project, id);
                    // Whatever an earlier submit passed on says nothing now.
                    if let Some(r) = run {
                        self.with_db(|db| db.clear_checked_sha(r.id))?;
                    }
                    self.spawn_worker(project, ticket.id, move |eng| eng.run_checks(&p, id, turn))?;
                }
                Effect::StopChecks => {
                    self.next_check_turn(project, ticket.id);
                }
                Effect::StopAgent => {
                    if let Some(r) = run {
                        self.host().stop_agent(&r.agent_id);
                    }
                }
                Effect::ArchiveTab => {
                    if let Some(r) = run {
                        self.host().archive_tab(&r.agent_id);
                    }
                }
                Effect::RemoveWorktree { delete_branch } => {
                    if let Some(r) = run {
                        self.remove_worktree(project, r, delete_branch);
                    }
                }
                Effect::NotifyMergeWaiting { .. } if self.host().quiet() => {}
                Effect::NotifyMergeWaiting { error } => {
                    let agent = run.map(|r| r.agent_id.as_str());
                    self.host().notify_waiting(project, ticket, agent, &error)
                }
                // The stop of everything moved it: the owner did that.
                Effect::Notify(_) if self.host().quiet() => {}
                Effect::Notify(state) => {
                    let agent = run.map(|r| r.agent_id.as_str());
                    self.host().notify(project, ticket, agent, state)
                }
                Effect::ArchiveTicket => {
                    self.with_db(|db| db.archive_ticket(project, ticket.id))?;
                }
                Effect::Merge => {
                    let (p, id) = (project.to_string(), ticket.id);
                    self.spawn_worker(project, ticket.id, move |eng| eng.merge_run(&p, id))?;
                }
                Effect::StartReviewer => self.schedule_reviewers(project),
                Effect::StopReviewer => self.stop_reviewer(project, ticket.id),
                Effect::DeliverAnswer(answer) => {
                    if let Some(r) = run {
                        self.hand_answer(r, &answer)?;
                    }
                }
                Effect::StartProof => self.schedule_proofs(project),
                Effect::StopProof => self.stop_proof(project, ticket.id),
                Effect::StartMerger { with, paths } => {
                    let (p, id) = (project.to_string(), ticket.id);
                    let (with, paths) = (with.to_owned(), paths.to_owned());
                    self.spawn_worker(project, ticket.id, move |eng| {
                        eng.start_merger(&p, id, with, &paths)
                    })?;
                }
                Effect::StopMerger => self.stop_merger(project, ticket.id),
                Effect::DenyPermission => {
                    let refused = run.is_some_and(|r| {
                        self.host()
                            .deny_permission(&r.agent_id, super::recover::NOBODY_HERE)
                    });
                    if !refused {
                        let reason = format!(
                            "{}: agent is waiting on a permission prompt",
                            super::machine::BLOCK_PERMISSION
                        );
                        self.block_directly(project, ticket.id, &reason, "permission pending");
                    }
                }
                Effect::MergeLater => {
                    let (p, id) = (project.to_string(), ticket.id);
                    self.spawn_worker(project, ticket.id, move |eng| {
                        std::thread::sleep(MERGE_RETRY);
                        eng.merge_run(&p, id)
                    })?;
                }
                Effect::FlagBehindBaseOthers => {
                    let base = run
                        .and_then(snapshot)
                        .and_then(|c| c.base_branch)
                        .ok_or_else(|| anyhow!("no base branch"))?;
                    self.flag_behind_base_others(project, ticket.id, &base);
                }
            }
        }
        Ok(())
    }

    /// Switch the agent to `to` and record it. Success logs `advisor_escalated`
    /// and stores the model in the run's snapshot (so it happens once per run).
    /// Failure logs `advisor_escalation_failed` and changes nothing else: the
    /// agent stays on its model, the ticket is not blocked, and the next trigger
    /// (another failed check, another ask) tries again.
    fn switch_model(
        &self,
        project: &str,
        id: u32,
        agent: &str,
        from: Option<String>,
        to: &str,
        reason: &str,
    ) {
        let (kind, payload) = match self.host().set_model(agent, to) {
            Ok(()) => (
                "advisor_escalated",
                json!({"from": from, "to": to, "reason": reason}),
            ),
            Err(e) => {
                eventlog::log(format!(
                    "ticket {project}/T-{id} advisor switch to {to} failed: {e:#}"
                ));
                (
                    "advisor_escalation_failed",
                    json!({"from": from, "to": to, "reason": reason, "error": format!("{e:#}")}),
                )
            }
        };
        let ok = kind == "advisor_escalated";
        let res = self.with_db(|db| {
            // Re-read the run: the caller's copy predates this step's own changes.
            let run = db.active_run(project, id)?.map(|mut r| {
                if let (true, Some(mut c)) = (ok, snapshot(&r)) {
                    c.model = Some(to.to_string());
                    if let Ok(j) = serde_json::to_string(&c) {
                        r.config_json = j;
                    }
                }
                r
            });
            db.transition_with_run(
                project,
                id,
                |_| Ok(vec![(kind.to_string(), payload)]),
                run.as_ref(),
            )
        });
        if let Err(e) = res {
            eventlog::log(format!(
                "ticket {project}/T-{id} recording {kind} failed: {e:#}"
            ));
        }
        eventlog::log(format!(
            "ticket {project}/T-{id} {kind}: {agent} -> {to} ({reason})"
        ));
    }

    /// Render the template `key` from the run's config snapshot.
    fn render_for<'r>(
        &self,
        ticket: &Ticket,
        run: Option<&'r Run>,
        key: &str,
        extra: Option<&str>,
    ) -> Result<(&'r Run, String)> {
        let r = run.ok_or_else(|| anyhow!("no active run"))?;
        let cfg = snapshot(r).ok_or_else(|| anyhow!("run config snapshot unreadable"))?;
        let extra = extra.unwrap_or("");
        let (notes, output) = if key == "checks_failed_prompt" {
            ("", extra)
        } else {
            (extra, "")
        };
        let mut v = self.with_epic_vars(ticket, vars(ticket, run, &cfg, notes, output));
        if ticket.kind == TicketKind::Epic
            && matches!(
                key,
                "epic_ready_prompt" | "epic_conflict_prompt" | "epic_question_prompt"
            )
        {
            // The lead's own nudge: name the sub-tasks waiting on it.
            let kids = self
                .with_db(|db| db.children(&ticket.project_id, ticket.id))
                .unwrap_or_default();
            let waiting = |c: &&Ticket| match key {
                "epic_ready_prompt" => {
                    c.state == TicketState::Review
                        && c.sub_status.as_deref() == Some(machine::SUB_READY)
                }
                "epic_conflict_prompt" => {
                    c.state == TicketState::Review
                        && c.sub_status.as_deref() == Some(machine::SUB_CONFLICT)
                }
                _ => super::engine::asks_lead(c),
            };
            let names = kids
                .iter()
                .filter(waiting)
                .map(|c| format!("{} {}", c.label(), c.title))
                .collect::<Vec<_>>()
                .join(", ");
            v.extra.push(("subtask".into(), names));
            if key == "epic_conflict_prompt" {
                v.extra
                    .push(("paths".into(), "(see `git status` in your worktree)".into()));
            } else if key == "epic_question_prompt" {
                let q = kids
                    .iter()
                    .find(waiting)
                    .and_then(|c| c.blocked_reason.as_deref())
                    .map(|r| r.split_once(": ").map_or(r, |(_, q)| q).to_string())
                    .unwrap_or_default();
                v.extra.push(("question".into(), q));
                let events = kids
                    .iter()
                    .find(waiting)
                    .and_then(|c| self.with_db(|db| db.events(&c.project_id, c.id)).ok())
                    .unwrap_or_default();
                let (detail, file) = super::commands::ask_extras(
                    events.iter().map(|e| (e.kind.as_str(), &e.payload)),
                );
                v.extra.push(("detail".into(), detail.unwrap_or_default()));
                v.extra.push(("file".into(), file.unwrap_or_default()));
            }
        }
        let text = prompt::render(template(&cfg, key)?, &v);
        Ok((r, text))
    }

    /// Prompt the parent epic's live lead with `template`, rendered with the
    /// sub-task's variables plus `extra`. `{{branch}}` is the epic branch, the
    /// one the sub-task merges into. No-op without a parent or a live run.
    fn tell_lead(
        &self,
        ticket: &Ticket,
        run: Option<&Run>,
        template_key: &str,
        extra: Vec<(String, String)>,
    ) -> Result<()> {
        let Some(parent) = ticket.parent_id else {
            return Ok(());
        };
        let Some(lead) = self.with_db(|db| db.active_run(&ticket.project_id, parent))? else {
            return Ok(());
        };
        let cfg = run
            .and_then(snapshot)
            .or_else(|| snapshot(&lead))
            .ok_or_else(|| anyhow!("run config snapshot unreadable"))?;
        let mut v = self.with_epic_vars(ticket, vars(ticket, run, &cfg, "", ""));
        v.branch = lead.branch.clone();
        v.extra = extra;
        let text = prompt::render(template(&cfg, template_key)?, &v);
        self.host().prompt(&lead.agent_id, &text, &[])?;
        // Fresh news for the lead refills its idle-nudge budget: it is only
        // "stopped without finishing" if it ignores what it was just told.
        // Re-read the run, the caller's copy may be stale.
        self.with_db(|db| {
            if let Some(mut r) = db.active_run(&ticket.project_id, parent)? {
                if r.nudges != 0 {
                    r.nudges = 0;
                    db.update_run(&r)?;
                }
            }
            Ok::<_, anyhow::Error>(())
        })
    }

    /// A sub-task landed in its epic: once every child is Done the lead is
    /// asked to integrate (the epic's integration step).
    fn subtask_merged(&self, project: &str, ticket: &Ticket) {
        let Some(parent) = ticket.parent_id else {
            return;
        };
        let all_done = self
            .with_db(|db| db.children(project, parent))
            .map(|kids| !kids.is_empty() && kids.iter().all(|k| k.state == TicketState::Done));
        match all_done {
            Ok(true) => {
                if let Err(e) = self.apply(project, parent, Input::SubtasksDone) {
                    eventlog::log(format!("epic {project}/T-{parent} integration: {e:#}"));
                }
            }
            Ok(false) => {}
            Err(e) => eventlog::log(format!("epic {project}/T-{parent} children: {e:#}")),
        }
    }

    /// Fill `{{subtasks}}` (an epic's children) and `{{parent}}` (a sub-task's
    /// epic). Flat tickets get neither. A failed read leaves them empty.
    pub(super) fn with_epic_vars(&self, t: &Ticket, mut v: PromptVars) -> PromptVars {
        let found = self.with_db(|db| {
            Ok::<_, anyhow::Error>(match (t.kind, t.parent_id) {
                (TicketKind::Epic, _) => (db.children(&t.project_id, t.id)?, None),
                (_, Some(p)) => (Vec::new(), db.ticket(&t.project_id, p)?),
                _ => (Vec::new(), None),
            })
        });
        if let Ok((children, parent)) = found {
            v.subtasks = children
                .iter()
                .map(|c| format!("{} {}", c.label(), c.title))
                .collect::<Vec<_>>()
                .join("\n");
            if let Some(p) = parent {
                v.parent = format!("T-{} {}: {}", p.id, p.title, p.description);
            }
        }
        v.epic_scope = self.epic_scope(t);
        v
    }

    /// Get the "base moved, rebase" message to the agent of a ticket whose
    /// branch conflicts with the base. Idle agent (or `idle`: its turn just
    /// ended): send now. Busy: mark it queued and arm a timer, so a long turn
    /// cannot hold it back past `rebase_steer_after_secs`, when it is steered
    /// into the running turn. The status lives on the ticket, so a restart or a
    /// stop in Blocked does not lose it, and a second base move re-evaluates the
    /// same pending message instead of adding another. `reset`: the conflict set
    /// changed, so a message already sent no longer describes it.
    pub(super) fn deliver_rebase(
        &self,
        project: &str,
        id: u32,
        reset: bool,
        idle: bool,
        timed_out: bool,
    ) -> Result<()> {
        let (t, run) = self.with_db(|db| {
            let t = db.ticket(project, id)?;
            let run = db.active_run(project, id)?;
            Ok::<_, anyhow::Error>((t, run))
        })?;
        let (Some(t), Some(run)) = (t, run) else {
            return Ok(());
        };
        // Its agent waits for a slot; the rebase goes with the slot.
        if t.state == TicketState::InProgress && machine::waiting_for_slot(&t) {
            return Ok(());
        }
        if t.state != TicketState::InProgress || t.base_conflicts.is_empty() {
            return Ok(());
        }
        let cfg = snapshot(&run).unwrap_or_default();
        let now = self.host().now_ms();
        let mut status = t.rebase_status.clone();
        let mut at = t.rebase_at;
        if reset {
            status = None;
            at = None;
        }
        if status.as_deref() == Some(super::REBASE_SENT) {
            return Ok(());
        }
        let since = if status.as_deref() == Some(super::REBASE_QUEUED) {
            at.unwrap_or(now)
        } else {
            now
        };
        let waited_ms = now.saturating_sub(since);
        let steer_ms = cfg.rebase_steer_after_secs.saturating_mul(1000);
        let due =
            idle || timed_out || !self.host().agent_busy(&run.agent_id) || waited_ms >= steer_ms;
        if !due {
            if status.as_deref() != Some(super::REBASE_QUEUED) || reset {
                self.with_db(|db| {
                    db.set_rebase(project, id, Some(super::REBASE_QUEUED), Some(since))
                })?;
                let paths = t.base_conflicts.clone();
                self.with_db(|db| {
                    db.add_event(project, id, "rebase_queued", &json!({"paths": paths}), now)
                })?;
                self.host().board_changed(project);
                self.arm_rebase_timer(project, id, steer_ms - waited_ms);
            }
            return Ok(());
        }
        if reset {
            self.with_db(|db| db.set_rebase(project, id, None, None))?;
        }
        if !self.with_db(|db| db.claim_rebase_send(project, id, now))? {
            return Ok(());
        }
        let note = format!("Conflicting files: {}", t.base_conflicts.join(", "));
        let steered = !idle && self.host().agent_busy(&run.agent_id);
        let sent = self
            .render_for(&t, Some(&run), "rebase_prompt", Some(&note))
            .and_then(|(r, text)| self.host().prompt(&r.agent_id, &text, &[]));
        if let Err(e) = sent {
            // Keep it pending; the next trigger tries again.
            self.with_db(|db| db.set_rebase(project, id, Some(super::REBASE_QUEUED), Some(since)))?;
            return Err(e);
        }
        let paths = t.base_conflicts.clone();
        self.with_db(|db| {
            db.add_event(
                project,
                id,
                "rebase_sent",
                &json!({"paths": paths, "steered": steered}),
                now,
            )
        })?;
        self.host().board_changed(project);
        Ok(())
    }

    /// After `delay_ms`, deliver a still-queued rebase message (steering it in
    /// if the agent is still mid-turn).
    fn arm_rebase_timer(&self, project: &str, id: u32, delay_ms: u64) {
        let eng = self.clone();
        let project = project.to_string();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(delay_ms));
            if let Err(e) = eng.deliver_rebase(&project, id, false, false, true) {
                eventlog::log(format!("rebase timer on {project}/T-{id} failed: {e:#}"));
            }
        });
    }

    fn remove_worktree(&self, project: &str, run: &Run, delete_branch: bool) {
        let repo = self
            .host()
            .project_dir(project)
            .and_then(|d| worktree::repo_root(&d));
        let Some(repo) = repo else {
            eventlog::log(format!(
                "remove worktree {}: no repo",
                run.worktree_path.display()
            ));
            return;
        };
        let wt = AgentWorktree {
            path: run.worktree_path.clone(),
            branch: run.branch.clone(),
            base: run.base_sha.clone(),
            subdir: PathBuf::new(),
        };
        if delete_branch {
            worktree::remove(&repo, &wt);
            return;
        }
        worktree::remove_keep_branch(&repo, &wt.path);
    }

    /// Run `f` on a counted worker thread. An `Err` blocks the ticket; the
    /// board is refreshed and the scheduler run when the worker ends.
    pub(super) fn spawn_worker(
        &self,
        project: &str,
        id: u32,
        f: impl FnOnce(&TicketEngine) -> Result<()> + Send + 'static,
    ) -> Result<()> {
        *lock(&self.inner.workers.0) += 1;
        let eng = self.clone();
        let project = project.to_string();
        let spawned = std::thread::Builder::new()
            .name("ticket-worker".into())
            .spawn(move || {
                // Declared first so the count drops even if anything below panics.
                let _guard = WorkerGuard(eng.clone());
                match catch_unwind(AssertUnwindSafe(|| f(&eng))) {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => eng.fail(&project, id, &e),
                    Err(_) => eng.fail(&project, id, &anyhow!("internal error")),
                }
                eng.after(&project);
            });
        if let Err(e) = spawned {
            *lock(&self.inner.workers.0) -= 1;
            bail!("cannot start worker: {e}");
        }
        Ok(())
    }

    /// A failed `start_run`: back to Backlog when no run was made, or the
    /// error, for `fail`, when one was, the stop of everything refused it, or
    /// everything is stopped.
    fn start_failed_or(&self, project: &str, id: u32, e: anyhow::Error) -> Result<()> {
        let has_run = self
            .with_db(|db| db.active_run(project, id))
            .map_or(true, |r| r.is_some());
        if e.is::<crate::stop_all::Stopped>() || self.host().quiet() || has_run {
            return Err(e);
        }
        self.start_failed(project, id, &e);
        Ok(())
    }

    /// Worker: worktree, setup command, tab, run record, initial prompt.
    fn start_run(&self, project: &str, id: u32) -> Result<()> {
        let (mut cfg, ticket) = self.with_db(|db| {
            let t = db
                .ticket(project, id)?
                .ok_or_else(|| anyhow!("no ticket T-{id}"))?;
            Ok::<_, anyhow::Error>((config::load(db, project)?, t))
        })?;
        let dir = self
            .host()
            .project_dir(project)
            .ok_or_else(|| anyhow!("needs a git repo"))?;
        let repo = worktree::repo_root(&dir).ok_or_else(|| anyhow!("needs a git repo"))?;
        if cfg.advisor_enabled {
            // The advisor picks the model: a leftover Model setting is ignored, and
            // `model` in the run's snapshot then only ever means "escalated to".
            cfg.model = None;
        }
        let start = cfg.start_model(ticket.kind, ticket.model_pick.as_ref());
        if start.tier == Some(ModelTier::Stronger) {
            // As after an escalation: the run is on the advisor model.
            cfg.model = start.model.clone();
        }
        if cfg.base_branch.is_none() {
            let b = git::current_branch(&repo)
                .ok_or_else(|| anyhow!("cannot pick a base branch (detached HEAD)"))?;
            self.with_db(|db| {
                config::save_override(db, Some(project), &json!({"base_branch": b}))
            })?;
            cfg.base_branch = Some(b);
        }
        // A sub-task is cut from its epic's branch and merges back into it.
        let mut start_point = cfg.base_branch.clone().unwrap_or_default();
        if let Some(pid) = ticket.parent_id {
            let parent_run = self
                .with_db(|db| db.active_run(project, pid))?
                .ok_or_else(|| anyhow!("epic has no active run"))?;
            start_point = parent_run.branch.clone();
            cfg.base_branch = Some(parent_run.branch);
        }
        let base = start_point;
        if ticket.parent_id.is_none() {
            self.host().fresh_base(project);
        }
        if ticket.merge_in.is_some() {
            // A squash would make the same work look new on the next Bring in.
            cfg.merge_style = config::MergeStyle::NoFf;
        }
        let branch = prompt::branch_name(&cfg.branch_template, id, &ticket.title);
        let root = self.worktree_root_for(project, &cfg);
        let wt = worktree::create_from(&repo, &root, &branch, &base, &dir)?;
        let cwd = wt.path.join(&wt.subdir);
        if !cfg.setup_command.trim().is_empty() {
            let out = checks::run(
                &cfg.setup_command,
                &cwd,
                Duration::from_secs(cfg.check_timeout_secs),
                TAIL_BYTES,
            );
            if out.timed_out || out.exit_code != Some(0) {
                worktree::remove(&repo, &wt);
                bail!("setup failed: {}", out.output_tail.trim());
            }
        }
        // Order matters: the tab is created now but its adapter starts on the first
        // prompt, and `session/new` offers the `tickets` MCP feature only to an agent
        // that has an active run. So the run is inserted below, before that prompt.
        let config_json = match serde_json::to_string(&cfg) {
            Ok(j) => j,
            Err(e) => {
                worktree::remove(&repo, &wt);
                return Err(e.into());
            }
        };
        let name = format!("{} {}", ticket.label(), ticket.title);
        let made = self
            .host()
            .create_ticket_tab(project, &name, &ticket.label(), &cwd, &cfg);
        let agent_id = match made {
            Ok(a) => a,
            Err(e) => {
                worktree::remove(&repo, &wt);
                return Err(e);
            }
        };
        let mut run = Run {
            id: 0,
            ticket_id: id,
            project_id: project.to_string(),
            agent_id,
            branch: wt.branch.clone(),
            worktree_path: wt.path.clone(),
            base_sha: wt.base.clone(),
            config_json,
            started_ms: self.host().now_ms(),
            ended_ms: None,
            outcome: None,
            nudges: 0,
            check_failures: 0,
            created_count: 0,
            reviewed_sha: None,
            review_rounds: 0,
            review_agent_id: None,
            review_raised: 0,
            conflict_attempts: 0,
            submitted_sha: None,
            recoveries: Default::default(),
            level_scale: hmux_core::must_ask::LEVEL_SCALE,
            proof_agent_id: None,
            proof_rounds: 0,
            proved_sha: None,
        };
        // The ticket may have been reset (or otherwise moved) while we were
        // busy. Check and insert under one lock so a reset either sees the run
        // (and cleans it up) or we see the reset (and clean up here).
        let inserted = self.with_db(|db| {
            let current = db.ticket(project, id)?;
            let live = current.is_some_and(|t| t.state == TicketState::InProgress)
                && db.active_run(project, id)?.is_none();
            if !live {
                return Ok(None);
            }
            let run_id = db.insert_run(&run)?;
            db.add_event(
                project,
                id,
                "model_started",
                &json!({
                    "model": start.model,
                    "tier": start.tier,
                    "by": start.by,
                    "reason": start.reason,
                }),
                run.started_ms,
            )?;
            anyhow::Ok(Some(run_id))
        });
        match inserted {
            Ok(Some(i)) => run.id = i,
            Ok(None) => {
                eventlog::log(format!("ticket {project}/T-{id} start abandoned"));
                self.host().stop_agent(&run.agent_id);
                self.host().archive_tab(&run.agent_id);
                worktree::remove(&repo, &wt);
                return Ok(());
            }
            Err(e) => {
                self.host().stop_agent(&run.agent_id);
                self.host().archive_tab(&run.agent_id);
                worktree::remove(&repo, &wt);
                return Err(e);
            }
        }
        let first = if ticket.kind == TicketKind::Epic {
            &cfg.epic_prompt
        } else {
            &cfg.prompt_template
        };
        let mut v = self.with_epic_vars(&ticket, vars(&ticket, Some(&run), &cfg, "", ""));
        let planner = self.with_db(|db| db.plan_agent(project, id))?;
        let mut agreed = String::new();
        if ticket.plan_approved_ms.is_some() {
            // An approved plan is the contract; the chat that led to it is not.
            let block = if ticket.kind == TicketKind::Epic {
                let kids = self
                    .with_db(|db| db.children(project, id))
                    .unwrap_or_default();
                let label_of = |sub: u32| {
                    kids.iter()
                        .find(|k| k.id == sub)
                        .map_or_else(|| format!("sub-task {sub}"), |k| k.label())
                };
                prompt::epic_plan_block(&ticket.design, &ticket.plan, &label_of)
            } else {
                prompt::execute_plan_block(
                    &ticket.design,
                    super::commands::existing_mock(self, project, id).as_deref(),
                    &ticket.plan,
                )
            };
            v.extra.push(("plan_block".into(), block));
        } else {
            // The owner's planning chat, if they had one, goes along as notes.
            let notes = planner
                .as_deref()
                .map(|p| {
                    super::plan::planning_notes(&self.host().chat_lines(p), PLANNING_NOTES_CAP)
                })
                .unwrap_or_default();
            let chat = if notes.is_empty() {
                String::new()
            } else {
                format!("\nPlanning chat with the owner (newest last):\n{notes}\n")
            };
            agreed = prompt::agreed_design_block(
                &ticket.design,
                super::commands::existing_mock(self, project, id).as_deref(),
            );
            let block = format!("{agreed}{chat}");
            v.extra.push(("planning".into(), notes));
            v.extra.push(("planning_block".into(), block));
        }
        let mut text = prompt::render_scoped(first, &v);
        // A saved template from before plans has no `{{plan_block}}` slot.
        if !first.contains("{{plan_block}}") {
            if let Some((_, b)) = v.extra.iter().find(|(k, _)| k == "plan_block") {
                text = format!("{}\n{}", text.trim_end(), b);
            }
        }
        if !agreed.is_empty() && !first.contains("{{planning_block}}") {
            text = format!("{}\n{agreed}", text.trim_end());
        }
        if machine::scheduled(&ticket) {
            text = format!("{}\n\n{}", text.trim_end(), prompt::SCHEDULED_NOTE);
        }
        text = format!(
            "{}\n\n{}\n\n{}",
            text.trim_end(),
            prompt::PROGRESS_NOTE,
            prompt::full_run_note(prompt::TestRunner::Agent, &cfg.check_command)
        );
        // The owner's screenshots ride along as images on the first prompt.
        self.host()
            .prompt(&run.agent_id, &text, &ticket.screenshots)?;
        // Planning is over once the agent has it; the chat stays readable.
        if let Some(p) = planner {
            self.host().stop_agent(&p);
        }
        Ok(())
    }

    /// Worker: run the check command in the worktree, record, feed back.
    fn run_checks(&self, project: &str, id: u32, turn: u64) -> Result<()> {
        let run = self
            .with_db(|db| db.active_run(project, id))?
            .ok_or_else(|| anyhow!("no active run"))?;
        let cfg = snapshot(&run).ok_or_else(|| anyhow!("run config snapshot unreadable"))?;
        // Held until the result is applied, so no state is missing in between.
        let Some((passed, tail, _shown)) = self.check_once(project, &run, &cfg, Some(turn))? else {
            return Ok(());
        };
        let input = if passed {
            Input::ChecksPassed
        } else {
            Input::ChecksFailed { output_tail: tail }
        };
        self.apply_checked(project, id, run.id, input, Some(turn))
            .map(|_| ())
    }

    /// Whether the run is its ticket's live one and the ticket is at its
    /// checks: a stop or reset leaves the queue.
    pub(super) fn at_checks(&self, project: &str, id: u32, run_id: i64) -> bool {
        self.with_db(|db| {
            let t = db.ticket(project, id)?;
            let live = db.active_run(project, id)?;
            Ok::<_, anyhow::Error>(t.is_some_and(|t| is_at_checks(&t, live.as_ref(), run_id)))
        })
        .unwrap_or(false)
    }

    /// Show `state` as where the run's checks stand; the entry is made on
    /// first use and lives as long as `shown`.
    fn show_check(
        &self,
        shown: &OnceCell<LiveCheck>,
        project: &str,
        run: &Run,
        state: ChecksState,
        holder: Option<String>,
    ) {
        let checks = ChecksDto {
            state,
            holder,
            since_ms: self.host().now_ms(),
        };
        let live: &LiveCheck = shown.get_or_init(|| {
            self.add_check_entry(Entry {
                project: project.to_string(),
                ticket: run.ticket_id,
                run: run.id,
                agent: run.agent_id.clone(),
                checks: checks.clone(),
            })
        });
        live.set(checks);
    }

    /// This ticket's turn to run checks, waiting for one already running, and
    /// what the screen shows of it meanwhile.
    fn check_turn(
        &self,
        project: &str,
        run: &Run,
        turn: Option<u64>,
        shown: &OnceCell<LiveCheck>,
    ) -> Option<Slot> {
        let id = run.ticket_id;
        let label = self
            .with_db(|db| db.ticket(project, id))
            .ok()
            .flatten()
            .map_or_else(|| format!("T-{id}"), |t| t.label());
        let folder_of = |other: &str| {
            let dir = self.host().project_dir(other)?;
            Some(dir.file_name()?.to_string_lossy().into_owned())
        };
        let what = live_checks::turn_name(&label, project);
        let slot = checks::slot(&what, || {
            // With more slots than one it would be a guess.
            let holder = (checks::full_run_limit() == 1)
                .then(|| full_run::holder(&checks::lock_path()))
                .flatten()
                .and_then(|(_, what)| live_checks::holder_name(&what, &label, project, folder_of));
            self.show_check(shown, project, run, ChecksState::Waiting, holder);
            self.at_checks(project, id, run.id)
                && turn.is_none_or(|n| self.check_turn_is(project, id, n))
        })?;
        self.show_check(shown, project, run, ChecksState::Running, None);
        Some(slot)
    }

    /// Wait, holding no full-run turn, while the project's disk is low.
    /// False when the ticket stopped wanting these checks meanwhile.
    fn wait_for_disk(
        &self,
        project: &str,
        run: &Run,
        shown: &OnceCell<LiveCheck>,
        wanted: &dyn Fn() -> bool,
    ) -> bool {
        if !self.disk_low(project) {
            return true;
        }
        self.show_check(shown, project, run, ChecksState::Disk, None);
        let _rest = self.rest();
        loop {
            std::thread::sleep(DISK_POLL);
            if !wanted() {
                return false;
            }
            if !self.disk_low(project) {
                return true;
            }
        }
    }

    /// Whether a finished check only waited for disk space: the script said
    /// so, or it ran out of space while the disk is below the stop level.
    fn waited_for_disk(&self, project: &str, out: &checks::CheckOutcome) -> bool {
        let said = out.exit_code == Some(hmux_core::disk::WAIT_EXIT)
            && out
                .output_tail
                .lines()
                .any(|l| l.starts_with(hmux_core::disk::WAIT_LINE));
        let failed = out.exit_code != Some(0) || out.timed_out;
        said || (failed
            && hmux_core::disk::is_full_text(&out.output_tail)
            && self.disk_below_stop(project))
    }

    /// Run the check command once in the run's worktree and record it.
    /// Returns (passed, output tail for the agent, the shown state), or `None`
    /// when the ticket stopped wanting checks while it waited its turn, or
    /// `turn` stopped being its checks' number while they waited or ran.
    /// While the disk is low it waits; a run that only waited for disk space
    /// is not recorded and is run again once there is room.
    pub(super) fn check_once(
        &self,
        project: &str,
        run: &Run,
        cfg: &BoardConfig,
        turn: Option<u64>,
    ) -> Result<Option<(bool, String, LiveCheck)>> {
        let id = run.ticket_id;
        let current = || turn.is_none_or(|n| self.check_turn_is(project, id, n));
        let wanted = || self.at_checks(project, id, run.id) && current();
        let shown = OnceCell::new();
        let cwd = self.run_cwd(project, run);
        let (out, started_ms, head) = loop {
            if !self.wait_for_disk(project, run, &shown, &wanted) {
                return Ok(None);
            }
            let Some(slot) = self.check_turn(project, run, turn, &shown) else {
                return Ok(None);
            };
            let started_ms = self.host().now_ms();
            let head = super::git::rev(&cwd, "HEAD").ok();
            let out = checks::run_in(
                Some(&slot),
                cfg.base_branch.as_deref(),
                &cfg.check_command,
                &cwd,
                Duration::from_secs(cfg.check_timeout_secs),
                TAIL_BYTES,
                &[],
                &|| !current(),
            );
            if out.stopped {
                return Ok(None);
            }
            if self.waited_for_disk(project, &out) {
                eventlog::log(format!(
                    "checks of {project}/T-{id} wait for disk space: {}",
                    out.output_tail.lines().last().unwrap_or("")
                ));
                self.disk_was_full(project);
                drop(slot);
                continue;
            }
            break (out, started_ms, head);
        };
        let Some(shown) = shown.into_inner() else {
            return Ok(None);
        };
        let passed = out.exit_code == Some(0) && !out.timed_out;
        let tail = if out.timed_out {
            format!(
                "checks timed out after {}s\n{}",
                cfg.check_timeout_secs, out.output_tail
            )
        } else {
            out.output_tail.clone()
        };
        let rec = CheckRecord {
            run_id: run.id,
            command: cfg.check_command.clone(),
            exit_code: out.exit_code,
            timed_out: out.timed_out,
            output_tail: out.output_tail,
            started_ms,
            ended_ms: self.host().now_ms(),
        };
        self.with_db(|db| db.add_check(&rec))?;
        // A commit made while they ran means neither one was checked.
        if let Some(head) = head.filter(|_| passed && current()) {
            if super::git::rev(&cwd, "HEAD").is_ok_and(|now| now == head) {
                self.with_db(|db| db.set_checked_sha(run.id, &head))?;
            }
        }
        Ok(Some((passed, tail, shown)))
    }

    /// Where the agent works: the worktree plus the project's subdir.
    pub(super) fn run_cwd(&self, project: &str, run: &Run) -> PathBuf {
        let sub = self.host().project_dir(project).and_then(|d| {
            let repo = worktree::repo_root(&d)?;
            Some(worktree::subdir_of(&repo, &d))
        });
        match sub {
            Some(s) => run.worktree_path.join(s),
            None => run.worktree_path.clone(),
        }
    }
}
