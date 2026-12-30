//! Brings agents back after their tmux server died (killed, crashed, or gone with a
//! reboot). Every agent runs in one server, so its death stops them all at once.
//!
//! hmux's tmux config keeps the server up even when empty, so a server that is gone,
//! or another one in its place, always means a death. The session watch checks that
//! before it looks at single sessions ([`tick`]). What was running is taken from the
//! last look at the living server: by the time a death is noticed, the dying agents'
//! own hooks and exits have already changed their statuses.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use hmux_core::claude_sessions;
use hmux_core::ids::AgentId;
use hmux_core::status::Status;
use hmux_core::store::{Agent, AgentKind, Store};
use hmux_core::tmux::{is_tmux_process, restart_command_with, revive_command, ServerId, Tmux};

use crate::acp_runtime::Origin;
use crate::app_state::{default_shell, lock, now_ms, CoreState};
use crate::eventlog;
use crate::hooks_runtime::AppSink;
use crate::host::Host;
use crate::notify::{About, Banner};

/// What a revived agent that was mid-turn is told.
pub const CUT_OFF: &str = "hmux restarted your terminal and your last turn was cut off. \
                           Check where you got to and continue.";

/// Tells the UI a tab's session was replaced, so an open pane attaches again.
pub const PANE_RESTARTED_EVENT: &str = "pane-restarted";

/// Let the dying server and its agents finish exiting first.
const SETTLE: Duration = Duration::from_secs(2);
/// This many deaths within [`BRAKE_WINDOW_MS`] stop the revival.
const BRAKE_DEATHS: usize = 3;
const BRAKE_WINDOW_MS: u64 = 60 * 60 * 1000;
/// An agent not running any more counts as running this long: when the server dies its
/// agents go first, and a look in between must not forget them.
const SEEN_FOR_MS: u64 = 5_000;
/// Looks without an answer from a server whose process lives, before the owner is told.
const UNREACHABLE_ALERT: u32 = 5;
/// Looks at a dead server that ran nobody before it is forgotten: the exit of an adapter
/// that started since the last look may still be on its way (see [`CoreState::note_lost`]).
const EMPTY_LOOKS: u32 = 3;

/// An agent as it was while the server lived.
#[derive(Debug, Clone, PartialEq)]
pub struct Mark {
    pub before: Status,
    /// A Terminal tab that was running Claude Code.
    pub claude: bool,
    /// Who started the turn a subagent was running.
    pub origin: Origin,
}

impl Mark {
    fn of(a: &Agent) -> Mark {
        let turn = a.acp.as_ref().and_then(|i| i.turn.as_ref());
        Mark {
            before: a.status,
            claude: a.claude_active,
            origin: turn
                .and_then(|t| Origin::parse(&t.origin))
                .unwrap_or_default(),
        }
    }
}

/// Runtime state of the recovery (in [`CoreState`]).
#[derive(Default)]
pub struct Recovery {
    /// Running agents at the last look at the living server, and when that was.
    seen: HashMap<String, (Mark, u64)>,
    /// Still to be brought back. The owner stopping or restarting one takes it out.
    reviving: HashMap<String, Mark>,
    /// A recovery runs, or is due at startup: the session watch keeps out.
    active: bool,
    /// The dying agents' exits are all in: from now on an adapter that exits did so by
    /// itself, if a new server answers.
    settled: bool,
    /// The server the revived agents run on, until the recovery ends and it is saved.
    current: Option<ServerId>,
    /// An agent already back went down again: that server died too. The death is counted
    /// and handled once this recovery is over.
    died_again: bool,
    /// The brake tripped at startup, before anything could be shown.
    paused_at_boot: bool,
    /// Agents that startup found running on the new server.
    alive_at_boot: HashSet<String>,
    /// Startup could not reach a server that lives: its agents' files must stay.
    unreachable_at_boot: bool,
    unreachable: u32,
    empty_looks: u32,
}

/// What [`boot::reconcile_store`](crate::boot::reconcile_store) found.
#[derive(Debug, Default, PartialEq)]
pub enum BootDeath {
    #[default]
    None,
    /// The server died since hmux last ran: bring `marks` back. `alive` already are
    /// (hmux ended during a recovery).
    Revive {
        marks: HashMap<String, Mark>,
        alive: HashSet<String>,
    },
    /// It lives but does not answer: nothing can be said about its agents.
    Unreachable,
    /// It keeps dying: they stay stopped.
    Paused,
}

#[derive(Debug, PartialEq)]
enum Server {
    /// The one hmux knows; or the first one, to remember.
    Alive(ServerId),
    /// Never seen one: nothing was lost.
    NotStarted,
    Died,
    /// Its process lives but its socket does not answer: the agents still run.
    Unreachable(ServerId),
}

fn classify(
    known: Option<ServerId>,
    now: Option<ServerId>,
    process_lives: impl Fn(u32) -> bool,
) -> Server {
    match (known, now) {
        (None, None) => Server::NotStarted,
        (None, Some(n)) => Server::Alive(n),
        (Some(k), Some(n)) if k == n => Server::Alive(n),
        (Some(k), _) if process_lives(k.pid) => Server::Unreachable(k),
        (Some(_), _) => Server::Died,
    }
}

/// The server the agents were last on, if it was on this socket.
fn known(core: &CoreState, tmux: &Tmux) -> Option<ServerId> {
    let current = lock(&core.recovery).current.clone();
    current
        .or_else(|| lock(&core.store).tmux_server.clone())
        .filter(|s| s.socket == tmux.socket_name())
}

fn look(core: &CoreState, tmux: &Tmux) -> anyhow::Result<Server> {
    Ok(classify(
        known(core, tmux),
        tmux.server_id()?,
        is_tmux_process,
    ))
}

/// False when the server lives but does not answer, also after a try to get its
/// socket back.
pub(crate) fn reachable(core: &CoreState, tmux: &Tmux) -> bool {
    for i in 0..10 {
        match look(core, tmux) {
            Ok(Server::Unreachable(id)) if i == 0 => recreate_socket(tmux, &id),
            Ok(Server::Unreachable(_)) => {}
            Ok(_) => return true,
            Err(e) => {
                eventlog::log(format!("tmux server check failed: {e:#}"));
                return false;
            }
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    false
}

/// Whether an adapter that just exited went down with the tmux server. A server on its
/// way out can still answer for a moment, so this looks a few times.
pub fn server_died(core: &CoreState, tmux: &Tmux) -> bool {
    for i in 0..4 {
        if i > 0 {
            std::thread::sleep(Duration::from_millis(150));
        }
        if matches!(look(core, tmux), Ok(Server::Died)) {
            let now = tmux.server_id().ok().flatten();
            let mut r = lock(&core.recovery);
            let first_look = r.active && r.settled && r.current.is_none() && !r.died_again;
            if let (true, Some(now)) = (first_look, now) {
                // It ran on the server the others are being brought back on.
                r.current = Some(now);
                continue;
            }
            return true;
        }
    }
    false
}

/// Count a death; false when there were too many lately.
fn allow_revival(deaths: &mut Vec<u64>, now: u64) -> bool {
    deaths.retain(|t| now.saturating_sub(*t) < BRAKE_WINDOW_MS);
    deaths.push(now);
    deaths.len() < BRAKE_DEATHS
}

/// Agents of `store` that a death takes down and whose status says they ran. Claude
/// tabs start on demand, so for them only one that was busy surely had an adapter.
fn running_by_status(store: &Store) -> HashMap<String, Mark> {
    agents(store)
        .filter(|a| {
            if a.has_tmux() {
                a.status != Status::Stopped
            } else {
                matches!(a.status, Status::Running | Status::NeedsYou)
            }
        })
        .map(|a| (a.id.0.clone(), Mark::of(a)))
        .collect()
}

/// The agents whose session is live. Asked when another server answers in place of the
/// dead one: whoever already runs there must not be started again.
fn alive_on(store: &Store, live: &[String]) -> HashSet<String> {
    agents(store)
        .filter(|a| {
            if a.has_tmux() {
                live.contains(&a.session)
            } else {
                live.contains(&crate::acp_runtime::host::session_name(&a.id.0))
            }
        })
        .map(|a| a.id.0.clone())
        .collect()
}

/// tmux recreates a deleted socket when told to (tmux(1), SIGUSR1).
fn recreate_socket(tmux: &Tmux, id: &ServerId) {
    if tmux.socket_file().exists() {
        return;
    }
    eventlog::log(format!(
        "tmux server pid {} lost its socket: recreating it",
        id.pid
    ));
    // SAFETY: plain syscall; the pid was just checked to be a tmux process.
    unsafe { libc::kill(id.pid as i32, libc::SIGUSR1) };
}

fn agents(store: &Store) -> impl Iterator<Item = &Agent> {
    store.workspaces.iter().flat_map(|w| w.agents.iter())
}

fn log_death(when: &str, old: Option<&ServerId>, tmux: &Tmux, revive: usize, allowed: bool) {
    let was = old.map_or("unknown".to_string(), |s| {
        let up = (now_ms() / 1000).saturating_sub(s.start_time);
        format!("pid {} started {up}s ago", s.pid)
    });
    eventlog::log(format!(
        "tmux server gone ({when}) socket {} {was} socket_file_exists={} agents_running={revive} {}",
        tmux.socket_name(),
        tmux.socket_file().exists(),
        if allowed {
            "reviving"
        } else {
            "recovery paused: 3 deaths in 60 min"
        }
    ));
}

/// `log show` predicate for what macOS knows about the death of the server `pid`: tmux's
/// own lines, and app quits. Force Quit on an app also ends every process macOS counts
/// to that app, which can include the server (B-13).
#[cfg(any(test, target_os = "macos"))]
fn postmortem_predicate(pid: Option<u32>) -> String {
    let killed = pid.map_or(String::new(), |p| {
        format!(r#" OR eventMessage CONTAINS "killPID: pid={p}/""#)
    });
    format!(
        r#"process == "tmux" OR eventMessage CONTAINS "tmux" OR (subsystem == "com.apple.dock" AND eventMessage CONTAINS "force quit") OR (subsystem == "com.apple.launchservices" AND category == "quitsupport" AND (eventMessage CONTAINS "coalition pids"{killed}))"#
    )
}

/// The lines of `log show` output worth keeping: the first ones about app quits (the
/// app the owner quit comes before the ones macOS quits along with it), then the last
/// others. Long enough for a whole list of pids.
#[cfg(any(test, target_os = "macos"))]
fn postmortem_lines(out: &str) -> Vec<String> {
    const EACH: usize = 30;
    const MAX_CHARS: usize = 2000;
    let (quits, rest): (Vec<&str>, Vec<&str>) = out
        .lines()
        .skip(1)
        .partition(|l| l.contains("[com.apple.dock:") || l.contains(":quitsupport]"));
    quits
        .iter()
        .take(EACH)
        .chain(&rest[rest.len().saturating_sub(EACH)..])
        .map(|l| l.chars().take(MAX_CHARS).collect())
        .collect()
}

/// macOS says why it killed a process (memory pressure, a crash, a force quit) only in
/// its own log, which is gone within hours: keep what it has about the server `pid` now.
fn log_system_view(pid: Option<u32>) {
    #[cfg(any(test, not(target_os = "macos")))]
    let _ = pid;
    #[cfg(all(target_os = "macos", not(test)))]
    let _ = std::thread::Builder::new()
        .name("hmux-tmux-postmortem".into())
        .spawn(move || {
            let out = std::process::Command::new("/usr/bin/log")
                .args(["show", "--last", "2m", "--info", "--debug"])
                .args(["--style", "compact", "--predicate"])
                .arg(postmortem_predicate(pid))
                .output();
            let Ok(out) = out else { return };
            let lines = postmortem_lines(&String::from_utf8_lossy(&out.stdout));
            eventlog::log(format!(
                "tmux server gone: {} system log lines",
                lines.len()
            ));
            for l in lines {
                eventlog::log(format!("system log: {l}"));
            }
        });
}

impl CoreState {
    /// The owner (or the board) stopped, restarted or removed this agent: a recovery
    /// leaves it alone.
    pub fn forget_revival(&self, agent_id: &str) {
        let mut r = lock(&self.recovery);
        r.seen.remove(agent_id);
        r.reviving.remove(agent_id);
    }

    /// An adapter went down with the server: bring its tab back too, even one that
    /// started after the last look.
    pub fn note_lost(&self, agent_id: &str) {
        let mark = lock(&self.store)
            .agent(&AgentId(agent_id.to_string()))
            .filter(|a| a.status != Status::Stopped)
            .map(Mark::of);
        let Some(mark) = mark else { return };
        let mut r = lock(&self.recovery);
        // One already back, or lost with the server the others are brought back on, went
        // down in a further death: not for this recovery, or that death is never counted.
        let again = r.active && (r.current.is_some() || r.seen.contains_key(agent_id));
        if r.active && !again {
            r.reviving.entry(agent_id.to_string()).or_insert(mark);
        } else {
            r.died_again |= again;
            r.seen
                .entry(agent_id.to_string())
                .or_insert((mark, now_ms()));
        }
    }

    /// Startup could not reach the tmux server, which lives with its agents.
    pub fn tmux_unreachable_at_boot(&self) -> bool {
        lock(&self.recovery).unreachable_at_boot
    }

    /// This agent is about to be brought back.
    pub fn is_reviving(&self, agent_id: &str) -> bool {
        lock(&self.recovery).reviving.contains_key(agent_id)
    }

    /// Agents are about to be brought back after a server death.
    pub fn recovering(&self) -> bool {
        lock(&self.recovery).active
    }

    /// Take what startup found, before the Claude tabs and the board come up.
    /// [`resume_boot`] then does the work.
    pub fn arm_recovery(&self, death: BootDeath) {
        // Everything was stopped: nobody is brought back. A server out of reach
        // still must keep its agents' files.
        if self.quiet() && death != BootDeath::Unreachable {
            return;
        }
        let mut r = lock(&self.recovery);
        match death {
            BootDeath::None => {}
            BootDeath::Paused => r.paused_at_boot = true,
            BootDeath::Unreachable => r.unreachable_at_boot = true,
            BootDeath::Revive { marks, alive } => {
                r.active = true;
                r.settled = true;
                r.reviving = marks;
                r.alive_at_boot = alive;
            }
        }
    }

    fn remember_server(&self, id: ServerId) {
        let mut store = lock(&self.store);
        if store.tmux_server.as_ref() != Some(&id) {
            eventlog::log(format!("tmux server pid {} on {}", id.pid, id.socket));
            store.tmux_server = Some(id);
            if let Err(e) = store.save() {
                eventlog::log(format!("store save failed: {e:#}"));
            }
        }
    }

    /// Note who runs, given the live tmux sessions and connected Claude tabs.
    fn note_running(&self, live: &[String], connected: &HashSet<String>) {
        let now = now_ms();
        let running: Vec<(String, Mark)> = agents(&lock(&self.store))
            .filter(|a| a.status != Status::Stopped)
            .filter(|a| {
                if a.has_tmux() {
                    live.contains(&a.session)
                } else {
                    connected.contains(&a.id.0)
                }
            })
            .map(|a| (a.id.0.clone(), Mark::of(a)))
            .collect();
        let mut r = lock(&self.recovery);
        r.seen
            .retain(|_, (_, at)| now.saturating_sub(*at) < SEEN_FOR_MS);
        for (id, m) in running {
            r.seen.insert(id, (m, now));
        }
    }
}

/// At startup, before the store is reconciled: did the server die since hmux last saw
/// it? Counts the death. The caller keeps the statuses of the agents to revive.
pub fn check_boot(store: &mut Store, tmux: &Tmux) -> BootDeath {
    let known = store
        .tmux_server
        .clone()
        .filter(|s| s.socket == tmux.socket_name());
    let look = || {
        tmux.server_id()
            .map(|now| classify(known.clone(), now, is_tmux_process))
    };
    let mut server = look();
    if let Ok(Server::Unreachable(id)) = &server {
        recreate_socket(tmux, id);
        for _ in 0..10 {
            std::thread::sleep(Duration::from_millis(200));
            server = look();
            if !matches!(server, Ok(Server::Unreachable(_))) {
                break;
            }
        }
    }
    match server {
        Ok(Server::Died) => {}
        Ok(Server::Unreachable(id)) => {
            eventlog::log(format!("tmux server pid {} does not answer", id.pid));
            return BootDeath::Unreachable;
        }
        Ok(_) => return BootDeath::None,
        Err(e) => {
            eventlog::log(format!("tmux server check skipped: {e:#}"));
            return BootDeath::None;
        }
    }
    let live = match tmux.live_sessions() {
        Ok(l) => l,
        Err(e) => {
            eventlog::log(format!("tmux server check skipped: {e:#}"));
            return BootDeath::None;
        }
    };
    let alive = alive_on(store, &live);
    let mut marks = running_by_status(store);
    marks.retain(|id, _| !alive.contains(id));
    let allowed = marks.is_empty() || allow_revival(&mut store.tmux_deaths, now_ms());
    log_death("at startup", known.as_ref(), tmux, marks.len(), allowed);
    if allowed {
        BootDeath::Revive { marks, alive }
    } else {
        store.tmux_server = None;
        BootDeath::Paused
    }
}

/// Bring back what [`CoreState::arm_recovery`] was given. Runs in the background.
pub fn resume_boot<H: Host>(host: &H) {
    let (active, paused) = {
        let r = lock(&host.state().core.recovery);
        (r.active, r.paused_at_boot)
    };
    if paused {
        alert_paused(host);
    }
    if active {
        // The board brought its tickets' tabs up: those agents go on as well, also the
        // ones that were between turns.
        let working = host.ticket_engine().map(|e| e.agents_at_work());
        let ids = working.unwrap_or_default();
        let marks: Vec<(String, Mark)> = {
            let store = lock(&host.state().store);
            ids.iter()
                .filter_map(|id| store.agent(&AgentId(id.clone())))
                .map(|a| (a.id.0.clone(), Mark::of(a)))
                .collect()
        };
        {
            let mut r = lock(&host.state().core.recovery);
            for (id, m) in marks {
                if !r.alive_at_boot.contains(&id) {
                    r.reviving.entry(id).or_insert(m);
                }
            }
        }
        start_reviving(host, Duration::ZERO);
    }
}

/// One look by the session watch (or a pane's exit): the server first, then its sessions.
pub fn tick<H: Host>(host: &H) {
    let state = host.state();
    let core = &state.core;
    let _one = lock(&core.recovery_tick);
    if core.quiet() {
        return crate::stop_all::keep_stopped(host);
    }
    if core.recovering() {
        return;
    }
    let as_of = now_ms();
    let server = match look(core, &state.tmux) {
        Ok(s) => s,
        Err(e) => return eventlog::log(format!("reconcile skipped: {e:#}")),
    };
    let mut sink = AppSink(host.clone());
    match server {
        Server::Alive(id) => {
            {
                let mut r = lock(&core.recovery);
                r.unreachable = 0;
                r.empty_looks = 0;
            }
            core.remember_server(id);
            match state.tmux.live_sessions() {
                Ok(live) => {
                    let connected = state.acp.get().map(|rt| rt.connected_ids());
                    core.note_running(&live, &connected.unwrap_or_default());
                    let ended = state.note_run_ends(&live);
                    core.reconcile_live(&live, as_of, &mut sink);
                    for e in &ended {
                        crate::command_alert::raise(host, e);
                    }
                }
                Err(e) => eventlog::log(format!("reconcile skipped: {e:#}")),
            }
        }
        Server::NotStarted => core.reconcile_live(&[], as_of, &mut sink),
        Server::Unreachable(id) => unreachable_server(host, &id),
        Server::Died => on_death(host),
    }
}

/// The server runs but does not answer. Its agents are alive: nothing is marked stopped
/// and nothing is started twice. A deleted socket (a cleaned `/tmp`) can be repaired.
fn unreachable_server<H: Host>(host: &H, id: &ServerId) {
    let n = {
        let mut r = lock(&host.state().core.recovery);
        r.unreachable = r.unreachable.saturating_add(1);
        r.unreachable
    };
    if n == 1 {
        eventlog::log(format!("tmux server pid {} not answering", id.pid));
    }
    if n < UNREACHABLE_ALERT {
        recreate_socket(&host.state().tmux, id);
    } else if n == UNREACHABLE_ALERT {
        let body = format!(
            "tmux (pid {}) runs but does not answer, so hmux cannot reach your terminals. See events.log.",
            id.pid
        );
        banner(host, None, "Agents unreachable", &body, true);
    }
}

fn on_death<H: Host>(host: &H) {
    let state = host.state();
    let core = &state.core;
    let old = known(core, &state.tmux);
    // Another server may already run in its place, with tabs the owner just started.
    let live = match state.tmux.live_sessions() {
        Ok(l) => l,
        Err(e) => return eventlog::log(format!("tmux recovery waits: {e:#}")),
    };
    let (marks, allowed) = {
        let mut store = lock(&core.store);
        let mut r = lock(&core.recovery);
        let mut marks: HashMap<String, Mark> = running_by_status(&store)
            .into_iter()
            .filter(|(id, _)| {
                store
                    .agent(&AgentId(id.clone()))
                    .is_some_and(Agent::has_tmux)
            })
            .collect();
        marks.extend(r.seen.iter().map(|(id, (m, _))| (id.clone(), m.clone())));
        let alive = alive_on(&store, &live);
        marks.retain(|id, _| !alive.contains(id) && store.agent(&AgentId(id.clone())).is_some());
        if marks.is_empty() && r.empty_looks < EMPTY_LOOKS {
            r.empty_looks += 1;
            return;
        }
        r.seen.clear();
        r.current = None;
        r.died_again = false;
        r.unreachable = 0;
        r.empty_looks = 0;
        let allowed = marks.is_empty() || allow_revival(&mut store.tmux_deaths, now_ms());
        if marks.is_empty() || !allowed {
            store.tmux_server = None;
        } else {
            // The old server stays on record until all are back: should hmux end before
            // that, the next start finds the death and goes on.
            r.active = true;
            r.settled = false;
            r.reviving = marks.clone();
        }
        if let Err(e) = store.save() {
            eventlog::log(format!("store save failed: {e:#}"));
        }
        (marks, allowed)
    };
    log_death("live", old.as_ref(), &state.tmux, marks.len(), allowed);
    log_system_view(old.as_ref().map(|s| s.pid));
    if marks.is_empty() {
        return;
    }
    if allowed {
        return start_reviving(host, SETTLE);
    }
    core.reconcile_live(&live, now_ms(), &mut AppSink(host.clone()));
    alert_paused(host);
    if let Some(rt) = state.acp.get() {
        // Once their exits are in, with those that started after the last look.
        std::thread::sleep(SETTLE);
        let late: Vec<String> = lock(&core.recovery)
            .seen
            .drain()
            .map(|(id, _)| id)
            .collect();
        // Leads first, so no subagent's report wakes one.
        let order = revival_order(&lock(&core.store));
        for (_, id, _) in order {
            if marks.contains_key(&id) || late.contains(&id) {
                rt.give_up(&id, "tmux keeps dying");
            }
        }
    }
}

fn start_reviving<H: Host>(host: &H, delay: Duration) {
    let h = host.clone();
    let spawned = std::thread::Builder::new()
        .name("hmux-tmux-recovery".into())
        .spawn(move || {
            std::thread::sleep(delay);
            lock(&h.state().core.recovery).settled = true;
            revive_all(&h);
        });
    if let Err(e) = spawned {
        eventlog::log(format!("tmux recovery not started: {e}"));
        lock(&host.state().core.recovery).active = false;
    }
}

/// Every agent as (is a subagent, id, name): leads before subagents, else in tab order.
pub(crate) fn revival_order(store: &Store) -> Vec<(bool, String, String)> {
    let mut order: Vec<_> = agents(store)
        .map(|a| {
            let child = a.acp.as_ref().is_some_and(|i| i.parent_id.is_some());
            (child, a.id.0.clone(), a.name.clone())
        })
        .collect();
    order.sort_by_key(|(child, ..)| *child);
    order
}

/// The next agent to bring back; with none left, the recovery is over and the session
/// watch takes over again, from the server they run on now.
fn next_to_revive(core: &CoreState) -> Option<(String, String, Mark)> {
    let mut store = lock(&core.store);
    let mut r = lock(&core.recovery);
    if core.quiet() {
        // Everything was stopped meanwhile: this recovery ends here.
        r.reviving.clear();
        r.current = None;
        r.died_again = false;
    }
    let next = revival_order(&store)
        .into_iter()
        .find_map(|(_, id, name)| r.reviving.get(&id).cloned().map(|m| (id, name, m)));
    if next.is_some() {
        return next;
    }
    let current = r.current.take();
    // Died again before it was even noted: the old one stays on record, so that the next
    // look finds a death.
    if current.is_some() || !r.died_again {
        store.tmux_server = current;
    }
    r.died_again = false;
    if let Err(e) = store.save() {
        eventlog::log(format!("store save failed: {e:#}"));
    }
    r.reviving.clear();
    r.active = false;
    None
}

fn revive_all<H: Host>(host: &H) {
    let state = host.state();
    let core = &state.core;
    let (mut back, mut waiting, mut failed) = (Vec::new(), Vec::new(), 0);
    // Looked up anew each time: an exit that is late may still add one.
    while let Some((id, name, mark)) = next_to_revive(core) {
        match revive(host, &id, &mark) {
            Ok(()) => {
                eventlog::log(format!("revived {id}"));
                if mark.before == Status::NeedsYou {
                    waiting.push(name);
                }
                back.push(id.clone());
            }
            Err(e) => {
                eventlog::log(format!("revive failed {id}: {e:#}"));
                failed += 1;
            }
        }
        let server = state.tmux.server_id().ok().flatten();
        let mut r = lock(&core.recovery);
        r.reviving.remove(&id);
        // Should this server die too, the agents already back are known.
        r.seen.insert(id, (mark, now_ms()));
        if r.current.is_none() && !r.died_again {
            r.current = server;
        }
    }
    if back.is_empty() && failed == 0 {
        return;
    }
    let mut body = format!("tmux restarted; {} agents resumed", back.len());
    if back.len() == 1 {
        body = "tmux restarted; 1 agent resumed".into();
    }
    if !waiting.is_empty() {
        body.push_str(&format!(". Were waiting on you: {}", waiting.join(", ")));
    }
    if failed > 0 {
        body.push_str(&format!(". {failed} could not be resumed"));
    }
    eventlog::log(format!("tmux recovery done: {body}"));
    banner(host, back.first(), "Agents resumed", &body, false);
}

fn revive<H: Host>(host: &H, id: &str, mark: &Mark) -> anyhow::Result<()> {
    let state = host.state();
    // A ticket's agent goes on whatever it was doing: what it waited for (a permission,
    // its own background command) went down too, and nothing else would wake it.
    let cut_off = mark.before == Status::Running
        || host
            .ticket_engine()
            .is_some_and(|e| e.agents_at_work().iter().any(|a| a == id));
    let has_tmux = lock(&state.store)
        .agent(&AgentId(id.to_string()))
        .is_some_and(Agent::has_tmux);
    let mut sink = AppSink(host.clone());
    if !has_tmux {
        let rt = state
            .acp
            .get()
            .ok_or_else(|| anyhow::anyhow!("Claude tabs are off"))?;
        return rt
            .revive(id, cut_off.then_some((CUT_OFF, mark.origin)))
            .inspect_err(|e| rt.give_up(id, &e.to_string()));
    }
    let session = state.tmux_session_of(id)?;
    if state.tmux.live_sessions()?.contains(&session) {
        // The owner was faster.
        return Ok(());
    }
    let args = state.restart_args(id);
    let shell = default_shell();
    let done = state.restart_agent(
        id,
        |kind, resume| {
            let resume = claude_sessions::resumable(resume);
            let args = match kind {
                AgentKind::Claude => state.with_board_mcp(&AgentId(id.to_string()), &args),
                // What the owner typed after `claude` in their terminal is not known.
                _ => String::new(),
            };
            let message = cut_off.then_some(CUT_OFF);
            let terminal = kind == AgentKind::Shell;
            resume
                .filter(|_| kind == AgentKind::Claude || mark.claude)
                .and_then(|r| revive_command(&shell, r, &args, message, terminal))
                .unwrap_or_else(|| restart_command_with(kind, &shell, resume, &args))
        },
        &mut sink,
    );
    if let Err(e) = done {
        // Gone before a new session was tried (its folder, say): it is not running.
        let _ = state.set_status_direct(id, Status::Stopped, "revive failed", &mut sink);
        return Err(e);
    }
    host.emit(PANE_RESTARTED_EVENT, serde_json::json!({ "agentId": id }));
    Ok(())
}

fn alert_paused<H: Host>(host: &H) {
    let body = "tmux died 3 times in an hour; hmux stopped reviving agents. See events.log.";
    banner(host, None, "Agents stopped", body, true);
}

/// `loud`: the owner is needed. Such news is about all agents, whatever `agent`
/// a click opens.
fn banner<H: Host>(host: &H, agent: Option<&String>, title: &str, body: &str, loud: bool) {
    let core = &host.state().core;
    let s = core.settings();
    if !s.banners {
        return eventlog::log(format!("banner suppressed \"{title}\" (banners off)"));
    }
    // A click opens a tab: any will do when the news is about all of them.
    let first = agents(&lock(&core.store)).next().map(|a| a.id.0.clone());
    core.notifier.notify(Banner {
        agent_id: agent.cloned().or(first).unwrap_or_default(),
        title: title.into(),
        body: body.into(),
        sound: loud && s.sound,
        tone: Default::default(),
        ticket: None,
        needs_owner: loud.then_some(About::Everyone),
    });
}

#[cfg(test)]
#[path = "tmux_recovery_tests.rs"]
pub(crate) mod tests;
