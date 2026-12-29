//! Tabs whose Claude runs on the app's Mac (`run_on`): the bridge stands in for
//! the adapter.

use std::io::PipeWriter;
use std::path::PathBuf;

use hmux_core::store::RunOn;

use super::*;

const TOKEN: &str = "HMUX_MCP_TOKEN";

fn studio() -> RunOn {
    RunOn {
        app_id: "app-1".into(),
        name: "Studio".into(),
    }
}

fn set_run_on(f: &Fx, id: &str, run_on: RunOn) {
    let mut store = lock(&f.core.store);
    let info = store.agent_mut(&AgentId(id.into())).unwrap();
    info.acp.as_mut().unwrap().run_on = Some(run_on);
}

fn run_on_of(f: &Fx, id: &str) -> Option<RunOn> {
    let store = lock(&f.core.store);
    let agent = store.agent(&AgentId(id.into())).unwrap();
    agent.acp.as_ref().unwrap().run_on.clone()
}

/// The folder a tab's bridge listens in.
fn bridge_dir(f: &Fx, id: &str) -> PathBuf {
    f._dir.path().join("tabs").join(id)
}

/// The bridge says it listens.
fn listen(f: &Fx, id: &str) {
    let dir = bridge_dir(f, id);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("bridge.sock"), "").unwrap();
}

fn use_bridge(f: &Fx, launcher: Launcher) {
    let tabs = f._dir.path().join("tabs");
    f.rt.set_bridge(Bridge {
        hook: "/remote/hmux-hook".into(),
        dir: Arc::new(move |id: &str| tabs.join(id)),
        launcher,
    });
}

/// A `run_on` tab whose bridge leads to a scripted adapter.
fn remote(script: Script) -> (Fx, Fake) {
    let f = fx(Script::default());
    set_run_on(&f, &f.id, studio());
    let (l, bridge) = launcher(Script {
        lead_id: f.id.clone(),
        ..script
    });
    use_bridge(&f, l);
    (f, bridge)
}

/// The far end of each bridge launched: the test writes what the relay would.
#[derive(Default)]
struct Piped {
    out: Mutex<Vec<PipeWriter>>,
    killed: Arc<AtomicBool>,
    launches: AtomicUsize,
}

impl Piped {
    fn launcher(self: &Arc<Self>) -> Launcher {
        let piped = self.clone();
        Arc::new(move |_: &str, _: &Path, _: &str| {
            piped.launches.fetch_add(1, Ordering::SeqCst);
            let (r, w) = std::io::pipe().unwrap();
            lock(&piped.out).push(w);
            let killed = piped.killed.clone();
            Ok(Spawned {
                stdin: Box::new(RecWrite(Default::default())),
                stdout: Box::new(r),
                stderr: Box::new(std::io::empty()),
                kill: Box::new(move || killed.store(true, Ordering::SeqCst)),
                persistent: false,
                host_pid: 0,
            })
        })
    }

    /// The bridge exits with `code`.
    fn exit(&self, code: i32) {
        let mut w = lock(&self.out).pop().expect("a bridge was launched");
        writeln!(w, r#"{{"exited":{code}}}"#).unwrap();
    }
}

/// A `run_on` tab whose bridge nobody joins.
fn unjoined() -> (Fx, Arc<Piped>) {
    let f = fx(Script::default());
    set_run_on(&f, &f.id, studio());
    let piped = Arc::new(Piped::default());
    use_bridge(&f, piped.launcher());
    (f, piped)
}

fn waiting() -> AcpTabState {
    AcpTabState::WaitingForApp {
        name: "Studio".into(),
    }
}

fn say(f: &Fx, text: &str) {
    f.rt.prompt(&f.id, text).unwrap();
}

fn wait_state(f: &Fx, id: &str, state: AcpTabState) {
    wait_for(&format!("{state:?}"), || f.rt.state(id) == state);
}

fn queued(f: &Fx) -> Vec<String> {
    f.rt.queue(&f.id).into_iter().map(|q| q.text).collect()
}

#[test]
fn a_run_on_tab_launches_the_bridge_and_no_local_claude_is_needed() {
    let (f, bridge) = remote(Script::default());
    f.rt.enable_mcp("/tmp/h.sock".into(), "/opt/hmux-hook".into());
    say(&f, "hi");
    wait_for("reply", || texts(&f).contains(&"hello".to_string()));
    assert_eq!(f.fake.launches.load(Ordering::SeqCst), 0);
    assert_eq!(bridge.launches.load(Ordering::SeqCst), 1);
    // The token never goes down the adapter's pipe (the relay logs it).
    let params = lock(&bridge.seen).session_params.clone().unwrap();
    assert_eq!(params["mcpServers"], json!([]));

    let spec = super::super::launch::bridge_spec(
        Path::new("/opt/hmux-hook"),
        Path::new("/data/acp/a1"),
        Path::new("/srv/p"),
    );
    assert_eq!(spec.program, Path::new("/opt/hmux-hook"));
    assert_eq!(spec.args, ["acp-bridge", "--dir", "/data/acp/a1"]);
    assert_eq!(spec.cwd, Path::new("/srv/p"));
}

/// The same literal stands in `hmux-remotes`, which reads it.
const WANTED_JSON: &str = r#"{"agentId":"a1","root":"/srv/project","dir":"/data/acp/a1","hook":"/opt/hmux-hook","mcpEnv":{"HMUX_MCP_TOKEN":"t"},"projectRules":"Use tabs."}"#;

#[test]
fn wanted_has_the_json_the_app_reads_for_run_on() {
    let w: Wanted = serde_json::from_str(WANTED_JSON).unwrap();
    assert_eq!(serde_json::to_string(&w).unwrap(), WANTED_JSON);
}

#[test]
fn claude_wanted_waits_for_the_bridge_socket() {
    let (f, _piped) = unjoined();
    f.rt.enable_mcp("/tmp/h.sock".into(), "/opt/hmux-hook".into());
    say(&f, "hi");
    std::thread::sleep(Duration::from_millis(200));
    assert!(f.rt.claude_wanted("app-1").is_empty());
    assert!(lock(&f.sink.wanted).is_empty());

    listen(&f, &f.id);
    wait_for("claude-wanted", || !lock(&f.sink.wanted).is_empty());
    let (app, w) = lock(&f.sink.wanted)[0].clone();
    assert_eq!(app, "app-1");
    let root = f._dir.path().canonicalize().unwrap();
    assert_eq!(w.agent_id, f.id);
    assert_eq!(Path::new(&w.root).canonicalize().unwrap(), root);
    assert_eq!(w.dir, bridge_dir(&f, &f.id).to_string_lossy());
    assert_eq!(w.hook, "/remote/hmux-hook");
    assert_eq!(w.mcp_env["HMUX_SOCKET"], "/tmp/h.sock");
    assert_eq!(w.mcp_env["HMUX_AGENT_ID"], f.id);
    assert_eq!(w.mcp_env["HMUX_MCP_ROLE"], "lead");
    assert!(f.rt.token_ok(&f.id, &w.mcp_env[TOKEN]));
    // Asked again, the token is the same: a second one would end the first.
    assert_eq!(f.rt.claude_wanted("app-1")[0].mcp_env, w.mcp_env);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(lock(&f.sink.wanted).len(), 1);

    // Joined: nobody else is wanted.
    std::fs::write(bridge_dir(&f, &f.id).join("joined"), "").unwrap();
    assert!(f.rt.claude_wanted("app-1").is_empty());
}

#[test]
fn claude_wanted_carries_the_rules_of_a_trusted_run_on_project_only() {
    let (f, _piped) = unjoined();
    let root = f._dir.path();
    std::fs::write(root.join("CLAUDE.md"), "Use tabs.").unwrap();
    std::fs::create_dir_all(root.join(".claude")).unwrap();
    std::fs::write(root.join(".claude/CLAUDE.md"), "No emoji.").unwrap();
    say(&f, "hi");
    listen(&f, &f.id);
    assert_eq!(f.rt.claude_wanted("app-1")[0].project_rules, "");
    {
        let mut store = lock(&f.core.store);
        store.workspaces[0].trusted = true;
    }
    assert_eq!(
        f.rt.claude_wanted("app-1")[0].project_rules,
        "Use tabs.\n\nNo emoji."
    );
}

#[test]
fn claude_wanted_lists_only_that_apps_tabs() {
    let (f, _piped) = unjoined();
    let other = {
        let mut store = lock(&f.core.store);
        let ws = store.workspaces[0].id.clone();
        store.add_acp_agent(&ws, None, "claude").unwrap().0
    };
    set_run_on(
        &f,
        &other,
        RunOn {
            app_id: "app-2".into(),
            name: "Air".into(),
        },
    );
    say(&f, "hi");
    f.rt.prompt(&other, "hi").unwrap();
    listen(&f, &f.id);
    listen(&f, &other);
    let ids = |app: &str| -> Vec<String> {
        f.rt.claude_wanted(app)
            .into_iter()
            .map(|w| w.agent_id)
            .collect()
    };
    assert_eq!(ids("app-1"), std::slice::from_ref(&f.id));
    assert_eq!(ids("app-2"), [other]);
    assert!(ids("app-3").is_empty());
}

#[test]
fn subagents_run_where_their_lead_does() {
    let (f, bridge) = remote(Script::default());
    f.core
        .update_settings(hmux_core::settings::Settings {
            agent_teams: true,
            ..f.core.settings()
        })
        .unwrap();
    let sub = f.rt.spawn_subagent(&f.id, Some("x"), "go", None).unwrap();
    let mate =
        f.rt.spawn_member(
            &f.id,
            "go",
            SpawnOpts {
                name: Some("y"),
                teammate: true,
                ..Default::default()
            },
        )
        .unwrap();
    for id in [&sub.id, &mate.id] {
        assert_eq!(run_on_of(&f, id), Some(studio()));
    }
    wait_for("both bridges", || {
        bridge.launches.load(Ordering::SeqCst) >= 2
    });
    assert_eq!(f.fake.launches.load(Ordering::SeqCst), 0);
}

#[test]
fn exit_75_or_a_lost_bridge_is_waiting_for_app() {
    // Nobody joined in time.
    let (f, piped) = unjoined();
    say(&f, "do it");
    piped.exit(75);
    wait_state(&f, &f.id, waiting());
    assert_eq!(
        serde_json::to_value(f.rt.state(&f.id)).unwrap(),
        json!({"type": "waiting_for_app", "name": "Studio"})
    );
    wait_for("idle", || status(&f) == Status::Idle);
    // The message that never reached Claude is kept for the owner to send.
    assert_eq!(queued(&f), ["do it"]);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(piped.launches.load(Ordering::SeqCst), 1, "no restart loop");
    assert!(!ticket_events(&f)
        .iter()
        .any(|e| e.starts_with("tab_exited")));

    // The link drops with a permission card open.
    let (f, _bridge) = remote(Script {
        permission: true,
        lose_after_permission: true,
        ..Script::default()
    });
    say(&f, "write");
    wait_state(&f, &f.id, waiting());
    wait_for("idle", || status(&f) == Status::Idle);
    assert!(f.rt.answer_permission(&f.id, "900", "allow-once").is_err());
    let events = ticket_events(&f);
    assert!(
        events.contains(&format!("permission_closed {}", f.id)),
        "{events:?}"
    );
    assert!(queued(&f).is_empty(), "it did reach Claude");

    // A bridge that could not run at all is a failure, not a wait.
    let (f, piped) = unjoined();
    say(&f, "do it");
    piped.exit(2);
    wait_for("crashed", || {
        matches!(f.rt.state(&f.id), AcpTabState::Crashed { .. })
    });
}

#[test]
fn a_subagent_waiting_for_app_tells_its_lead() {
    let (f, piped) = unjoined();
    let sub = f.rt.spawn_subagent(&f.id, Some("x"), "go", None).unwrap();
    piped.exit(75);
    wait_state(&f, &sub.id, waiting());
    wait_for("the lead is told", || {
        let store = lock(&f.core.store);
        let lead = store.agent(&AgentId(f.id.clone())).unwrap();
        lead.acp
            .as_ref()
            .unwrap()
            .pending_wakes
            .iter()
            .any(|w| w.contains("Studio"))
    });
    // The wake-up started the lead, whose Mac is not there either: it stays
    // owed by the store alone, and nothing starts again by itself.
    wait_for("the lead is woken", || {
        piped.launches.load(Ordering::SeqCst) == 2
    });
    piped.exit(75);
    wait_state(&f, &f.id, waiting());
    std::thread::sleep(Duration::from_millis(200));
    assert!(queued(&f).is_empty(), "{:?}", queued(&f));
    assert_eq!(piped.launches.load(Ordering::SeqCst), 2);
}

#[test]
fn an_account_change_here_leaves_run_on_tabs_alone() {
    let (f, bridge) = remote(Script {
        load: true,
        ..Script::default()
    });
    say(&f, "hi");
    wait_for("reply", || texts(&f).contains(&"hello".to_string()));
    f.rt.reload_all();
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(bridge.launches.load(Ordering::SeqCst), 1);
}

#[test]
fn the_next_message_after_waiting_loads_the_same_session() {
    let f = fx(Script::default());
    set_run_on(&f, &f.id, studio());
    let (lost, _first) = launcher(Script {
        load: true,
        crash_with: Some("gone".into()),
        ..Script::default()
    });
    let (back, second) = launcher(Script {
        load: true,
        ..Script::default()
    });
    let n = AtomicUsize::new(0);
    use_bridge(
        &f,
        Arc::new(
            move |a: &str, c: &Path, g: &str| match n.fetch_add(1, Ordering::SeqCst) {
                0 => lost(a, c, g),
                _ => back(a, c, g),
            },
        ),
    );
    say(&f, "one");
    wait_state(&f, &f.id, waiting());
    say(&f, "two");
    wait_for("reply", || texts(&f).contains(&"hello".to_string()));
    let seen = lock(&second.seen);
    assert!(seen.methods.contains(&"session/load".to_string()));
    assert_eq!(seen.session_params.as_ref().unwrap()["sessionId"], "sess-1");
    assert_eq!(seen.prompt_texts, ["two"]);
}

fn failed(sentence: &str) -> AcpTabState {
    AcpTabState::Crashed {
        stderr_tail: sentence.into(),
    }
}

#[test]
fn claude_here_failed_ends_the_wait() {
    let (f, piped) = unjoined();
    say(&f, "hi");
    listen(&f, &f.id);
    f.rt.claude_here_failed(&f.id, HereFailed::NotInstalled);
    assert_eq!(
        f.rt.state(&f.id),
        failed("Claude Code isn't installed on Studio.")
    );
    assert!(piped.killed.load(Ordering::SeqCst));
    assert!(f.rt.claude_wanted("app-1").is_empty());
    assert_eq!(queued(&f), ["hi"]);

    // The bridge can be seen to go before the app's word arrives.
    let (f, piped) = unjoined();
    say(&f, "hi");
    piped.exit(0);
    wait_state(&f, &f.id, waiting());
    f.rt.claude_here_failed(&f.id, HereFailed::Crashed);
    assert_eq!(
        f.rt.state(&f.id),
        failed("Claude stopped on Studio. The details are shown there.")
    );

    // A bridge lost after Claude had answered is not a wait for a join.
    let (f, _bridge) = remote(Script {
        crash_with: Some("gone".into()),
        ..Script::default()
    });
    say(&f, "hi");
    wait_state(&f, &f.id, waiting());
    f.rt.claude_here_failed(&f.id, HereFailed::Crashed);
    assert_eq!(f.rt.state(&f.id), waiting());
}

#[test]
fn claude_here_failed_is_ignored_for_a_tab_without_run_on() {
    let f = fx(Script {
        init_delay_ms: 500,
        ..Script::default()
    });
    say(&f, "hi");
    f.rt.claude_here_failed(&f.id, HereFailed::Crashed);
    f.rt.claude_here_failed("nobody", HereFailed::Crashed);
    assert_eq!(f.rt.state(&f.id), AcpTabState::Starting);
    assert!(!f.fake.killed.load(Ordering::SeqCst));
}

#[test]
fn a_run_on_tab_is_restored_with_its_relay_still_waiting() {
    let (f, _piped) = unjoined();
    let init = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}});
    let _h = attach(&f, vec![(f.id.clone(), vec![sent(init), LIVE.into()])]);
    listen(&f, &f.id);
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("claude-wanted", || !lock(&f.sink.wanted).is_empty());
    assert_eq!(f.rt.claude_wanted("app-1").len(), 1);
}

#[test]
fn a_run_on_tab_keeps_its_mcp_token_across_a_restart() {
    let (f, _piped) = unjoined();
    f.rt.enable_mcp("/s".into(), "hmux-hook".into());
    say(&f, "hi");
    listen(&f, &f.id);
    let token = f.rt.claude_wanted("app-1")[0].mcp_env[TOKEN].clone();
    let stored = std::fs::read_to_string(&f.core.paths.store).unwrap();
    assert!(!stored.contains(&token));

    let (l, _) = launcher(Script::default());
    let again = AcpRuntime::with_home(f.core.clone(), f.sink.clone(), l, None);
    assert!(!again.token_ok(&f.id, "something else"));
    assert!(again.token_ok(&f.id, &token));
}

#[test]
fn a_run_on_tab_with_its_relay_gone_starts_the_bridge_again() {
    let (f, bridge) = remote(Script {
        load: true,
        ..Script::default()
    });
    lock(&f.core.store).set_acp_session_id(&AgentId(f.id.clone()), Some("sess-1"));
    let _h = attach(&f, vec![]);
    assert_eq!(f.rt.reconnect_all(), 0);
    assert_eq!(f.rt.state(&f.id), AcpTabState::NotStarted);
    assert!(f.rt.resume(&f.id));
    wait_state(&f, &f.id, AcpTabState::Ready);
    assert_eq!(bridge.launches.load(Ordering::SeqCst), 1);
}
