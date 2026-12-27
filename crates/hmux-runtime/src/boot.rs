//! Startup steps shared by the desktop app and the daemon.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use hmux_core::data_lock::{DataLock, InUse};
use hmux_core::ipc::HookServer;
use hmux_core::paths::Paths;
use hmux_core::store::Store;

use crate::app_state::lock;
use crate::host::Host;
use crate::tickets;
use crate::tickets::engine::TicketEngine;
use crate::tmux_recovery::{self, BootDeath};
use crate::{acp_runtime, eventlog};

/// How often agent tmux sessions are checked for a live pane.
const SESSION_WATCH_INTERVAL: Duration = Duration::from_secs(2);
/// How long [`claim`] waits for another hmux to let go: the updater can start
/// the new app while the old one is still exiting.
const CLAIM_WAIT: Duration = Duration::from_secs(2);
const CLAIM_RETRY: Duration = Duration::from_millis(50);

/// What makes this process the one hmux on its data folder. Keep `lock` for
/// the life of the process. `hooks` is bound, not yet served: hand it to
/// [`crate::hooks_runtime::start`].
pub struct Claim {
    pub lock: DataLock,
    pub hooks: HookServer,
}

/// Take the data folder's lock, then the hook socket (which an hmux from
/// before the lock holds alone). Call it before reading or writing anything
/// in the folder.
pub fn claim(paths: &Paths) -> anyhow::Result<Claim> {
    let deadline = Instant::now() + CLAIM_WAIT;
    loop {
        match try_claim(paths) {
            Err(e) if e.is::<InUse>() && Instant::now() < deadline => {
                std::thread::sleep(CLAIM_RETRY)
            }
            done => return done,
        }
    }
}

/// One try. A refused socket drops the lock again, so two starters can't each
/// hold half.
fn try_claim(paths: &Paths) -> anyhow::Result<Claim> {
    let lock = DataLock::acquire(&paths.data_dir)?;
    let hooks = HookServer::bind(&paths.socket)?;
    Ok(Claim { lock, hooks })
}

/// Background reconcile: an agent whose session was killed externally or
/// whose process exited (dead pane, kept by remain-on-exit) becomes Stopped
/// while the host runs, not only at the next launch. Agents lost with their whole
/// tmux server are brought back, now or whenever it dies (see [`tmux_recovery`]).
pub fn start_session_watch<H: Host>(host: H) {
    tmux_recovery::resume_boot(&host);
    let spawned = std::thread::Builder::new()
        .name("hmux-session-watch".into())
        .spawn(move || loop {
            std::thread::sleep(SESSION_WATCH_INTERVAL);
            tmux_recovery::tick(&host);
            if let Some(engine) = host.ticket_engine() {
                engine.limit_tick();
                engine.trigger_tick();
            }
        });
    if let Err(e) = spawned {
        eventlog::log(format!("session watch not started: {e}"));
    }
}

/// Open the ticket database and hand the engine to the Claude tabs (their
/// `ticket_*` tools and events). A database that will not open leaves the
/// board off; it never blocks startup.
pub fn start_ticket_board<H: Host>(host: &H, rt: &acp_runtime::AcpRuntime) -> Option<TicketEngine> {
    let path = host.state().core.paths.data_dir.join("hmux.db");
    match tickets::db::Db::open(&path) {
        Ok(db) => {
            let ticket_host = Arc::new(tickets::host::AppTicketHost::new(host.clone()));
            let engine = TicketEngine::new(db, ticket_host);
            // After ACP reconnect (`tab_alive` must see the reconnected tabs) and
            // before anything can reach the engine (tools, commands, events), so
            // reconcile never races a live call.
            engine.reconcile_all();
            rt.set_ticket_tools(Arc::new(engine.clone()));
            let probe = engine.clone();
            *lock(&host.state().core.is_ticket_tab) = Some(Arc::new(move |id: &str| {
                acp_runtime::TicketTools::has_ticket_history(&probe, id)
            }));
            Some(engine)
        }
        Err(e) => {
            eventlog::log(format!("ticket board off: {e:#}"));
            None
        }
    }
}

/// Everything after the Claude-tab runtime exists (`state.acp` set): the
/// subagent tools, reattaching hosted tabs, the ticket board, and leftovers
/// from before the last quit. `on_engine` receives the board engine so the
/// caller can keep it where its `Host` finds it.
pub fn finish_acp<H: Host>(
    host: &H,
    hook: Option<PathBuf>,
    acp_host: Option<Arc<acp_runtime::host::Host>>,
    on_engine: impl FnOnce(TicketEngine),
) {
    let state = host.state();
    let Some(rt) = state.acp.get() else { return };
    // Subagent tools for Claude tabs need the hmux-hook sidecar.
    if let Some(hook) = hook {
        let socket = state.core.paths.socket.to_string_lossy().into_owned();
        rt.enable_mcp(socket, hook.to_string_lossy().into_owned());
    }
    if let Some(h) = acp_host {
        let attach = h.clone();
        rt.set_attacher(Arc::new(move |id: &str| attach.attach(id)));
        let kill = h.clone();
        rt.set_killer(Arc::new(move |id: &str| kill.kill(id)));
        let (core, tmux) = (state.core.clone(), state.tmux.clone());
        rt.set_server_died(Arc::new(move || tmux_recovery::server_died(&core, &tmux)));
        let n = rt.reconnect_all();
        // Hosts nothing reconnected to (dead, unknown agent, not answering) and
        // their files are left over: end them.
        // Not when their server is only out of reach: they live, and need those files.
        let swept = if state.core.tmux_unreachable_at_boot() {
            0
        } else {
            h.sweep(&|id| rt.connected(id))
        };
        eventlog::log(format!("acp reconnected {n} tab(s), swept {swept} host(s)"));
    }
    if let Some(engine) = start_ticket_board(host, rt) {
        on_engine(engine);
    }
    // A Claude tab saved busy whose host died while hmux was closed isn't running anything.
    rt.idle_unreconnected();
    rt.set_worktree_root(state.core.paths.data_dir.join("worktrees"));
    // A subagent finished before the last quit and its lead was never told.
    rt.deliver_pending_all();
}

/// The built-in Home workspace at ~ (adopts an existing ~ project), saved
/// when it changed. Never fails startup: returns the line to log (empty when
/// nothing changed); the first-run card stays the fallback.
pub fn ensure_home_step(store: &mut Store, home: Option<&Path>) -> String {
    let Some(home) = home else {
        return "home workspace skipped: no home dir".into();
    };
    match store.ensure_home(home) {
        Ok(true) => match store.save() {
            Ok(()) => "home workspace ensured".into(),
            Err(e) => format!("home workspace save failed: {e:#}"),
        },
        Ok(false) => String::new(),
        Err(e) => format!("home workspace skipped: {e:#}"),
    }
}

/// Reconcile the store with the live tmux sessions (orphans are logged, not
/// killed), then make sure Home exists. Agents lost with their tmux server keep their
/// status and are returned: hand them to `CoreState::arm_recovery`.
pub fn reconcile_store(
    store: &mut Store,
    tmux: &hmux_core::tmux::Tmux,
) -> anyhow::Result<BootDeath> {
    if let Err(e) = tmux.guard(&store.dir().join("events.log")) {
        eventlog::log(format!("tmux guard not set: {e:#}"));
    }
    let death = tmux_recovery::check_boot(store, tmux);
    match tmux.live_sessions() {
        // Its agents live, only out of reach: none is stopped.
        _ if death == BootDeath::Unreachable => {}
        Ok(live) => {
            let orphans = store.reconcile(&live);
            if let BootDeath::Revive { marks, .. } = &death {
                for a in store.workspaces.iter_mut().flat_map(|w| &mut w.agents) {
                    if let Some(m) = marks.get(&a.id.0) {
                        a.status = m.before;
                        a.claude_active = m.claude;
                    }
                }
            }
            for o in &orphans {
                eventlog::log(format!("orphan tmux session {o} (no store record)"));
            }
            store.save()?;
            eventlog::log(format!("reconciled {} live session(s)", live.len()));
        }
        Err(e) => eventlog::log(format!("reconcile skipped: {e:#}")),
    }
    let line = ensure_home_step(store, dirs::home_dir().as_deref());
    if !line.is_empty() {
        eventlog::log(line);
    }
    Ok(death)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hmux_core::hook_event::{HookEvent, HookMessage};
    use hmux_core::ipc;

    #[test]
    fn home_step_logs_save_failure_and_carries_on() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let blocker = d.path().join("blocker");
        let mut store = Store::load(&blocker.join("store.json")).unwrap();
        // The store's parent is now a file, so save() must fail.
        std::fs::write(&blocker, "").unwrap();
        let line = ensure_home_step(&mut store, Some(&home));
        assert!(line.starts_with("home workspace save failed:"), "{line}");
        assert!(store.home_id().is_some(), "Home still shown this run");
    }

    #[test]
    fn home_step_saves_only_on_change() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let path = d.path().join("store.json");
        let mut store = Store::load(&path).unwrap();
        assert_eq!(
            ensure_home_step(&mut store, Some(&home)),
            "home workspace ensured"
        );
        assert!(path.exists());
        assert_eq!(ensure_home_step(&mut store, Some(&home)), "");
        assert_eq!(
            ensure_home_step(&mut store, None),
            "home workspace skipped: no home dir"
        );
    }

    fn hook() -> HookMessage {
        HookMessage {
            agent_id: "a000001".into(),
            event: HookEvent::PromptSubmitted,
            ts_ms: 1,
            pane: None,
            sub: None,
            origin: None,
        }
    }

    #[test]
    fn claim_refuses_while_an_older_hmux_holds_the_socket() {
        let d = tempfile::tempdir().unwrap();
        let paths = Paths::at(d.path());
        // An hmux from before the lock: the socket, and no lock.
        let older = HookServer::bind(&paths.socket).unwrap();
        let e = claim(&paths).err().expect("refused").to_string();
        assert!(e.contains("another hmux is running"), "{e}");
        drop(older);
        claim(&paths).unwrap();
    }

    #[test]
    fn claim_waits_for_an_owner_that_is_exiting() {
        let d = tempfile::tempdir().unwrap();
        let paths = Paths::at(d.path());
        let first = claim(&paths).unwrap();
        let exiting = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            drop(first);
        });
        claim(&paths).unwrap();
        exiting.join().unwrap();
    }

    #[test]
    fn claim_does_not_wait_on_any_other_error() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("file");
        std::fs::write(&file, "").unwrap();
        let start = Instant::now();
        assert!(claim(&Paths::at(&file.join("data"))).is_err());
        assert!(start.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn a_message_sent_between_claim_and_serving_is_delivered() {
        let d = tempfile::tempdir().unwrap();
        let paths = Paths::at(d.path());
        let claim = claim(&paths).unwrap();
        ipc::send(&paths.socket, &hook(), Duration::from_millis(300)).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let tx = std::sync::Mutex::new(tx);
        claim.hooks.spawn(move |m| {
            let _ = tx.lock().unwrap().send(m);
        });
        assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), hook());
    }
}
