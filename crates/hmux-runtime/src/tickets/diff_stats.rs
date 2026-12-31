//! The size of each Review ticket's diff, measured in the background and kept
//! with its run, so listing a board never waits for git. A ticket that is
//! opened gets a fresh one (`commands::ticket_detail`).

use anyhow::Result;

use super::commands::{effective_base, project_repo};
use super::effects::WorkerGuard;
use super::engine::{lock, TicketEngine};
use super::git;
use crate::eventlog;

impl TicketEngine {
    /// Measure again, on a worker, the Review tickets whose branch has moved
    /// since they were last measured. The board is told only if one had. A
    /// call while the project is being measured makes that worker go once more.
    pub(super) fn refresh_diffs(&self, project: &str) {
        match self.with_db(|db| db.review_runs(project)) {
            Ok(runs) if runs.is_empty() => return,
            Ok(_) => {}
            Err(e) => return eventlog::log(format!("diffs of {project} not read: {e:#}")),
        }
        {
            let mut measuring = lock(&self.inner.measuring);
            if let Some(again) = measuring.get_mut(project) {
                *again = true;
                return;
            }
            measuring.insert(project.to_string(), false);
        }
        *lock(&self.inner.workers.0) += 1;
        let guard = WorkerGuard(self.clone());
        let name = project.to_string();
        let spawned = std::thread::Builder::new()
            .name("ticket-diffs".into())
            .spawn(move || {
                let eng = &guard.0;
                loop {
                    match eng.measure_diffs(&name) {
                        Ok(true) => eng.host().board_changed(&name),
                        Ok(false) => {}
                        Err(e) => eventlog::log(format!("diffs of {name} not measured: {e:#}")),
                    }
                    let mut measuring = lock(&eng.inner.measuring);
                    match measuring.get_mut(&name) {
                        Some(again) if *again => *again = false,
                        _ => {
                            measuring.remove(&name);
                            break;
                        }
                    }
                }
            });
        // The guard went with the closure, so the worker count is right already.
        if let Err(e) = spawned {
            lock(&self.inner.measuring).remove(project);
            eventlog::log(format!("cannot start the diff worker: {e}"));
        }
    }

    /// Whether any stored diff changed.
    fn measure_diffs(&self, project: &str) -> Result<bool> {
        let Some(repo) = project_repo(self, project) else {
            return Ok(false);
        };
        let mut changed = false;
        for run in self.with_db(|db| db.review_runs(project))? {
            // The branch can be gone already (a merge cleaning up).
            let Ok(tip) = git::rev(&repo, &run.branch) else {
                continue;
            };
            let old = self.with_db(|db| db.run_diff(run.id))?;
            if old.as_ref().is_some_and(|(sha, _)| *sha == tip) {
                continue;
            }
            let Ok((f, a, d)) = git::diff_stat(&repo, &effective_base(&repo, &run), &tip) else {
                continue;
            };
            let stat = [f, a, d];
            self.with_db(|db| db.set_run_diff(run.id, &tip, stat))?;
            changed |= old.is_none_or(|(_, was)| was != stat);
        }
        Ok(changed)
    }
}
