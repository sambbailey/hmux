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
    dir: tempfile::TempDir,
}
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.tmux.kill_server();
    }
}

#[derive(Clone)]
struct TestHost {
    state: Arc<AppState>,
    events: Arc<Mutex<Vec<(String, Value)>>>,
    banners: Banners,
    server: Arc<Server>,
    poller: Arc<crate::usage_poller::Poller>,
    ws: WorkspaceId,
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
    let tmux = Tmux::new(&socket, paths.tmux_conf.clone()).unwrap();
    let mut store = Store::load(&paths.store).unwrap();
    let ws = store.add_workspace("p", dir.path()).unwrap().0;
    let server = Arc::new(Server { tmux, dir });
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
        server,
        ws,
    }
}

impl TestHost {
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
        self.server.tmux.live_sessions().unwrap().contains(&session)
    }
    fn recovered(&self) {
        let end = Instant::now() + Duration::from_secs(20);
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
    let first = h.server.tmux.server_id().unwrap().unwrap();
    h.server.tmux.kill_server().unwrap();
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
    h.server.tmux.kill_session(&session).unwrap();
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
    h.server.tmux.kill_server().unwrap();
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
    h.server.tmux.kill_server().unwrap();
    tick(&h);
    assert!(!h.state.recovering());
    assert_eq!(h.status(&a), Status::Stopped);
    assert_eq!(h.banner_titles(), ["Agents stopped"]);
    tick(&h);
    assert_eq!(h.banner_titles().len(), 1, "said once");
}

#[test]
fn a_server_whose_socket_was_deleted_is_reached_again_and_nothing_restarts() {
    let h = host();
    let a = h.spawn();
    tick(&h);
    let first = h.server.tmux.server_id().unwrap();
    std::fs::remove_file(h.server.tmux.socket_file()).unwrap();
    for _ in 0..UNREACHABLE_REPAIR {
        tick(&h);
        assert!(!h.state.recovering());
        assert_eq!(h.status(&a), Status::Idle);
    }
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(h.server.tmux.server_id().unwrap(), first);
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
    let (server, ws) = (h.server.clone(), h.ws.clone());
    drop(h);
    server.tmux.kill_server().unwrap();

    let path = Paths::at(server.dir.path()).store;
    let mut store = Store::load(&path).unwrap();
    let death = crate::boot::reconcile_store(&mut store, &server.tmux).unwrap();
    let BootDeath::Revive(marks) = &death else {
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
    let death = crate::boot::reconcile_store(&mut store, &h.server.tmux).unwrap();
    assert_eq!(death, BootDeath::None);
    // Nor does the first start of a version that records the server.
    h.server.tmux.kill_server().unwrap();
    store.tmux_server = None;
    let death = crate::boot::reconcile_store(&mut store, &h.server.tmux).unwrap();
    assert_eq!(death, BootDeath::None);
    let a = store.agent(&AgentId(a)).unwrap();
    assert_eq!(a.status, Status::Stopped);
}

/// A Claude tab in a real relay, mid-turn, when the server is killed outright.
#[test]
fn a_claude_tab_mid_turn_goes_on_after_its_server_is_killed() {
    use crate::acp_runtime::{app::AppAcpSink, host as acp_host, launch::LaunchSpec, AcpRuntime};
    use std::os::unix::fs::PermissionsExt;
    let Some(hook) = acp_host::test_hook_bin() else {
        return;
    };
    let h = host();
    // The runtime's sink holds the host and the host the runtime: neither is dropped.
    struct End(Tmux);
    impl Drop for End {
        fn drop(&mut self) {
            let _ = self.0.kill_server();
        }
    }
    let _end = End(h.server.tmux.clone());
    let dir = h.server.dir.path().to_path_buf();
    // Just enough ACP. A prompt is noted and never answered: the turn goes on.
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
    std::fs::write(&script, body.replace("PROMPTS", &prompts.to_string_lossy())).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let spec = LaunchSpec {
        program: script,
        args: vec![],
        cwd: dir.clone(),
        env: vec![("PATH".into(), "/usr/bin:/bin".into())],
    };
    let relay = Arc::new(acp_host::Host::new(
        h.server.tmux.clone(),
        dir.join("acp"),
        hook,
    ));
    let launcher = acp_host::host_launcher_with(relay.clone(), move |_, _| Ok(spec.clone()));
    let rt = AcpRuntime::new(
        h.state.core.clone(),
        Arc::new(AppAcpSink(h.clone())),
        launcher,
    );
    let _ = h.state.acp.set(rt.clone());
    crate::boot::finish_acp(&h, None, Some(relay), |_| {});
    let id = {
        let mut store = lock(&h.state.store);
        store.add_acp_agent(&h.ws, None, "claude").unwrap().0
    };
    let sent = || std::fs::read_to_string(&prompts).unwrap_or_default();
    let wait = |what: &str, f: &dyn Fn() -> bool| {
        let end = Instant::now() + Duration::from_secs(20);
        while !f() {
            assert!(
                Instant::now() < end,
                "timed out waiting for {what}: {}",
                sent()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    rt.prompt(&id, "build it").unwrap();
    wait("the first turn", &|| sent().contains("build it"));
    wait("running", &|| h.status(&id) == Status::Running);
    tick(&h);

    let pid = h.server.tmux.server_id().unwrap().unwrap().pid;
    // SAFETY: plain syscall on this test's own tmux server.
    unsafe { libc::kill(pid as i32, libc::SIGKILL) };
    wait("the death to be noticed", &|| {
        tick(&h);
        h.state.recovering()
    });
    h.recovered();
    wait("the agent to be told", &|| {
        sent().contains("your last turn was cut off")
    });
    assert!(rt.connected(&id));
    wait("running again", &|| h.status(&id) == Status::Running);
    rt.stop(&id);
}
