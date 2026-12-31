//! Whether the board's own work on this machine needs it awake (see
//! `keep_awake::wanted`). Asked every few seconds: no git, no process and no
//! log line here.

use std::sync::atomic::Ordering;

use super::engine::{lock, TicketEngine};
use super::live_checks::ChecksState;
use crate::keep_awake::MAX_TURN_WAIT_MS;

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

    /// A worker that is not resting is checking, merging, catching up or starting a ticket.
    /// A check that has waited [`MAX_TURN_WAIT_MS`] for its turn no longer
    /// counts: a hung queue must not keep the computer awake for good.
    pub fn at_work(&self) -> bool {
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
}
