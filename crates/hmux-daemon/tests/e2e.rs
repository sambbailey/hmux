//! The real `hmux-daemon` binary over a loopback socket: terminal agents,
//! reconnects and a daemon restart. HOME, data dir and tmux socket are private
//! to each run, so the user's Claude settings and agents are never touched.

use std::io::{BufRead, BufReader, Read};
use std::net::{SocketAddr, TcpStream};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use hmux_core::hook_event::{HookEvent, HookMessage};
use hmux_core::paths::Paths;
use hmux_daemon::protocol::{split_pty_frame, Ask, ClientFrame, ServerFrame, PROTOCOL_VERSION};
use serde_json::{json, Value};
use tungstenite::{Message, WebSocket};

struct Daemon {
    child: Child,
    addr: SocketAddr,
}

impl Daemon {
    fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        self.kill();
    }
}

struct Env {
    dir: tempfile::TempDir,
    socket: String,
}

impl Env {
    fn new() -> Env {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        Env {
            dir: tempfile::tempdir().unwrap(),
            socket: format!(
                "hmux-e2e-{}-{}",
                std::process::id(),
                N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            ),
        }
    }

    fn home(&self) -> std::path::PathBuf {
        let h = self.dir.path().join("home");
        std::fs::create_dir_all(&h).unwrap();
        h
    }

    fn data(&self) -> std::path::PathBuf {
        self.dir.path().join("data")
    }

    fn token(&self) -> String {
        std::fs::read_to_string(self.data().join("daemon-token"))
            .unwrap()
            .trim()
            .to_string()
    }

    /// `hmux-daemon serve` on this env's data dir.
    fn command(&self) -> Command {
        self.command_of(env!("CARGO_BIN_EXE_hmux-daemon").as_ref())
    }

    fn command_of(&self, bin: &std::path::Path) -> Command {
        let mut c = Command::new(bin);
        c.args(["serve", "--port", "0", "--data-dir"])
            .arg(self.data())
            .env("HOME", self.home())
            .env("HMUX_TMUX_SOCKET", &self.socket)
            // Either would lead out of this env's folders.
            .env_remove("HMUX_CLAUDE_SETTINGS")
            .env_remove("HMUX_DATA_DIR");
        c
    }

    fn start(&self) -> Daemon {
        self.start_as(self.command())
    }

    fn start_as(&self, mut command: Command) -> Daemon {
        let mut child = command
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let first = lines.next().expect("daemon printed nothing").unwrap();
        let addr = first
            .strip_prefix("listening ")
            .unwrap_or_else(|| panic!("unexpected first line {first:?}"))
            .parse()
            .unwrap();
        // Keep draining so the daemon never blocks on a full pipe.
        std::thread::spawn(move || for _ in lines {});
        Daemon { child, addr }
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        // Short on purpose: hmux's tmux config refuses the full `kill-server`.
        let _ = Command::new("tmux")
            .args(["-L", &self.socket, "kill-serv"])
            .output();
    }
}

struct Client {
    ws: WebSocket<TcpStream>,
}

impl Client {
    fn connect(addr: SocketAddr, token: &str) -> Client {
        let stream = TcpStream::connect(addr).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let (ws, _) = tungstenite::client(format!("ws://{addr}"), stream).unwrap();
        let mut c = Client { ws };
        c.send(ClientFrame::Hello {
            protocol: PROTOCOL_VERSION,
            token: token.into(),
            client: "e2e".into(),
        });
        assert!(matches!(c.recv(), ServerFrame::Welcome { .. }));
        c
    }

    fn send(&mut self, f: ClientFrame) {
        self.ws
            .send(Message::Text(serde_json::to_string(&f).unwrap().into()))
            .unwrap();
    }

    /// Subscribe, and wait until it has taken effect. It has no reply, and a
    /// hook goes over another socket, so it could overtake it: the answer to a
    /// call made after it on this connection proves it landed.
    fn subscribe(&mut self) {
        self.send(ClientFrame::Subscribe);
        self.call(0, "get_state", json!({}));
    }

    fn recv(&mut self) -> ServerFrame {
        loop {
            match self.ws.read().unwrap() {
                Message::Text(t) => return serde_json::from_str(&t).unwrap(),
                Message::Close(_) => panic!("closed"),
                _ => {}
            }
        }
    }

    fn call(&mut self, id: u64, method: &str, args: Value) -> Value {
        self.try_call(id, method, args)
            .unwrap_or_else(|e| panic!("{method}: {e}"))
    }

    /// The answer, or the message of the error.
    fn try_call(&mut self, id: u64, method: &str, args: Value) -> Result<Value, String> {
        self.send(ClientFrame::Call {
            id,
            method: method.into(),
            args,
        });
        loop {
            match self.recv() {
                ServerFrame::Event { .. } => continue,
                ServerFrame::Result { ok, .. } => return Ok(ok),
                ServerFrame::Error { message, .. } => return Err(message),
                f => panic!("{method}: {f:?}"),
            }
        }
    }

    /// Read pty bytes on stream `id` until `needle` shows up.
    fn pty_until(&mut self, id: u32, needle: &str) -> String {
        let mut seen = Vec::new();
        let end = Instant::now() + Duration::from_secs(10);
        while Instant::now() < end {
            if let Message::Binary(b) = self.ws.read().unwrap() {
                let (sid, bytes) = split_pty_frame(&b).unwrap();
                assert_eq!(sid, id);
                seen.extend_from_slice(bytes);
                if String::from_utf8_lossy(&seen).contains(needle) {
                    break;
                }
            }
        }
        String::from_utf8_lossy(&seen).into_owned()
    }
}

/// Every agent id across all workspaces in a `get_state` result.
fn agent_ids(state: &Value) -> Vec<String> {
    state["workspaces"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|w| w["agents"].as_array().cloned().unwrap_or_default())
        .map(|a| a["id"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn daemon_end_to_end() {
    let env = Env::new();
    let mut d = env.start();
    let work = env.dir.path().join("work");
    std::fs::create_dir_all(&work).unwrap();

    let mut c = Client::connect(d.addr, &env.token());
    let ws = c.call(1, "create_workspace", json!({"name": "e2e", "path": work}));
    let ws_id = ws["id"].as_str().unwrap().to_string();
    let agent = c.call(
        2,
        "create_agent",
        json!({"workspaceId": ws_id, "kind": "shell"}),
    );
    let agent_id = agent["id"].as_str().unwrap().to_string();

    c.send(ClientFrame::PtyOpen {
        id: 1,
        agent_id: agent_id.clone(),
        cols: 80,
        rows: 24,
        native: false,
    });
    c.send(ClientFrame::PtyInput {
        id: 1,
        data: "echo e2e-$((6*7))\n".into(),
        binary: false,
    });
    assert!(c.pty_until(1, "e2e-42").contains("e2e-42"));
    drop(c);

    // A second client sees the same agent.
    let mut c = Client::connect(d.addr, &env.token());
    let before = agent_ids(&c.call(1, "get_state", json!({})));
    assert!(before.contains(&agent_id), "{before:?}");
    drop(c);

    // The daemon dies hard; the tmux-hosted agent survives and is adopted
    // again, not duplicated.
    d.kill();
    let d = env.start();
    let mut c = Client::connect(d.addr, &env.token());
    let after = agent_ids(&c.call(1, "get_state", json!({})));
    assert_eq!(
        after.iter().filter(|i| **i == agent_id).count(),
        1,
        "{after:?}"
    );
    assert_eq!(after.len(), before.len(), "{after:?} vs {before:?}");

    // And its terminal still answers.
    c.send(ClientFrame::PtyOpen {
        id: 2,
        agent_id,
        cols: 80,
        rows: 24,
        native: false,
    });
    c.send(ClientFrame::PtyInput {
        id: 2,
        data: "echo again-$((1+1))\n".into(),
        binary: false,
    });
    assert!(c.pty_until(2, "again-2").contains("again-2"));
}

/// The pid of every pane on the env's tmux server.
fn pane_pids(env: &Env) -> Vec<String> {
    let out = Command::new("tmux")
        .args(["-L", &env.socket, "list-panes", "-a", "-F", "#{pane_pid}"])
        .output()
        .unwrap();
    String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect()
}

#[test]
fn a_daemon_asked_to_exit_leaves_its_agents() {
    let env = Env::new();
    let mut d = env.start();
    let work = env.dir.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let mut c = Client::connect(d.addr, &env.token());
    let ws = c.call(1, "create_workspace", json!({"name": "e2e", "path": work}));
    let agent = c.call(
        2,
        "create_agent",
        json!({"workspaceId": ws["id"], "kind": "shell"}),
    );
    let agent_id = agent["id"].as_str().unwrap().to_string();
    c.send(ClientFrame::PtyOpen {
        id: 1,
        agent_id: agent_id.clone(),
        cols: 80,
        rows: 24,
        native: false,
    });
    c.send(ClientFrame::PtyInput {
        id: 1,
        data: "echo e2e-$((6*7))\n".into(),
        binary: false,
    });
    assert!(c.pty_until(1, "e2e-42").contains("e2e-42"));
    let before = pane_pids(&env);
    assert_eq!(before.len(), 1, "{before:?}");

    c.send(ClientFrame::Control {
        token: env.token(),
        ask: Ask::Exit,
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    let status = loop {
        if let Some(status) = d.child.try_wait().unwrap() {
            break status;
        }
        assert!(Instant::now() < deadline, "the daemon kept running");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(status.success(), "{status}");

    let d = env.start();
    let mut c = Client::connect(d.addr, &env.token());
    let ids = agent_ids(&c.call(1, "get_state", json!({})));
    assert!(ids.contains(&agent_id), "{ids:?}");
    assert_eq!(pane_pids(&env), before);
}

/// As the app starts the server on the user's own Mac.
fn start_local(env: &Env) -> Daemon {
    let mut c = env.command();
    c.arg("--local");
    env.start_as(c)
}

/// A workspace with one running shell: their ids.
fn one_shell(env: &Env, c: &mut Client) -> (String, String) {
    let work = env.dir.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let ws = c.call(1, "create_workspace", json!({"name": "e2e", "path": work}));
    let args = json!({"workspaceId": ws["id"], "kind": "shell"});
    let agent = c.call(2, "create_agent", args);
    assert_eq!(pane_pids(env).len(), 1);
    let id = |v: &Value| v["id"].as_str().unwrap().to_string();
    (id(&ws), id(&agent))
}

fn agent_status(c: &mut Client, agent: &str) -> String {
    let state = c.call(9, "get_state", json!({}));
    let all = state["workspaces"].as_array().unwrap().iter();
    let a = all
        .flat_map(|w| w["agents"].as_array().unwrap())
        .find(|a| a["id"] == agent)
        .unwrap();
    a["status"].as_str().unwrap().to_string()
}

/// The banner `c` is sent when `agent` asks for a permission.
fn asks(env: &Env, c: &mut Client, agent: &str) -> Value {
    let msg = HookMessage {
        agent_id: agent.into(),
        event: HookEvent::PermissionRequested {
            tool_name: "Bash".into(),
        },
        ts_ms: 1,
        pane: None,
        sub: None,
        origin: None,
    };
    let socket = Paths::at(&env.data()).socket;
    hmux_core::ipc::send(&socket, &msg, Duration::from_secs(5)).unwrap();
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        assert!(Instant::now() < end, "no banner");
        if let ServerFrame::Event { event, data } = c.recv() {
            if event == "remote-banner" {
                return data;
            }
        }
    }
}

#[test]
fn only_a_local_daemon_keeps_an_ask_until_it_is_shown() {
    let env = Env::new();
    let mut d = env.start();
    let mut c = Client::connect(d.addr, &env.token());
    let (_, agent) = one_shell(&env, &mut c);
    c.subscribe();
    let sent = asks(&env, &mut c, &agent);
    assert_eq!(sent["needsOwner"], json!({ "agent": agent }));
    assert!(sent.get("alertId").is_none(), "{sent}");

    d.kill();
    let d = start_local(&env);
    let mut c = Client::connect(d.addr, &env.token());
    c.subscribe();
    c.call(1, "restart_agent", json!({ "agentId": agent }));
    let sent = asks(&env, &mut c, &agent);
    let id = sent["alertId"].as_str().expect("no alertId");
    c.call(2, "alert_shown", json!({ "alertId": id }));
}

#[test]
fn a_remote_daemon_can_not_be_stopped_by_a_client() {
    let env = Env::new();
    let d = env.start();
    let mut c = Client::connect(d.addr, &env.token());
    let (_, agent) = one_shell(&env, &mut c);
    assert!(!env.data().join("server-owned").exists());
    for method in ["stop_all", "reopened"] {
        let e = c.try_call(3, method, json!({})).unwrap_err();
        assert!(e.contains("only this Mac's own"), "{e}");
    }
    assert_eq!(pane_pids(&env).len(), 1);
    assert_ne!(agent_status(&mut c, &agent), "stopped");
    assert!(!env.data().join("stopped.json").exists());
}

#[test]
fn a_stopped_local_daemon_stays_stopped_over_a_restart() {
    let env = Env::new();
    let mut d = start_local(&env);
    let mut c = Client::connect(d.addr, &env.token());
    let (ws, agent) = one_shell(&env, &mut c);
    assert_eq!(std::fs::read(env.data().join("server-owned")).unwrap(), b"");
    let report = c.call(3, "stop_all", json!({}));
    assert_eq!(report, json!({"stopped": 1, "failed": []}));
    assert_eq!(pane_pids(&env), Vec::<String>::new());

    d.kill();
    let d = start_local(&env);
    let mut c = Client::connect(d.addr, &env.token());
    assert_eq!(agent_status(&mut c, &agent), "stopped");
    let shell = json!({"workspaceId": ws, "kind": "shell"});
    let e = c.try_call(4, "create_agent", shell.clone()).unwrap_err();
    assert!(e.contains("hmux is stopped"), "{e}");
    assert_eq!(pane_pids(&env), Vec::<String>::new());

    c.call(5, "reopened", json!({}));
    assert_eq!(agent_status(&mut c, &agent), "stopped");
    c.call(6, "create_agent", shell);
    assert_eq!(pane_pids(&env).len(), 1);
}

/// The server was killed after it wrote the mark and before it ended anything.
#[test]
fn a_local_daemon_finishes_a_stop_that_was_cut_short() {
    let env = Env::new();
    let mut d = start_local(&env);
    let mut c = Client::connect(d.addr, &env.token());
    let (ws, agent) = one_shell(&env, &mut c);
    d.kill();
    assert_eq!(pane_pids(&env).len(), 1);
    let mark = json!({"at_ms": 1, "reopened": false, "agents": [agent], "projects": [ws]});
    std::fs::write(env.data().join("stopped.json"), mark.to_string()).unwrap();

    let d = start_local(&env);
    let mut c = Client::connect(d.addr, &env.token());
    let end = Instant::now() + Duration::from_secs(10);
    while !pane_pids(&env).is_empty() || agent_status(&mut c, &agent) != "stopped" {
        assert!(Instant::now() < end, "still running: {:?}", pane_pids(&env));
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The files a second hmux must not touch (`None`: not there).
fn owned_files(data: &std::path::Path) -> Vec<Option<Vec<u8>>> {
    ["store.json", "hmux.db", "daemon-token"]
        .map(|f| std::fs::read(data.join(f)).ok())
        .to_vec()
}

#[test]
fn a_second_daemon_refuses_before_touching_anything() {
    let env = Env::new();
    let d = env.start();
    let mut c = Client::connect(d.addr, &env.token());
    c.call(1, "get_state", json!({}));
    // Let the first daemon's own writes finish.
    let mut before = owned_files(&env.data());
    let mut since = Instant::now();
    while since.elapsed() < Duration::from_secs(1) {
        std::thread::sleep(Duration::from_millis(50));
        let now = owned_files(&env.data());
        if now != before {
            before = now;
            since = Instant::now();
        }
    }

    let child = env
        .command()
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut second = Daemon {
        child,
        addr: d.addr,
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    let status = loop {
        if let Some(status) = second.child.try_wait().unwrap() {
            break status;
        }
        assert!(Instant::now() < deadline, "the second daemon kept running");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(!status.success(), "{status}");
    let mut err = String::new();
    second
        .child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut err)
        .unwrap();
    assert!(err.contains("another hmux"), "{err}");
    assert!(owned_files(&env.data()) == before, "files changed");
    // Nor did it write to the first one's log.
    let log = std::fs::read_to_string(env.data().join("events.log")).unwrap();
    assert_eq!(log.matches("daemon startup").count(), 1, "{log}");
    c.call(2, "get_state", json!({}));
}

/// The log has every one of `lines`, in this order.
fn assert_in_order(log: &str, lines: &[String]) {
    let mut from = 0;
    for line in lines {
        let at = log[from..]
            .find(line.as_str())
            .unwrap_or_else(|| panic!("no {line:?} in its place:\n{log}"));
        from += at + line.len();
    }
}

/// Whether this build installs into Claude Code's settings.
const PROD: bool = !cfg!(any(feature = "dev", feature = "qa"));

/// The binary with its sidecars, in `dir` under the env's folder. The folder's
/// real path: macOS temp folders are behind a link.
fn copy_with_sidecars(env: &Env, dir: &str) -> std::path::PathBuf {
    let dir = env.dir.path().join(dir);
    std::fs::create_dir_all(&dir).unwrap();
    hmux_test_util::copy_executable(env!("CARGO_BIN_EXE_hmux-daemon"), dir.join("hmux-daemon"));
    for sidecar in ["hmux-cli", "hmux-hook"] {
        std::fs::write(dir.join(sidecar), "").unwrap();
    }
    dir.canonicalize().unwrap()
}

#[test]
fn a_daemon_started_through_a_link_uses_the_bundles_sidecars() {
    let env = Env::new();
    let bundle = copy_with_sidecars(&env, "hmux.app/Contents/MacOS");
    let link = env.dir.path().join("hmux-daemon");
    std::os::unix::fs::symlink(bundle.join("hmux-daemon"), &link).unwrap();
    let d = env.start_as(env.command_of(&link));
    assert_eq!(
        std::fs::read_link(env.data().join("bin/hmux")).unwrap(),
        bundle.join("hmux-cli")
    );
    let log = std::fs::read_to_string(env.data().join("events.log")).unwrap();
    assert!(!log.contains("hmux-hook missing"), "{log}");
    if PROD {
        let hook = bundle.join("hmux-hook");
        assert!(log.contains(&format!("-> {}", hook.display())), "{log}");
        // Settings, later on, finds the same sidecar.
        let mut c = Client::connect(d.addr, &env.token());
        let status = c.call(1, "hooks_status", json!({}));
        assert_eq!(status["installed"], true, "{status}");
    }
}

/// The rules are about the user, so they are kept on their own machine.
#[test]
fn only_a_local_daemon_has_about_you() {
    let env = Env::new();
    let mut d = env.start();
    let mut c = Client::connect(d.addr, &env.token());
    let about = c.call(1, "about_you_get", json!({}));
    assert_eq!(about["available"], false, "{about}");
    drop(c);
    d.kill();

    let d = start_local(&env);
    let mut c = Client::connect(d.addr, &env.token());
    let about = c.call(1, "about_you_get", json!({}));
    assert_eq!(about["available"], true, "{about}");
}

#[test]
fn every_daemon_links_the_command_and_a_local_one_does_the_apps_setup() {
    let env = Env::new();
    let bin_dir = copy_with_sidecars(&env, "MacOS");
    let bin = bin_dir.join("hmux-daemon");
    std::fs::create_dir_all(env.data()).unwrap();
    std::fs::write(
        env.data().join("settings.json"),
        r#"{"hmuxStatusline":true,"hmuxSkill":true}"#,
    )
    .unwrap();
    let link = env.data().join("bin/hmux");
    let skill = env.home().join(".claude/skills/hmux-terminals/SKILL.md");
    let log = || std::fs::read_to_string(env.data().join("events.log")).unwrap();

    // As on a remote server: agents there get `hmux` too, and nothing else of
    // the app's work.
    let mut d = env.start_as(env.command_of(&bin));
    d.kill();
    assert_eq!(std::fs::read_link(&link).unwrap(), bin_dir.join("hmux-cli"));
    std::fs::remove_file(&link).unwrap();
    assert!(!skill.exists());
    for line in ["tmux ok", "settings loaded", "statusline", "terminal skill"] {
        assert!(!log().contains(line), "{line}:\n{}", log());
    }
    // But it still sees to its hooks.
    let hooks = if PROD {
        "hooks installed"
    } else {
        "hooks not installed: dev build"
    };
    assert!(log().contains(hooks), "{}", log());

    std::fs::remove_file(env.data().join("events.log")).unwrap();
    let mut local = env.command_of(&bin);
    local.arg("--local");
    let _d = env.start_as(local);
    assert_eq!(std::fs::read_link(&link).unwrap(), bin_dir.join("hmux-cli"));
    assert_eq!(skill.exists(), PROD, "{}", log());
    // The app's order.
    let mut want = vec![
        "daemon startup data_dir".to_string(),
        format!("tmux ok socket {}", env.socket),
        "reconcile".into(),
    ];
    want.extend(
        if PROD {
            [
                "hooks installed",
                "settings loaded",
                "statusline installed",
                "terminal skill installed",
            ]
            .as_slice()
        } else {
            &[
                "hooks not installed: dev build",
                "settings loaded",
                "terminal skill not changed: dev build",
            ]
        }
        .iter()
        .map(|l| l.to_string()),
    );
    want.push("daemon listening".into());
    assert_in_order(&log(), &want);
}
