//! The reviewer agent's runtime side: slots, the read-only tab, its
//! lifecycle events and restart reconcile. The verdicts themselves are
//! machine inputs (`ReviewPass`, `ReviewSendBack`, `ReviewerFailed`); the
//! `review_*` tools that feed them live in `tools.rs`.

use anyhow::{anyhow, Result};

use super::config;
use super::effects::{template, vars};
use super::engine::{lock, snapshot, AgentEvent, TicketEngine};
use super::machine::{checks_pending, under_review, Input};
use super::prompt;
use super::{Run, TicketKind};
use crate::eventlog;

/// `review_agent_id` of a reviewer slot that is claimed but whose tab is not
/// created yet. Never a real tab id.
pub(super) const STARTING: &str = "starting";

impl TicketEngine {
    /// Start reviewer tabs for tickets that wait in `reviewing`, while fewer
    /// than `reviewer_max_concurrent` reviewers hold a slot. A ticket without
    /// a slot stays `reviewing` (queued) until one frees up.
    pub(super) fn schedule_reviewers(&self, project: &str) {
        if self.host().quiet() || self.held_by_limit() || self.disk_low(project) {
            return;
        }
        let claimed = self.claim_reviewer_slots(project);
        match claimed {
            Ok(ids) => {
                for id in ids {
                    let p = project.to_string();
                    let spawned = {
                        let _g = lock(&self.inner.rsched);
                        self.spawn_worker(project, id, move |eng| eng.start_reviewer(&p, id))
                    };
                    if let Err(e) = spawned {
                        eventlog::log(format!("reviewer start {project}/T-{id} failed: {e:#}"));
                        self.reviewer_failed(project, id, &format!("{e:#}"));
                    }
                }
            }
            Err(e) => eventlog::log(format!("schedule reviewers {project} failed: {e:#}")),
        }
    }

    /// Give free reviewer slots to queued tickets; returns the tickets that
    /// got one.
    fn claim_reviewer_slots(&self, project: &str) -> Result<Vec<u32>> {
        let _g = lock(&self.inner.rsched);
        // After a stop of everything, a review of work from before it waits too.
        let held = self.host().holds_project(project).is_some();
        self.with_db(|db| {
            let cap = config::load(db, project)?
                .resolved()
                .reviewer_max_concurrent as usize;
            let runs = db.reviewing_runs(project)?;
            let live = runs.iter().filter(|r| r.review_agent_id.is_some()).count();
            let free = cap.saturating_sub(live);
            let mut claimed = Vec::new();
            for r in runs
                .iter()
                .filter(|r| r.review_agent_id.is_none())
                .filter(|r| !held || !self.host().holds_agent(&r.agent_id))
                .take(free)
            {
                db.set_review_agent(project, r.ticket_id, Some(STARTING))?;
                claimed.push(r.ticket_id);
            }
            Ok(claimed)
        })
    }

    /// Worker: reviewer tab, run record, review prompt. Any failure fails the
    /// review (the ticket stays in Review for the owner) instead of blocking.
    pub(super) fn start_reviewer(&self, project: &str, id: u32) -> Result<()> {
        let (ticket, run, summary, events, subs, raised) = self.with_db(|db| {
            let t = db
                .ticket(project, id)?
                .ok_or_else(|| anyhow!("no ticket T-{id}"))?;
            let r = db.active_run(project, id)?;
            let events = db.events(project, id)?;
            let summary = events
                .iter()
                .rev()
                .find(|e| e.kind == "submit")
                .and_then(|e| e.payload["summary"].as_str().map(String::from))
                .unwrap_or_default();
            // An epic is reviewed with what its sub-tasks did: their steps as
            // they stand, and the events of each one's last run.
            let mut subs = Vec::new();
            if t.kind == TicketKind::Epic {
                for k in db.children(project, id)? {
                    let evs = db.events(project, k.id)?;
                    subs.push((k, evs));
                }
            }
            let raised = prompt::raised_earlier_block(id, &db.tickets(project)?);
            Ok::<_, anyhow::Error>((t, r, summary, events, subs, raised))
        })?;
        let Some(run) = run.filter(|_| under_review(&ticket)) else {
            // The ticket moved on while the slot was claimed.
            self.with_db(|db| db.set_review_agent(project, id, None))?;
            return Ok(());
        };
        let Some(cfg) = snapshot(&run) else {
            self.reviewer_failed(project, id, "run config snapshot unreadable");
            return Ok(());
        };
        let cwd = self.run_cwd(project, &run);
        let name = format!("{} review", ticket.label());
        let agent = match self
            .host()
            .create_reviewer_tab(project, &name, &cwd, &cfg, &run.agent_id)
        {
            Ok(a) => a,
            Err(e) => {
                self.reviewer_failed(project, id, &format!("cannot start the reviewer: {e:#}"));
                return Ok(());
            }
        };
        // The tab's adapter starts on its first prompt: record its id first so
        // `session/new` offers it the `review` tools and nothing else.
        let kept = self.with_db(|db| {
            // The claim is gone after a stop, and a quick resubmit claims
            // again: only one of the two tabs stays.
            let claimed = db
                .active_run(project, id)?
                .is_some_and(|r| r.review_agent_id.as_deref() == Some(STARTING));
            let still = claimed && db.ticket(project, id)?.is_some_and(|t| under_review(&t));
            if still {
                db.set_review_agent(project, id, Some(&agent))?;
            }
            Ok::<_, anyhow::Error>(still)
        })?;
        if !kept {
            self.host().archive_tab(&agent);
            return Ok(());
        }
        let mut v = self.with_epic_vars(&ticket, vars(&ticket, Some(&run), &cfg, &summary, ""));
        let tpl = template(&cfg, "reviewer_prompt")?;
        let plan = ticket.plan_approved_ms.map(|_| {
            if ticket.kind != TicketKind::Epic {
                return prompt::review_plan_block(&ticket.plan);
            }
            let steps: Vec<_> = subs
                .iter()
                .filter(|(k, _)| !k.plan.is_empty())
                .map(|(k, _)| (k.label(), k.plan.clone()))
                .collect();
            prompt::epic_review_plan_block(&ticket.plan, &steps)
        });
        if let Some(block) = &plan {
            v.extra.push(("plan_block".into(), block.clone()));
        }
        let mut text = prompt::render_scoped(tpl, &v);
        // A saved template from before plans has no `{{plan_block}}` slot.
        if let Some(block) = plan.filter(|_| !tpl.contains("{{plan_block}}")) {
            text = format!("{}\n{}", text.trim_end(), block);
        }
        let is_sub = ticket.parent_id.is_some();
        if let Some(block) =
            prompt::review_decisions_block(&events, run.id, ticket.plan_approved_ms, is_sub)
        {
            text.push_str(&block);
        }
        for (k, evs) in &subs {
            let Some(last_run) = evs.iter().filter_map(|e| e.run_id).max() else {
                continue;
            };
            if let Some(block) =
                prompt::review_decisions_block(evs, last_run, k.plan_approved_ms, true)
            {
                text.push_str(&format!("\nFrom {}:\n{}", k.label(), block.trim_start()));
            }
        }
        if ticket.kind == TicketKind::Epic {
            text.push_str("\nThis is the whole epic: all sub-tasks are merged here; check they work together. Call `epic_overview` for the plan.\n");
        }
        if let Some(block) = raised {
            text.push_str(&block);
        }
        text = format!(
            "{}\n\n{}",
            text.trim_end(),
            prompt::full_run_note(prompt::TestRunner::Reviewer, &cfg.check_command)
        );
        if let Err(e) = self.host().prompt(&agent, &text, &[]) {
            self.reviewer_failed(project, id, &format!("cannot prompt the reviewer: {e:#}"));
        }
        Ok(())
    }

    /// Release the ticket's reviewer slot and take its tab down. The id is
    /// cleared first, so the tab's own exit event no longer maps to the
    /// ticket. The tab goes on a worker: the caller may be the reviewer's own
    /// tool call.
    pub(super) fn stop_reviewer(&self, project: &str, id: u32) {
        let agent = self.with_db(|db| {
            let a = db.active_run(project, id)?.and_then(|r| r.review_agent_id);
            if a.is_some() {
                db.set_review_agent(project, id, None)?;
            }
            Ok::<_, anyhow::Error>(a)
        });
        let agent = match agent {
            Ok(Some(a)) if a != STARTING => a,
            Ok(_) => return,
            Err(e) => {
                eventlog::log(format!("stop reviewer {project}/T-{id} failed: {e:#}"));
                return;
            }
        };
        lock(&self.inner.perms).1.remove(&agent);
        let spawned = self.spawn_worker(project, id, move |eng| {
            eng.host().archive_tab(&agent);
            Ok(())
        });
        if let Err(e) = spawned {
            eventlog::log(format!("stop reviewer {project}/T-{id} failed: {e:#}"));
        }
    }

    /// Feed `ReviewerFailed`; a ticket not under review ignores it.
    pub(super) fn reviewer_failed(&self, project: &str, id: u32, error: &str) {
        // A stop of everything blocks a ticket whose checks are going.
        if self.host().quiet() {
            let ticket = self.with_db(|db| db.ticket(project, id));
            if ticket.ok().flatten().is_some_and(|t| checks_pending(&t)) {
                return;
            }
        }
        let input = Input::ReviewerFailed {
            error: error.to_string(),
        };
        if let Err(e) = self.input(project, id, input) {
            eventlog::log(format!("reviewer failed on {project}/T-{id}: {e:#}"));
        }
    }

    /// An event from a reviewer tab (any other agent is ignored).
    pub(super) fn on_reviewer_event(&self, agent_id: &str, ev: AgentEvent) {
        let run = match self.with_db(|db| db.run_by_review_agent(agent_id)) {
            Ok(Some(r)) => r,
            Ok(None) => return,
            Err(e) => {
                eventlog::log(format!("reviewer event lookup {agent_id} failed: {e:#}"));
                return;
            }
        };
        let (project, id) = (run.project_id.clone(), run.ticket_id);
        let error = match ev {
            AgentEvent::WorkLost => {
                return self.tell_lost(agent_id, "Finish the review and give your verdict.")
            }
            AgentEvent::PermissionOpened => {
                // A prompt nobody answers must not leave the ticket reviewing.
                let cfg = snapshot(&run).unwrap_or_default();
                let stale = Input::ReviewerFailed {
                    error: "the reviewer is waiting on a permission prompt".into(),
                };
                self.arm_timer(agent_id, &run, &cfg, Some(stale));
                return;
            }
            AgentEvent::PermissionClosed => {
                lock(&self.inner.perms).1.remove(agent_id);
                return;
            }
            // The verdict tool call lands before the turn ends.
            AgentEvent::TurnEnded => "the reviewer finished without a verdict".to_string(),
            AgentEvent::OwnerStopped => "the reviewer was stopped".to_string(),
            AgentEvent::Exited { error } => {
                lock(&self.inner.perms).1.remove(agent_id);
                error.unwrap_or_else(|| "the reviewer tab exited".to_string())
            }
        };
        self.reviewer_failed(&project, id, &error);
    }

    /// Restart: a ticket left `reviewing` has no running reviewer unless its
    /// tab is still connected. Fail the review (owner decides) otherwise.
    pub(super) fn reconcile_reviewing(&self, project: &str, id: u32, run: &Run) {
        let live = run.review_agent_id.as_deref().is_some_and(|a| {
            let h = self.host();
            a != STARTING && (h.tab_alive(a) || (h.recovering() && h.resume(a)))
        });
        if !live {
            self.reviewer_failed(project, id, "hmux restarted during the review");
        }
    }
}
