//! "Stop hmux and all agents": the server ends every agent, and nothing
//! starts again until the owner opens hmux. `stopped.json` keeps that, so a
//! server killed half-way finishes the stop when it is started again.
//!
//! Only this Mac's own server writes the file. Without one, nothing here
//! changes what hmux does.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::TryLockError;

use hmux_core::ids::AgentId;
use hmux_core::status::Status;
use hmux_core::store::Store;
use hmux_core::tmux::Tmux;
use serde::{Deserialize, Serialize};

use crate::api::{self, AgentIdArgs};
use crate::app_state::{lock, now_ms, CoreState};
use crate::hooks_runtime::AppSink;
use crate::host::Host;
use crate::{eventlog, tmux_recovery};

/// What a refused start answers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stopped;

impl std::fmt::Display for Stopped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("hmux is stopped")
    }
}

impl std::error::Error for Stopped {}

const NOT_LOCAL: &str = "only this Mac's own hmux server can do this";

/// Everything was stopped at `at_ms`. Once `reopened`, `agents` and `projects`
/// are the ones still held: nothing in them starts until the owner starts it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Mark {
    pub at_ms: u64,
    pub reopened: bool,
    pub agents: BTreeSet<String>,
    pub projects: BTreeSet<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct StopReport {
    /// Agents that were not stopped yet.
    pub stopped: usize,
    /// What could not be ended.
    pub failed: Vec<String>,
}

fn everything(store: &Store) -> (BTreeSet<String>, BTreeSet<String>) {
    let agents = store.workspaces.iter().flat_map(|w| &w.agents);
    (
        agents.map(|a| a.id.0.clone()).collect(),
        store.workspaces.iter().map(|w| w.id.0.clone()).collect(),
    )
}

/// The mark in `<data dir>/stopped.json`. One that can't be read still says
/// that hmux was stopped; what is queued by now counts as from before that.
pub(crate) fn load(data_dir: &std::path::Path) -> Option<Mark> {
    let unreadable = || Mark {
        at_ms: now_ms(),
        ..Mark::default()
    };
    let bytes = match std::fs::read(data_dir.join("stopped.json")) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(e) => {
            eventlog::log(format!("stopped.json not read: {e}"));
            return Some(unreadable());
        }
    };
    Some(serde_json::from_slice(&bytes).unwrap_or_else(|e| {
        eventlog::log(format!("stopped.json not understood: {e}"));
        unreadable()
    }))
}

/// The mark's lock is taken last: under it nothing but the file is touched.
impl CoreState {
    fn mark_path(&self) -> PathBuf {
        self.paths.data_dir.join("stopped.json")
    }

    /// Save `mark`, then make it current. One that holds nothing any more goes.
    fn put_mark(&self, cur: &mut Option<Mark>, mark: Mark) -> Result<(), String> {
        let path = self.mark_path();
        if mark.reopened && mark.agents.is_empty() && mark.projects.is_empty() {
            match std::fs::remove_file(&path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    return Err(format!("removing {}: {e}", path.display()))
                }
                _ => *cur = None,
            }
            return Ok(());
        }
        let bytes = serde_json::to_vec(&mark).map_err(|e| e.to_string())?;
        hmux_core::atomic::write(&path, bytes).map_err(|e| format!("{e:#}"))?;
        *cur = Some(mark);
        Ok(())
    }

    /// Everything was stopped and hmux was not opened since: nothing starts.
    pub fn quiet(&self) -> bool {
        lock(&self.stopped).as_ref().is_some_and(|m| !m.reopened)
    }

    /// An error while [`CoreState::quiet`].
    pub(crate) fn may_start(&self) -> anyhow::Result<()> {
        if self.quiet() {
            return Err(Stopped.into());
        }
        Ok(())
    }

    /// The agent was stopped with all others and the owner has not started or
    /// messaged it since.
    pub fn holds_agent(&self, id: &str) -> bool {
        lock(&self.stopped)
            .as_ref()
            .is_some_and(|m| !m.reopened || m.agents.contains(id))
    }

    /// When everything was stopped, while the project's tickets from before that
    /// still wait for the owner to start or resume one.
    pub fn holds_project(&self, id: &str) -> Option<u64> {
        lock(&self.stopped)
            .as_ref()
            .filter(|m| !m.reopened || m.projects.contains(id))
            .map(|m| m.at_ms)
    }

    pub fn release_agent(&self, id: &str) {
        self.release(|m| m.agents.remove(id));
    }

    pub fn release_project(&self, id: &str) {
        self.release(|m| m.projects.remove(id));
    }

    fn release(&self, take: impl FnOnce(&mut Mark) -> bool) {
        let mut cur = lock(&self.stopped);
        let Some(mut m) = cur.clone().filter(|m| m.reopened) else {
            return;
        };
        if !take(&mut m) {
            return;
        }
        if let Err(e) = self.put_mark(&mut cur, m.clone()) {
            // It is free all the same, until hmux is started again.
            eventlog::log(format!("stopped.json not updated: {e}"));
            *cur = Some(m);
        }
    }
}

/// Stop every agent, and start nothing until [`reopened`].
pub fn stop_all<H: Host>(host: &H) -> Result<StopReport, String> {
    let core = &host.state().core;
    if !core.local_server {
        return Err(NOT_LOCAL.into());
    }
    let _one = lock(&core.stopping);
    let (agents, projects) = everything(&lock(&core.store));
    {
        let mut cur = lock(&core.stopped);
        let mark = Mark {
            at_ms: now_ms(),
            reopened: false,
            agents,
            projects,
        };
        core.put_mark(&mut cur, mark)?;
    }
    eventlog::log("stopping every agent: asked by the owner");
    // A look of the session watch from before the mark would note a stopped agent as
    // running. Under this lock it only ever tries for `stopping`: no deadlock.
    drop(lock(&core.recovery_tick));
    Ok(stop_everything(host))
}

/// hmux was opened: schedules run again. What was stopped stays so until the
/// owner starts it.
pub fn reopened<H: Host>(host: &H) -> Result<(), String> {
    let core = &host.state().core;
    if !core.local_server {
        return Err(NOT_LOCAL.into());
    }
    let projects = {
        let _one = lock(&core.stopping);
        let (agents, projects) = everything(&lock(&core.store));
        let mut cur = lock(&core.stopped);
        let Some(mut m) = cur.clone().filter(|m| !m.reopened) else {
            return Ok(());
        };
        m.reopened = true;
        // Without the ones that are gone.
        m.agents.retain(|a| agents.contains(a));
        m.projects.retain(|p| projects.contains(p));
        core.put_mark(&mut cur, m)?;
        projects
    };
    eventlog::log("hmux opened again after a stop");
    if let Some(servers) = core.servers.get() {
        servers.resume();
    }
    if let Some(e) = host.ticket_engine() {
        e.trigger_tick();
        // What was made while stopped is not held.
        projects.iter().for_each(|p| e.schedule(p));
    }
    Ok(())
}

/// At startup: finish the stop this server, or the one before it, was at.
pub(crate) fn finish<H: Host>(host: &H) {
    let core = &host.state().core;
    let _one = lock(&core.stopping);
    if core.quiet() {
        let r = stop_everything(host);
        eventlog::log(format!("stopped before this start: {r:?}"));
    }
}

/// The session watch's look while [`CoreState::quiet`]: end what a stop could
/// not reach, or what was still starting.
pub(crate) fn keep_stopped<H: Host>(host: &H) {
    let state = host.state();
    let _one = match state.core.stopping.try_lock() {
        Ok(g) => g,
        Err(TryLockError::Poisoned(p)) => p.into_inner(),
        Err(TryLockError::WouldBlock) => return,
    };
    if !state.core.quiet() {
        return;
    }
    let left = running(&lock(&state.store));
    if !left.is_empty() || state.tmux.list_sessions().is_ok_and(|l| !l.is_empty()) {
        stop_everything(host);
    }
}

fn running(store: &Store) -> Vec<String> {
    let agents = store.workspaces.iter().flat_map(|w| &w.agents);
    agents
        .filter(|a| a.status != Status::Stopped)
        .map(|a| a.id.0.clone())
        .collect()
}

/// Call with the mark written and `stopping` held.
fn stop_everything<H: Host>(host: &H) -> StopReport {
    let state = host.state();
    let core = &state.core;
    let mut report = StopReport::default();
    if let Some(e) = host.ticket_engine() {
        e.settle_starts();
    }
    if !tmux_recovery::reachable(core, &state.tmux) {
        // Its agents would look gone, and go on. The session watch tries again.
        report.failed.push("tmux does not answer".into());
        return report;
    }
    // Looked up only now: one that was starting is in the store by now.
    let (agents, projects) = everything(&lock(&core.store));
    {
        let mut cur = lock(&core.stopped);
        if let Some(mut m) = cur.clone() {
            m.agents.extend(agents);
            m.projects.extend(projects);
            if cur.as_ref() != Some(&m) {
                if let Err(e) = core.put_mark(&mut cur, m) {
                    eventlog::log(format!("stopped.json not updated: {e}"));
                }
            }
        }
    }
    report.stopped = running(&lock(&core.store)).len();
    // Before the agents: the end of theirs is then no news, and nobody is alerted.
    if let Some(e) = host.ticket_engine() {
        e.block_all_stopped();
    }
    // Subagents first: their ends are then no news to a stopped lead.
    let mut order = tmux_recovery::revival_order(&lock(&core.store));
    order.reverse();
    for (_, id, name) in order {
        let args = AgentIdArgs {
            agent_id: id.clone(),
        };
        if let Err(e) = api::stop_agent(host, args) {
            // A reviewer's tab goes with its review.
            if lock(&core.store).agent(&AgentId(id.clone())).is_some() {
                eventlog::log(format!("stop of {id} failed: {e}"));
                report.failed.push(name);
            }
        }
    }
    // One that was going back to work as everything stopped.
    if let Some(e) = host.ticket_engine() {
        e.block_all_stopped();
    }
    end_sessions(&state.tmux, &mut report);
    if let Some(servers) = core.servers.get() {
        servers.stop_all();
    }
    if report.failed.is_empty() {
        end_empty_tmux(&state.tmux);
        // A blocked ticket's agent shows that it needs the owner: not now.
        // Not in the `for` line: its lock would be held through the loop.
        let left = running(&lock(&core.store));
        for id in left {
            let mut sink = AppSink(host.clone());
            if let Err(e) = core.set_status_direct(&id, Status::Stopped, "stop", &mut sink) {
                eventlog::log(format!("stop of {id} not saved: {e:#}"));
            }
        }
        // The next start must not take the end of this server for a death.
        let mut store = lock(&core.store);
        store.tmux_server = None;
        if let Err(e) = store.save() {
            eventlog::log(format!("store save failed: {e:#}"));
        }
    }
    report
}

/// End what is left on the socket: sessions no agent in the store has, and
/// those of agents whose own stop failed.
fn end_sessions(tmux: &Tmux, report: &mut StopReport) {
    let left = match tmux.list_sessions() {
        Ok(l) => l,
        Err(e) => {
            eventlog::log(format!("sessions not listed: {e:#}"));
            return report.failed.push("tmux sessions".into());
        }
    };
    for session in left {
        match tmux.kill_session_if_exists(&session) {
            Ok(_) => eventlog::log(format!("ended session {session}")),
            Err(e) => {
                eventlog::log(format!("session {session} not ended: {e:#}"));
                report.failed.push(session);
            }
        }
    }
}

/// End the tmux server once nothing runs in it. The next agent then starts one
/// under this server: one that an older hmux app started belongs to that app for
/// macOS, and its Force Quit would end every agent in it.
fn end_empty_tmux(tmux: &Tmux) {
    match tmux.list_sessions() {
        Ok(l) if l.is_empty() => {
            if let Err(e) = tmux.kill_server() {
                eventlog::log(format!("empty tmux server not ended: {e:#}"));
            }
        }
        Ok(l) => eventlog::log(format!("tmux server kept: {} sessions", l.len())),
        Err(e) => eventlog::log(format!("tmux server kept: {e:#}")),
    }
}

#[cfg(test)]
#[path = "stop_all_tests.rs"]
mod tests;
