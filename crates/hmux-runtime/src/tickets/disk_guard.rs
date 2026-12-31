//! The disk guard: while the volume with a project's worktrees is low on
//! space, nothing new starts by itself (tickets, reviewers, planners, plan
//! checks, Proof, full checks). Work already running goes on. Once there is
//! room again the board starts by itself. It only waits and tells: it never
//! deletes anything. The levels are in `hmux_core::disk`.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use hmux_core::disk::{self, Limits};

use super::config;
use super::engine::{lock, TicketEngine};
use crate::eventlog;

/// A full-disk failure keeps the volume low at least this long, even when
/// free space looks fine: the failing write may have been bigger than what
/// is free.
pub(super) const FULL_HOLD_MS: u64 = 5 * 60 * 1000;

/// A volume that is low.
#[derive(Debug, Clone, Default)]
pub(super) struct DiskLow {
    /// When a write last failed on it for want of space.
    full_ms: Option<u64>,
}

/// The volumes now low, by worktree root.
pub(super) type DiskMap = HashMap<PathBuf, DiskLow>;

/// What `disk_tick` acts on, by project. Any caller of `disk_low` may be the
/// first to see a volume get low or come back, so the tick never compares
/// [`DiskMap`] before and after its own reads: it would miss a change seen
/// first by someone else.
#[derive(Debug, Default)]
pub(super) struct DiskSeen {
    /// Projects seen low since the tick last scheduled them. The tick takes
    /// a project out, and schedules it, once its volume has room again.
    held: HashSet<String>,
    /// Projects the board was told are low.
    told: HashSet<String>,
}

impl TicketEngine {
    /// Where `project`'s worktrees go; its volume is the one watched.
    fn disk_root(&self, project: &str) -> PathBuf {
        match self.with_db(|db| config::load(db, project)) {
            Ok(cfg) => self.worktree_root_for(project, &cfg),
            Err(_) => self.host().worktree_root(project),
        }
    }

    /// Whether `project`'s worktree volume is low now. Reads free space and
    /// updates what the engine knows; the first volume to get low alerts the
    /// owner.
    pub(super) fn disk_low(&self, project: &str) -> bool {
        let root = self.disk_root(project);
        let free = self.host().free_bytes(&root);
        let limits = self.host().disk_limits();
        let now = self.host().now_ms();
        let (low, alert) = {
            let mut map = lock(&self.inner.disk);
            let was = map.get(&root).cloned();
            let held = was
                .as_ref()
                .and_then(|d| d.full_ms)
                .is_some_and(|t| now.saturating_sub(t) < FULL_HOLD_MS);
            let low = held || limits.low(free, was.is_some());
            let alert = match (low, was.is_some()) {
                (true, false) => {
                    let first = map.is_empty();
                    map.insert(root.clone(), DiskLow::default());
                    first
                }
                (false, true) => {
                    map.remove(&root);
                    false
                }
                _ => false,
            };
            if low != was.is_some() {
                let free = free.map_or("unknown".into(), |f| format!("{} GB", disk::gb(f)));
                eventlog::log(if low {
                    format!(
                        "disk low at {}: {free} free; new tickets wait",
                        root.display()
                    )
                } else {
                    format!("disk space back at {}: {free} free", root.display())
                });
            }
            (low, alert)
        };
        if low {
            lock(&self.inner.disk_seen).held.insert(project.to_string());
        }
        if alert {
            self.alert_disk(free, limits);
        }
        low
    }

    /// Whether free space on `project`'s volume is below the stop level now.
    pub(super) fn disk_below_stop(&self, project: &str) -> bool {
        let root = self.disk_root(project);
        self.host()
            .disk_limits()
            .low(self.host().free_bytes(&root), false)
    }

    /// What the engine last knew of `project`'s volume, without reading it.
    pub(super) fn disk_low_now(&self, project: &str) -> bool {
        let root = self.disk_root(project);
        lock(&self.inner.disk).contains_key(&root)
    }

    /// A write on `project`'s volume failed for want of space: it is low now,
    /// and for at least [`FULL_HOLD_MS`].
    pub(super) fn disk_was_full(&self, project: &str) {
        let root = self.disk_root(project);
        let now = self.host().now_ms();
        let first = {
            let mut map = lock(&self.inner.disk);
            let first = map.is_empty();
            let was = map.insert(root.clone(), DiskLow { full_ms: Some(now) });
            if was.is_none() {
                eventlog::log(format!("disk full at {}: new tickets wait", root.display()));
            }
            first && was.is_none()
        };
        lock(&self.inner.disk_seen).held.insert(project.to_string());
        if first {
            let free = self.host().free_bytes(&root);
            self.alert_disk(free, self.host().disk_limits());
        }
    }

    fn alert_disk(&self, free: Option<u64>, limits: Limits) {
        let now = match free {
            Some(f) => format!("{} GB free.", disk::gb(f)),
            None => "The disk is full.".into(),
        };
        self.host().alert_owner(
            "Disk almost full: tickets wait".into(),
            format!(
                "{now} New tickets, reviews and checks start by themselves at {} GB. \
                 Work already running goes on.",
                disk::gb(limits.go)
            ),
        );
    }

    /// Called every few seconds: a project seen low (by anyone) whose volume
    /// has room again is scheduled; one that is low and the board was not
    /// told of yet tells the board, which shows what waits.
    pub fn disk_tick(&self) {
        if self.host().quiet() {
            return;
        }
        self.retry_start_failed();
        let projects = match self.with_db(|db| db.projects()) {
            Ok(p) => p,
            Err(e) => {
                eventlog::log(format!("disk check failed: {e:#}"));
                return;
            }
        };
        for p in &projects {
            let low = self.disk_low(p);
            let (tell, back) = {
                let mut seen = lock(&self.inner.disk_seen);
                if low {
                    (seen.told.insert(p.clone()), false)
                } else {
                    seen.told.remove(p);
                    (false, seen.held.remove(p))
                }
            };
            // Neither lock is held here: `after` takes the scheduler's.
            if back {
                self.after(p);
            } else if tell {
                self.host().board_changed(p);
            }
        }
    }
}
