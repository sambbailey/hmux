//! Unattended tickets try again before they stop for the owner: how many
//! times each kind of stop is retried in one run.

use serde::{Deserialize, Serialize};

use super::stops::StopKind;

/// Retries used so far in a run, by kind of stop.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Recoveries {
    pub stopped: u8,
    pub tab: u8,
    pub checks: u8,
    pub review: u8,
    pub reviewer: u8,
    pub proof: u8,
    pub prover: u8,
    pub merge: u8,
}

/// What a permission prompt nobody answers is told when unattended.
pub const NOBODY_HERE: &str =
    "Nobody is here to allow this. Find another way, or call ticket_ask with a level.";

impl Recoveries {
    fn slot(&mut self, kind: StopKind) -> Option<(&mut u8, u8)> {
        Some(match kind {
            StopKind::Stopped => (&mut self.stopped, 1),
            StopKind::TabExited => (&mut self.tab, 2),
            StopKind::Checks => (&mut self.checks, 1),
            StopKind::ReviewRounds => (&mut self.review, 1),
            StopKind::ReviewerFailed => (&mut self.reviewer, 1),
            StopKind::ProofRounds => (&mut self.proof, 1),
            StopKind::ProofFailed => (&mut self.prover, 1),
            StopKind::MergeFailed => (&mut self.merge, 3),
            _ => return None,
        })
    }

    /// Use one retry of `kind`; its number, or `None` when none are left.
    pub fn take(&mut self, kind: StopKind) -> Option<u8> {
        let (used, limit) = self.slot(kind)?;
        (*used < limit).then(|| {
            *used += 1;
            *used
        })
    }
}

/// True when a stop of `kind` may still be retried.
pub fn allow(kind: StopKind, used: &Recoveries) -> bool {
    let mut copy = *used;
    copy.take(kind).is_some()
}
