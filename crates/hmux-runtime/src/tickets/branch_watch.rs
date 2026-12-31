//! Looks at the git branches tickets care about, on a timer and with no agent
//! running: whether a branch a ticket starts after is merged yet, and whether a
//! ticket at work has a commit newer than its progress line. Everything it
//! finds is saved, so the scheduler and the board never run git themselves.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use anyhow::Result;
use serde_json::json;

use super::engine::{snapshot, TicketEngine};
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
    /// Tickets at work, whose commits may replace their progress line.
    working: Vec<Working>,
}

#[derive(PartialEq)]
struct Working {
    id: u32,
    run_id: i64,
    branch: String,
    base: String,
    progress_ms: Option<u64>,
    /// The branch's commit when the line was set.
    after: Option<String>,
    since_ms: u64,
}

/// `s` without a commit prefix like `fix(proof):`.
pub(super) fn short_subject(s: &str) -> &str {
    let Some((head, rest)) = s.split_once(": ") else {
        return s;
    };
    let head = head.strip_suffix('!').unwrap_or(head);
    let word = match head.split_once('(') {
        Some((word, scope)) if scope.ends_with(')') => word,
        Some(_) => return s,
        None => head,
    };
    if !word.is_empty() && word.bytes().all(|b| b.is_ascii_lowercase()) {
        rest
    } else {
        s
    }
}

/// `w` as it is now. `tip` is the branch's commit, None once it is deleted.
fn judge(repo: &Path, base: &str, w: &BranchWait, tip: Option<&str>) -> BranchWait {
    if w.state == BranchState::Merged {
        return w.clone();
    }
    let seen = tip.or(w.tip.as_deref());
    // What was seen of a branch holds for it only while it grows from the
    // commit seen: one recreated by that name starts over (a rebased or
    // amended one still has its reflog's commits).
    let same_line = match (tip, w.tip.as_deref()) {
        (Some(now), Some(was)) => git::contains(repo, now, was),
        _ => true,
    };
    let own = (w.own && same_line)
        || seen.is_some_and(|s| {
            git::rev(repo, s).is_ok() && !git::contains(repo, &format!("refs/heads/{base}"), s)
        })
        || (tip.is_some() && git::has_commit_entry(repo, &w.name));
    // By name too: a branch amended or rebased since the last look, merged
    // and deleted, has a saved tip that was never merged.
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
        let (waits, working, cfg) = self.with_db(|db| {
            let mut waits = Vec::new();
            let mut working = Vec::new();
            for t in db.tickets(project)? {
                match t.state {
                    TicketState::Backlog => {
                        let open = |w: &Wait| {
                            matches!(w, Wait::Branch(b) if b.state != BranchState::Merged)
                        };
                        if t.starts_after.iter().any(open) {
                            waits.push((t.id, t.starts_after));
                        }
                    }
                    TicketState::InProgress | TicketState::Blocked | TicketState::Review => {
                        let Some(run) = db.active_run(project, t.id)? else {
                            continue;
                        };
                        let Some(base) = snapshot(&run).and_then(|c| c.base_branch) else {
                            continue;
                        };
                        working.push(Working {
                            id: t.id,
                            run_id: run.id,
                            branch: run.branch,
                            base,
                            progress_ms: t.progress_ms,
                            after: t.progress_tip,
                            since_ms: t.progress_ms.unwrap_or(run.started_ms),
                        });
                    }
                    TicketState::Done => {}
                }
            }
            Ok::<_, anyhow::Error>((waits, working, config::load(db, project)?))
        })?;
        if waits.is_empty() && working.is_empty() {
            self.branch_watch().seen.remove(project);
            return Ok(());
        }
        let Some(repo) = self.repo_of(project) else {
            return Ok(());
        };
        // Before the base is read, so that a merge followed at once by the
        // delete is never seen as a delete alone.
        let tips = git::branch_tips(&repo)?;
        // Empty when there is none: no branch can be judged then.
        let base = cfg
            .base_branch
            .or_else(|| git::current_branch(&repo))
            .filter(|b| tips.contains_key(b))
            .unwrap_or_default();
        let looked = Looked {
            tips,
            base,
            waits,
            working,
        };
        if self.branch_watch().seen.get(project) == Some(&looked) {
            return Ok(());
        }
        let (mut moved, mut learned) = (false, false);
        let waits = looked.waits.iter().filter(|_| !looked.base.is_empty());
        for (id, list) in waits {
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
        let mut spoke = false;
        for w in &looked.working {
            spoke |= self.take_commit(project, &repo, w)?;
        }
        self.branch_watch().seen.insert(project.to_string(), looked);
        if moved {
            self.after(project);
        } else if learned || spoke {
            self.host().board_changed(project);
        }
        Ok(())
    }

    /// Save the subject of a commit newer than `w`'s progress line, unless a
    /// new line was set since it was read. True when the text changed.
    fn take_commit(&self, project: &str, repo: &Path, w: &Working) -> Result<bool> {
        let after = w.after.as_deref();
        let subject = match git::newest_own_commit(repo, &w.branch, &w.base, after, w.since_ms) {
            Ok(Some(s)) => short_subject(&s).to_string(),
            // Nothing new, or a branch git cannot read: leave the line be.
            Ok(None) => return Ok(false),
            Err(e) => {
                eventlog::log(format!("branch watch {project}/T-{}: {e:#}", w.id));
                return Ok(false);
            }
        };
        self.with_db(|db| {
            if db.ticket(project, w.id)?.is_none() {
                return Ok(false);
            }
            let mut changed = false;
            db.transition(project, w.id, |t| {
                if t.progress_ms == w.progress_ms && t.progress_commit.as_ref() != Some(&subject) {
                    t.progress_commit = Some(subject);
                    changed = true;
                }
                Ok(vec![])
            })?;
            Ok(changed)
        })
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
