//! Stop against a real tmux server, with a scripted chat adapter.

use std::io::{BufRead, BufReader, Write};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use hmux_core::ids::WorkspaceId;
use hmux_core::paths::Paths;
use hmux_core::status::Status;
use hmux_core::store::{AgentKind, Store};
use hmux_core::tmux::{SessionSpec, Tmux};
use serde_json::{json, Value};

use super::*;
use crate::acp_runtime::host::session_name;
use crate::acp_runtime::{app::AppAcpSink, AcpRuntime, Launcher, Spawned};
use crate::app_state::{now_ms, AppState};
use crate::notify::{Banner, Notifier};
use crate::test_tmux::kill_and_wait;
use crate::tickets::engine::TicketEngine;
use crate::tickets::machine::{block_kind, Input, BLOCK_PERMISSION, BLOCK_STOPPED};
use crate::tickets::trigger::{Schedule, TriggerInput};
use crate::tickets::{
    config, CreatedBy, NewTicket, PlanChange, PlanStep, StepStatus, Ticket, TicketKind, TicketState,
};
use crate::{api, boot, tmux_recovery};

struct NoNotify;
impl Notifier for NoNotify {
    fn request_permission(&self) {}
    fn notify(&self, _: Banner) {}
}

/// What outlives hmux: the folders, the tmux server and what the adapters were sent.
struct World {
    tmux: Tmux,
    dir: hmux_test_util::GoneDir,
    ws: WorkspaceId,
    /// (agent, text) of every prompt.
    prompts: Arc<Mutex<Vec<(String, String)>>>,
}
impl Drop for World {
    fn drop(&mut self) {
        let _ = self.tmux.kill_server();
    }
}

struct TestHost {
    state: Arc<AppState>,
    engine: Arc<OnceLock<TicketEngine>>,
    poller: Arc<crate::usage_poller::Poller>,
    events: Arc<Mutex<Vec<String>>>,
    panics: Arc<AtomicBool>,
    /// This server was killed: its session watch ends.
    dead: Arc<AtomicBool>,
    world: std::sync::Weak<World>,
    ws: String,
    /// Held by the host the test made, not by its clones: the runtime's sink
    /// and the session watch keep clones for good, and would keep the world's
    /// folder and tmux server with them.
    made: Option<Arc<World>>,
}

impl Clone for TestHost {
    fn clone(&self) -> Self {
        TestHost {
            state: self.state.clone(),
            engine: self.engine.clone(),
            poller: self.poller.clone(),
            events: self.events.clone(),
            panics: self.panics.clone(),
            dead: self.dead.clone(),
            world: self.world.clone(),
            ws: self.ws.clone(),
            made: None,
        }
    }
}

/// The test is done with this server: its session watch ends.
impl Drop for TestHost {
    fn drop(&mut self) {
        if self.made.is_some() {
            self.dead.store(true, Ordering::SeqCst);
        }
    }
}

impl Host for TestHost {
    fn emit(&self, event: &str, _: Value) {
        assert!(!self.panics.load(Ordering::SeqCst), "killed at {event}");
        lock(&self.events).push(event.into());
    }
    fn state(&self) -> &AppState {
        &self.state
    }
    fn ticket_engine(&self) -> Option<&TicketEngine> {
        self.engine.get()
    }
    fn poller(&self) -> &Arc<crate::usage_poller::Poller> {
        &self.poller
    }
    fn window_active(&self) -> Option<bool> {
        None
    }
}

fn git(dir: &std::path::Path, args: &[&str]) {
    let done = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .status()
        .unwrap();
    assert!(done.success(), "git {args:?}");
}

/// A board with `cfg`, in a workspace that is a git repo. Nothing runs yet.
fn world(cfg: Value) -> Arc<World> {
    static N: AtomicUsize = AtomicUsize::new(0);
    hmux_core::tmux::sweep_dead_test_servers();
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::at(&dir.path().join("data"));
    paths.ensure().unwrap();
    let repo = dir.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("a.txt"), "a\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "init"]);
    let socket = format!(
        "hmux-test-stop-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    );
    let tmux = Tmux::for_tests(&socket, paths.tmux_conf.clone()).unwrap();
    let mut store = Store::load(&paths.store).unwrap();
    let ws = store.add_workspace("p", &repo).unwrap().0;
    let p = store.workspaces.iter_mut().find(|w| w.id == ws).unwrap();
    p.trusted = true;
    store.save().unwrap();
    let mut db = crate::tickets::db::Db::open(&paths.data_dir.join("hmux.db")).unwrap();
    config::save_override(&mut db, Some(&ws.0), &cfg).unwrap();
    Arc::new(World {
        tmux,
        dir: hmux_test_util::GoneDir(dir),
        ws,
        prompts: Arc::default(),
    })
}

/// Chat adapters in tmux sessions of their own, as `host_launcher` hosts them.
/// A ticket's or a "wait" prompt never ends; any other is answered.
fn launcher(w: &Arc<World>) -> Launcher {
    let (tmux, prompts) = (w.tmux.clone(), w.prompts.clone());
    Arc::new(move |agent: &str, cwd: &std::path::Path, _: &str| {
        let session = session_name(agent);
        let _ = tmux.kill_session_if_exists(&session);
        tmux.new_session(&SessionSpec {
            name: session.clone(),
            cwd: cwd.to_path_buf(),
            env: vec![],
            command: vec!["sleep".into(), "300".into()],
        })
        .unwrap();
        let (stdout, mut out) = std::io::pipe().unwrap();
        let (input, stdin) = std::io::pipe().unwrap();
        let (prompts, agent) = (prompts.clone(), agent.to_string());
        std::thread::spawn(move || {
            for line in BufReader::new(input).lines().map_while(Result::ok) {
                let m: Value = serde_json::from_str(&line).unwrap();
                let Some(id) = m.get("id").filter(|_| m.get("method").is_some()) else {
                    continue;
                };
                let result = match m["method"].as_str().unwrap() {
                    "initialize" => json!({"protocolVersion": 1,
                        "agentCapabilities": {"loadSession": true}, "authMethods": []}),
                    "session/new" => json!({"sessionId": "sess-1"}),
                    "session/prompt" => {
                        let text = m["params"]["prompt"][0]["text"].as_str().unwrap();
                        lock(&prompts).push((agent.clone(), text.into()));
                        if text.contains("needs a permission") {
                            let ask = json!({"jsonrpc": "2.0", "id": 900,
                                "method": "session/request_permission",
                                "params": {"sessionId": "sess-1",
                                    "toolCall": {"toolCallId": "t1", "title": "Write a.txt"},
                                    "options": [{"optionId": "allow-once", "name": "Yes",
                                        "kind": "allow_once"}]}});
                            writeln!(out, "{ask}").unwrap();
                        }
                        if text.contains("T-") || text.contains("wait") {
                            continue;
                        }
                        json!({"stopReason": "end_turn"})
                    }
                    _ => json!({}),
                };
                let answer = json!({"jsonrpc": "2.0", "id": id, "result": result});
                if writeln!(out, "{answer}").is_err() {
                    break;
                }
            }
        });
        let tmux = tmux.clone();
        Ok(Spawned {
            stdin: Box::new(stdin),
            stdout: Box::new(stdout),
            stderr: Box::new(std::io::empty()),
            kill: Box::new(move || {
                let _ = tmux.kill_session_if_exists(&session);
            }),
            persistent: true,
            host_pid: 0,
        })
    })
}

/// The server starting on what `w` holds, in the daemon's order.
fn start(w: &Arc<World>) -> TestHost {
    let paths = Paths::at(&w.dir.path().join("data"));
    let mut store = Store::load(&paths.store).unwrap();
    let death = boot::reconcile_store(&mut store, &w.tmux).unwrap();
    let core = Arc::new(CoreState::new(store, paths, Box::new(NoNotify)).with_local_server(true));
    core.arm_recovery(death);
    let h = TestHost {
        poller: Arc::new(crate::usage_poller::Poller::new(core.clone())),
        state: Arc::new(AppState::new(core.clone(), w.tmux.clone())),
        engine: Arc::default(),
        events: Arc::default(),
        panics: Arc::default(),
        dead: Arc::default(),
        world: Arc::downgrade(w),
        ws: w.ws.0.clone(),
        made: Some(w.clone()),
    };
    let rt = AcpRuntime::with_home(
        core,
        Arc::new(AppAcpSink(h.clone())),
        launcher(w),
        Some(w.dir.path().join("home")),
    );
    let tmux = w.tmux.clone();
    rt.set_killer(Arc::new(move |id: &str| {
        let _ = tmux.kill_session_if_exists(&session_name(id));
    }));
    let _ = h.state.acp.set(rt);
    let engine = h.engine.clone();
    boot::finish_acp(&h, None, None, move |e| {
        let _ = engine.set(e);
    });
    // As `boot::start_session_watch`, until the server is killed.
    tmux_recovery::resume_boot(&h);
    let watch = h.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(200));
        if watch.dead.load(Ordering::SeqCst) {
            break;
        }
        tmux_recovery::tick(&watch);
        watch.eng().limit_tick();
        watch.eng().trigger_tick();
    });
    h
}

fn wait_for(what: &str, f: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Long enough for anything wrongly started to show, session watch included.
fn settle() {
    std::thread::sleep(Duration::from_millis(1_000));
}

impl TestHost {
    /// The server goes down; its agents live on.
    fn killed(self) {
        self.dead.store(true, Ordering::SeqCst);
        // A look in progress ends first.
        std::thread::sleep(Duration::from_millis(400));
        drop(lock(&self.state.recovery_tick));
        self.rt().detach_all();
    }
    fn rt(&self) -> &AcpRuntime {
        self.state.acp.get().unwrap()
    }
    fn eng(&self) -> &TicketEngine {
        self.engine.get().unwrap()
    }
    fn world(&self) -> Arc<World> {
        self.world.upgrade().expect("the test holds the world")
    }
    fn ws(&self) -> &str {
        &self.ws
    }
    fn mark_file(&self) -> std::path::PathBuf {
        self.state.paths.data_dir.join("stopped.json")
    }
    fn terminal(&self, kind: AgentKind) -> String {
        let cmd = Some(vec!["sleep".into(), "300".into()]);
        let id = self
            .state
            .spawn_agent_kind(&self.world().ws, None, kind, cmd)
            .unwrap();
        id.0
    }
    fn chat(&self) -> String {
        let id = self
            .state
            .spawn_acp_agent(&self.world().ws, None, "claude")
            .unwrap();
        id.0
    }
    fn say(&self, id: &str, text: &str) {
        let args = json!({"agentId": id, "text": text});
        api::dispatch(self, "acp_prompt", args).unwrap();
    }
    fn call(&self, method: &str) -> api::ApiResult {
        api::dispatch(self, method, json!({}))
    }
    fn status(&self, id: &str) -> Status {
        let store = lock(&self.state.store);
        store.agent(&AgentId(id.into())).unwrap().status
    }
    /// Alerts so far (toast, banner or notification center: each sends this).
    fn alerts(&self) -> usize {
        let all = lock(&self.events);
        all.iter().filter(|e| *e == "agent-toast").count()
    }
    fn agent_of(&self, ticket: u32) -> String {
        let run = self.eng().with_db(|db| db.active_run(self.ws(), ticket));
        run.unwrap().unwrap().agent_id
    }
    /// Put a ticket in a state its agent's work would lead to.
    fn edit(&self, ticket: u32, f: impl FnOnce(&mut Ticket)) {
        let done = self.eng().with_db(|db| {
            db.transition(self.ws(), ticket, |t| {
                f(t);
                Ok(vec![])
            })
        });
        done.unwrap();
    }
    fn owe(&self, lead: &str, wake: &str) {
        let mut store = lock(&self.state.store);
        let a = store.agent_mut(&AgentId(lead.into())).unwrap();
        a.acp.as_mut().unwrap().pending_wakes = vec![wake.into()];
        store.save().unwrap();
    }
    fn owed(&self, lead: &str) -> usize {
        let store = lock(&self.state.store);
        let a = store.agent(&AgentId(lead.into())).unwrap();
        a.acp.as_ref().unwrap().pending_wakes.len()
    }
    fn prompts_with(&self, text: &str) -> usize {
        let world = self.world();
        let all = lock(&world.prompts);
        all.iter().filter(|(_, t)| t.contains(text)).count()
    }
    fn add(&self, title: &str) -> u32 {
        let t = NewTicket {
            title: title.into(),
            description: "d".into(),
            acceptance: String::new(),
            created_by: CreatedBy::User,
            proposed: false,
            screenshots: vec![],
            starts_after: Vec::new(),
            kind: TicketKind::Task,
            parent_id: None,
        };
        self.eng().create(self.ws(), t).unwrap().id
    }
    fn ticket(&self, id: u32) -> Ticket {
        let found = self.eng().with_db(|db| db.ticket(self.ws(), id));
        found.unwrap().unwrap()
    }
    fn tickets(&self) -> usize {
        let all = self.eng().with_db(|db| db.tickets(self.ws()));
        all.unwrap().len()
    }
    fn at_work(&self, id: u32) {
        wait_for("the ticket's prompt", || {
            self.prompts_with(&format!("T-{id}")) > 0
        });
    }
    fn stopped_by_owner(&self, id: u32) {
        let t = self.ticket(id);
        assert_eq!(t.state, TicketState::Blocked, "{t:?}");
        assert_eq!(block_kind(&t.blocked_reason.unwrap()), BLOCK_STOPPED);
    }
}

/// What a server killed half-way through Stop leaves behind.
fn write_half_way(w: &World) {
    let mark = json!({"at_ms": now_ms(), "reopened": false, "agents": [], "projects": []});
    std::fs::write(w.dir.path().join("data/stopped.json"), mark.to_string()).unwrap();
}

#[test]
fn stopping_leaves_no_session_and_every_agent_stopped() {
    let h = start(&world(json!({})));
    let (claude, shell, chat) = (
        h.terminal(AgentKind::Claude),
        h.terminal(AgentKind::Shell),
        h.chat(),
    );
    {
        let mut store = lock(&h.state.store);
        let a = store.agent_mut(&AgentId(claude.clone())).unwrap();
        a.claude_session_id = Some("conv-1".into());
    }
    h.say(&chat, "wait");
    wait_for("the chat's turn", || h.prompts_with("wait") == 1);
    // One that hmux knows nothing about.
    let stray = SessionSpec {
        name: "stray".into(),
        cwd: h.world().dir.path().into(),
        env: vec![],
        command: vec!["sleep".into(), "300".into()],
    };
    h.world().tmux.new_session(&stray).unwrap();
    assert_eq!(h.world().tmux.live_sessions().unwrap().len(), 4);

    let report = h.call("stop_all").unwrap();
    assert_eq!(report, json!({"stopped": 3, "failed": []}));
    assert!(h.world().tmux.list_sessions().unwrap().is_empty());
    // The next agent gets a new tmux server.
    assert!(!h.world().tmux.socket_file().exists());
    for id in [&claude, &shell, &chat] {
        assert_eq!(h.status(id), Status::Stopped);
    }
    let store = lock(&h.state.store);
    let session = |id: &str| {
        let a = store.agent(&AgentId(id.into())).unwrap();
        let chat = a.acp.as_ref().and_then(|i| i.session_id.clone());
        a.claude_session_id.clone().or(chat)
    };
    assert_eq!(session(&claude).as_deref(), Some("conv-1"));
    assert_eq!(session(&chat).as_deref(), Some("sess-1"));
    assert!(store.tmux_server.is_none());
}

#[test]
fn only_a_tmux_that_says_it_is_empty_is_ended() {
    let h = start(&world(json!({})));
    let tmux = &h.world().tmux;
    h.terminal(AgentKind::Shell);
    super::end_empty_tmux(tmux);
    assert_eq!(tmux.live_sessions().unwrap().len(), 1, "one with sessions");

    tmux.kill_session_if_exists(&tmux.list_sessions().unwrap()[0])
        .unwrap();
    let bin = h.world().dir.path().join("tmux-hung");
    let real = tmux.bin().display();
    let script = format!(
        "#!/bin/sh\nfor a in \"$@\"; do [ \"$a\" = list-sessions ] && exec sleep 30; done\nexec '{real}' \"$@\"\n"
    );
    hmux_test_util::write_executable(&bin, script);
    let conf = h.state.paths.tmux_conf.clone();
    let mut hung = Tmux::with_bin(tmux.socket_name(), conf, bin);
    hung.set_timeout(std::time::Duration::from_millis(500));
    super::end_empty_tmux(&hung);
    assert!(tmux.socket_file().exists(), "one that does not answer");
    super::end_empty_tmux(tmux);
    assert!(!tmux.socket_file().exists());
}

#[test]
fn the_mark_is_written_before_anything_stops() {
    let h = start(&world(json!({})));
    let id = h.terminal(AgentKind::Shell);
    h.panics.store(true, Ordering::SeqCst);
    let died = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| stop_all(&h)));
    h.panics.store(false, Ordering::SeqCst);
    assert!(died.is_err());
    let mark: Mark = serde_json::from_slice(&std::fs::read(h.mark_file()).unwrap()).unwrap();
    assert!(!mark.reopened);
    assert!(mark.agents.contains(&id) && mark.projects.contains(h.ws()));
}

#[test]
fn a_restart_half_way_finishes_the_stop() {
    let w = world(json!({"on_restart": "auto_resume"}));
    let h = start(&w);
    let (shell, chat) = (h.terminal(AgentKind::Shell), h.chat());
    h.say(&chat, "wait");
    let t = h.add("one");
    h.at_work(t);
    tmux_recovery::tick(&h);
    h.owe(&chat, "a report");
    let sent = lock(&w.prompts).len();
    h.killed();
    write_half_way(&w);

    let h = start(&w);
    assert!(w.tmux.list_sessions().unwrap().is_empty());
    settle();
    assert!(w.tmux.list_sessions().unwrap().is_empty());
    assert_eq!(lock(&w.prompts).len(), sent, "nothing was told to go on");
    for id in [&shell, &chat] {
        assert_eq!(h.status(id), Status::Stopped);
    }
    h.stopped_by_owner(t);
}

#[test]
fn a_tmux_death_half_way_revives_nothing() {
    let w = world(json!({"on_restart": "auto_resume"}));
    let h = start(&w);
    let shell = h.terminal(AgentKind::Shell);
    let t = h.add("one");
    h.at_work(t);
    tmux_recovery::tick(&h);
    assert!(lock(&h.state.store).tmux_server.is_some());
    let sent = lock(&w.prompts).len();
    h.killed();
    write_half_way(&w);
    kill_and_wait(&w.tmux);

    let h = start(&w);
    settle();
    assert!(!h.state.recovering());
    assert!(w.tmux.list_sessions().unwrap().is_empty());
    assert_eq!(lock(&w.prompts).len(), sent);
    assert_eq!(h.status(&shell), Status::Stopped);
    h.stopped_by_owner(t);
}

#[test]
fn a_ticket_in_progress_is_blocked_as_stopped_by_the_owner() {
    for on_restart in ["block", "auto_resume"] {
        let w = world(json!({"on_restart": on_restart, "max_concurrent": 2}));
        let h = start(&w);
        let (working, checked) = (h.add("one"), h.add("two"));
        h.at_work(working);
        h.at_work(checked);
        // Its checks run: the agent's stop alone would leave it in progress.
        h.edit(checked, |t| t.sub_status = Some("running checks".into()));
        h.call("stop_all").unwrap();
        h.stopped_by_owner(working);
        h.stopped_by_owner(checked);
        let agents = lock(&h.state.store)
            .workspaces
            .iter()
            .flat_map(|w| &w.agents)
            .map(|a| a.status)
            .collect::<Vec<_>>();
        assert_eq!(agents, [Status::Stopped; 2]);
        // Still so once the server and then hmux are started again.
        h.killed();
        let h = start(&w);
        h.call("reopened").unwrap();
        settle();
        h.stopped_by_owner(working);
        h.stopped_by_owner(checked);
        assert!(w.tmux.list_sessions().unwrap().is_empty());
    }
}

#[test]
fn queued_tickets_wait_until_the_owner_starts_one() {
    let h = start(&world(json!({"max_concurrent": 1})));
    let first = h.add("one");
    h.at_work(first);
    let (second, third) = (h.add("two"), h.add("three"));
    h.call("stop_all").unwrap();
    let start = |id: u32| {
        let args = json!({"workspaceId": h.ws(), "id": id});
        api::dispatch(&h, "ticket_start", args)
    };
    let refused = start(second).unwrap_err();
    assert_eq!(refused.message, "hmux is stopped");
    h.call("reopened").unwrap();
    h.eng().schedule(h.ws());
    settle();
    for id in [second, third] {
        assert_eq!(h.ticket(id).state, TicketState::Backlog);
    }

    assert_eq!(start(second).unwrap(), Value::Null);
    h.at_work(second);
    assert_eq!(
        h.ticket(third).state,
        TicketState::Backlog,
        "no slot is free"
    );
    let agent = h.agent_of(second);
    api::dispatch(&h, "stop_agent", json!({"agentId": agent})).unwrap();
    h.at_work(third);
}

#[test]
fn an_overdue_schedule_makes_one_ticket_after_reopening() {
    let h = start(&world(json!({"max_concurrent": 1})));
    let first = h.add("one");
    h.at_work(first);
    let queued = h.add("two");
    h.call("stop_all").unwrap();
    let hourly = TriggerInput {
        name: "Hourly".into(),
        schedule: Schedule::Hours { n: 1 },
        description: "look".into(),
        acceptance: "seen".into(),
        enabled: true,
    };
    let mut due = h.eng().trigger_create(h.ws(), hourly).unwrap();
    due.next_run_ms = Some(now_ms() - 3 * 60 * 60 * 1000);
    h.eng().with_db(|db| db.update_trigger(&due)).unwrap();
    settle();
    assert_eq!(h.tickets(), 2, "none while stopped");

    h.call("reopened").unwrap();
    assert_eq!(h.tickets(), 3);
    h.at_work(3);
    settle();
    assert_eq!(h.tickets(), 3, "one for all it missed");
    assert_eq!(h.ticket(queued).state, TicketState::Backlog);
}

#[test]
fn a_stored_report_does_not_wake_a_stopped_lead() {
    let w = world(json!({}));
    let h = start(&w);
    let lead = h.chat();
    h.say(&lead, "hello");
    wait_for("the lead's turn", || h.status(&lead) == Status::Done);
    h.call("stop_all").unwrap();
    h.owe(&lead, "a report");
    h.rt().deliver_pending_all();
    h.call("reopened").unwrap();
    // Also over a restart of the server.
    h.killed();
    let h = start(&w);
    h.rt().deliver_pending_all();
    // The app loads the conversation it shows: that is not the owner starting it.
    api::dispatch(&h, "acp_resume", json!({"agentId": lead})).unwrap();
    settle();
    assert_eq!((h.owed(&lead), h.prompts_with("a report")), (1, 0));
    assert_eq!(h.status(&lead), Status::Stopped);

    h.say(&lead, "carry on");
    wait_for("the report", || h.prompts_with("a report") == 1);
    wait_for("nothing owed", || h.owed(&lead) == 0);
}

#[test]
fn without_a_mark_nothing_changes() {
    let w = world(json!({}));
    let h = start(&w);
    let (shell, lead) = (h.terminal(AgentKind::Shell), h.chat());
    tmux_recovery::tick(&h);
    h.owe(&lead, "a report");
    h.killed();
    kill_and_wait(&w.tmux);

    let h = start(&w);
    assert!(!h.state.quiet());
    wait_for("the report", || h.prompts_with("a report") == 1);
    let session = h.state.tmux_session_of(&shell).unwrap();
    wait_for("the shell", || {
        w.tmux.live_sessions().unwrap().contains(&session)
    });
    // The event follows the new session.
    wait_for("the restart event", || {
        lock(&h.events).iter().any(|e| e == "pane-restarted")
    });
    h.call("reopened").unwrap();
    assert!(!h.mark_file().exists());
}

#[test]
fn nothing_can_be_started_while_stopped() {
    let h = start(&world(json!({})));
    let (shell, chat) = (h.terminal(AgentKind::Shell), h.chat());
    h.call("stop_all").unwrap();
    for (method, args) in [
        (
            "create_agent",
            json!({"workspaceId": h.ws(), "kind": "shell"}),
        ),
        (
            "create_agent",
            json!({"workspaceId": h.ws(), "kind": "acp"}),
        ),
        ("restart_agent", json!({"agentId": shell})),
        ("acp_prompt", json!({"agentId": chat, "text": "hi"})),
    ] {
        let e = api::dispatch(&h, method, args).unwrap_err();
        assert_eq!(e.message, "hmux is stopped", "{method}");
    }
    assert_eq!(
        api::dispatch(&h, "acp_resume", json!({"agentId": chat})).unwrap(),
        false
    );
    assert!(h.world().tmux.list_sessions().unwrap().is_empty());
}

#[test]
fn the_mark_goes_once_nothing_is_held() {
    let h = start(&world(json!({})));
    let (shell, chat) = (h.terminal(AgentKind::Shell), h.chat());
    h.call("stop_all").unwrap();
    h.call("reopened").unwrap();
    assert!(h.mark_file().exists() && !h.state.quiet());
    api::dispatch(&h, "restart_agent", json!({"agentId": shell})).unwrap();
    h.say(&chat, "hi");
    let mark: Mark = serde_json::from_slice(&std::fs::read(h.mark_file()).unwrap()).unwrap();
    assert!(mark.reopened && mark.agents.is_empty());
    for p in &mark.projects {
        h.state.release_project(p);
    }
    assert!(!h.mark_file().exists());
}

#[test]
fn a_blocked_ticket_stays_blocked_while_stopped() {
    let h = start(&world(json!({"max_concurrent": 3})));
    let (stopped, asking, review) = (h.add("one"), h.add("two"), h.add("three"));
    for id in [stopped, asking, review] {
        h.at_work(id);
    }
    h.edit(asking, |t| {
        t.state = TicketState::Blocked;
        t.blocked_reason = Some("ask: Which colour?".into());
    });
    h.edit(review, |t| t.state = TicketState::Review);
    h.call("stop_all").unwrap();
    let on = |id: u32, more: Value| {
        let mut args = json!({"workspaceId": h.ws(), "id": id});
        args.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        args
    };
    let tab = |id: u32| json!({"agentId": h.agent_of(id), "text": "blue"});
    for (method, args) in [
        ("acp_prompt", tab(stopped)),
        ("acp_prompt", tab(asking)),
        ("ticket_answer", on(asking, json!({"text": "blue"}))),
        ("ticket_resume", on(stopped, json!({}))),
        ("ticket_send_back", on(review, json!({"notes": "more"}))),
    ] {
        let e = api::dispatch(&h, method, args).unwrap_err();
        assert_eq!(e.message, "hmux is stopped", "{method}");
    }
    let unchanged = || {
        h.stopped_by_owner(stopped);
        let t = h.ticket(asking);
        assert_eq!(t.state, TicketState::Blocked);
        assert_eq!(t.blocked_reason.as_deref(), Some("ask: Which colour?"));
        assert_eq!(h.ticket(review).state, TicketState::Review);
    };
    unchanged();
    h.call("reopened").unwrap();
    settle();
    unchanged();

    // The message reaches the agent; only it can tell whether that answered.
    api::dispatch(&h, "acp_prompt", tab(asking)).unwrap();
    assert_eq!(h.ticket(asking).state, TicketState::Blocked);
    wait_for("the message", || h.prompts_with("blue") == 1);
}

fn step(title: &str) -> PlanStep {
    PlanStep {
        n: 1,
        title: title.into(),
        files: vec!["a.txt".into()],
        new_files: vec![],
        change: "c".into(),
        check: "true".into(),
        sub: None,
        status: StepStatus::Todo,
        note: String::new(),
    }
}

#[test]
fn a_plan_change_is_not_approved_while_stopped() {
    let h = start(&world(json!({})));
    let id = h.add("one");
    h.at_work(id);
    let change = PlanChange {
        n: 1,
        reason: "no such API".into(),
        after: step("Second"),
    };
    let set = h.eng().with_db(|db| {
        db.set_plan(h.ws(), id, &[step("First")])?;
        db.set_plan_change(h.ws(), id, Some(&change))
    });
    set.unwrap();
    h.edit(id, |t| {
        t.state = TicketState::Blocked;
        t.blocked_reason = Some("ask: Plan change for step 1: no such API".into());
    });
    h.call("stop_all").unwrap();
    let before = h.ticket(id);
    let events = || h.eng().with_db(|db| db.events(h.ws(), id)).unwrap().len();
    let had = events();
    let approve = || {
        let args = json!({"workspaceId": h.ws(), "id": id});
        api::dispatch(&h, "ticket_plan_change_approve", args)
    };
    assert_eq!(approve().unwrap_err().message, "hmux is stopped");
    assert_eq!(h.ticket(id), before);
    assert_eq!(events(), had);

    h.call("reopened").unwrap();
    approve().unwrap();
    let t = h.ticket(id);
    assert_eq!(t.state, TicketState::InProgress);
    assert_eq!(t.plan[0].title, "Second");
    wait_for("the answer", || h.prompts_with("Plan change approved") == 1);
}

#[test]
fn a_plan_is_neither_opened_nor_approved_while_stopped() {
    let h = start(&world(json!({"auto_start": false})));
    let (planned, bare) = (h.add("one"), h.add("two"));
    let planner = h.chat();
    let set = h.eng().with_db(|db| {
        db.set_design(h.ws(), planned, "Keep it small.")?;
        db.set_plan(h.ws(), planned, &[step("First")])?;
        db.set_plan_agent(h.ws(), planned, &planner)
    });
    set.unwrap();
    h.call("stop_all").unwrap();
    let on =
        |method: &str, id: u32| api::dispatch(&h, method, json!({"workspaceId": h.ws(), "id": id}));
    for (method, id) in [
        ("ticket_plan_approve", planned),
        ("ticket_plan_open", planned),
        ("ticket_plan_open", bare),
    ] {
        let before = h.ticket(id);
        let e = on(method, id).unwrap_err();
        assert_eq!(e.message, "hmux is stopped", "{method}");
        assert_eq!(h.ticket(id), before, "{method}");
    }
    let planner_of = |id: u32| h.eng().with_db(|db| db.plan_agent(h.ws(), id)).unwrap();
    assert_eq!(planner_of(planned), Some(planner));
    assert_eq!(planner_of(bare), None);

    h.call("reopened").unwrap();
    on("ticket_plan_approve", planned).unwrap();
    h.at_work(planned);
}

#[test]
fn send_now_on_a_held_chat_sends_the_message() {
    let h = start(&world(json!({})));
    let chat = h.chat();
    h.say(&chat, "wait");
    wait_for("the chat's turn", || h.prompts_with("wait") == 1);
    h.say(&chat, "written before");
    h.call("stop_all").unwrap();
    let queue = h.rt().queue(&chat);
    assert_eq!(queue.len(), 1);
    let send_now = || {
        let args = json!({"agentId": chat, "id": queue[0].id});
        api::dispatch(&h, "acp_send_now", args)
    };
    assert_eq!(send_now().unwrap_err().message, "hmux is stopped");

    h.call("reopened").unwrap();
    api::dispatch(&h, "acp_resume", json!({"agentId": chat})).unwrap();
    settle();
    assert_eq!(
        h.prompts_with("written before"),
        0,
        "it waits for the owner"
    );
    assert_eq!(h.rt().queue(&chat).len(), 1);
    send_now().unwrap();
    wait_for("the message", || h.prompts_with("written before") == 1);
    assert!(!h.state.holds_agent(&chat));
}

#[test]
fn a_stop_alerts_about_nothing() {
    let w = world(json!({"max_concurrent": 6, "blocked_after_secs": 1}));
    let h = start(&w);
    let (working, checked, reviewed) = (h.add("one"), h.add("two"), h.add("three"));
    // Submitted, with its checks and its reviewer both going.
    let both = h.add("both");
    // Blocked on a card that closes as its agent ends.
    let permission = h.add("needs a permission");
    wait_for("the block", || {
        let reason = h.ticket(permission).blocked_reason;
        reason.is_some_and(|r| block_kind(&r) == BLOCK_PERMISSION)
    });
    for id in [working, checked, reviewed, both] {
        h.at_work(id);
    }
    let second_reviewer = h.chat();
    h.say(&second_reviewer, "wait");
    h.edit(both, |t| {
        t.state = TicketState::Review;
        t.sub_status = Some("checking and reviewing".into());
    });
    let set = h
        .eng()
        .with_db(|db| db.set_review_agent(h.ws(), both, Some(&second_reviewer)));
    set.unwrap();
    h.edit(checked, |t| t.sub_status = Some("running checks".into()));
    let reviewer = h.chat();
    h.say(&reviewer, "wait");
    h.edit(reviewed, |t| {
        t.state = TicketState::Review;
        t.sub_status = Some("reviewing".into());
    });
    let set = h
        .eng()
        .with_db(|db| db.set_review_agent(h.ws(), reviewed, Some(&reviewer)));
    set.unwrap();
    // One whose agent is not there yet when everything stops.
    let slow = json!({"max_concurrent": 6, "setup_command": "sleep 1"});
    let saved = h
        .eng()
        .with_db(|db| config::save_override(db, Some(h.ws()), &slow));
    saved.unwrap();
    let starting = h.add("four");
    let before = h.alerts();

    h.call("stop_all").unwrap();
    settle();
    h.eng().idle();
    for id in [working, checked, permission, starting, both] {
        h.stopped_by_owner(id);
    }
    assert_eq!(h.ticket(reviewed).state, TicketState::Review);
    assert_eq!(h.alerts(), before);
    // Nor when the next server finds them.
    h.killed();
    let h = start(&w);
    h.call("reopened").unwrap();
    settle();
    assert_eq!(h.alerts(), 0);
}

#[test]
fn a_ticket_made_after_the_stop_starts_while_the_old_ones_wait() {
    let h = start(&world(json!({"max_concurrent": 2})));
    let (first, second) = (h.add("one"), h.add("two"));
    h.at_work(first);
    h.at_work(second);
    let old = h.add("three");
    h.call("stop_all").unwrap();
    std::thread::sleep(Duration::from_millis(5));
    let while_stopped = h.add("four");
    settle();
    assert_eq!(h.ticket(while_stopped).state, TicketState::Backlog);

    h.call("reopened").unwrap();
    h.at_work(while_stopped);
    let after = h.add("five");
    h.at_work(after);
    settle();
    assert_eq!(h.ticket(old).state, TicketState::Backlog);
    assert!(h.state.holds_project(h.ws()).is_some());
}

#[test]
fn an_unreadable_mark_holds_what_was_queued() {
    let w = world(json!({"max_concurrent": 1}));
    let h = start(&w);
    let first = h.add("one");
    h.at_work(first);
    let queued = h.add("two");
    h.call("stop_all").unwrap();
    let file = h.mark_file();
    h.killed();
    std::fs::write(file, "{").unwrap();

    let h = start(&w);
    assert!(h.state.quiet());
    h.call("reopened").unwrap();
    settle();
    assert_eq!(h.ticket(queued).state, TicketState::Backlog);
    let new = h.add("three");
    h.at_work(new);
}

#[test]
fn a_refused_move_does_not_release_the_project() {
    let h = start(&world(json!({})));
    let id = h.add("one");
    h.at_work(id);
    h.call("stop_all").unwrap();
    h.call("reopened").unwrap();
    let to = Input::ManualMove {
        to: TicketState::InProgress,
    };
    assert!(h.eng().input(h.ws(), id, to).is_err());
    assert!(h.state.holds_project(h.ws()).is_some());
}

/// A look of the session watch that began before the stop would note a stopped
/// agent as running.
#[test]
fn a_stop_waits_for_a_look_in_progress() {
    let h = start(&world(json!({})));
    let shell = h.terminal(AgentKind::Shell);
    let look = lock(&h.state.recovery_tick);
    std::thread::scope(|s| {
        let stop = s.spawn(|| h.call("stop_all"));
        wait_for("the mark", || h.mark_file().exists());
        std::thread::sleep(Duration::from_millis(500));
        let up = h.world().tmux.list_sessions().unwrap().len();
        drop(look);
        stop.join().unwrap().unwrap();
        assert_eq!(up, 1, "stopped during the look");
    });
    assert_eq!(h.status(&shell), Status::Stopped);
}

#[test]
fn only_a_local_server_can_be_stopped() {
    let w = world(json!({}));
    // From a server that was: this one could never be opened again.
    write_half_way(&w);
    let paths = Paths::at(&w.dir.path().join("data"));
    let store = Store::load(&paths.store).unwrap();
    let core = Arc::new(CoreState::new(store, paths, Box::new(NoNotify)));
    let h = TestHost {
        poller: Arc::new(crate::usage_poller::Poller::new(core.clone())),
        state: Arc::new(AppState::new(core, w.tmux.clone())),
        engine: Arc::default(),
        events: Arc::default(),
        panics: Arc::default(),
        dead: Arc::default(),
        world: Arc::downgrade(&w),
        ws: w.ws.0.clone(),
        made: Some(w),
    };
    for method in ["stop_all", "reopened"] {
        assert_eq!(h.call(method).unwrap_err().code, "failed");
    }
    assert!(!h.state.quiet() && h.state.holds_project(h.ws()).is_none());
    h.terminal(AgentKind::Shell);
}
