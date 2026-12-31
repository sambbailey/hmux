//! Startup steps shared by the desktop app and the daemon.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use hmux_core::data_lock::{DataLock, InUse};
use hmux_core::flavor::Flavor;
use hmux_core::ipc::HookServer;
use hmux_core::migrate;
use hmux_core::paths::Paths;
use hmux_core::settings::Settings;
use hmux_core::store::Store;
use hmux_core::tmux::Tmux;

use crate::about_you::{self, AboutYou};
use crate::app_state::{lock, own_exe, settings_path, CoreState};
use crate::host::Host;
use crate::servers::{self, Servers};
use crate::tickets;
use crate::tickets::engine::TicketEngine;
use crate::tmux_recovery::{self, BootDeath};
use crate::{acp_runtime, claude_skill_setup, cli_link, eventlog, hooks_setup, statusline_setup};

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

/// The folder this process runs from, where the sidecars are; empty when unknown.
pub fn exe_dir() -> PathBuf {
    own_exe()
        .ok()
        .and_then(|e| e.parent().map(Path::to_path_buf))
        .unwrap_or_default()
}

/// Mavvy (or Agmen) -> hmux data dir, before anything creates the new one.
/// Skipped when the data dir is `overridden` (tests, e2e), and always in dev.
/// Returns the lines to log once the log is open.
pub fn migrate_data(flavor: Flavor, overridden: bool) -> Vec<String> {
    migrate_data_in(dirs::data_dir(), flavor, overridden)
}

fn migrate_data_in(base: Option<PathBuf>, flavor: Flavor, overridden: bool) -> Vec<String> {
    match base {
        Some(base) if !overridden && flavor.runs_legacy_migration() => {
            migrate::migrate_data_dir(&base)
        }
        _ => vec![],
    }
}

/// `hmux` for agents: link it next to the data, never fatal.
pub fn link_command(paths: &Paths, exe_dir: &Path) {
    if exe_dir.as_os_str().is_empty() {
        eventlog::log("hmux cli link skipped: no executable dir");
    } else if let Err(e) = cli_link::ensure(&paths.data_dir, exe_dir) {
        eventlog::log(format!("hmux cli link skipped: {e}"));
    }
}

/// The tmux the agents live in. `socket_override`: `HMUX_TMUX_SOCKET`.
pub fn open_tmux(
    paths: &Paths,
    flavor: Flavor,
    socket_override: Option<OsString>,
) -> anyhow::Result<Tmux> {
    let mut socket = hmux_core::paths::tmux_socket_name_for(socket_override.clone(), flavor);
    let mut tmux = Tmux::new(&socket, paths.tmux_conf.clone())?;
    if flavor.runs_legacy_migration()
        && socket_override.is_none_or(|s| s.to_string_lossy().trim().is_empty())
    {
        // Carry a live Mavvy (or Agmen) tmux server over to the `hmux` socket name.
        let dir = migrate::tmux_socket_dir(std::env::var_os("TMUX_TMPDIR"));
        let m = migrate::migrate_tmux_socket(&dir, |p| migrate::tmux_answers(tmux.bin(), p));
        for line in m.log {
            eventlog::log(line);
        }
        if m.name != socket {
            socket = m.name;
            tmux = Tmux::new(&socket, paths.tmux_conf.clone())?;
        }
    }
    eventlog::log(format!("tmux ok socket {socket}"));
    // An already-running server may have inherited another terminal's
    // identity (TERM_PROGRAM=ghostty, TERMINFO, ...) from whoever started it.
    match tmux.scrub_global_env() {
        Ok(removed) if !removed.is_empty() => {
            eventlog::log(format!("tmux global env scrubbed: {}", removed.join(" ")))
        }
        Ok(_) => {}
        Err(e) => eventlog::log(format!("tmux global env scrub skipped: {e:#}")),
    }
    Ok(tmux)
}

/// Claude Code's side of hmux: the hooks, then the status line and the skill
/// if they are on. Failures are logged, never fatal. Dev and QA never touch
/// Claude Code's settings.
pub fn claude_setup(flavor: Flavor, paths: &Paths, settings: &Settings, exe_dir: &Path) {
    claude_setup_at(flavor, paths, settings, exe_dir, settings_path().as_deref());
}

fn claude_setup_at(
    flavor: Flavor,
    paths: &Paths,
    settings: &Settings,
    exe_dir: &Path,
    claude_settings: Option<&Path>,
) {
    let hook = exe_dir.join("hmux-hook");
    let hook = (!exe_dir.as_os_str().is_empty() && hook.is_file()).then_some(hook);
    let hook = hook.as_deref();
    let _ = hooks_setup::install_for_at(flavor, claude_settings, hook, false);
    eventlog::log(format!("settings loaded {settings:?}"));
    // Setting on but our statusLine missing or at an old path (app moved
    // or updated): put it back.
    let _ = statusline_setup::repair_at(
        flavor,
        claude_settings,
        hook,
        &paths.statusline_backup,
        settings.hmux_statusline,
    );
    // Skill opted in: keep it in place.
    if settings.hmux_skill {
        let _ = claude_skill_setup::apply_at(flavor, claude_settings.and_then(Path::parent), true);
    }
}

/// Turn on "About you" for the user's own machine. Dev and QA get no Claude
/// folder, so they never write the real rules file.
pub fn start_about_you<H: Host>(host: H, core: &CoreState, flavor: Flavor) {
    let claude_dir = flavor
        .manages_hooks()
        .then(claude_skill_setup::real_claude_dir)
        .flatten();
    let about = AboutYou::new(
        &core.paths.data_dir,
        claude_dir,
        Box::new(move |dto| host.emit(about_you::EVENT, serde_json::json!(dto))),
    );
    let _ = core.about_you.set(about);
}

/// Turn on saved servers for the owner's own machine, and connect to them.
pub fn start_servers<H: Host>(host: H, core: &CoreState) {
    let dir = &core.paths.data_dir;
    let started = Servers::start(
        dir,
        Servers::real_ssh(dir),
        servers::Timing::default(),
        core.quiet(),
        move || host.emit(servers::EVENT, serde_json::json!({})),
    );
    let _ = core.servers.set(started);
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
            crate::unsaved::tick(&host);
            tmux_recovery::tick(&host);
            if let Some(engine) = host.ticket_engine() {
                engine.limit_tick();
                engine.disk_tick();
                engine.trigger_tick();
                engine.branch_tick();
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
            // Tabs made before `ticket_of` was kept.
            let marked = db
                .ticket_tabs()
                .and_then(|tabs| ticket_host.mark_ticket_tabs(&tabs));
            if let Err(e) = marked {
                eventlog::log(format!("ticket tabs not marked: {e:#}"));
            }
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
        rt.set_bridge(acp_runtime::host::Host::bridge(h.clone()));
        let (core, tmux) = (state.core.clone(), state.tmux.clone());
        rt.set_server_died(Arc::new(move || tmux_recovery::server_died(&core, &tmux)));
        // After a stop of everything they are left over too.
        let n = if state.core.quiet() {
            0
        } else {
            rt.reconnect_all()
        };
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
        // An app that loaded before the board was up has no state of the
        // checks reconcile started again.
        host.emit("workspaces-changed", serde_json::json!({}));
    }
    // A check worktree a quit left part way through a Bring in.
    crate::link::bring::clean_up(host);
    // A Claude tab saved busy whose host died while hmux was closed isn't running anything.
    rt.idle_unreconnected();
    rt.set_worktree_root(state.core.paths.data_dir.join("worktrees"));
    // Before anything else can start an agent, and with the board there to block its tickets.
    crate::stop_all::finish(host);
    // Before anything is delivered.
    crate::term_wait::after_restart(&state.core);
    // What was queued at the last quit; before the sweep for unanswered questions.
    rt.resume_queues();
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
pub fn reconcile_store(store: &mut Store, tmux: &Tmux) -> anyhow::Result<BootDeath> {
    if let Err(e) = tmux.guard(&store.dir().join("events.log")) {
        eventlog::log(format!("tmux guard not set: {e:#}"));
    }
    let death = tmux_recovery::check_boot(store, tmux);
    match tmux.live_sessions() {
        // Its agents live, only out of reach: none is stopped.
        _ if death == BootDeath::Unreachable => {}
        Ok(live) => {
            // A command that finished while hmux was closed: old news, no alert.
            let _ = crate::app_state::note_run_ends(store, tmux, &live);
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

    /// A base folder holding a data folder from before the rename.
    fn legacy_base() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join("Mavvy")).unwrap();
        std::fs::write(d.path().join("Mavvy/store.json"), "{}").unwrap();
        d
    }

    #[test]
    fn an_overridden_folder_is_never_migrated() {
        let d = legacy_base();
        let migrate = |flavor, over| migrate_data_in(Some(d.path().into()), flavor, over);
        assert!(migrate(Flavor::Prod, true).is_empty());
        for flavor in [Flavor::Dev, Flavor::Qa] {
            assert!(migrate(flavor, false).is_empty(), "{flavor:?}");
        }
        assert!(!d.path().join("hmux").exists());
        // Prod on its own folder is.
        assert!(!migrate(Flavor::Prod, false).is_empty());
        assert!(d.path().join("hmux/store.json").exists());
        assert!(migrate_data_in(None, Flavor::Prod, false).is_empty());
    }

    #[test]
    fn link_command_links_the_command() {
        let d = tempfile::tempdir().unwrap();
        let paths = Paths::at(&d.path().join("data"));
        let link = paths.data_dir.join("bin/hmux");
        // No sidecar, or no known folder: not an error, and no link.
        link_command(&paths, d.path());
        link_command(&paths, Path::new(""));
        assert!(link.symlink_metadata().is_err());
        std::fs::write(d.path().join("hmux-cli"), "").unwrap();
        link_command(&paths, d.path());
        assert_eq!(
            std::fs::read_link(&link).unwrap(),
            d.path().join("hmux-cli")
        );
    }

    #[test]
    fn open_tmux_uses_the_override() {
        let d = tempfile::tempdir().unwrap();
        let paths = Paths::at(d.path());
        paths.ensure().unwrap();
        // No server is started: nothing runs on this socket.
        let name = format!("hmux-test-boot-{}", std::process::id());
        let tmux = open_tmux(&paths, Flavor::Prod, Some(name.clone().into())).unwrap();
        assert_eq!(tmux.socket_name(), name);
    }

    #[test]
    fn claude_setup_installs_what_is_on_for_prod_only() {
        let d = tempfile::tempdir().unwrap();
        let paths = Paths::at(&d.path().join("data"));
        paths.ensure().unwrap();
        let exe_dir = d.path().join("MacOS");
        std::fs::create_dir(&exe_dir).unwrap();
        let hook = exe_dir.join("hmux-hook");
        let claude = d.path().join("claude");
        let file = claude.join("settings.json");
        let on = Settings {
            hmux_statusline: true,
            hmux_skill: true,
            ..Settings::default()
        };
        // Its own copy of Claude's settings: never the real ones.
        let run = |flavor, settings: &Settings| {
            claude_setup_at(flavor, &paths, settings, &exe_dir, Some(&file));
        };

        // Without the sidecar nothing is installed, and nothing fails.
        run(Flavor::Prod, &Settings::default());
        assert!(!file.exists());
        std::fs::write(&hook, "").unwrap();
        run(Flavor::Dev, &on);
        run(Flavor::Qa, &on);
        assert!(!claude.exists());

        run(Flavor::Prod, &Settings::default());
        assert!(hmux_core::installer::hooks_installed(&file, &hook).unwrap());
        assert!(!std::fs::read_to_string(&file)
            .unwrap()
            .contains("statusLine"));
        assert!(!claude_skill_setup::is_installed(&claude));

        run(Flavor::Prod, &on);
        assert!(std::fs::read_to_string(&file)
            .unwrap()
            .contains("statusLine"));
        assert!(claude_skill_setup::is_installed(&claude));
    }
}
