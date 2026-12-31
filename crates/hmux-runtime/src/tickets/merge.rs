//! Approve and the behind-base flow: the merge itself runs on a worker
//! thread; its outcome (and any re-run of the checks first) is fed back to
//! the state machine as inputs.
//!
//! A branch that lacks the base tip is caught up by the board, not the
//! agent: when the base moves, `git merge-tree` tells whether the branch
//! still merges cleanly (only a real conflict is flagged). On approve a clean
//! branch gets the base merged into it in its worktree, the checks run on the
//! combined code, and it lands. Only a conflict goes back to the agent.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use anyhow::{anyhow, Result};
use serde_json::json;

use super::awake::Resting;
use super::checks;
use super::commands::effective_base;
use super::config::{self, MergerFor, RerunChecks};
use super::effects::vars;
use super::engine::{lock, snapshot, TicketEngine};
use super::git::{self, CatchUp, MergeError, WorktreeMerge};
use super::machine::{ConflictWith, Input, SUB_MERGING};
use super::merge_turn;
use super::prompt;
use super::proof_agent::ReplayAfter;
use super::stops::StopKind;
use super::{Run, Ticket, TicketState};
use crate::acp_runtime::worktree;
use crate::eventlog;

/// One lock per repository: merges into its base run one at a time.
pub(crate) fn repo_lock(repo: &Path) -> Arc<Mutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> = OnceLock::new();
    let mut map = lock(LOCKS.get_or_init(Mutex::default));
    map.entry(repo.to_path_buf()).or_default().clone()
}

/// What git says about a ticket's branch relative to its base.
pub(super) struct BranchFacts {
    pub lacks_base: bool,
    pub tip: String,
    /// Paths that conflict with the base (empty when it merges cleanly).
    pub conflicts: Vec<String>,
    /// `(files, added, deleted)` of the ticket's own work.
    pub diff: Option<(u32, u32, u32)>,
}

/// How many times a merge catches up with a base that keeps moving before it
/// gives up, or, unattended, takes right of way (see `merge_turn`).
const CATCH_UP_TRIES: u32 = 3;

/// The repo's own answer to whether a moved base needs the checks again,
/// relative to the run's folder (see `recheck_skip`).
const RECHECK: &str = ".hmux/recheck-needed";
const RECHECK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// A top-level merge blocked by the base checkout's uncommitted changes
/// retries this often until it can merge or the owner acts.
#[cfg(not(test))]
const DIRTY_WAIT: std::time::Duration = std::time::Duration::from_secs(30);
#[cfg(test)]
const DIRTY_WAIT: std::time::Duration = std::time::Duration::from_millis(20);
/// A merge waiting this long alerts the owner.
const WAIT_ALERT_MS: u64 = 15 * 60 * 1000;

/// A merge kept waiting by a git lock file this long alerts the owner.
const LOCK_ALERT_MS: u64 = 15 * 60 * 1000;

/// Since when a merge worker has been kept out by a lock, and whether it said
/// so. A catch-up (the branch's worktree) and the merge (the base's checkout)
/// are timed apart: one getting through ends only its own wait.
#[derive(Default)]
struct LockWait {
    catch_up_since_ms: Option<u64>,
    merge_since_ms: Option<u64>,
    alerted: bool,
    /// Held from the first wait on: the computer may sleep meanwhile. Kept
    /// through the tries that only fail again, each a moment of `merging`;
    /// dropped when a try has real work to do (see `merge_run`).
    rest: Option<Resting>,
}

/// Which of the two met the lock.
#[derive(Clone, Copy)]
enum LockedAt {
    CatchUp,
    Merge,
}

/// Result of one catch-up attempt in `merge_run`.
enum CatchUpStep {
    /// The branch already contains the base tip.
    UpToDate,
    /// The board merged the base into the branch.
    Merged,
    /// Handed back to the state machine (conflict or worktree not clean).
    Stopped,
    /// Nothing to do but try again later.
    Waiting(String),
    /// A lock file kept the merge out of the worktree.
    Locked(PathBuf),
}

impl TicketEngine {
    /// Approve a Review ticket: the merge worker catches the branch up with
    /// its base first when needed (see `merge_run`).
    pub fn approve(&self, project: &str, id: u32) -> Result<Ticket> {
        self.input(project, id, Input::Approve)
    }

    /// The ticket's branch tip, whether it lacks its base's current tip and,
    /// if so, what would conflict. `None` when there is no run, repo or
    /// readable branch.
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
        let lacks_base = !git::contains(&repo, &branch_ref, &base_tip);
        let conflicts = if lacks_base {
            conflicts_logged(&repo, &base_tip, &branch_ref, project, id)
        } else {
            Vec::new()
        };
        // A size that can't be read is left out; it never stops the submit.
        let diff = git::diff_stat(&repo, &effective_base(&repo, &run), &tip).ok();
        Some(BranchFacts {
            diff,
            lacks_base,
            tip,
            conflicts,
        })
    }

    pub(super) fn repo_of(&self, project: &str) -> Option<std::path::PathBuf> {
        self.host()
            .project_dir(project)
            .and_then(|d| worktree::repo_root(&d))
    }

    /// Whether `tip` must be checked before it merges: not when it is what the
    /// checks passed on, or that plus catch-up merges the repo says cannot
    /// matter. A skip is judged against the checked commit, so skips never add
    /// up to something unchecked. It goes in the history once per `tip`.
    fn needs_recheck(
        &self,
        project: &str,
        run: &Run,
        repo: &Path,
        base: &str,
        tip: &str,
        noted: &mut Option<String>,
    ) -> Result<bool> {
        let Some(checked) = self.with_db(|db| db.checked_sha(run.id))? else {
            return Ok(true);
        };
        if checked == tip {
            return Ok(false);
        }
        let base_ref = format!("refs/heads/{base}");
        if !git::only_catch_ups_since(repo, tip, &checked, &base_ref) {
            return Ok(true);
        }
        let base_tip = git::rev(repo, &base_ref)?;
        let cwd = self.run_cwd(project, run);
        let Some(reason) = recheck_skip(&cwd, &checked, &base_tip) else {
            return Ok(true);
        };
        if noted.as_deref() != Some(tip) {
            let payload = json!({ "reason": reason });
            let now = self.host().now_ms();
            self.with_db(|db| {
                db.add_event(project, run.ticket_id, "checks_skipped", &payload, now)
            })?;
            *noted = Some(tip.to_string());
        }
        Ok(false)
    }

    /// Id of the ticket's newest `approve` event.
    fn latest_approve(&self, project: &str, id: u32) -> Result<Option<i64>> {
        Ok(self
            .with_db(|db| db.events(project, id))?
            .into_iter()
            .rev()
            .find(|e| e.kind == "approve")
            .map(|e| e.id))
    }

    /// The owner approved since the last submit, so nothing waits on Proof.
    fn owner_approved(&self, project: &str, id: u32) -> Result<bool> {
        let events = self.with_db(|db| db.events(project, id))?;
        let newest = events
            .iter()
            .rev()
            .find(|e| e.kind == "approve" || e.kind == "submit");
        Ok(newest.is_some_and(|e| e.kind == "approve"))
    }

    /// Worker for `Effect::Merge`: catch the branch up with its base, re-run
    /// the checks when configured, merge, and report the outcome as
    /// `MergeOk` / `MergeFailed` / `ChecksFailed`.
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
        if ticket.parent_id.is_some() {
            return self.merge_subtask(project, &ticket, &run, &repo, &cfg);
        }
        let branch_ref = format!("refs/heads/{}", run.branch);
        let Some(mut tip) = self.submitted_tip(project, id, &run, &repo, &cfg)? else {
            return Ok(());
        };
        // With Proof on, the board lands only what Proof passed, or that plus
        // a clean catch-up it replayed. An owner's approve stands on its own.
        let gated = cfg.proof_enabled && !self.owner_approved(project, id)?;
        let mut proved = run.proved_sha.clone();
        if gated {
            let base_ref = format!("refs/heads/{base}");
            let covered = proved
                .as_deref()
                .is_some_and(|p| p == tip || git::is_catch_up_of(&repo, &tip, p, &base_ref));
            if !covered {
                return self.refuse_changed(project, id, &run, &cfg, &tip);
            }
        }
        let has_checks = !cfg.check_command.trim().is_empty();
        let mut caught_up = false;
        // This worker's identity: the Approve that started it (see the wait below).
        let my_approve = self.latest_approve(project, id)?;
        // Passes so far (a pass after the first only re-checks changed code)
        // and catch-ups lost to a moving base.
        let (mut pass, mut catch_ups) = (0u32, 0u32);
        let mut alerted = false;
        // The tip whose skipped recheck is already in the history: a merge
        // waiting on the base checkout loops over it again and again.
        let mut noted = None;
        let mut locks = LockWait::default();
        // Given up by every way out, and while waiting on the owner's checkout
        // or a lock file, so a place never holds up others for good.
        let mut turn: Option<merge_turn::Turn> = None;
        loop {
            let attempt = pass;
            pass += 1;
            let merged_now = match self.catch_up(project, id, &run, &repo, &base, &cfg)? {
                CatchUpStep::UpToDate => false,
                CatchUpStep::Merged => true,
                CatchUpStep::Stopped => return Ok(()),
                CatchUpStep::Waiting(error) => {
                    turn = None;
                    self.apply(
                        project,
                        id,
                        Input::MergeWaiting {
                            error,
                            alert: false,
                        },
                    )?;
                    if !self.wait_and_resume(project, id, my_approve, &mut locks)? {
                        return Ok(());
                    }
                    continue;
                }
                CatchUpStep::Locked(lock) => {
                    // Nothing was checked: this pass does not count.
                    pass = attempt;
                    let at = LockedAt::CatchUp;
                    turn = None;
                    if !self.wait_on_lock(&ticket, &run, &lock, at, &mut locks, my_approve)? {
                        return Ok(());
                    }
                    continue;
                }
            };
            locks.catch_up_since_ms = None;
            caught_up |= merged_now;
            if merged_now {
                // Real work again: count it.
                locks.rest = None;
                // The base moved: an earlier lock on its checkout is over.
                locks.merge_since_ms = None;
                let now = git::rev(&repo, &branch_ref)?;
                let base_ref = format!("refs/heads/{base}");
                if !git::is_catch_up_of(&repo, &now, &tip, &base_ref) {
                    self.refuse_changed(project, id, &run, &cfg, &now)?;
                    return Ok(());
                }
                self.with_db(|db| db.set_submitted_sha(run.id, &now))?;
                tip = now;
            }
            // `Always` checks on the first pass and then code that changed (a
            // new catch-up merge); `WhenBaseMoved` asks on every pass.
            let rerun = has_checks
                && match cfg.rerun_checks_before_merge {
                    // Unless nothing ever passed on it: the review can pass first.
                    RerunChecks::Never => self.with_db(|db| db.checked_sha(run.id))?.is_none(),
                    RerunChecks::Always => merged_now || attempt == 0,
                    RerunChecks::WhenBaseMoved => {
                        self.needs_recheck(project, &run, &repo, &base, &tip, &mut noted)?
                    }
                };
            if rerun {
                locks.rest = None;
                let Some((passed, tail, _shown)) = self.check_once(project, &run, &cfg, None)?
                else {
                    return Ok(());
                };
                if !passed {
                    let output_tail = if caught_up {
                        format!(
                            "These checks failed after the board merged {base} into {} \
                             (catching up to {base}); they may be failing because of \
                             how your changes combine with {base}.\n\n{tail}",
                            run.branch
                        )
                    } else {
                        tail
                    };
                    let failed = Input::ChecksFailed { output_tail };
                    return self
                        .apply_checked(project, id, run.id, failed, None)
                        .map(|_| ());
                }
                // Stopped or reset while the command ran: the ticket no longer
                // wants this merge, and a reset deleted this worker's branch.
                if !self.at_checks(project, id, run.id) {
                    return Ok(());
                }
            }
            if gated && proved.as_deref() != Some(tip.as_str()) {
                locks.rest = None;
                match self.replay_saved(&ticket, &run, &cfg, &tip)? {
                    ReplayAfter::Passed => {
                        self.with_db(|db| db.set_proved_sha(run.id, Some(&tip)))?;
                        proved = Some(tip.clone());
                    }
                    ReplayAfter::Failed(notes) => {
                        let notes = format!("This broke when combined with {base}.\n\n{notes}");
                        let back = Input::ProofSendBack { notes };
                        return self.apply(project, id, back).map(|_| ());
                    }
                    ReplayAfter::CouldNotRun(error) => {
                        let failed = Input::ProofFailed { error };
                        return self.apply(project, id, failed).map(|_| ());
                    }
                    ReplayAfter::Stopped => return Ok(()),
                }
            }
            // Another merge has right of way: hold back, unless the owner
            // approved this one. The ticket goes on showing "merging".
            let mut waited = false;
            while merge_turn::others_first(&repo, &base, project, id)
                && !self.owner_approved(project, id)?
            {
                std::thread::sleep(DIRTY_WAIT);
                waited = true;
                if !self.still_merging(project, id, run.id, my_approve)? {
                    return Ok(());
                }
            }
            if waited {
                continue; // catch up with what landed meanwhile
            }
            // One merge at a time per repo. Catch-up and checks ran outside the
            // lock, so the base may have moved since: look again before merging.
            let repo_guard = repo_lock(&repo);
            let _merging = lock(&repo_guard);
            let now = git::rev(&repo, &branch_ref)?;
            if now != tip {
                drop(_merging);
                locks.rest = None;
                self.refuse_changed(project, id, &run, &cfg, &now)?;
                return Ok(());
            }
            let base_tip = git::rev(&repo, &format!("refs/heads/{base}"))?;
            if !git::contains(&repo, &tip, &base_tip) {
                catch_ups += 1;
                drop(_merging);
                let raced = json!({"base": base, "lost": catch_ups});
                let now_ms = self.host().now_ms();
                self.with_db(|db| db.add_event(project, id, "merge_raced", &raced, now_ms))?;
                if catch_ups >= CATCH_UP_TRIES {
                    let mut now_cfg = cfg.clone();
                    now_cfg.take_live_merger(&self.with_db(|db| config::load(db, project))?);
                    if !now_cfg.resolved().unattended {
                        break;
                    }
                    turn.get_or_insert_with(|| merge_turn::take(&repo, &base, project, id));
                    if !self.still_merging(project, id, run.id, my_approve)? {
                        return Ok(());
                    }
                }
                continue; // moved again: catch up again
            }
            let msg = prompt::render(
                &cfg.merge_message_template,
                &vars(&ticket, Some(&run), &cfg, "", ""),
            );
            // A dirty base checkout only blocks when its changes overlap the
            // merge (see `git::merge`). The owner usually commits or discards
            // them soon, so a top-level merge waits and retries until then.
            // Read live: a change reaches a merge already waiting.
            let live = self.with_db(|db| config::load(db, project))?;
            let resolved = self.resolution(project, id, &base_tip, &tip);
            let merged = if live.combine_local_edits {
                git::merge_resolved(&repo, &base, &tip, cfg.merge_style, &msg, &resolved)
            } else {
                git::merge(&repo, &base, &tip, cfg.merge_style, &msg).map(|sha| (sha, None))
            };
            let input = match merged {
                Ok((sha, landed)) => {
                    self.with_db(|db| db.set_merge_sha(project, id, &sha))?;
                    if cfg.proof_enabled && !resolved.is_empty() {
                        self.note_on_proof(
                            project,
                            id,
                            "The combined local files were not proved.",
                        );
                    }
                    if let Some(land) = landed.filter(|_| !resolved.is_empty()) {
                        self.resolution_landed(project, id, &land);
                    }
                    Input::MergeOk
                }
                Err(MergeError::Locked(lock)) => {
                    drop(_merging);
                    drop(repo_guard);
                    let at = LockedAt::Merge;
                    turn = None;
                    if !self.wait_on_lock(&ticket, &run, &lock, at, &mut locks, my_approve)? {
                        return Ok(());
                    }
                    continue;
                }
                Err(e @ (MergeError::Clash(..) | MergeError::Changed))
                    if ticket.parent_id.is_none() =>
                {
                    if let MergeError::Clash(checkout, clashes) = &e {
                        let kind = ConflictWith::LocalEdits;
                        if self.merger_takes(project, &ticket, run.id, &live, kind)?
                            && self.ready_for_merger(checkout, clashes, &live)
                        {
                            let paths = clashes.iter().map(|c| c.path.clone()).collect();
                            let found = Input::ConflictFound { with: kind, paths };
                            return self.apply(project, id, found).map(|_| ());
                        }
                    }
                    // Once, and only when the wait has gone on a while: the
                    // owner usually commits or discards soon. A save that raced
                    // the merge (`Changed`) is never worth it.
                    let now = self.host().now_ms();
                    let since = self.with_db(|db| {
                        Ok::<_, anyhow::Error>(
                            db.open_stops(project, id)?
                                .iter()
                                .find(|s| s.kind == StopKind::MergeWaiting)
                                .map(|s| s.opened_ms),
                        )
                    })?;
                    let alert = !alerted
                        && matches!(e, MergeError::Clash(..))
                        && since.is_some_and(|t| now.saturating_sub(t) >= WAIT_ALERT_MS);
                    alerted |= alert;
                    locks.merge_since_ms = None;
                    let error = e.to_string();
                    self.apply(project, id, Input::MergeWaiting { error, alert })?;
                    drop(_merging);
                    drop(repo_guard);
                    turn = None;
                    if !self.wait_and_resume(project, id, my_approve, &mut locks)? {
                        return Ok(());
                    }
                    continue;
                }
                Err(e @ (MergeError::Clash(..) | MergeError::Changed)) => Input::MergeFailed {
                    error: e.to_string(),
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
            return self.apply(project, id, input).map(|_| ());
        }
        let gave_up = Input::MergeFailed {
            error: format!("{base} kept moving while catching up; approve again"),
            conflict: false,
        };
        self.apply(project, id, gave_up).map(|_| ())
    }

    /// The ticket still wants this worker's merge.
    fn still_merging(
        &self,
        project: &str,
        id: u32,
        run_id: i64,
        my_approve: Option<i64>,
    ) -> Result<bool> {
        Ok(self.at_checks(project, id, run_id) && self.latest_approve(project, id)? == my_approve)
    }

    /// Keep a merge a lock file kept out waiting, alerting the owner once when
    /// it has gone on long. `false` when the owner acted meanwhile.
    fn wait_on_lock(
        &self,
        ticket: &Ticket,
        run: &Run,
        lock: &Path,
        at: LockedAt,
        wait: &mut LockWait,
        my_approve: Option<i64>,
    ) -> Result<bool> {
        let (project, id) = (ticket.project_id.as_str(), ticket.id);
        let now = self.host().now_ms();
        let since = match at {
            LockedAt::CatchUp => &mut wait.catch_up_since_ms,
            LockedAt::Merge => &mut wait.merge_since_ms,
        };
        let since = *since.get_or_insert(now);
        if !wait.alerted && now.saturating_sub(since) >= LOCK_ALERT_MS && !self.host().quiet() {
            wait.alerted = true;
            let body = format!(
                "Another git process has held {} for 15 minutes. The merge runs once it is gone; hmux never removes lock files.",
                lock.display()
            );
            let about = crate::notify::TicketRef {
                workspace_id: project.to_string(),
                ticket_id: id,
            };
            let title = format!("{} is waiting to merge", ticket.label());
            self.host()
                .alert(&run.agent_id, title, body, "needs-you", Some(about));
        }
        let error = MergeError::Locked(lock.to_path_buf()).to_string();
        self.apply(
            project,
            id,
            Input::MergeWaiting {
                error,
                alert: false,
            },
        )?;
        self.wait_and_resume(project, id, my_approve, wait)
    }

    /// Sleep between two tries of a waiting merge. `false` when the owner
    /// acted meanwhile: a Send back or Reset leaves no wait to resume, and a
    /// newer Approve started its own worker, which owns the merge now.
    ///
    /// The order matters. Resume first: it flips the wait to merging, which is
    /// busy, so no Approve can get in after it. Only then read the approve log:
    /// an Approve that landed before the resume is already in it. Reading the
    /// log first would leave a gap where an Approve starts a second worker and
    /// this resume, a no-op, still returns a merging ticket.
    fn wait_and_resume(
        &self,
        project: &str,
        id: u32,
        my_approve: Option<i64>,
        wait: &mut LockWait,
    ) -> Result<bool> {
        if wait.rest.is_none() {
            wait.rest = Some(self.rest());
        }
        std::thread::sleep(DIRTY_WAIT);
        let resumed = self.apply(project, id, Input::MergeResume)?;
        Ok(resumed.state == TicketState::Review
            && resumed.sub_status.as_deref() == Some(SUB_MERGING)
            && self.latest_approve(project, id)? == my_approve)
    }

    /// The commit an approve may land: the branch's tip, as long as it is the
    /// one that was submitted. `None` when the branch changed since and the
    /// ticket went back for another look (see `refuse_changed`).
    fn submitted_tip(
        &self,
        project: &str,
        id: u32,
        run: &Run,
        repo: &Path,
        cfg: &config::BoardConfig,
    ) -> Result<Option<String>> {
        let tip = git::rev(repo, &format!("refs/heads/{}", run.branch))?;
        if run.submitted_sha.as_ref().is_none_or(|s| *s == tip) {
            return Ok(Some(tip));
        }
        self.refuse_changed(project, id, run, cfg, &tip)?;
        Ok(None)
    }

    /// The branch moved to `tip` after it was checked and reviewed: merge
    /// nothing. The checks run on the new commits; when they pass, the ticket
    /// stays in Review and the next approve lands `tip`.
    fn refuse_changed(
        &self,
        project: &str,
        id: u32,
        run: &Run,
        cfg: &config::BoardConfig,
        tip: &str,
    ) -> Result<()> {
        // Held until the result is applied, so the screen shows no gap.
        let mut _shown = None;
        if !cfg.check_command.trim().is_empty() {
            let Some((passed, output_tail, shown)) = self.check_once(project, run, cfg, None)?
            else {
                return Ok(());
            };
            _shown = Some(shown);
            if !passed {
                let failed = Input::ChecksFailed { output_tail };
                self.apply_checked(project, id, run.id, failed, None)?;
                return Ok(());
            }
        }
        self.with_db(|db| db.set_submitted_sha(run.id, tip))?;
        let error = format!(
            "{} changed after it was submitted, so nothing was merged; look at the changes again, then approve",
            run.branch
        );
        self.apply_checked(project, id, run.id, Input::BranchChanged { error }, None)?;
        Ok(())
    }

    /// A sub-task's merge target is its epic's branch, checked out in the
    /// epic's worktree: no catch-up (the lead resolves conflicts there). Checks
    /// run only when none passed on the submitted commit, which happens when
    /// the review gave up during them; the lead still tests the combined
    /// branch. A conflict stays in progress in that worktree for the lead.
    fn merge_subtask(
        &self,
        project: &str,
        ticket: &Ticket,
        run: &Run,
        repo: &Path,
        cfg: &config::BoardConfig,
    ) -> Result<()> {
        let parent = ticket.parent_id.ok_or_else(|| anyhow!("not a sub-task"))?;
        let epic_run = self
            .with_db(|db| db.active_run(project, parent))?
            .ok_or_else(|| anyhow!("the epic has no active run"))?;
        let msg = prompt::render(
            &cfg.merge_message_template,
            &vars(ticket, Some(run), cfg, "", ""),
        );
        let Some(tip) = self.submitted_tip(project, ticket.id, run, repo, cfg)? else {
            return Ok(());
        };
        let unchecked = !cfg.check_command.trim().is_empty()
            && self.with_db(|db| db.checked_sha(run.id))?.as_ref() != Some(&tip);
        if unchecked {
            // `_shown` is held until the result is applied: no gap on screen.
            let Some((passed, output_tail, _shown)) = self.check_once(project, run, cfg, None)?
            else {
                return Ok(());
            };
            if !passed {
                let failed = Input::ChecksFailed { output_tail };
                self.apply_checked(project, ticket.id, run.id, failed, None)?;
                return Ok(());
            }
            // A commit made while they ran was not checked: `refuse_changed`.
            if !self.at_checks(project, ticket.id, run.id)
                || self
                    .submitted_tip(project, ticket.id, run, repo, cfg)?
                    .is_none()
            {
                return Ok(());
            }
        }
        let my_approve = self.latest_approve(project, ticket.id)?;
        let mut locks = LockWait::default();
        let merged = loop {
            let tried = {
                let repo_guard = repo_lock(repo);
                let _merging = lock(&repo_guard);
                git::merge_into_worktree(&epic_run.worktree_path, &epic_run.branch, &tip, &msg)
            };
            let Ok(WorktreeMerge::Locked(held)) = tried else {
                break tried;
            };
            let at = LockedAt::Merge;
            if !self.wait_on_lock(ticket, run, &held, at, &mut locks, my_approve)? {
                return Ok(());
            }
        };
        let input = match merged {
            Ok(WorktreeMerge::Merged(_)) => Input::MergeOk,
            Ok(WorktreeMerge::Conflicts(paths)) => Input::MergeFailed {
                error: paths.join(", "),
                conflict: true,
            },
            Ok(WorktreeMerge::Dirty(paths)) => Input::MergeFailed {
                error: format!(
                    "commit your changes in the epic worktree first: {}",
                    paths.join(", ")
                ),
                conflict: false,
            },
            Ok(WorktreeMerge::WrongBranch(on)) => Input::MergeFailed {
                error: format!(
                    "switch your worktree back to {} first (it is on {on})",
                    epic_run.branch
                ),
                conflict: false,
            },
            Ok(WorktreeMerge::Locked(_)) => unreachable!("waited for above"),
            Err(e) => Input::MergeFailed {
                error: format!("{e:#}"),
                conflict: false,
            },
        };
        self.apply(project, ticket.id, input).map(|_| ())
    }

    /// One catch-up attempt for a merging ticket: nothing to do when the
    /// branch contains the base tip; otherwise merge the base into it in its
    /// worktree when that is clean, or hand a conflict (or a worktree the
    /// board must not touch) to the state machine, which prompts the agent.
    fn catch_up(
        &self,
        project: &str,
        id: u32,
        run: &Run,
        repo: &Path,
        base: &str,
        run_cfg: &config::BoardConfig,
    ) -> Result<CatchUpStep> {
        let base_tip = git::rev(repo, &format!("refs/heads/{base}"))?;
        let branch_ref = format!("refs/heads/{}", run.branch);
        if git::contains(repo, &branch_ref, &base_tip) {
            return Ok(CatchUpStep::UpToDate);
        }
        let conflicts = git::conflicts_with(repo, &base_tip, &branch_ref)?;
        let outcome = if conflicts.is_empty() {
            git::catch_up(&run.worktree_path, &run.branch, base, &base_tip)?
        } else {
            CatchUp::Conflict(conflicts)
        };
        let error = match outcome {
            CatchUp::Merged => {
                self.apply(
                    project,
                    id,
                    Input::CaughtUp {
                        base: base.to_string(),
                    },
                )?;
                return Ok(CatchUpStep::Merged);
            }
            CatchUp::Conflict(paths) => {
                let mut live = run_cfg.clone();
                live.take_live_merger(&self.with_db(|db| config::load(db, project))?);
                let ticket = self
                    .with_db(|db| db.ticket(project, id))?
                    .ok_or_else(|| anyhow!("no ticket T-{id}"))?;
                if live.merger_for != MergerFor::Off && ticket.parent_id.is_none() {
                    if self.merger_takes(project, &ticket, run.id, &live, ConflictWith::Base)? {
                        let found = Input::ConflictFound {
                            with: ConflictWith::Base,
                            paths,
                        };
                        self.apply(project, id, found)?;
                        return Ok(CatchUpStep::Stopped);
                    }
                    // Out of attempts: wait, and merge if the conflict goes.
                    let error = format!("conflicts with {base} in {}", paths.join(", "));
                    return Ok(CatchUpStep::Waiting(error));
                }
                let error = format!("conflicts with {base} in {}", paths.join(", "));
                self.apply(project, id, Input::BaseMoved { conflicts: paths })?;
                error
            }
            CatchUp::Refused(reason) => reason,
            CatchUp::Locked(lock) => return Ok(CatchUpStep::Locked(lock)),
        };
        let input = Input::MergeFailed {
            error,
            conflict: true,
        };
        self.apply(project, id, input)?;
        Ok(CatchUpStep::Stopped)
    }

    /// After a merge: every other in-flight ticket whose branch lacks the new
    /// base tip is told its base moved, with what (if anything) would conflict.
    /// No agent is interrupted for a clean move.
    pub(crate) fn flag_behind_base_others(&self, project: &str, merged: u32, base: &str) {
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
            // Only tickets that merge into `base`: siblings for a sub-task's
            // merge into its epic branch, flat tickets for a merge into base.
            if snapshot(&run).and_then(|c| c.base_branch).as_deref() != Some(base) {
                continue;
            }
            let branch_ref = format!("refs/heads/{}", run.branch);
            if git::contains(&repo, &branch_ref, &base_tip) {
                continue;
            }
            let conflicts = conflicts_logged(&repo, &base_tip, &branch_ref, project, t.id);
            if let Err(e) = self.apply(project, t.id, Input::BaseMoved { conflicts }) {
                eventlog::log(format!("base moved on {project}/T-{}: {e:#}", t.id));
            }
        }
    }
}

/// `git::conflicts_with`, logging (and treating as clean) a failure: the
/// approve-time catch-up looks again before anything is merged.
fn conflicts_logged(
    repo: &Path,
    base_tip: &str,
    branch: &str,
    project: &str,
    id: u32,
) -> Vec<String> {
    git::conflicts_with(repo, base_tip, branch).unwrap_or_else(|e| {
        eventlog::log(format!("merge-tree {project}/T-{id}: {e:#}"));
        Vec::new()
    })
}

/// Why the repo's `.hmux/recheck-needed` says checks that passed on `checked`
/// need not run again. `None` (run them) unless it exits 0 with a last line
/// `skip: <reason>`.
fn recheck_skip(cwd: &Path, checked: &str, base_tip: &str) -> Option<String> {
    if !cwd.join(RECHECK).is_file() {
        return None;
    }
    let out = checks::run(
        &format!("{RECHECK} {checked} {base_tip}"),
        cwd,
        RECHECK_TIMEOUT,
        4096,
    );
    if out.exit_code != Some(0) || out.timed_out {
        return None;
    }
    let last = out.output_tail.lines().last()?;
    last.strip_prefix("skip: ").map(str::to_string)
}
