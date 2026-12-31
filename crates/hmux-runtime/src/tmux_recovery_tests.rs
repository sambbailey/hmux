//! The recovery against real tmux servers on private sockets.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use hmux_core::ids::WorkspaceId;
use hmux_core::paths::Paths;
use serde_json::Value;

use super::*;
use crate::app_state::AppState;
use crate::notify::Notifier;
use crate::tickets::engine::TicketEngine;

type Banners = Arc<Mutex<Vec<Banner>>>;

struct RecNotify(Banners);
impl Notifier for RecNotify {
    fn request_permission(&self) {}
    fn notify(&self, b: Banner) {
        lock(&self.0).push(b);
    }
}

struct Server {
    tmux: Tmux,
    dir: hmux_test_util::GoneDir,
}
impl Server {
    fn kill(&self) {
        crate::test_tmux::kill_and_wait(&self.tmux);
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.tmux.kill_server();
    }
}

struct TestHost {
    state: Arc<AppState>,
    events: Arc<Mutex<Vec<(String, Value)>>>,
    banners: Banners,
    server: std::sync::Weak<Server>,
    /// Held by a host the test made, not by its clones: a Claude runtime's
    /// sink keeps a clone for good, and would keep the server's tmux and
    /// folder with it.
    _made: Option<Arc<Server>>,
    poller: Arc<crate::usage_poller::Poller>,
    ws: WorkspaceId,
}

impl Clone for TestHost {
    fn clone(&self) -> Self {
        TestHost {
            state: self.state.clone(),
            events: self.events.clone(),
            banners: self.banners.clone(),
            server: self.server.clone(),
            _made: None,
            poller: self.poller.clone(),
            ws: self.ws.clone(),
        }
    }
}

impl Host for TestHost {
    fn emit(&self, event: &str, payload: Value) {
        lock(&self.events).push((event.into(), payload));
    }
    fn state(&self) -> &AppState {
        &self.state
    }
    fn ticket_engine(&self) -> Option<&TicketEngine> {
        None
    }
    fn poller(&self) -> &Arc<crate::usage_poller::Poller> {
        &self.poller
    }
    fn window_active(&self) -> Option<bool> {
        None
    }
}

fn host() -> TestHost {
    static N: AtomicUsize = AtomicUsize::new(0);
    hmux_core::tmux::sweep_dead_test_servers();
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::at(dir.path());
    paths.ensure().unwrap();
    let socket = format!(
        "hmux-test-recovery-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    );
    let tmux = Tmux::for_tests(&socket, paths.tmux_conf.clone()).unwrap();
    let mut store = Store::load(&paths.store).unwrap();
    let ws = store.add_workspace("p", dir.path()).unwrap().0;
    let server = Arc::new(Server {
        tmux,
        dir: hmux_test_util::GoneDir(dir),
    });
    launch(server, store, ws, BootDeath::None)
}

/// hmux starting over `store`.
fn launch(server: Arc<Server>, store: Store, ws: WorkspaceId, death: BootDeath) -> TestHost {
    let banners = Banners::default();
    let paths = Paths::at(server.dir.path());
    let core = Arc::new(CoreState::new(
        store,
        paths,
        Box::new(RecNotify(banners.clone())),
    ));
    core.arm_recovery(death);
    TestHost {
        poller: Arc::new(crate::usage_poller::Poller::new(core.clone())),
        state: Arc::new(AppState::new(core, server.tmux.clone())),
        events: Default::default(),
        banners,
        server: Arc::downgrade(&server),
        _made: Some(server),
        ws,
    }
}

impl TestHost {
    fn server(&self) -> Arc<Server> {
        self.server.upgrade().expect("the test holds the server")
    }
    fn spawn(&self) -> String {
        let cmd = Some(vec!["sleep".into(), "300".into()]);
        let id = self
            .state
            .spawn_agent_kind(&self.ws, None, AgentKind::Shell, cmd)
            .unwrap();
        id.0
    }
    fn status(&self, id: &str) -> Status {
        let store = lock(&self.state.store);
        store.agent(&AgentId(id.into())).unwrap().status
    }
    fn set_status(&self, id: &str, to: Status) {
        let mut store = lock(&self.state.store);
        store.agent_mut(&AgentId(id.into())).unwrap().status = to;
        store.save().unwrap();
    }
    fn is_live(&self, id: &str) -> bool {
        let session = self.state.tmux_session_of(id).unwrap();
        self.server()
            .tmux
            .live_sessions()
            .unwrap()
            .contains(&session)
    }
    fn recovered(&self) {
        let end = Instant::now() + Duration::from_secs(60);
        while self.state.recovering() {
            assert!(Instant::now() < end, "recovery did not finish");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    fn restarted(&self) -> Vec<String> {
        let mut ids: Vec<String> = lock(&self.events)
            .iter()
            .filter(|(e, _)| e == PANE_RESTARTED_EVENT)
            .map(|(_, v)| v["agentId"].as_str().unwrap().to_string())
            .collect();
        ids.sort();
        ids
    }
    fn banner_titles(&self) -> Vec<String> {
        lock(&self.banners)
            .iter()
            .map(|b| b.title.clone())
            .collect()
    }
}

fn id(pid: u32) -> ServerId {
    ServerId {
        socket: "s".into(),
        pid,
        start_time: 1,
    }
}

#[test]
fn a_server_is_dead_only_when_its_process_is_gone_too() {
    let (dead, lives) = (|_| false, |_| true);
    assert_eq!(classify(None, None, dead), super::Server::NotStarted);
    let alive = super::Server::Alive(id(1));
    assert_eq!(classify(None, Some(id(1)), dead), alive);
    assert_eq!(classify(Some(id(1)), Some(id(1)), dead), alive);
    assert_eq!(classify(Some(id(1)), None, dead), super::Server::Died);
    assert_eq!(
        classify(Some(id(1)), Some(id(2)), dead),
        super::Server::Died
    );
    let hidden = super::Server::Unreachable(id(1));
    assert_eq!(classify(Some(id(1)), None, lives), hidden);
    assert_eq!(classify(Some(id(1)), Some(id(2)), lives), hidden);
}

/// From the death of 2026-12-27 (B-13), shortened.
#[test]
fn the_postmortem_keeps_the_force_quit_that_took_the_server_down() {
    let tmux = "2026-12-27 18:58:12.235 A  tmux[53608:47fec81] (libsystem_info.dylib) Retrieve User by ID\n";
    let click = "2026-12-27 18:58:12.200 Df Dock[71324:5a259b5] [com.apple.dock:tile] Calling force quit asn=(0x0 0x7047040)";
    let list = format!(
        "2026-12-27 18:58:12.223 Db Dock[71324:5a259b5] [com.apple.launchservices:quitsupport] _LSForceQuitApplication: asn=0x0-0x7047040 \"Google Chrome\" (62652), coalition pids to consider killing:[{}, 53608].",
        ", 18423".repeat(80)
    );
    let kill = "2026-12-27 18:58:12.231 Db Dock[71324:5a259b5] [com.apple.launchservices:quitsupport] killPID: pid=53608/<private> hard=NO succeeded";
    let out = format!(
        "Timestamp               Ty Process[PID:TID]\n{click}\n{list}\n{kill}\n{}",
        tmux.repeat(100)
    );
    let kept = postmortem_lines(&out);
    assert_eq!(kept[..3], [click.to_string(), list, kill.to_string()]);
    assert_eq!(kept.len(), 33, "tmux's own chatter is capped");
    assert!(postmortem_lines("").is_empty());
}

#[test]
fn the_postmortem_asks_for_the_signal_to_this_server() {
    assert!(postmortem_predicate(Some(53608)).contains(r#""killPID: pid=53608/""#));
    assert!(!postmortem_predicate(None).contains("killPID"));
}

#[test]
fn the_third_death_within_an_hour_stops_the_revival() {
    let mut deaths = vec![];
    let min = 60_000;
    assert!(allow_revival(&mut deaths, 100 * min));
    assert!(allow_revival(&mut deaths, 110 * min));
    assert!(!allow_revival(&mut deaths, 120 * min));
    assert!(!allow_revival(&mut deaths, 130 * min));
    // Quiet for an hour: it starts over.
    assert!(allow_revival(&mut deaths, 200 * min));
    assert_eq!(deaths, [200 * min]);
}

#[test]
fn agents_come_back_after_their_server_is_killed_but_a_stopped_one_does_not() {
    let h = host();
    let (a, b, stopped) = (h.spawn(), h.spawn(), h.spawn());
    tick(&h);
    h.state
        .stop_agent(&stopped, &mut AppSink(h.clone()))
        .unwrap();
    let first = h.server().tmux.server_id().unwrap().unwrap();
    h.server().kill();
    // The dying agents' own exits get in first.
    h.set_status(&a, Status::Stopped);
    tick(&h);
    assert!(h.state.recovering());
    h.recovered();
    assert!(h.is_live(&a) && h.is_live(&b));
    assert!(!h.is_live(&stopped));
    assert_eq!(h.status(&stopped), Status::Stopped);
    let mut back = vec![a.clone(), b.clone()];
    back.sort();
    assert_eq!(h.restarted(), back);
    assert_eq!(h.banner_titles(), ["Agents resumed"]);
    assert_eq!(lock(&h.banners)[0].needs_owner, None);
    let now = lock(&h.state.store).tmux_server.clone().unwrap();
    assert_ne!(now, first);
    // Settled: the next look finds nothing to do.
    tick(&h);
    assert!(!h.state.recovering());
    assert_eq!(h.status(&a), Status::Idle);
}

#[test]
fn one_agent_ending_is_no_death_even_when_it_was_the_last() {
    let h = host();
    let a = h.spawn();
    tick(&h);
    let session = h.state.tmux_session_of(&a).unwrap();
    h.server().tmux.kill_session(&session).unwrap();
    tick(&h);
    assert!(!h.state.recovering());
    assert_eq!(h.status(&a), Status::Stopped);
    assert!(lock(&h.state.store).tmux_deaths.is_empty());
}

#[test]
fn one_stopped_by_the_owner_during_the_recovery_stays_stopped() {
    let h = host();
    let a = h.spawn();
    tick(&h);
    h.server().kill();
    tick(&h);
    h.state.stop_agent(&a, &mut AppSink(h.clone())).unwrap();
    h.recovered();
    assert!(!h.is_live(&a));
    assert_eq!(h.status(&a), Status::Stopped);
}

#[test]
fn a_server_that_keeps_dying_is_left_dead() {
    let h = host();
    let a = h.spawn();
    tick(&h);
    lock(&h.state.store).tmux_deaths = vec![now_ms() - 2_000, now_ms() - 1_000];
    h.server().kill();
    tick(&h);
    assert!(!h.state.recovering());
    assert_eq!(h.status(&a), Status::Stopped);
    assert_eq!(h.banner_titles(), ["Agents stopped"]);
    assert_eq!(lock(&h.banners)[0].needs_owner, Some(About::Everyone));
    tick(&h);
    assert_eq!(h.banner_titles().len(), 1, "said once");
}

#[test]
fn a_server_whose_socket_was_deleted_is_reached_again_and_nothing_restarts() {
    let h = host();
    let a = h.spawn();
    tick(&h);
    let first = h.server().tmux.server_id().unwrap();
    std::fs::remove_file(h.server().tmux.socket_file()).unwrap();
    for _ in 0..2 {
        tick(&h);
        assert!(!h.state.recovering());
        assert_eq!(h.status(&a), Status::Idle);
    }
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(h.server().tmux.server_id().unwrap(), first);
    tick(&h);
    assert!(h.is_live(&a));
    assert!(h.restarted().is_empty());
}

#[test]
fn a_death_while_hmux_was_closed_is_recovered_at_startup() {
    let h = host();
    let (a, stopped) = (h.spawn(), h.spawn());
    tick(&h);
    h.state
        .stop_agent(&stopped, &mut AppSink(h.clone()))
        .unwrap();
    h.set_status(&a, Status::Running);
    let (server, ws) = (h.server(), h.ws.clone());
    drop(h);
    server.kill();

    let path = Paths::at(server.dir.path()).store;
    let mut store = Store::load(&path).unwrap();
    let death = crate::boot::reconcile_store(&mut store, &server.tmux).unwrap();
    let BootDeath::Revive { marks, .. } = &death else {
        panic!("{death:?}")
    };
    assert_eq!(marks.keys().collect::<Vec<_>>(), [&a]);
    assert_eq!(marks[&a].before, Status::Running);
    // Should this start end early too, the next one still knows who ran.
    let saved = Store::load(&path).unwrap();
    let saved = saved.agent(&AgentId(a.clone())).unwrap().status;
    assert_eq!(saved, Status::Running);

    let h = launch(server, store, ws, death);
    tick(&h);
    assert_eq!(h.status(&a), Status::Running, "the watch keeps out");
    resume_boot(&h);
    h.recovered();
    assert!(h.is_live(&a) && !h.is_live(&stopped));
}

#[test]
fn a_plain_restart_of_hmux_revives_nothing() {
    let h = host();
    let a = h.spawn();
    tick(&h);
    let mut store = Store::load(&h.state.paths.store).unwrap();
    let death = crate::boot::reconcile_store(&mut store, &h.server().tmux).unwrap();
    assert_eq!(death, BootDeath::None);
    // Nor does the first start of a version that records the server.
    h.server().kill();
    store.tmux_server = None;
    let death = crate::boot::reconcile_store(&mut store, &h.server().tmux).unwrap();
    assert_eq!(death, BootDeath::None);
    let a = store.agent(&AgentId(a)).unwrap();
    assert_eq!(a.status, Status::Stopped);
}

/// `h` with Claude tabs in real relays, on an adapter that notes each prompt and never
/// answers it: the turn goes on.
struct Tabs {
    h: TestHost,
    rt: crate::acp_runtime::AcpRuntime,
    prompts: std::path::PathBuf,
}
/// The runtime's sink holds the host and the host the runtime: neither is ever dropped.
impl Drop for Tabs {
    fn drop(&mut self) {
        let _ = self.h.server().tmux.kill_server();
    }
}

fn tabs() -> Option<Tabs> {
    use crate::acp_runtime::{app::AppAcpSink, host as acp_host, launch::LaunchSpec, AcpRuntime};
    let hook = acp_host::test_hook_bin()?;
    let h = host();
    let dir = h.server().dir.path().to_path_buf();
    let prompts = dir.join("prompts");
    let script = dir.join("fake-acp.sh");
    let body = r#"#!/bin/sh
while IFS= read -r l; do
  id=$(printf '%s' "$l" | sed -n 's/^{[^{]*"id":\([0-9]*\).*/\1/p')
  [ -z "$id" ] && continue
  case "$l" in
    *'"method":"initialize"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1,"agentCapabilities":{"loadSession":true}}}\n' "$id" ;;
    *'"method":"session/new"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"s1"}}\n' "$id" ;;
    *'"method":"session/prompt"'*) printf '%s\n' "$l" >> 'PROMPTS' ;;
    *) printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id" ;;
  esac
done
"#;
    hmux_test_util::write_executable(&script, body.replace("PROMPTS", &prompts.to_string_lossy()));
    let spec = LaunchSpec {
        program: script,
        args: vec![],
        cwd: dir.clone(),
        env: vec![("PATH".into(), "/usr/bin:/bin".into())],
    };
    let relay = Arc::new(acp_host::Host::new(
        h.server().tmux.clone(),
        dir.join("acp"),
        hook,
    ));
    let launcher = acp_host::host_launcher_with(relay.clone(), move |_, _| Ok(spec.clone()));
    let sink = Arc::new(AppAcpSink(h.clone()));
    let rt = AcpRuntime::new(h.state.core.clone(), sink, launcher);
    let _ = h.state.acp.set(rt.clone());
    crate::boot::finish_acp(&h, None, Some(relay), |_| {});
    Some(Tabs { h, rt, prompts })
}

impl Tabs {
    fn sent(&self) -> String {
        std::fs::read_to_string(&self.prompts).unwrap_or_default()
    }
    fn wait(&self, what: &str, f: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(60);
        while !f() {
            assert!(Instant::now() < end, "timed out: {what}: {}", self.sent());
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    /// A tab in the middle of the turn `text` started.
    fn busy(&self, text: &str) -> String {
        let id = {
            let mut store = lock(&self.h.state.store);
            store.add_acp_agent(&self.h.ws, None, "claude").unwrap().0
        };
        self.rt.prompt(&id, text).unwrap();
        self.wait("its turn", || {
            self.sent().contains(text) && self.h.status(&id) == Status::Running
        });
        id
    }
    /// End the server as a crash or `kill -9` would.
    fn kill_server(&self) {
        let pid = self.h.server().tmux.server_id().unwrap().unwrap().pid;
        // SAFETY: plain syscall on this test's own tmux server.
        unsafe { libc::kill(pid as i32, libc::SIGKILL) };
    }
    fn told_to_go_on(&self) -> usize {
        self.sent().matches("cut off the turn you were in").count()
    }
}

#[test]
fn a_claude_tab_mid_turn_goes_on_after_its_server_is_killed() {
    let Some(t) = tabs() else { return };
    let id = t.busy("build it");
    tick(&t.h);
    // Started after the last look: only its adapter's exit tells of it.
    let late = t.busy("test it");
    t.kill_server();
    t.wait("the death to be noticed", || {
        tick(&t.h);
        t.h.state.recovering()
    });
    t.h.recovered();
    t.wait("both to be told", || t.told_to_go_on() == 2);
    t.wait("both to run", || {
        [&id, &late]
            .iter()
            .all(|i| t.h.status(i) == Status::Running)
    });
    // One that crashes by itself from now on is a plain crash again.
    let session = crate::acp_runtime::host::session_name(&id);
    t.h.server().tmux.kill_session(&session).unwrap();
    t.wait("the crash", || t.h.status(&id) == Status::Stopped);
}

#[test]
fn the_brake_gives_claude_tabs_up_and_hmux_stays_responsive() {
    let Some(t) = tabs() else { return };
    let id = t.busy("build it");
    tick(&t.h);
    lock(&t.h.state.store).tmux_deaths = vec![now_ms() - 2_000, now_ms() - 1_000];
    t.kill_server();
    let h = t.h.clone();
    let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let d = done.clone();
    // On its own thread: a deadlock would hang the test run.
    std::thread::spawn(move || {
        while !lock(&h.banners).iter().any(|b| b.title == "Agents stopped") {
            tick(&h);
            std::thread::sleep(Duration::from_millis(50));
        }
        d.store(true, Ordering::SeqCst);
    });
    t.wait("the brake", || done.load(Ordering::SeqCst));
    t.wait("the tab to be given up", || {
        t.h.status(&id) == Status::Stopped
    });
    assert_eq!(t.told_to_go_on(), 0);
}

#[test]
fn agents_already_back_are_left_alone_when_hmux_ended_during_a_recovery() {
    let h = host();
    let (a, b) = (h.spawn(), h.spawn());
    tick(&h);
    let first = lock(&h.state.store).tmux_server.clone();
    h.server().kill();
    // `a` is back on a new server; then hmux ended, with the old one still on record.
    let session = h.state.tmux_session_of(&a).unwrap();
    let spec = hmux_core::tmux::SessionSpec {
        name: session.clone(),
        cwd: h.server().dir.path().to_path_buf(),
        env: vec![],
        command: vec!["sleep".into(), "300".into()],
    };
    h.server().tmux.new_session(&spec).unwrap();
    let pane = || h.server().tmux.list_panes(&session).unwrap()[0].pid;
    let before = pane();
    let mut store = Store::load(&h.state.paths.store).unwrap();
    assert_eq!(store.tmux_server, first);
    let death = crate::boot::reconcile_store(&mut store, &h.server().tmux).unwrap();
    let next = launch(h.server(), store, h.ws.clone(), death);
    resume_boot(&next);
    next.recovered();
    assert_eq!(pane(), before, "restarted a healthy agent");
    assert!(next.is_live(&b));
    assert_eq!(next.restarted(), [b]);
}

#[test]
fn a_tab_the_owner_started_before_the_death_was_noticed_is_left_alone() {
    let h = host();
    let a = h.spawn();
    tick(&h);
    h.server().kill();
    let new = h.spawn();
    tick(&h);
    h.recovered();
    assert_eq!(h.restarted(), std::slice::from_ref(&a));
    assert!(h.is_live(&a) && h.is_live(&new));
}

#[test]
fn startup_repairs_a_deleted_socket_and_stops_nobody() {
    let h = host();
    let a = h.spawn();
    tick(&h);
    std::fs::remove_file(h.server().tmux.socket_file()).unwrap();
    let mut store = Store::load(&h.state.paths.store).unwrap();
    let death = crate::boot::reconcile_store(&mut store, &h.server().tmux).unwrap();
    assert_eq!(death, BootDeath::None);
    let status = store.agent(&AgentId(a.clone())).unwrap().status;
    assert_eq!(status, Status::Idle);
    assert!(h.is_live(&a));
}

/// `h` in the middle of a recovery whose new server is `current`.
fn mid_recovery(h: &TestHost, current: Option<ServerId>) {
    let mut r = lock(&h.state.core.recovery);
    r.active = true;
    r.settled = true;
    r.current = current;
}

fn dead_server(h: &TestHost) -> ServerId {
    ServerId {
        socket: h.server().tmux.socket_name().into(),
        ..id(4_000_000)
    }
}

/// End `a`'s session as its server's death would, with another server up by now.
fn lose(h: &TestHost, a: &str) {
    let session = h.state.tmux_session_of(a).unwrap();
    h.server().tmux.kill_session(&session).unwrap();
    assert!(server_died(&h.state.core, &h.server().tmux));
    h.state.core.note_lost(a);
    assert!(!h.state.core.is_reviving(a), "a death nobody would count");
}

fn counted_and_revived(h: &TestHost, a: &str) {
    assert!(next_to_revive(&h.state.core).is_none());
    assert!(!h.state.recovering());
    tick(h);
    assert_eq!(lock(&h.state.store).tmux_deaths.len(), 1);
    h.recovered();
    assert!(h.is_live(a));
    assert_eq!(h.restarted(), [a]);
    tick(h);
    assert!(!h.state.recovering());
}

#[test]
fn a_second_death_during_a_recovery_is_counted_and_recovered_after_it() {
    let h = host();
    let (a, _other) = (h.spawn(), h.spawn());
    mid_recovery(&h, Some(dead_server(&h)));
    lose(&h, &a);
    counted_and_revived(&h, &a);
}

#[test]
fn a_second_death_before_the_new_server_was_noted_is_not_missed() {
    let h = host();
    let (a, _other) = (h.spawn(), h.spawn());
    lock(&h.state.store).tmux_server = Some(dead_server(&h));
    mid_recovery(&h, None);
    let mark = {
        let store = lock(&h.state.store);
        Mark::of(store.agent(&AgentId(a.clone())).unwrap())
    };
    {
        let mut r = lock(&h.state.core.recovery);
        r.seen.insert(a.clone(), (mark, now_ms()));
    }
    let session = h.state.tmux_session_of(&a).unwrap();
    h.server().tmux.kill_session(&session).unwrap();
    h.state.core.note_lost(&a);
    assert!(!h.state.core.is_reviving(&a));
    counted_and_revived(&h, &a);
}

#[test]
fn during_a_recovery_a_crash_on_the_new_server_is_a_plain_crash() {
    let h = host();
    let late = h.spawn();
    lock(&h.state.store).tmux_server = Some(dead_server(&h));
    mid_recovery(&h, None);
    // Lost with the first server, its exit only came in late: this recovery's.
    h.state.core.note_lost(&late);
    assert!(h.state.core.is_reviving(&late));
    assert!(!server_died(&h.state.core, &h.server().tmux));
    assert_eq!(
        lock(&h.state.core.recovery).current,
        h.server().tmux.server_id().unwrap()
    );
}

/// A saved command that ends by itself; returns its tab once it has.
fn ended_command(h: &TestHost, line: &str) -> String {
    let dir = h.server().dir.path().join(".hmux");
    std::fs::create_dir_all(&dir).unwrap();
    let json = serde_json::json!([{ "name": "build", "command": line }]);
    std::fs::write(dir.join("commands.json"), json.to_string()).unwrap();
    let (id, _) = h.state.run_project_command(&h.ws, "build").unwrap();
    let session = h.state.tmux_session_of(&id.0).unwrap();
    let end = Instant::now() + Duration::from_secs(60);
    while h.server().tmux.exit_status(&session).unwrap().is_none() {
        assert!(Instant::now() < end, "the command did not end");
        std::thread::sleep(Duration::from_millis(20));
    }
    id.0
}

fn toasts(h: &TestHost) -> Vec<Value> {
    let events = lock(&h.events);
    let toasts = events.iter().filter(|(e, _)| e == "agent-toast");
    toasts.map(|(_, v)| v.clone()).collect()
}

#[test]
fn a_command_that_ends_is_told_once_with_its_own_sound() {
    let h = host();
    let id = ended_command(&h, "exit 3");
    tick(&h);
    tick(&h);
    let banners = lock(&h.banners).clone();
    assert_eq!(banners.len(), 1);
    let b = &banners[0];
    assert_eq!(
        (b.agent_id.as_str(), b.title.as_str()),
        (id.as_str(), "p · build")
    );
    assert!(b.body.starts_with("Failed (exit 3) after "), "{}", b.body);
    assert!(b.sound && b.tone == crate::notify::Tone::Command);
    assert_eq!(b.needs_owner, None);
    // The banner plays the sound; the notification center has a record.
    let t = toasts(&h);
    assert_eq!(t.len(), 1);
    assert_eq!(
        (&t[0]["toast"], &t[0]["sound"]),
        (&false.into(), &false.into())
    );
}

#[test]
fn a_command_that_ends_while_hmux_is_in_front_is_a_toast_unless_on_screen() {
    let h = host();
    lock(&h.state.view).app_active = true;
    ended_command(&h, "true");
    tick(&h);
    let t = toasts(&h);
    assert_eq!(t.len(), 1);
    assert_eq!(
        (&t[0]["toast"], &t[0]["sound"]),
        (&true.into(), &true.into())
    );
    assert_eq!(
        (&t[0]["tone"], &t[0]["kind"]),
        (&"command".into(), &"done".into())
    );

    let h = host();
    let id = ended_command(&h, "true");
    let mut sink = AppSink(h.clone());
    h.state.set_app_active(true, &mut sink);
    h.state.set_focused_agent(Some(id), &mut sink);
    tick(&h);
    assert!(toasts(&h).is_empty());
    assert!(lock(&h.banners).is_empty());
}

#[test]
fn a_command_that_ends_with_banners_off_is_only_recorded() {
    let h = host();
    let off = hmux_core::settings::Settings {
        banners: false,
        ..h.state.settings()
    };
    *lock(&h.state.settings) = off;
    ended_command(&h, "true");
    tick(&h);
    assert!(lock(&h.banners).is_empty());
    let t = toasts(&h);
    assert_eq!(t.len(), 1);
    assert_eq!(
        (&t[0]["toast"], &t[0]["sound"]),
        (&false.into(), &false.into())
    );
}
