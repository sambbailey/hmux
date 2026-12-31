//! Startup reconcile: bring tickets back in line with what survived a restart
//! (tabs, worktrees, interrupted merges and checks) and sweep leftovers.

use std::time::SystemTime;

use std::path::{Path, PathBuf};

use hmux_core::store::AgentWorktree;
use serde_json::json;

use super::combine;
use super::config::{self, BoardConfig, OnRestart};
use super::engine::settle_direct;
use super::engine::{lock, snapshot, TicketEngine};
use super::git;
use super::machine::{
    checks_pending, under_review, Effect, Input, BLOCK_ERROR, BLOCK_STOPPED, SUB_APPLY,
    SUB_CONFLICT, SUB_INTEGRATING, SUB_MERGE_WAIT, SUB_MERGING, SUB_PROVING, SUB_READY,
    SUB_RESOLVING, SUB_REVIEWING, SUB_RUNNING_CHECKS,
};
use super::review::STARTING;
use super::stops::EndedBy;
use super::{Run, Ticket, TicketState};
use crate::acp_runtime::worktree;
use crate::eventlog;

const WORKTREE_MISSING: &str = "worktree missing";

impl TicketEngine {
    /// Reconcile every project's tickets once at startup, then schedule.
    pub fn reconcile_all(&self) {
        super::proof_agent::sweep_pictures(&self.host().proofs_root(), SystemTime::now());
        self.sweep_left_over_runs();
        let projects = match self.with_db(|db| db.projects()) {
            Ok(p) => p,
            Err(e) => {
                eventlog::log(format!("reconcile: cannot list projects: {e:#}"));
                return;
            }
        };
        // First: resuming a tab below reads them.
        self.restore_picks(&projects);
        for project in projects {
            self.recover_combines(&project);
            match self.with_db(|db| db.tickets(&project)) {
                Ok(tickets) => {
                    for t in tickets.iter().filter(|t| {
                        matches!(
                            t.state,
                            TicketState::InProgress | TicketState::Blocked | TicketState::Review
                        )
                    }) {
                        self.reconcile_ticket(&project, t);
                    }
                }
                Err(e) => eventlog::log(format!("reconcile {project} failed: {e:#}")),
            }
            self.sweep_orphans(&project);
            self.reconcile_auto_plans(&project);
            self.after(&project);
        }
    }

    /// Give every active run's agent the mode, model and effort of its run:
    /// a tab keeps them only in memory.
    fn restore_picks(&self, projects: &[String]) {
        for project in projects {
            let runs: anyhow::Result<Vec<Run>> = self.with_db(|db| {
                let mut runs = Vec::new();
                for t in db.tickets(project)? {
                    if matches!(
                        t.state,
                        TicketState::InProgress | TicketState::Blocked | TicketState::Review
                    ) {
                        runs.extend(db.active_run(project, t.id)?);
                    }
                }
                Ok(runs)
            });
            // Outside the database lock: the host takes its own.
            match runs {
                Ok(runs) => {
                    for run in runs {
                        if let Some(cfg) = snapshot(&run) {
                            self.host().restore_picks(&run.agent_id, &cfg);
                        }
                    }
                }
                Err(e) => eventlog::log(format!("reconcile {project}: picks not restored: {e:#}")),
            }
        }
    }

    /// Finish or take back what a kill cut off in the project's checkout.
    fn recover_combines(&self, project: &str) {
        let Some(dir) = self.host().project_dir(project) else {
            return;
        };
        if worktree::repo_root(&dir).is_none() {
            return;
        }
        if let Err(e) = combine::recover_all(&dir) {
            eventlog::log(format!("reconcile {project}: combine not recovered: {e}"));
        }
        self.sweep_merges(project);
    }

    /// Agents that should be working: their ticket is in progress and waits neither for
    /// the owner (it would be blocked) nor for its checks; or they are reviewing one.
    pub fn agents_at_work(&self) -> Vec<String> {
        let found: anyhow::Result<Vec<String>> = self.with_db(|db| {
            let mut ids = Vec::new();
            for project in db.projects()? {
                for t in db.tickets(&project)? {
                    let sub = t.sub_status.as_deref();
                    let working = t.state == TicketState::InProgress
                        && sub != Some(SUB_RUNNING_CHECKS)
                        && !super::machine::waiting_for_slot(&t);
                    let reviewed = under_review(&t);
                    let proved = t.state == TicketState::Review && sub == Some(SUB_PROVING);
                    if !working && !reviewed && !proved {
                        continue;
                    }
                    let Some(run) = db.active_run(&project, t.id)? else {
                        continue;
                    };
                    if working {
                        ids.push(run.agent_id);
                    } else if proved {
                        ids.extend(run.proof_agent_id.filter(|a| a != STARTING));
                    } else {
                        ids.extend(run.review_agent_id.filter(|a| a != STARTING));
                    }
                }
            }
            Ok(ids)
        });
        found.unwrap_or_else(|e| {
            eventlog::log(format!("agents at work not known: {e:#}"));
            Vec::new()
        })
    }

    fn reconcile_ticket(&self, project: &str, t: &Ticket) {
        let id = t.id;
        let checking = t.state == TicketState::Review && checks_pending(t);
        if self.host().quiet() && (t.state == TicketState::InProgress || checking) {
            // Not cut off by a restart: the owner stopped everything.
            return self.block_stopped(project, id, t.state);
        }
        // Under the scheduler lock: a start in flight finishes (run inserted)
        // before we look, so a live ticket is never mistaken for a dead one.
        let run = {
            let _sched = lock(&self.inner.sched);
            match self.with_db(|db| db.active_run(project, id)) {
                Ok(Some(r)) => r,
                Ok(None) => {
                    if t.state == TicketState::InProgress {
                        self.block_if_runless(project, id);
                    }
                    return;
                }
                Err(e) => {
                    eventlog::log(format!("reconcile {project}/T-{id} failed: {e:#}"));
                    return;
                }
            }
        };
        let live = self.with_db(|db| config::load(db, project)).ok();
        let mut cfg = snapshot(&run).or_else(|| live.clone()).unwrap_or_default();
        if let Some(live) = &live {
            cfg.take_live_merger(live);
        }
        let mut cfg = cfg.resolved();
        if self.host().recovering() {
            // `on_restart` is about hmux restarting. When tmux died (a reboot, say)
            // every agent is brought back, and its ticket always goes on.
            cfg.on_restart = OnRestart::AutoResume;
        }
        if t.rebase_status.as_deref() == Some(super::REBASE_QUEUED) {
            // Queued before a restart: the timer died with the process.
            if let Err(e) = self.deliver_rebase(project, id, false, false, false) {
                eventlog::log(format!("reconcile rebase {project}/T-{id} failed: {e:#}"));
            }
        }
        let interrupted = t.sub_status.clone();
        let merging = t.state == TicketState::Review
            && matches!(interrupted.as_deref(), Some(SUB_MERGING | SUB_MERGE_WAIT));
        if merging && self.already_landed(project, &run, &cfg) {
            // The merge finished; only the bookkeeping was lost.
            if t.parent_id.is_none() {
                self.record_base_tip(project, id, &cfg);
            }
            if let Err(e) = self.apply(project, id, Input::MergeOk) {
                self.fail(project, id, &e);
            }
            return;
        }
        if t.state == TicketState::Review && interrupted.as_deref() == Some(SUB_RESOLVING) {
            self.reconcile_resolving(project, id);
            return;
        }
        if super::machine::waiting_for_slot(t) {
            // Not in flight: the scheduler takes it up.
            return;
        }
        if t.state == TicketState::Review && interrupted.as_deref() == Some(SUB_APPLY) {
            // Waiting on the owner, not in flight.
            return;
        }
        if checking {
            self.reconcile_checking(project, t, &run, &cfg);
            return;
        }
        if t.state == TicketState::Review && interrupted.as_deref() == Some(SUB_REVIEWING) {
            self.reconcile_reviewing(project, id, &run);
            return;
        }
        if t.state == TicketState::Review && interrupted.as_deref() == Some(SUB_PROVING) {
            self.reconcile_proving(project, id, &run);
            return;
        }
        if t.state == TicketState::Review
            && t.parent_id.is_some()
            && matches!(interrupted.as_deref(), Some(SUB_READY | SUB_CONFLICT))
        {
            // Waiting on the lead, not in flight: keep it and tell the lead
            // again (its tab may have restarted and lost the message).
            self.retell_lead(project, t, &run);
            return;
        }
        if t.state == TicketState::InProgress
            && interrupted.as_deref() == Some(SUB_INTEGRATING)
            && self.host().tab_alive(&run.agent_id)
        {
            // Integrating is not in flight: keep it, and send the lead its
            // integrate prompt again (its tab may have restarted and lost
            // it).
            self.retell_integrate(project, t, &run);
            return;
        }
        if interrupted.is_some() {
            self.clear_sub_status(project, id);
        }
        // A merge needs the branch, not the worktree; everything else needs both.
        if !merging && !run.worktree_path.exists() {
            let reason = format!("{BLOCK_ERROR}: {WORKTREE_MISSING}");
            if t.blocked_reason.as_deref() != Some(reason.as_str()) {
                self.block_directly(project, id, &reason, WORKTREE_MISSING);
            }
            return;
        }
        match (t.state, interrupted.as_deref()) {
            (TicketState::Review, Some(SUB_MERGING | SUB_MERGE_WAIT)) => {
                if let Err(e) = self.input(project, id, Input::MergeRestart) {
                    self.fail(project, id, &e);
                }
            }
            (TicketState::InProgress, Some(SUB_RUNNING_CHECKS)) => {
                self.restart_checks(project, id, &run, &cfg);
            }
            (TicketState::InProgress, _) if !self.host().tab_alive(&run.agent_id) => {
                self.restart_dead_tab(project, id, &run, &cfg);
            }
            _ => {}
        }
    }

    /// A submitted ticket whose checks were cut off: they start again, and a
    /// reviewer still at work carries on. No new submit, which would start a
    /// second review.
    fn reconcile_checking(&self, project: &str, t: &Ticket, run: &Run, cfg: &BoardConfig) {
        let id = t.id;
        if !run.worktree_path.exists() {
            let reason = format!("{BLOCK_ERROR}: {WORKTREE_MISSING}");
            return self.block_directly(project, id, &reason, WORKTREE_MISSING);
        }
        if cfg.on_restart == OnRestart::Block {
            return self.block_restarted_checks(project, id);
        }
        if let Err(e) = self.exec(project, t, Some(run), vec![Effect::RunChecks]) {
            return self.fail(project, id, &e);
        }
        if under_review(t) {
            self.reconcile_reviewing(project, id, run);
        }
    }

    fn block_restarted_checks(&self, project: &str, id: u32) {
        self.block_directly(
            project,
            id,
            &format!("{BLOCK_ERROR}: hmux restarted during checks"),
            "hmux restarted during checks",
        );
    }

    /// Re-send an integrating epic's prompt to its live lead.
    fn retell_integrate(&self, project: &str, t: &Ticket, run: &Run) {
        let effect = Effect::Prompt("epic_integrate_prompt".into(), None);
        if let Err(e) = self.exec(project, t, Some(run), vec![effect]) {
            eventlog::log(format!(
                "reconcile {project}/T-{} re-tell failed: {e:#}",
                t.id
            ));
        }
    }

    /// Re-send a parked sub-task's hand-off to its epic's lead, if its tab is up.
    fn retell_lead(&self, project: &str, t: &Ticket, run: &Run) {
        let Some(parent) = t.parent_id else { return };
        let lead = self.with_db(|db| db.active_run(project, parent));
        let Ok(Some(lead)) = lead else { return };
        if !self.host().tab_alive(&lead.agent_id) {
            return;
        }
        let subtask = ("subtask".to_string(), format!("{} {}", t.label(), t.title));
        let effect = if t.sub_status.as_deref() == Some(SUB_CONFLICT) {
            Effect::TellLead {
                template: "epic_conflict_prompt".into(),
                vars: vec![
                    subtask,
                    ("paths".into(), "(see `git status` in your worktree)".into()),
                ],
            }
        } else {
            Effect::TellLead {
                template: "epic_ready_prompt".into(),
                vars: vec![subtask],
            }
        };
        if let Err(e) = self.exec(project, t, Some(run), vec![effect]) {
            eventlog::log(format!(
                "reconcile {project}/T-{} re-tell failed: {e:#}",
                t.id
            ));
        }
    }

    /// The worker that would have made the run died with hmux. Re-checked in
    /// one db transaction: only a ticket still InProgress with no run blocks.
    fn block_if_runless(&self, project: &str, id: u32) {
        let still = self.with_db(|db| {
            Ok::<_, anyhow::Error>(
                db.ticket(project, id)?
                    .is_some_and(|t| t.state == TicketState::InProgress)
                    && db.active_run(project, id)?.is_none(),
            )
        });
        if matches!(still, Ok(true)) {
            self.start_failed(
                project,
                id,
                &anyhow::anyhow!("hmux restarted before the ticket started"),
            );
        }
    }

    /// A merge found after a restart: the base's tip stands for its commit.
    fn record_base_tip(&self, project: &str, id: u32, cfg: &BoardConfig) {
        let repo = self
            .host()
            .project_dir(project)
            .and_then(|d| worktree::repo_root(&d));
        let (Some(repo), Some(base)) = (repo, cfg.base_branch.as_deref()) else {
            return;
        };
        let res = git::rev(&repo, &format!("refs/heads/{base}"))
            .and_then(|sha| self.with_db(|db| db.set_merge_sha(project, id, &sha)));
        if let Err(e) = res {
            eventlog::log(format!("record merge {project}/T-{id}: {e:#}"));
        }
    }

    /// True when the base branch already contains the run's branch tip.
    fn already_landed(&self, project: &str, run: &Run, cfg: &BoardConfig) -> bool {
        let repo = self
            .host()
            .project_dir(project)
            .and_then(|d| worktree::repo_root(&d));
        let (Some(repo), Some(base)) = (repo, cfg.base_branch.as_deref()) else {
            return false;
        };
        git::rev(&repo, &format!("refs/heads/{}", run.branch))
            .is_ok_and(|tip| git::contains(&repo, &format!("refs/heads/{base}"), &tip))
    }

    fn clear_sub_status(&self, project: &str, id: u32) {
        let now = self.host().now_ms();
        let res = self.with_db(|db| {
            let before = db.ticket(project, id)?;
            let after = db.transition(project, id, |t| {
                t.sub_status = None;
                t.updated_ms = now;
                Ok(vec![("restart".to_string(), json!({}))])
            })?;
            match &before {
                Some(before) => {
                    settle_direct(db, before, &after, (EndedBy::Hmux, "restarted"), now)
                }
                None => Ok(()),
            }
        });
        if let Err(e) = res {
            eventlog::log(format!("reconcile {project}/T-{id} clear failed: {e:#}"));
        }
    }

    fn restart_checks(&self, project: &str, id: u32, run: &Run, cfg: &BoardConfig) {
        if cfg.on_restart == OnRestart::Block {
            return self.block_restarted_checks(project, id);
        }
        let input = Input::Submit {
            summary: "Resubmitted after hmux restarted.".to_string(),
            has_commits: git::commits_past(&run.worktree_path, &run.base_sha).is_ok_and(|n| n > 0),
            dirty: git::is_dirty(&run.worktree_path),
        };
        if let Err(e) = self.apply(project, id, input) {
            self.fail(project, id, &e);
        }
    }

    fn restart_dead_tab(&self, project: &str, id: u32, run: &Run, cfg: &BoardConfig) {
        if cfg.on_restart == OnRestart::AutoResume && self.host().resume(&run.agent_id) {
            // Resuming only loads the conversation: what was cut off needs a word.
            // After a tmux death the revival gives it (`AcpRuntime::revive`).
            if !self.host().recovering() && self.host().has_lost(&run.agent_id) {
                if let Err(e) = self.apply(project, id, Input::WorkLost) {
                    self.fail(project, id, &e);
                }
            }
            return;
        }
        self.block_directly(
            project,
            id,
            &format!("{BLOCK_STOPPED}: hmux restarted; resume or reset"),
            "hmux restarted; tab not running",
        );
    }

    /// Remove worktrees under the project's worktree root that belong to a
    /// ticket branch whose ticket is back in Backlog or Done with no run.
    /// Never touches uncommitted work or commits the base does not have; a
    /// Done ticket's branch is kept when its run asked to keep it.
    fn sweep_orphans(&self, project: &str) {
        let _sched = lock(&self.inner.sched);
        let Some(repo) = self
            .host()
            .project_dir(project)
            .and_then(|d| worktree::repo_root(&d))
        else {
            return;
        };
        let Ok(cfg) = self.with_db(|db| config::load(db, project)) else {
            return;
        };
        let Ok(root) = self.worktree_root_for(project, &cfg).canonicalize() else {
            return;
        };
        for (path, branch) in listed_worktrees(&repo) {
            let under = path.canonicalize().is_ok_and(|p| p.starts_with(&root));
            let Some(id) = under
                .then(|| ticket_id_of_branch(&cfg.branch_template, &branch))
                .flatten()
            else {
                continue;
            };
            let looked = self.with_db(|db| {
                Ok::<_, anyhow::Error>((
                    db.ticket(project, id)?.map(|t| t.state),
                    db.active_run(project, id)?.is_some(),
                    db.last_run(project, id)?,
                ))
            });
            let (state, live, last) = match looked {
                Ok(x) => x,
                Err(e) => {
                    eventlog::log(format!("reconcile {project}/T-{id} sweep failed: {e:#}"));
                    continue;
                }
            };
            if live || !matches!(state, Some(TicketState::Backlog | TicketState::Done)) {
                continue;
            }
            let run_cfg = last
                .as_ref()
                .and_then(snapshot)
                .unwrap_or_else(|| cfg.clone());
            let Some(base) = run_cfg
                .base_branch
                .as_deref()
                .or(cfg.base_branch.as_deref())
            else {
                continue;
            };
            let landed = git::rev(&repo, &format!("refs/heads/{branch}"))
                .is_ok_and(|tip| git::contains(&repo, &format!("refs/heads/{base}"), &tip));
            if git::is_dirty(&path) || !landed {
                eventlog::log(format!(
                    "reconcile {project}/T-{id}: keeping worktree {} (uncommitted or unmerged work)",
                    path.display()
                ));
                continue;
            }
            eventlog::log(format!(
                "reconcile {project}/T-{id}: removing orphan worktree {}",
                path.display()
            ));
            let keep_branch = state == Some(TicketState::Done) && !run_cfg.delete_branch_on_merge;
            if keep_branch {
                worktree::remove_keep_branch(&repo, &path);
                continue;
            }
            worktree::remove(
                &repo,
                &AgentWorktree {
                    path,
                    branch,
                    base: String::new(),
                    subdir: PathBuf::new(),
                },
            );
        }
    }
}

/// (path, branch) of every worktree on a branch, from `git worktree list`.
fn listed_worktrees(repo: &Path) -> Vec<(PathBuf, String)> {
    let out = match worktree::git(repo, &["worktree", "list", "--porcelain"]) {
        Ok(o) => o,
        Err(e) => {
            eventlog::log(format!("reconcile: worktree list failed: {e:#}"));
            return Vec::new();
        }
    };
    let mut found = Vec::new();
    for block in out.split("\n\n") {
        let mut path = None;
        let mut branch = None;
        for line in block.lines() {
            if let Some(p) = line.strip_prefix("worktree ") {
                path = Some(PathBuf::from(p));
            } else if let Some(b) = line.strip_prefix("branch refs/heads/") {
                branch = Some(b.to_string());
            }
        }
        if let (Some(p), Some(b)) = (path, branch) {
            found.push((p, b));
        }
    }
    found
}

/// The ticket id in `branch` when it was made from `template`
/// (`prefix{{id}}rest`), else `None`.
fn ticket_id_of_branch(template: &str, branch: &str) -> Option<u32> {
    let (prefix, rest) = template.split_once("{{id}}")?;
    if prefix.contains("{{") {
        return None;
    }
    let after = branch.strip_prefix(prefix)?;
    let digits: String = after.chars().take_while(char::is_ascii_digit).collect();
    // The literal text up to the next placeholder must follow the id.
    let literal = rest.split("{{").next().unwrap_or_default();
    after[digits.len()..]
        .starts_with(literal)
        .then(|| digits.parse().ok())?
}

#[cfg(test)]
mod tests {
    use super::ticket_id_of_branch;

    #[test]
    fn branch_pattern_yields_the_ticket_id() {
        let t = "hmux/t-{{id}}-{{slug}}";
        assert_eq!(ticket_id_of_branch(t, "hmux/t-12-add-widget"), Some(12));
        assert_eq!(ticket_id_of_branch(t, "hmux/t-12-add-widget-2"), Some(12));
        assert_eq!(ticket_id_of_branch(t, "feature/other"), None);
        assert_eq!(ticket_id_of_branch(t, "hmux/t-x-y"), None);
        assert_eq!(ticket_id_of_branch(t, "hmux/t-7"), None);
    }
}
