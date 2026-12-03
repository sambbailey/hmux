//! Approve and the behind-base flow: the merge itself runs on a worker
//! thread; its outcome (and any re-run of the checks first) is fed back to
//! the state machine as inputs.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use anyhow::{anyhow, Result};

use super::config::{self, BoardConfig, RerunChecks};
use super::effects::vars;
use super::engine::{lock, snapshot, TicketEngine};
use super::git::{self, MergeError};
use super::machine::{busy, Input};
use super::prompt;
use super::{Run, Ticket, TicketState};
use crate::acp_runtime::worktree;
use crate::eventlog;

/// One lock per repository: merges into its base run one at a time.
fn repo_lock(repo: &Path) -> Arc<Mutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> = OnceLock::new();
    let mut map = lock(LOCKS.get_or_init(Mutex::default));
    map.entry(repo.to_path_buf()).or_default().clone()
}

/// What git says about a ticket's branch relative to its base.
pub(super) struct BranchFacts {
    pub lacks_base: bool,
    pub tip: String,
}

impl TicketEngine {
    /// Approve a Review ticket. A branch that lacks the base tip goes through
    /// the rebase flow instead; otherwise the merge starts (its pre-merge
    /// checks run on the worker, see `merge_run`).
    pub fn approve(&self, project: &str, id: u32) -> Result<Ticket> {
        let ticket = self
            .with_db(|db| db.ticket(project, id))?
            .ok_or_else(|| anyhow!("no ticket T-{id}"))?;
        if ticket.state == TicketState::Review && !busy(&ticket) {
            if let Some(f) = self.branch_facts(project, id) {
                if f.lacks_base {
                    return self.input(project, id, Input::BaseMoved);
                }
            }
        }
        self.input(project, id, Input::Approve)
    }

    /// The ticket's branch tip and whether it lacks its base's current tip.
    /// `None` when there is no run, repo or readable branch.
    pub(super) fn branch_facts(&self, project: &str, id: u32) -> Option<BranchFacts> {
        let (run, cfg) = self
            .with_db(|db| {
                let run = db.active_run(project, id)?;
                let cfg = match run.as_ref().and_then(snapshot) {
                    Some(c) => c,
                    None => config::load(db, project)?,
                };
                Ok::<_, anyhow::Error>((run, cfg))
            })
            .ok()?;
        let run = run?;
        let repo = self.repo_of(project)?;
        let base_tip =
            git::rev(&repo, &format!("refs/heads/{}", cfg.base_branch.as_ref()?)).ok()?;
        let branch_ref = format!("refs/heads/{}", run.branch);
        let tip = git::rev(&repo, &branch_ref).ok()?;
        Some(BranchFacts {
            lacks_base: !git::contains(&repo, &branch_ref, &base_tip),
            tip,
        })
    }

    fn repo_of(&self, project: &str) -> Option<std::path::PathBuf> {
        self.host()
            .project_dir(project)
            .and_then(|d| worktree::repo_root(&d))
    }

    /// Worker for `Effect::Merge`: re-run the checks when configured, merge,
    /// and report the outcome as `MergeOk` / `MergeFailed` / `ChecksFailed`.
    pub(super) fn merge_run(&self, project: &str, id: u32) -> Result<()> {
        let (ticket, run) = self.with_db(|db| {
            Ok::<_, anyhow::Error>((db.ticket(project, id)?, db.active_run(project, id)?))
        })?;
        let (Some(ticket), Some(run)) = (ticket, run) else {
            return Ok(());
        };
        let cfg = snapshot(&run).ok_or_else(|| anyhow!("run config snapshot unreadable"))?;
        let repo = self
            .repo_of(project)
            .ok_or_else(|| anyhow!("needs a git repo"))?;
        let base = cfg
            .base_branch
            .clone()
            .ok_or_else(|| anyhow!("no base branch"))?;
        if !cfg.check_command.trim().is_empty() && rerun_needed(&cfg, &run, &repo, &base) {
            let (passed, tail) = self.check_once(project, &run, &cfg)?;
            if !passed {
                return self
                    .apply(project, id, Input::ChecksFailed { output_tail: tail })
                    .map(|_| ());
            }
        }
        // One merge at a time per repo. Checks above ran outside the lock, so the
        // base may have moved since: look again before merging.
        let repo_guard = repo_lock(&repo);
        let _merging = lock(&repo_guard);
        let branch_ref = format!("refs/heads/{}", run.branch);
        let base_tip = git::rev(&repo, &format!("refs/heads/{base}"))?;
        if !git::contains(&repo, &branch_ref, &base_tip) {
            let moved = Input::MergeFailed {
                error: format!("{base} moved while merging; rebase needed"),
                conflict: false,
            };
            self.apply(project, id, moved)?;
            return self.apply(project, id, Input::BaseMoved).map(|_| ());
        }
        let msg = prompt::render(
            &cfg.merge_message_template,
            &vars(&ticket, Some(&run), &cfg, "", ""),
        );
        let input = match merge_retrying_dirty(&repo, &base, &run.branch, &cfg, &msg) {
            Ok(_) => Input::MergeOk,
            Err(MergeError::Dirty(p)) => Input::MergeFailed {
                error: format!("commit or stash in {} first", p.display()),
                conflict: false,
            },
            Err(e @ MergeError::Conflict(_)) => Input::MergeFailed {
                error: e.to_string(),
                conflict: true,
            },
            Err(MergeError::Other(error)) => Input::MergeFailed {
                error,
                conflict: false,
            },
        };
        self.apply(project, id, input).map(|_| ())
    }

    /// After a merge: every other in-flight ticket whose branch lacks the new
    /// base tip is told its base moved.
    pub(super) fn flag_behind_base_others(&self, project: &str, merged: u32, base: &str) {
        let Some(repo) = self.repo_of(project) else {
            return;
        };
        let Ok(base_tip) = git::rev(&repo, &format!("refs/heads/{base}")) else {
            return;
        };
        let tickets = match self.with_db(|db| db.tickets(project)) {
            Ok(t) => t,
            Err(e) => {
                eventlog::log(format!("flag behind base {project}: {e:#}"));
                return;
            }
        };
        for t in tickets.iter().filter(|t| {
            t.id != merged && matches!(t.state, TicketState::InProgress | TicketState::Review)
        }) {
            let Ok(Some(run)) = self.with_db(|db| db.active_run(project, t.id)) else {
                continue;
            };
            let branch_ref = format!("refs/heads/{}", run.branch);
            if git::contains(&repo, &branch_ref, &base_tip) {
                continue;
            }
            if let Err(e) = self.apply(project, t.id, Input::BaseMoved) {
                eventlog::log(format!("base moved on {project}/T-{}: {e:#}", t.id));
            }
        }
    }
}

/// A dirty base checkout is usually transient (another merge or an agent
/// mid-edit), so retry a few times before reporting it.
fn merge_retrying_dirty(
    repo: &Path,
    base: &str,
    branch: &str,
    cfg: &BoardConfig,
    msg: &str,
) -> Result<String, MergeError> {
    const ATTEMPTS: u32 = 6;
    const DELAY: std::time::Duration = if cfg!(test) {
        std::time::Duration::from_millis(5)
    } else {
        std::time::Duration::from_millis(1500)
    };
    let mut result = git::merge(repo, base, branch, cfg.merge_style, msg);
    for _ in 1..ATTEMPTS {
        if !matches!(result, Err(MergeError::Dirty(_))) {
            break;
        }
        std::thread::sleep(DELAY);
        result = git::merge(repo, base, branch, cfg.merge_style, msg);
    }
    result
}

fn rerun_needed(cfg: &BoardConfig, run: &Run, repo: &std::path::Path, base: &str) -> bool {
    match cfg.rerun_checks_before_merge {
        RerunChecks::Always => true,
        RerunChecks::Never => false,
        RerunChecks::WhenBaseMoved => {
            git::rev(repo, &format!("refs/heads/{base}")).map_or(true, |tip| tip != run.base_sha)
        }
    }
}
