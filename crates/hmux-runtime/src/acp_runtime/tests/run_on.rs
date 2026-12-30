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

pub(super) fn set_run_on(f: &Fx, id: &str, run_on: RunOn) {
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

/// A tab on a Mac's own server, set to 400k at 90%, whose app `app-1` is set to
/// 200k at 75%. 160k tokens are 40% of the one and 80% of the other.
fn two_macs(run_on: bool) -> (Fx, Option<Fake>) {
    let script = Script {
        usage: vec![
            json!({"used": 160000, "size": 1000000, "_meta": {"_claude/model": "claude-opus-5-5"}}),
        ],
        ..Script::default()
    };
    let f = fx_on(script.clone(), true);
    f.core
        .update_settings(hmux_core::settings::Settings {
            context_window: Some(400_000),
            ..f.core.settings()
        })
        .unwrap();
    let theirs = crate::app_state::Compaction {
        auto_compact: true,
        auto_compact_threshold: 75,
        context_window: Some(200_000),
    };
    f.core.set_compaction("app-1", theirs).unwrap();
    let mut theirs = None;
    if run_on {
        set_run_on(&f, &f.id, studio());
        let (bridge, fake) = launcher(Script {
            lead_id: f.id.clone(),
            ..script
        });
        use_bridge(&f, bridge);
        theirs = Some(fake);
    }
    (f, theirs)
}

#[test]
fn a_run_on_tab_compacts_as_the_mac_that_runs_its_claude_is_set() {
    let (f, bridge) = two_macs(true);
    let bridge = bridge.expect("a run_on tab");
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("update", || !lock(&f.sink.contexts).is_empty());
    assert_eq!(lock(&f.sink.contexts)[0], (f.id.clone(), Some(80)));
    wait_for("compact sent", || {
        let seen = lock(&bridge.seen);
        seen.methods
            .iter()
            .filter(|m| *m == "session/prompt")
            .count()
            == 2
    });
}

#[test]
fn an_ordinary_tab_on_the_same_server_compacts_as_the_server_is_set() {
    let (f, _) = two_macs(false);
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("update", || !lock(&f.sink.contexts).is_empty());
    assert_eq!(*lock(&f.sink.contexts), vec![(f.id.clone(), Some(40))]);
    settle();
    assert_eq!(prompt_texts(&f), ["hi"]);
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

    /// The adapter behind the bridge answers request `id` with `body` (its `result` or `error`).
    fn answer(&self, id: u64, body: Value) {
        let mut line = json!({"jsonrpc": "2.0", "id": id});
        line.as_object_mut()
            .unwrap()
            .extend(body.as_object().unwrap().clone());
        let mut out = lock(&self.out);
        writeln!(out.last_mut().expect("a bridge was launched"), "{line}").unwrap();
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

/// A `run_on` tab whose first bridge the test plays, and any later one a scripted adapter.
fn then_scripted() -> (Fx, Arc<Piped>, Fake) {
    let (f, piped) = unjoined();
    let (later, fake) = launcher(Script::default());
    use_bridge(&f, first_then(piped.launcher(), later));
    (f, piped, fake)
}

fn first_then(first: Launcher, later: Launcher) -> Launcher {
    let n = AtomicUsize::new(0);
    Arc::new(
        move |a: &str, c: &Path, g: &str| match n.fetch_add(1, Ordering::SeqCst) {
            0 => first(a, c, g),
            _ => later(a, c, g),
        },
    )
}

/// The lead's bridge is `lead`, its subagents' `sub`.
fn use_bridges(f: &Fx, lead: Launcher, sub: Launcher) {
    let lead_id = f.id.clone();
    use_bridge(
        f,
        Arc::new(move |a: &str, c: &Path, g: &str| {
            if a == lead_id {
                lead(a, c, g)
            } else {
                sub(a, c, g)
            }
        }),
    );
}

fn wakes(f: &Fx) -> Vec<String> {
    let store = lock(&f.core.store);
    let lead = store.agent(&AgentId(f.id.clone())).unwrap();
    lead.acp.as_ref().unwrap().pending_wakes.clone()
}

/// The next message goes alone: what is `kept` waits for the owner.
fn next_goes_alone(f: &Fx, fake: &Fake, kept: &[&str]) {
    assert_eq!(queued(f), kept);
    say(f, "next");
    wait_for("reply", || texts(f).contains(&"hello".to_string()));
    wait_state(f, &f.id, AcpTabState::Ready);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(lock(&fake.seen).prompt_texts, ["next"]);
    assert_eq!(queued(f), kept);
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
    assert_eq!(lock(&f.sink.wanted)[0], ("app-1".to_string(), f.id.clone()));
    let w = f.rt.claude_wanted("app-1").remove(0);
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
fn the_claude_wanted_event_names_the_tab_and_no_token() {
    let event = super::super::app::ClaudeWantedEvent {
        app_id: "app-1".into(),
        agent_id: "a1".into(),
    };
    assert_eq!(
        serde_json::to_value(event).unwrap(),
        json!({"appId": "app-1", "agentId": "a1"})
    );
}

#[test]
fn claude_wanted_lists_the_tab_when_its_event_goes_out() {
    let (f, _piped) = unjoined();
    let listed = Arc::new(Mutex::new(None));
    let (rt, seen) = (f.rt.clone(), listed.clone());
    *lock(&f.sink.wanted_probe) = Some(Arc::new(move || {
        let ids: Vec<String> = rt
            .claude_wanted("app-1")
            .into_iter()
            .map(|w| w.agent_id)
            .collect();
        *lock(&seen) = Some(ids);
    }));
    say(&f, "hi");
    listen(&f, &f.id);
    wait_for("claude-wanted", || lock(&listed).is_some());
    assert_eq!(*lock(&listed), Some(vec![f.id.clone()]));
    *lock(&f.sink.wanted_probe) = None;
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

#[test]
fn messages_typed_while_starting_are_kept_in_order() {
    let (f, piped, fake) = then_scripted();
    say(&f, "one");
    say(&f, "two");
    piped.exit(75);
    wait_state(&f, &f.id, waiting());
    next_goes_alone(&f, &fake, &["one", "two"]);
}

#[test]
fn messages_kept_from_an_earlier_wait_stay_first() {
    let (f, piped) = unjoined();
    for (n, text) in ["one", "two"].into_iter().enumerate() {
        say(&f, text);
        wait_for("bridge", || piped.launches.load(Ordering::SeqCst) == n + 1);
        piped.exit(75);
        wait_state(&f, &f.id, waiting());
    }
    assert_eq!(queued(&f), ["one", "two"]);
}

#[test]
fn messages_typed_mid_turn_are_kept_in_order() {
    // In hmux's queue, and in Claude Code's own.
    for queueing in [false, true] {
        let (f, piped, fake) = then_scripted();
        say(&f, "one");
        piped.answer(
            1,
            json!({"result": {"protocolVersion": 1, "agentCapabilities":
                {"_meta": {"claudeCode": {"promptQueueing": queueing}}}}}),
        );
        piped.answer(2, json!({"result": {"sessionId": "sess-1"}}));
        // The tab's mode is set before the first prompt.
        piped.answer(3, json!({"result": {}}));
        wait_state(&f, &f.id, AcpTabState::Running);
        say(&f, "two");
        say(&f, "three");
        piped.exit(0);
        wait_state(&f, &f.id, waiting());
        next_goes_alone(&f, &fake, &["two", "three"]);
    }
}

#[test]
fn claude_here_failed_keeps_messages_in_order() {
    let (f, _piped, fake) = then_scripted();
    say(&f, "one");
    say(&f, "two");
    f.rt.claude_here_failed(&f.id, HereFailed::Crashed);
    next_goes_alone(&f, &fake, &["one", "two"]);
}

#[test]
fn a_lead_waiting_for_its_mac_still_gets_a_reply_it_was_blocked_on() {
    let (f, lead) = unjoined();
    let (sub, _fake) = launcher(Script {
        sub_delay_ms: 500,
        ..Script::default()
    });
    use_bridges(&f, lead.launcher(), sub);
    say(&f, "hi");
    spawn(&f, "tests", "go");
    let (rt, id) = (f.rt.clone(), f.id.clone());
    let _rx = in_thread(move || rt.wait_subagent(&id, "tests"));
    wait_for("foreground", || f.rt.foreground_waits(&f.id) == 1);
    lead.exit(75);
    wait_state(&f, &f.id, waiting());
    wait_for("the reply is owed", || {
        wakes(&f).iter().any(|w| w.contains("replied: hello"))
    });
}

#[test]
fn a_lead_lost_before_its_subagent_hears_of_the_lost_turn() {
    let (f, lead) = unjoined();
    let sub = Arc::new(Piped::default());
    use_bridges(&f, lead.launcher(), sub.launcher());
    say(&f, "hi");
    let s = spawn(&f, "tests", "go");
    let (rt, id) = (f.rt.clone(), f.id.clone());
    let _rx = in_thread(move || rt.wait_subagent(&id, "tests"));
    wait_for("foreground", || f.rt.foreground_waits(&f.id) == 1);
    lead.exit(0);
    wait_state(&f, &f.id, waiting());
    sub.exit(0);
    wait_state(&f, &s.id, waiting());
    wait_for("the lost turn is owed", || {
        wakes(&f)
            .iter()
            .any(|w| w.contains("the connection to Studio was lost"))
    });
}

#[test]
fn a_blocked_lead_hears_which_mac_was_lost() {
    let (f, piped) = unjoined();
    spawn(&f, "tests", "go");
    let (rt, id) = (f.rt.clone(), f.id.clone());
    let rx = in_thread(move || rt.wait_subagent(&id, "tests"));
    wait_for("foreground", || f.rt.foreground_waits(&f.id) == 1);
    piped.exit(75);
    let e = rx
        .recv_timeout(Duration::from_secs(3))
        .unwrap()
        .unwrap_err();
    assert_eq!(e, AcpError::MacLost("Studio".into()));
    assert_eq!(e.to_string(), "the connection to Studio was lost");
}

#[test]
fn waiting_for_app_forgets_a_top_level_tabs_stored_turn() {
    let (f, piped) = unjoined();
    say(&f, "hi");
    f.rt.save_turn(&f.id, Some((Origin::Owner, 3)));
    piped.exit(75);
    wait_state(&f, &f.id, waiting());
    let store = lock(&f.core.store);
    let agent = store.agent(&AgentId(f.id.clone())).unwrap();
    assert_eq!(agent.acp.as_ref().unwrap().turn, None);
}

#[test]
fn a_lost_bridge_keeps_the_sign_in_prompt() {
    let (f, piped, fake) = then_scripted();
    say(&f, "one");
    piped.answer(1, json!({"result": {"protocolVersion": 1}}));
    piped.answer(
        2,
        json!({"error": {"code": -32000, "message": "Authentication required"}}),
    );
    wait_state(&f, &f.id, AcpTabState::NotLoggedIn);
    piped.exit(0);
    wait_for("the bridge is reaped", || {
        piped.killed.load(Ordering::SeqCst)
    });
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(f.rt.state(&f.id), AcpTabState::NotLoggedIn);
    // The next message starts the bridge again.
    say(&f, "next");
    wait_for("reply", || texts(&f).contains(&"hello".to_string()));
    assert_eq!(fake.launches.load(Ordering::SeqCst), 1);
}

/// A lead still starting, so what it is owed stays in the store, and its subagent "x",
/// started with "go".
fn lead_and_sub() -> (Fx, Arc<Piped>, Arc<Piped>, String) {
    let (f, lead) = unjoined();
    let sub = Arc::new(Piped::default());
    use_bridges(&f, lead.launcher(), sub.launcher());
    say(&f, "hi");
    let id = spawn(&f, "x", "go").id;
    (f, lead, sub, id)
}

/// The adapter behind `sub` starts and takes its first prompt (request 4).
fn runs(f: &Fx, sub: &Piped, id: &str) {
    sub.answer(1, json!({"result": {"protocolVersion": 1}}));
    sub.answer(2, json!({"result": {"sessionId": "sess-1"}}));
    sub.answer(3, json!({"result": {}}));
    wait_state(f, id, AcpTabState::Running);
}

fn queue_of(f: &Fx, id: &str) -> Vec<String> {
    f.rt.queue(id).into_iter().map(|q| q.text).collect()
}

#[test]
fn a_lead_lost_after_its_subagent_hears_of_the_loss_once_it_is_back() {
    let (f, _) = unjoined();
    let (lead, sub) = (Arc::new(Piped::default()), Arc::new(Piped::default()));
    let (back, fake) = launcher(Script::default());
    use_bridges(&f, first_then(lead.launcher(), back), sub.launcher());
    say(&f, "hi");
    let s = spawn(&f, "tests", "go");
    let (rt, id) = (f.rt.clone(), f.id.clone());
    let _rx = in_thread(move || rt.wait_subagent(&id, "tests"));
    wait_for("foreground", || f.rt.foreground_waits(&f.id) == 1);
    sub.exit(0);
    wait_state(&f, &s.id, waiting());
    lead.exit(0);
    wait_state(&f, &f.id, waiting());
    say(&f, "next");
    wait_for("the lead hears", || {
        lock(&fake.seen)
            .prompt_texts
            .iter()
            .any(|t| t.contains("the connection to Studio was lost"))
    });
}

#[test]
fn a_leads_queued_message_is_reported_with_its_lost_turn() {
    let (f, _lead, sub, id) = lead_and_sub();
    runs(&f, &sub, &id);
    f.rt.message_subagent(&f.id, "x", "and the docs").unwrap();
    f.rt.prompt(&id, "from me").unwrap();
    sub.exit(0);
    wait_state(&f, &id, waiting());
    let told = wakes(&f);
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].contains("the connection to Studio was lost"));
    assert!(told[0].contains("\"and the docs\""), "{told:?}");
    assert!(!told[0].contains("from me"), "{told:?}");
    assert_eq!(queue_of(&f, &id), ["from me"]);
}

#[test]
fn a_leads_queued_message_is_reported_when_the_owners_turn_is_lost() {
    let (f, _lead, sub, id) = lead_and_sub();
    runs(&f, &sub, &id);
    sub.answer(4, json!({"result": {"stopReason": "end_turn"}}));
    wait_state(&f, &id, AcpTabState::Ready);
    f.rt.prompt(&id, "mine").unwrap();
    wait_state(&f, &id, AcpTabState::Running);
    f.rt.message_subagent(&f.id, "x", "and the docs").unwrap();
    f.rt.prompt(&id, "from me").unwrap();
    assert!(wakes(&f).is_empty());
    sub.exit(0);
    wait_state(&f, &id, waiting());
    let told = wakes(&f);
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].contains("\"and the docs\""), "{told:?}");
    // The owner's own turn is a note, as any end of one.
    assert!(pending_notes(&f)
        .iter()
        .any(|n| matches!(n, NoteKind::SubFailed { .. })));
    assert_eq!(queue_of(&f, &id), ["from me"]);
}

#[test]
fn claude_here_failed_reports_a_leads_undelivered_messages_once() {
    let (f, _lead, sub, id) = lead_and_sub();
    f.rt.message_subagent(&f.id, "x", "and the docs").unwrap();
    f.rt.prompt(&id, "from me").unwrap();
    sub.exit(0);
    wait_state(&f, &id, waiting());
    f.rt.claude_here_failed(&id, HereFailed::Crashed);
    let told = wakes(&f);
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].contains("\"go\", \"and the docs\""), "{told:?}");
    assert_eq!(queue_of(&f, &id), ["from me"]);

    // The app's word comes first.
    let (f, _lead, _sub, id) = lead_and_sub();
    f.rt.message_subagent(&f.id, "x", "and the docs").unwrap();
    f.rt.claude_here_failed(&id, HereFailed::NotInstalled);
    let told = wakes(&f);
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].contains("Claude Code isn't installed on Studio. "));
    assert!(told[0].contains("\"go\", \"and the docs\""), "{told:?}");
    assert!(queue_of(&f, &id).is_empty());
}

/// A lead blocked in `wait_agent` on a subagent that replies in 500 ms, with a note owed;
/// `lose` ends the lead's Claude. The notes still owed once the call has returned.
fn notes_after_a_dead_wait(f: &Fx, timeout: f64, lose: impl FnOnce()) -> usize {
    let tok = f.rt.current_token(&f.id);
    let req = mcp_req(
        &f.id,
        "wait_agent",
        &tok,
        json!({"agent": "tests", "timeout_seconds": timeout}),
    );
    let rt = f.rt.clone();
    let rx = in_thread(move || super::super::mcp::handle(&rt, &req).unwrap());
    wait_for("foreground", || f.rt.foreground_waits(&f.id) == 1);
    let owed = NoteKind::OwnerRemoved { sub: "old".into() };
    set_pending(f, vec![owed.clone()], vec![]);
    lose();
    assert!(rx.recv_timeout(Duration::from_secs(3)).unwrap().ok);
    pending_notes(f).iter().filter(|n| **n == owed).count()
}

#[test]
fn a_dead_wait_leaves_the_leads_notes() {
    // The subagent replies, or the wait times out first.
    for timeout in [30.0, 0.3] {
        let (f, lead) = unjoined();
        let (sub, _fake) = launcher(Script {
            sub_delay_ms: 500,
            ..Script::default()
        });
        use_bridges(&f, lead.launcher(), sub);
        say(&f, "hi");
        spawn(&f, "tests", "go");
        let left = notes_after_a_dead_wait(&f, timeout, || {
            lead.exit(0);
            wait_state(&f, &f.id, waiting());
        });
        assert_eq!(left, 1, "timeout {timeout}");
    }
    // A live wait still hands them over.
    let f = fx(Script {
        lead_hang: true,
        sub_delay_ms: 500,
        ..Script::default()
    });
    say(&f, "hi");
    wait_state(&f, &f.id, AcpTabState::Running);
    spawn(&f, "tests", "go");
    assert_eq!(notes_after_a_dead_wait(&f, 30.0, || {}), 0);
}

#[test]
fn a_local_lead_that_is_reloaded_mid_wait_keeps_its_notes() {
    let f = fx(Script {
        lead_hang: true,
        sub_delay_ms: 500,
        ..Script::default()
    });
    say(&f, "hi");
    wait_state(&f, &f.id, AcpTabState::Running);
    spawn(&f, "tests", "go");
    // Nothing to load again: the reload leaves the lead not started.
    lock(&f.core.store).set_acp_session_id(&AgentId(f.id.clone()), None);
    let tok = f.rt.current_token(&f.id);
    let req = mcp_req(&f.id, "wait_agent", &tok, json!({"agent": "tests"}));
    let rt = f.rt.clone();
    let rx = in_thread(move || super::super::mcp::handle(&rt, &req).unwrap());
    wait_for("foreground", || f.rt.foreground_waits(&f.id) == 1);
    f.rt.reload(&f.id);
    let owed = NoteKind::OwnerRemoved { sub: "old".into() };
    set_pending(&f, vec![owed], vec![]);
    let answer = rx.recv_timeout(Duration::from_secs(3)).unwrap();
    assert!(!mcp_text(&answer).contains("removed subagent"));
    wait_for("the wake-up carries the note", || {
        last_prompt_text(&f).contains(r#"[The user removed subagent "old".]"#)
    });
}

#[test]
fn an_undelivered_first_task_is_quoted_without_hmuxs_introduction() {
    use super::super::subagents::{teammate_preamble, without_preamble, SUBAGENT_PREAMBLE};
    let mate = teammate_preamble("x", "Lead", &[]);
    for intro in [SUBAGENT_PREAMBLE, &mate] {
        assert_eq!(without_preamble(&format!("{intro}\n\ngo")), "go");
    }
    assert_eq!(without_preamble("and the docs"), "and the docs");
}

/// A second Claude tab beside the fixture's.
fn another_tab(f: &Fx) -> String {
    let mut store = lock(&f.core.store);
    let ws = store.workspaces[0].id.clone();
    store.add_acp_agent(&ws, None, "claude").unwrap().0
}

fn air() -> RunOn {
    RunOn {
        app_id: "app-2".into(),
        name: "Air".into(),
    }
}

/// Prompt each tab and wait until it is idle again.
fn chat(f: &Fx, ids: &[&String]) {
    for id in ids {
        f.rt.prompt(id, "hi").unwrap();
        wait_state(f, id, AcpTabState::Ready);
    }
}

fn launched(fake: &Fake) -> usize {
    fake.launches.load(Ordering::SeqCst)
}

/// A `run_on` tab whose first bridge leads to a scripted adapter; nobody joins a later one.
fn joined_once(script: Script) -> (Fx, Fake, Arc<Piped>) {
    let f = fx(Script::default());
    set_run_on(&f, &f.id, studio());
    let (first, fake) = launcher(Script {
        lead_id: f.id.clone(),
        ..script
    });
    let later = Arc::new(Piped::default());
    use_bridge(&f, first_then(first, later.launcher()));
    (f, fake, later)
}

#[test]
fn claude_here_reload_touches_only_that_apps_tabs() {
    let (f, bridge) = remote(Script {
        load: true,
        ..Script::default()
    });
    let (other, local) = (another_tab(&f), another_tab(&f));
    set_run_on(&f, &other, air());
    chat(&f, &[&f.id, &other]);
    chat(&f, &[&local]);
    assert_eq!((launched(&bridge), launched(&f.fake)), (2, 1));

    f.rt.claude_here_reload("app-1");

    assert_eq!((launched(&bridge), launched(&f.fake)), (3, 1));
    wait_state(&f, &f.id, AcpTabState::Ready);
    // The same conversation, loaded again, and no banner on the way.
    assert!(lock(&bridge.seen)
        .methods
        .contains(&"session/load".to_string()));
    assert!(!lock(&f.sink.states)
        .iter()
        .any(|(_, s)| matches!(s, AcpTabState::WaitingForApp { .. })));
}

#[test]
fn claude_here_reload_asks_for_the_app_again() {
    let (f, _bridge, later) = joined_once(Script {
        load: true,
        ..Script::default()
    });
    chat(&f, &[&f.id]);

    f.rt.claude_here_reload("app-1");
    assert_eq!(later.launches.load(Ordering::SeqCst), 1);
    listen(&f, &f.id);

    wait_for("claude-wanted", || !lock(&f.sink.wanted).is_empty());
    assert_eq!(*lock(&f.sink.wanted), [("app-1".to_string(), f.id.clone())]);
    assert_eq!(f.rt.claude_wanted("app-1").len(), 1);
    assert_eq!(f.rt.state(&f.id), AcpTabState::Starting);
}

/// Every window of the app sends the command.
#[test]
fn claude_here_reload_asked_again_does_not_reload_again() {
    let (f, _bridge, later) = joined_once(Script {
        load: true,
        ..Script::default()
    });
    chat(&f, &[&f.id]);
    f.rt.claude_here_reload("app-1");
    say(&f, "next");

    f.rt.claude_here_reload("app-1");

    assert_eq!(later.launches.load(Ordering::SeqCst), 1);
    assert!(!lock(&f.rt.0.tabs).get(&f.id).unwrap().reload_after_turn);
    let tabs = lock(&f.rt.0.tabs);
    assert_eq!(
        tabs[&f.id].queued.as_ref().map(|q| q.0.as_str()),
        Some("next")
    );
}

#[test]
fn a_busy_tab_reloads_when_its_turn_ends() {
    let (f, bridge) = remote(Script {
        load: true,
        permission: true,
        ..Script::default()
    });
    say(&f, "go");
    wait_for("permission", || {
        matches!(f.rt.state(&f.id), AcpTabState::Permission { .. })
    });
    say(&f, "and then");

    f.rt.claude_here_reload("app-1");
    f.rt.claude_here_reload("app-1");
    assert_eq!(launched(&bridge), 1, "work is not cut off");
    let AcpTabState::Permission { request_id, .. } = f.rt.state(&f.id) else {
        unreachable!()
    };
    f.rt.answer_permission(&f.id, &request_id, "allow-once")
        .unwrap();

    // The queued message goes to the new adapter, not the old one.
    wait_for("the queued message", || {
        lock(&bridge.seen).prompt_texts == ["go", "and then"]
    });
    assert_eq!(launched(&bridge), 2);
    assert!(queued(&f).is_empty());
}

#[test]
fn a_waiting_tab_is_left_alone() {
    let (f, piped) = unjoined();
    say(&f, "do it");
    piped.exit(75);
    wait_state(&f, &f.id, waiting());

    f.rt.claude_here_reload("app-1");

    assert_eq!(f.rt.state(&f.id), waiting());
    assert_eq!(queued(&f), ["do it"]);
    assert_eq!(piped.launches.load(Ordering::SeqCst), 1);
}

#[test]
fn reload_all_still_leaves_run_on_tabs_alone() {
    let (f, bridge) = remote(Script {
        load: true,
        ..Script::default()
    });
    let local = another_tab(&f);
    chat(&f, &[&f.id, &local]);

    f.rt.reload_all();

    wait_state(&f, &local, AcpTabState::Ready);
    assert_eq!((launched(&bridge), launched(&f.fake)), (1, 2));
}

#[test]
fn a_restarted_run_on_tab_shows_starting_and_never_waiting() {
    let (f, _bridge, _later) = joined_once(Script {
        load: true,
        ..Script::default()
    });
    chat(&f, &[&f.id]);

    f.rt.reload(&f.id);

    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(f.rt.state(&f.id), AcpTabState::Starting);
    assert!(!lock(&f.sink.states)
        .iter()
        .any(|(_, s)| matches!(s, AcpTabState::WaitingForApp { .. })));
}

/// While the first of two idle tabs reloads, the second is sent a message:
/// it is answered before that tab reloads.
fn a_message_during_a_reload_is_answered(f: &Fx, fake: &Fake, reload: fn(&AcpRuntime)) {
    let other = another_tab(f);
    if run_on_of(f, &f.id).is_some() {
        set_run_on(f, &other, studio());
    }
    chat(f, &[&f.id, &other]);
    lock(&f.sink.statuses).clear();

    let rt = f.rt.clone();
    let reloading = std::thread::spawn(move || reload(&rt));
    // The launch takes a while, so the second tab is still to come.
    wait_for("the first reload", || launched(fake) == 3);
    let first = lock(&fake.seen).cwds.last().unwrap().0.clone();
    let second = if first == f.id { &other } else { &f.id };
    f.rt.prompt(second, "meanwhile").unwrap();
    reloading.join().unwrap();

    assert_eq!(f.rt.state(second), AcpTabState::Running, "not cut off");
    wait_for("the answer", || {
        lock(&f.sink.statuses).contains(&(second.clone(), Status::Done))
    });
    wait_for("its reload", || launched(fake) == 4);
    assert_eq!(&lock(&fake.seen).cwds.last().unwrap().0, second);
    wait_state(f, second, AcpTabState::Ready);
}

fn slow() -> Script {
    Script {
        load: true,
        launch_delay_ms: 300,
        reply_delay_ms: 900,
        ..Script::default()
    }
}

#[test]
fn a_message_sent_while_reload_all_runs_is_answered() {
    let f = fx(slow());
    a_message_during_a_reload_is_answered(&f, &f.fake, |rt| rt.reload_all());
}

#[test]
fn a_message_sent_while_claude_here_reload_runs_is_answered() {
    let (f, bridge) = remote(slow());
    a_message_during_a_reload_is_answered(&f, &bridge, |rt| rt.claude_here_reload("app-1"));
}

#[test]
fn a_tab_to_reload_that_turns_out_signed_out_reloads() {
    let f = fx(Script {
        logged_out: true,
        launch_delay_ms: 300,
        ..Script::default()
    });
    let (rt, id) = (f.rt.clone(), f.id.clone());
    let sending = std::thread::spawn(move || rt.prompt(&id, "hi").unwrap());
    wait_for("the launch", || launched(&f.fake) == 1);
    f.rt.reload_all();
    sending.join().unwrap();
    // With no conversation yet, a reload leaves it not started.
    wait_state(&f, &f.id, AcpTabState::NotStarted);
    assert!(lock(&f.sink.states).contains(&(f.id.clone(), AcpTabState::NotLoggedIn)));
}

fn no_clear(f: &Fx) -> usize {
    texts(f)
        .iter()
        .filter(|t| *t == super::super::titles::NO_CLEAR)
        .count()
}

fn name_of(f: &Fx) -> String {
    let store = lock(&f.core.store);
    store.agent(&AgentId(f.id.clone())).unwrap().name.clone()
}

#[test]
fn clear_in_a_run_on_tab_is_answered_and_not_sent() {
    let (f, bridge) = remote(Script {
        session_info: vec![json!({"title": "Fix login"})],
        ..Script::default()
    });
    // Not running: nothing is started for it.
    say(&f, "/clear");
    assert_eq!(no_clear(&f), 1);
    assert_eq!(bridge.launches.load(Ordering::SeqCst), 0);

    say(&f, "hi");
    wait_for("title", || name_of(&f) == "Fix login");
    wait_state(&f, &f.id, AcpTabState::Ready);
    say(&f, " /clear ");
    assert_eq!(no_clear(&f), 2);
    assert_eq!(f.rt.state(&f.id), AcpTabState::Ready);
    assert_eq!(name_of(&f), "Fix login");
    assert_eq!(texts(&f)[0..2], ["/clear", super::super::titles::NO_CLEAR]);
    assert!(texts(&f).contains(&"hello".to_string()), "still there");
    assert_eq!(lock(&bridge.seen).prompt_texts, ["hi"]);
    // Later titles are still taken.
    assert!(f.rt.tabs().get(&f.id).unwrap().cleared.is_none());
}

#[test]
fn a_queued_clear_in_a_run_on_tab_is_answered_when_the_turn_ends() {
    // Also where Claude Code's own queue would take it.
    for queueing in [false, true] {
        let (f, bridge) = remote(Script {
            queueing,
            reply_delay_ms: 600,
            ..Script::default()
        });
        say(&f, "hi");
        wait_state(&f, &f.id, AcpTabState::Running);
        say(&f, "/clear");
        assert_eq!(queued(&f), ["/clear"]);
        assert!(!f.rt.queue(&f.id)[0].sent);
        let id = f.rt.queue(&f.id)[0].id;
        assert!(matches!(f.rt.send_now(&f.id, id), Err(AcpError::NoClear)));
        assert_eq!(f.rt.state(&f.id), AcpTabState::Running, "not stopped");
        wait_for("answered", || no_clear(&f) == 1);
        wait_state(&f, &f.id, AcpTabState::Ready);
        assert!(queued(&f).is_empty());
        // What follows it still goes.
        say(&f, "more");
        wait_for("sent", || lock(&bridge.seen).prompt_texts == ["hi", "more"]);
    }
}

#[test]
fn a_queue_goes_on_past_a_clear_in_a_run_on_tab() {
    let (f, bridge) = remote(Script {
        reply_delay_ms: 300,
        ..Script::default()
    });
    for text in ["hi", "/clear", "more"] {
        say(&f, text);
    }
    wait_for("sent", || lock(&bridge.seen).prompt_texts == ["hi", "more"]);
    assert_eq!(no_clear(&f), 1);
}

#[test]
fn a_lead_cannot_clear_a_run_on_subagent() {
    let (f, _bridge) = remote(Script::default());
    assert!(matches!(
        f.rt.prompt_from(&f.id, "/clear", &[], Origin::Lead),
        Err(AcpError::NoClear)
    ));
}

/// The Mac came back: another adapter, which starts in its own mode first.
#[test]
fn dont_ask_again_holds_in_the_tabs_next_claude() {
    let mode = json!({"id": "mode", "name": "Mode", "category": "mode", "type": "select", "currentValue": "default",
        "options": [{"value": "default", "name": "Manual"}, {"value": "acceptEdits", "name": "Edits"}]});
    let (f, bridge) = remote(Script {
        load: true,
        config: vec![mode],
        ..Script::default()
    });
    f.rt.set_start_pick(&f.id, "mode", "acceptEdits").unwrap();
    chat(&f, &[&f.id]);
    let in_mode = |rt: &AcpRuntime| {
        let mode = rt.config(&f.id)[0].current.clone();
        rt.tabs()
            .get(&f.id)
            .is_some_and(|t| t.allowed.holds(&mode, "Bash"))
    };
    let mode = f.rt.config(&f.id)[0].current.clone();
    f.rt.tabs()
        .get_mut(&f.id)
        .unwrap()
        .allowed
        .add(mode, "Bash");
    f.rt.claude_here_reload("app-1");
    wait_state(&f, &f.id, AcpTabState::Ready);
    assert_eq!(launched(&bridge), 2);
    assert!(in_mode(&f.rt));
}
