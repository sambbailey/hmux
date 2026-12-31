//! Whether the board's own work on this machine needs it awake (see
//! `keep_awake::wanted`). Asked every few seconds: no git, no process and no
//! log line here.

use std::sync::atomic::Ordering;

use super::engine::{lock, running_tasks, Queue, TicketEngine};
use super::live_checks::ChecksState;
use super::machine;
use crate::keep_awake::{MAX_LIMIT_WAIT_MS, MAX_TURN_WAIT_MS};

/// Held by a worker while it only waits, such as a merge kept out by
/// uncommitted edits or a git lock: it does not count as work meanwhile.
pub(super) struct Resting(TicketEngine);

impl Drop for Resting {
    fn drop(&mut self) {
        self.0.inner.resting.fetch_sub(1, Ordering::SeqCst);
    }
}

impl TicketEngine {
    /// This worker only waits until the guard is dropped.
    pub(super) fn rest(&self) -> Resting {
        self.inner.resting.fetch_add(1, Ordering::SeqCst);
        Resting(self.clone())
    }

    /// A worker that is not resting is checking, merging, catching up or
    /// starting a ticket, or a ticket would start by itself but for a usage
    /// limit that lifts within [`MAX_LIMIT_WAIT_MS`]. A check that has waited
    /// [`MAX_TURN_WAIT_MS`] for its turn no longer counts: a hung queue must
    /// not keep the computer awake for good.
    pub fn at_work(&self) -> bool {
        self.workers_at_work() || self.start_held()
    }

    fn workers_at_work(&self) -> bool {
        let now = self.host().now_ms();
        let workers = *lock(&self.inner.workers.0);
        // One lock at a time: each check entry belongs to one worker.
        let stale = self
            .check_entries(None)
            .iter()
            .filter(|e| {
                e.checks.state == ChecksState::Waiting
                    && now.saturating_sub(e.checks.since_ms) >= MAX_TURN_WAIT_MS
            })
            .count();
        let resting = self.inner.resting.load(Ordering::SeqCst);
        workers.saturating_sub(resting) > stale
    }

    /// A ticket has a free slot and only a short usage limit holds it back.
    /// Without a limit the scheduler starts it at once, so nothing is left to
    /// count. Reads, never changes: no `held_by_limit`, no `slot_waits`.
    fn start_held(&self) -> bool {
        let host = self.host();
        if host.quiet() {
            return false;
        }
        let Some(until) = host.limited_until() else {
            return false;
        };
        if until.saturating_mul(1000) > host.now_ms().saturating_add(MAX_LIMIT_WAIT_MS) {
            return false;
        }
        let Ok(projects) = self.with_db(|db| db.projects()) else {
            return false;
        };
        projects
            .iter()
            .filter(|p| host.project_dir(p).is_some())
            .any(|p| self.queue(p).is_ok_and(|q| self.would_start(p, &q)))
    }

    /// Whether the scheduler would start one of `q`'s tickets now, were there
    /// no limit.
    fn would_start(&self, project: &str, q: &Queue) -> bool {
        let running = running_tasks(&q.tickets);
        let resumes = running < q.cfg.max_concurrent as usize
            && q.tickets
                .iter()
                .filter(|t| machine::waiting_for_slot(t))
                .any(|t| {
                    !t.parent_id
                        .is_some_and(|pid| self.is_resetting(project, pid))
                        && self
                            .slot_wait(project, t.id)
                            .is_ok_and(|w| q.held.is_none_or(|at| w.since_ms > at))
                });
        if resumes {
            return true;
        }
        let open_epics = q.tickets.iter().filter(|t| super::is_open_epic(t)).count();
        q.cfg.auto_start
            && q.tickets
                .iter()
                .any(|t| self.may_start(q, t) && self.has_room(q, t, running, open_epics))
    }
}
