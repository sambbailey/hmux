//! Looks at the git branches tickets care about, on a timer and with no agent
//! running: whether a branch a ticket starts after is merged yet. Everything it
//! finds is saved, so the scheduler and the board never run git themselves.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use anyhow::Result;
use serde_json::json;

use super::engine::TicketEngine;
use super::{config, git, BranchState, BranchWait, TicketState, Wait};
use crate::eventlog;

/// How often, at most, the branches are looked at.
const BRANCH_TICK_MS: u64 = 10_000;

#[derive(Default)]
pub(super) struct BranchWatch {
    ticked_ms: Option<u64>,
    /// What the last successful look at each project read. Lost on restart, so
    /// the first look after one starts over.
    seen: HashMap<String, Looked>,
}

#[derive(PartialEq)]
struct Looked {
    tips: BTreeMap<String, String>,
    base: String,
    /// Tickets with a branch still to be merged, and their lists.
    waits: Vec<(u32, Vec<Wait>)>,
}

/// `w` as it is now. `tip` is the branch's commit, None once it is deleted.
fn judge(repo: &Path, base: &str, w: &BranchWait, tip: Option<&str>) -> BranchWait {
    if w.state == BranchState::Merged {
        return w.clone();
    }
    let seen = tip.or(w.tip.as_deref());
    let own = w.own
        || seen.is_some_and(|s| {
            git::rev(repo, s).is_ok() && !git::contains(repo, &format!("refs/heads/{base}"), s)
        })
        || (tip.is_some() && git::has_commit_entry(repo, &w.name));
    let merged = (own && seen.is_some_and(|s| git::is_merged(repo, base, s)))
        || (tip.is_none()
            && w.tip
                .as_deref()
                .is_some_and(|since| git::merged_by_name(repo, base, &w.name, since)));
    let state = match (merged, tip) {
        (true, _) => BranchState::Merged,
        (false, None) => BranchState::Gone,
        (false, Some(_)) => BranchState::Open,
    };
    BranchWait {
        name: w.name.clone(),
        tip: seen.map(String::from),
        own,
        state,
    }
}

impl TicketEngine {
    /// From the session watch loop.
    pub fn branch_tick(&self) {
        if self.host().quiet() {
            return;
        }
        let now = self.host().now_ms();
        {
            let mut watch = self.branch_watch();
            if watch
                .ticked_ms
                .is_some_and(|last| now.abs_diff(last) < BRANCH_TICK_MS)
            {
                return;
            }
            watch.ticked_ms = Some(now);
        }
        match self.with_db(|db| db.projects()) {
            Ok(projects) => projects.iter().for_each(|p| self.check_branches(p)),
            Err(e) => eventlog::log(format!("branch watch: {e:#}")),
        }
    }

    fn branch_watch(&self) -> std::sync::MutexGuard<'_, BranchWatch> {
        self.inner
            .branches
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(super) fn check_branches(&self, project: &str) {
        if let Err(e) = self.try_check_branches(project) {
            eventlog::log(format!("branch watch {project}: {e:#}"));
        }
    }

    fn try_check_branches(&self, project: &str) -> Result<()> {
        let (waits, cfg) = self.with_db(|db| {
            let waits: Vec<(u32, Vec<Wait>)> = db
                .tickets(project)?
                .into_iter()
                .filter(|t| t.state == TicketState::Backlog)
                .filter(|t| {
                    t.starts_after
                        .iter()
                        .any(|w| matches!(w, Wait::Branch(b) if b.state != BranchState::Merged))
                })
                .map(|t| (t.id, t.starts_after))
                .collect();
            Ok::<_, anyhow::Error>((waits, config::load(db, project)?))
        })?;
        if waits.is_empty() {
            self.branch_watch().seen.remove(project);
            return Ok(());
        }
        let Some(repo) = self.repo_of(project) else {
            return Ok(());
        };
        // Before the base is read, so that a merge followed at once by the
        // delete is never seen as a delete alone.
        let tips = git::branch_tips(&repo)?;
        let Some(base) = cfg
            .base_branch
            .or_else(|| git::current_branch(&repo))
            .filter(|b| tips.contains_key(b))
        else {
            return Ok(());
        };
        let looked = Looked { tips, base, waits };
        if self.branch_watch().seen.get(project) == Some(&looked) {
            return Ok(());
        }
        let (mut moved, mut learned) = (false, false);
        for (id, list) in &looked.waits {
            for old in list {
                let Wait::Branch(b) = old else { continue };
                let tip = looked.tips.get(&b.name).map(String::as_str);
                let new = judge(&repo, &looked.base, b, tip);
                if new == *b || !self.save_branch(project, *id, old, &new, &looked.base)? {
                    continue;
                }
                moved |= new.state != b.state;
                learned |= new.own != b.own;
            }
        }
        self.branch_watch().seen.insert(project.to_string(), looked);
        if moved {
            self.after(project);
        } else if learned {
            self.host().board_changed(project);
        }
        Ok(())
    }

    /// Put `new` in the place of `old`, unless the list changed since it was
    /// read. No `updated_ms`: nobody edited the ticket.
    fn save_branch(
        &self,
        project: &str,
        id: u32,
        old: &Wait,
        new: &BranchWait,
        base: &str,
    ) -> Result<bool> {
        let now = self.host().now_ms();
        self.with_db(|db| {
            if db.ticket(project, id)?.is_none() {
                return Ok(false);
            }
            let mut was = None;
            db.transition(project, id, |t| {
                if let Some(w) = t.starts_after.iter_mut().find(|w| *w == old) {
                    if let Wait::Branch(b) = w {
                        was = Some(b.state);
                    }
                    *w = Wait::Branch(new.clone());
                }
                Ok(vec![])
            })?;
            let Some(was) = was else {
                return Ok(false);
            };
            // No alert for a branch that is gone: the card says it.
            let event = match new.state {
                state if state == was => None,
                BranchState::Merged => Some(("wait_merged", json!({"branch": new.name}))),
                BranchState::Gone => Some((
                    "wait_gone",
                    json!({"branch": new.name, "reason": new.problem(base)}),
                )),
                BranchState::Open => None,
            };
            if let Some((kind, payload)) = event {
                db.add_event(project, id, kind, &payload, now)?;
            }
            Ok(true)
        })
    }
}

#[cfg(test)]
#[path = "tests/branch_watch_tests.rs"]
mod tests;
