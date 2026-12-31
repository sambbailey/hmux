//! Bringing the remote's work into the Mac's base, taking it out again, and
//! pushing it. Every move of the base holds `repo_lock`; checks and the push
//! run outside it.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use hmux_core::ids::WorkspaceId;
use hmux_core::store::LinkUndo;
use serde_json::json;

use super::state::{self, LinkRuntime, Outcome, Phase};
use super::{base_of, board_config, fix, git, link_of};
use crate::app_state::lock;
use crate::eventlog;
use crate::git_panel;
use crate::hooks_runtime::AppSink;
use crate::host::Host;
use crate::tickets::checks;
use crate::tickets::config::{BoardConfig, MergeStyle};
use crate::tickets::git::{self as tgit, MergeError};
use crate::tickets::merge::repo_lock;

const BUSY: &str = "Already bringing work in.";
/// How many times a Bring in starts over when the base moves under it.
const TRIES: u32 = 3;
const TAIL_BYTES: usize = 4000;

fn changed<H: Host>(host: &H, workspace_id: &str) {
    host.emit("link-changed", json!({ "workspaceId": workspace_id }));
}

fn set_phase<H: Host>(host: &H, workspace_id: &str, phase: Phase) {
    lock(&host.state().links)
        .entry(workspace_id.to_string())
        .or_default()
        .phase = phase;
    changed(host, workspace_id);
}

/// Back to idle, showing `outcome`.
fn finish<H: Host>(host: &H, workspace_id: &str, outcome: Option<Outcome>) {
    let tip = link_of(host, workspace_id).and_then(|l| {
        let (repo, _) = base_of(host, workspace_id).ok()?;
        tgit::rev(&repo, &git::from_ref(&l.remote_id)).ok()
    });
    {
        let mut links = lock(&host.state().links);
        let r: &mut LinkRuntime = links.entry(workspace_id.to_string()).or_default();
        r.phase = Phase::Idle;
        r.outcome = outcome;
        r.outcome_tip = tip;
    }
    changed(host, workspace_id);
}

/// Claim the workspace for one piece of work and run it on a thread. A
/// failure or a panic ends in an outcome, never a stuck phase.
fn start<H: Host>(
    host: &H,
    workspace_id: &str,
    phase: Phase,
    work: impl FnOnce(&H, &str) -> Option<Outcome> + Send + 'static,
) -> Result<(), String> {
    {
        let mut links = lock(&host.state().links);
        let r = links.entry(workspace_id.to_string()).or_default();
        if r.phase != Phase::Idle {
            return Err(BUSY.into());
        }
        r.phase = phase;
        r.outcome = None;
    }
    changed(host, workspace_id);
    let (host, id) = (host.clone(), workspace_id.to_string());
    std::thread::spawn(move || {
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&host, &id)));
        let outcome = done.unwrap_or_else(|_| {
            Some(Outcome::Failed {
                message: "hmux stopped part way; nothing else was changed".into(),
            })
        });
        finish(&host, &id, outcome);
    });
    Ok(())
}

/// Bring the fetched work into the base. Returns at once; `link-changed` says
/// how it goes. Work that clashes or fails the checks gets its fix ticket here.
pub fn bring_in<H: Host>(
    host: &H,
    workspace_id: &str,
    accept_rewritten: bool,
) -> Result<(), String> {
    let link = link_of(host, workspace_id).ok_or("this workspace is not linked")?;
    let (repo, base) = base_of(host, workspace_id)?;
    let sent_gone = tgit::rev(&repo, &git::sent_ref(&link.remote_id))
        .is_ok_and(|sent| !tgit::contains(&repo, &format!("refs/heads/{base}"), &sent));
    if sent_gone && !accept_rewritten {
        return Err(format!(
            "Commits you sent to {} are gone from {base}. Bringing work in returns them.",
            link.remote_name
        ));
    }
    start(host, workspace_id, Phase::BringingIn, move |host, id| {
        let outcome = bring(host, id).unwrap_or_else(|message| Some(Outcome::Failed { message }));
        if let Some(Outcome::Clash { .. } | Outcome::ChecksFailed { .. }) = &outcome {
            // Without a ticket the card still offers "Let Claude fix it".
            if let Err(e) = fix::fix_outcome(host, id, accept_rewritten, outcome.as_ref()) {
                eventlog::log(format!("Bring in fix ticket for {id}: {e}"));
            }
        }
        outcome
    })
}

/// Where this workspace's combined code is checked.
fn check_dir<H: Host>(host: &H, workspace_id: &str, cfg: &BoardConfig) -> PathBuf {
    let root = match host.ticket_engine() {
        Some(e) => e.worktree_root_for(workspace_id, cfg),
        None => host.state().core.paths.data_dir.join("worktrees"),
    };
    root.join(format!("bring-in-{workspace_id}"))
}

fn raw_git(dir: &Path, args: &[&str]) -> Result<std::process::Output, String> {
    Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .map_err(|e| format!("could not run git: {e}"))
}

fn git_ok(dir: &Path, args: &[&str]) -> Result<String, String> {
    let o = raw_git(dir, args)?;
    if o.status.success() {
        Ok(String::from_utf8_lossy(&o.stdout).trim().to_string())
    } else {
        Err(String::from_utf8_lossy(&o.stderr).trim().to_string())
    }
}

/// Take away a check worktree, also one a crash left behind.
fn remove_check_dir(repo: &Path, dir: &Path) {
    let _ = raw_git(
        repo,
        &["worktree", "remove", "--force", &dir.to_string_lossy()],
    );
    if dir.exists() {
        if let Err(e) = std::fs::remove_dir_all(dir) {
            eventlog::log(format!("remove {}: {e}", dir.display()));
        }
    }
}

/// Removes the worktree on every way out.
struct CheckDir<'a> {
    repo: &'a Path,
    dir: PathBuf,
}

impl Drop for CheckDir<'_> {
    fn drop(&mut self) {
        remove_check_dir(self.repo, &self.dir);
    }
}

/// Remove check worktrees left by a quit part way, at server start.
pub fn clean_up<H: Host>(host: &H) {
    let linked: Vec<String> = lock(&host.state().store)
        .workspaces
        .iter()
        .filter(|w| w.link.is_some())
        .map(|w| w.id.0.clone())
        .collect();
    for id in linked {
        let (Ok(cfg), Ok((repo, _))) = (board_config(host, &id), base_of(host, &id)) else {
            continue;
        };
        remove_check_dir(&repo, &check_dir(host, &id, &cfg));
    }
}

enum Combined {
    Commit(String),
    Stop(Outcome),
}

/// Merge `tip` into `base_tip` in a worktree of its own and run the checks
/// there. No branch moves.
fn combine<H: Host>(
    host: &H,
    workspace_id: &str,
    repo: &Path,
    base_tip: &str,
    tip: &str,
    message: &str,
) -> Result<Combined, String> {
    let cfg = board_config(host, workspace_id)?;
    let dir = check_dir(host, workspace_id, &cfg);
    remove_check_dir(repo, &dir);
    if let Some(parent) = dir.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let at = dir.to_string_lossy().into_owned();
    let worktree = CheckDir {
        repo,
        dir: dir.clone(),
    };
    git_ok(repo, &["worktree", "add", "--detach", &at, base_tip])?;
    let o = raw_git(&dir, &["merge", "--no-ff", "-m", message, tip])?;
    if !o.status.success() {
        let unmerged = git_ok(&dir, &["diff", "--name-only", "--diff-filter=U"])?;
        if unmerged.is_empty() {
            return Err(format!(
                "git merge failed: {}",
                String::from_utf8_lossy(&o.stderr).trim()
            ));
        }
        let paths = unmerged.lines().map(str::to_string).collect();
        return Ok(Combined::Stop(Outcome::Clash { paths }));
    }
    let merged = git_ok(&dir, &["rev-parse", "HEAD"])?;
    let project = folder_of(host, workspace_id)?;
    let cwd = dir.join(crate::acp_runtime::worktree::subdir_of(repo, &project));
    set_phase(host, workspace_id, Phase::Checking);
    for command in [&cfg.setup_command, &cfg.check_command] {
        if command.trim().is_empty() {
            continue;
        }
        // Only the check is a full run; setup does not wait for a turn.
        let turn = (command == &cfg.check_command)
            .then(|| checks::slot("hmux checks for a Bring in", || true))
            .flatten();
        let out = checks::run_in(
            turn.as_ref(),
            cfg.base_branch.as_deref(),
            command,
            &cwd,
            Duration::from_secs(cfg.check_timeout_secs),
            TAIL_BYTES,
            &[],
            &|| false,
        );
        if out.timed_out || out.exit_code != Some(0) {
            let output_tail = out.output_tail;
            return Ok(Combined::Stop(Outcome::ChecksFailed { output_tail }));
        }
    }
    drop(worktree);
    Ok(Combined::Commit(merged))
}

fn folder_of<H: Host>(host: &H, workspace_id: &str) -> Result<PathBuf, String> {
    lock(&host.state().store)
        .workspace(&WorkspaceId(workspace_id.to_string()))
        .map(|w| w.path.clone())
        .ok_or_else(|| format!("unknown workspace {workspace_id}"))
}

/// Move `base` from `base_tip` forward to `to`. `Ok(false)` when the base is
/// no longer at `base_tip`.
fn advance(
    workspace_id: &str,
    repo: &Path,
    base: &str,
    base_tip: &str,
    to: &str,
) -> Result<Result<bool, Outcome>, String> {
    let lock_of_repo = repo_lock(repo);
    let _merging = lock(&lock_of_repo);
    git_panel::with_write_lock(workspace_id, || {
        let base_ref = format!("refs/heads/{base}");
        let at = |r: &str| tgit::rev(repo, r).map_err(|e| format!("{e:#}"));
        if at(&base_ref)? != base_tip {
            return Ok(Ok(false));
        }
        if let Some(checkout) = tgit::checked_out_at(repo, base) {
            if raw_git(&checkout, &["rev-parse", "-q", "--verify", "MERGE_HEAD"])?
                .status
                .success()
            {
                return Err(format!(
                    "A merge is under way in {}. Finish or abort it first.",
                    checkout.display()
                ));
            }
        }
        match tgit::merge(repo, base, to, MergeStyle::FfOnly, "") {
            Ok(_) => Ok(Ok(true)),
            Err(_) if at(&base_ref)? != base_tip => Ok(Ok(false)),
            Err(MergeError::Clash(_, c)) => Ok(Err(Outcome::Dirty {
                paths: tgit::clash_paths(&c),
            })),
            Err(e @ MergeError::Changed) => Err(e.to_string()),
            Err(MergeError::Conflict(paths)) => Ok(Err(Outcome::Clash { paths })),
            Err(e @ MergeError::Locked(_)) => Err(e.to_string()),
            Err(MergeError::Other(m)) => Err(m),
        }
    })
}

/// Tickets last listed by the remote that `tip` has and `base` doesn't.
fn waiting<H: Host>(host: &H, workspace_id: &str) -> Result<u32, String> {
    let tickets = lock(&host.state().links)
        .get(workspace_id)
        .map(|r| r.tickets.clone())
        .unwrap_or_default();
    Ok(state::of(host, workspace_id, tickets)?.map_or(0, |s| s.tickets.len() as u32))
}

fn bring<H: Host>(host: &H, workspace_id: &str) -> Result<Option<Outcome>, String> {
    for _ in 0..TRIES {
        let link = link_of(host, workspace_id).ok_or("this workspace is not linked")?;
        let (repo, base) = base_of(host, workspace_id)?;
        let base_ref = format!("refs/heads/{base}");
        let at = |r: &str| tgit::rev(&repo, r).map_err(|e| format!("{e:#}"));
        let tip = at(&git::from_ref(&link.remote_id))?;
        let base_tip = at(&base_ref)?;
        if tgit::contains(&repo, &base_ref, &tip) {
            return Ok(None);
        }
        let tickets = waiting(host, workspace_id)?;
        let to = if tgit::contains(&repo, &tip, &base_tip) {
            tip.clone()
        } else {
            let name = &link.remote_name;
            let message = match tickets {
                0 => format!("Merge {base} from {name}"),
                1 => format!("Merge 1 ticket from {name}"),
                n => format!("Merge {n} tickets from {name}"),
            };
            match combine(host, workspace_id, &repo, &base_tip, &tip, &message)? {
                Combined::Commit(sha) => sha,
                Combined::Stop(outcome) => return Ok(Some(outcome)),
            }
        };
        match advance(workspace_id, &repo, &base, &base_tip, &to)? {
            Ok(true) => {
                return Ok(Some(brought(host, workspace_id, base_tip, to, tickets)?));
            }
            Ok(false) => set_phase(host, workspace_id, Phase::BringingIn),
            Err(outcome) => return Ok(Some(outcome)),
        }
    }
    let (_, base) = base_of(host, workspace_id)?;
    Err(format!("{base} kept moving; try again"))
}

/// The work is in: remember how to undo it, and push if the owner wants that.
fn brought<H: Host>(
    host: &H,
    workspace_id: &str,
    before: String,
    after: String,
    tickets: u32,
) -> Result<Outcome, String> {
    let mut push_after = false;
    update(host, workspace_id, |l| {
        push_after = l.push_after;
        l.skip_tip = None;
        l.undo = Some(LinkUndo {
            before,
            after,
            tickets,
        });
    })?;
    let (_, base) = base_of(host, workspace_id)?;
    if let Some(engine) = host.ticket_engine() {
        engine.flag_behind_base_others(workspace_id, 0, &base);
    }
    if !push_after {
        return Ok(Outcome::Done {
            tickets,
            pushed: false,
        });
    }
    Ok(push_base(host, workspace_id, tickets))
}

fn update<H: Host>(
    host: &H,
    workspace_id: &str,
    f: impl FnOnce(&mut hmux_core::store::WorkspaceLink),
) -> Result<(), String> {
    host.state()
        .update_link(
            workspace_id,
            |l| {
                f(l.as_mut()
                    .ok_or_else(|| anyhow::anyhow!("this workspace is not linked"))?);
                Ok(())
            },
            &mut AppSink(host.clone()),
        )
        .map_err(|e| format!("{e:#}"))
}

/// Push the base to its upstream, never forced. Pushed work can't be undone.
fn push_base<H: Host>(host: &H, workspace_id: &str, tickets: u32) -> Outcome {
    set_phase(host, workspace_id, Phase::Pushing);
    let pushed = base_of(host, workspace_id).and_then(|(repo, base)| {
        git_panel::with_write_lock(workspace_id, || git_panel::push_branch(&repo, &base))
    });
    match pushed.and_then(|_| update(host, workspace_id, |l| l.undo = None)) {
        Ok(()) => Outcome::Done {
            tickets,
            pushed: true,
        },
        Err(message) => Outcome::PushFailed { message },
    }
}

/// Push the base because the owner asked.
pub fn push<H: Host>(host: &H, workspace_id: &str) -> Result<(), String> {
    let link = link_of(host, workspace_id).ok_or("this workspace is not linked")?;
    base_of(host, workspace_id)?;
    let tickets = link.undo.map_or(0, |u| u.tickets);
    start(host, workspace_id, Phase::Pushing, move |host, id| {
        Some(push_base(host, id, tickets))
    })
}

/// Take the last Bring in out again, while the base is still exactly its
/// result and nothing of it was pushed.
pub fn undo<H: Host>(host: &H, workspace_id: &str) -> Result<(), String> {
    let link = link_of(host, workspace_id).ok_or("this workspace is not linked")?;
    let done = link.undo.ok_or("there is nothing to undo")?;
    let (repo, base) = base_of(host, workspace_id)?;
    let lock_of_repo = repo_lock(&repo);
    let _merging = lock(&lock_of_repo);
    {
        let links = lock(&host.state().links);
        if links
            .get(workspace_id)
            .is_some_and(|r| r.phase != Phase::Idle)
        {
            return Err(BUSY.into());
        }
    }
    git_panel::with_write_lock(workspace_id, || {
        let base_ref = format!("refs/heads/{base}");
        if tgit::rev(&repo, &base_ref).map_err(|e| format!("{e:#}"))? != done.after {
            return Err(format!("{base} has moved on since; nothing was undone"));
        }
        if !git_ok(&repo, &["branch", "-r", "--contains", &done.after])?.is_empty() {
            return Err("it is already pushed; nothing was undone".into());
        }
        match tgit::checked_out_at(&repo, &base) {
            Some(checkout) => git_ok(&checkout, &["reset", "--quiet", "--keep", &done.before])?,
            None => git_ok(&repo, &["update-ref", &base_ref, &done.before, &done.after])?,
        };
        Ok(())
    })?;
    let sent = git::sent_ref(&link.remote_id);
    if tgit::rev(&repo, &sent).is_ok_and(|s| s == done.after) {
        git::update_ref(&repo, &sent, &done.before)?;
    }
    update(host, workspace_id, |l| {
        l.undo = None;
        // Anything within what was undone counts, also after the remote took
        // the merge back.
        l.skip_tip = Some(done.after.clone());
    })?;
    finish(host, workspace_id, None);
    Ok(())
}

/// Put the last outcome and its Undo away.
pub fn dismiss<H: Host>(host: &H, workspace_id: &str) -> Result<(), String> {
    update(host, workspace_id, |l| l.undo = None)?;
    if let Some(r) = lock(&host.state().links).get_mut(workspace_id) {
        r.outcome = None;
    }
    changed(host, workspace_id);
    Ok(())
}
