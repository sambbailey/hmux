//! Whether the board's own work on this machine needs it awake (see
//! `keep_awake::wanted`). Asked every few seconds: no git, no process and no
//! log line here.

use super::engine::{lock, TicketEngine};
use super::live_checks::ChecksState;
use crate::keep_awake::MAX_TURN_WAIT_MS;

impl TicketEngine {
    /// A worker is checking, merging, catching up or starting a ticket.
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
        workers > stale
    }
}
