//! A remote tab's Claude running on "this Mac", end to end, over real ssh:
//!
//! ```text
//! daemon - acp-host - acp-bridge ══ssh══ Runner + Guard - adapter
//! adapter's MCP servers - remote-mcp ══ssh══ remote-tools, in the project
//! ```
//!
//! "The remote" and "this Mac" are two folders of one temporary directory,
//! joined by a private sshd on 127.0.0.1 with throwaway keys. Nothing of the
//! user's ssh is read or written, and what runs on "the remote" has a HOME of the
//! test's. The adapter is this test binary, scripted
//! (see [`child_adapter`]). Skipped where sshd or ssh is missing, unless
//! `HMUX_REQUIRE_SSHD` is set.
//!
//! By hand, with the real adapter and this Mac's Claude login (model haiku):
//!
//! ```text
//! HMUX_REAL_ADAPTER=<hmux-acp> HMUX_REAL_CLAUDE=<claude> \
//!   cargo test -p hmux-daemon --test claude_here real_adapter -- --ignored --nocapture
//! ```
#![cfg(unix)]

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use hmux_daemon::protocol::{ClientFrame, ServerFrame, PROTOCOL_VERSION};
use hmux_remotes::claude_here::runner::{End, OnEnd, Runner, Wanted};
use hmux_remotes::ssh_tunnel::Target;
use serde_json::{json, Value};
use tungstenite::{Message, WebSocket};

// Waits for what must happen are long: they are there to catch a hang, not load.
const PATIENCE: Duration = Duration::from_secs(60);
const SSHD: &str = "/usr/sbin/sshd";
const SSH: &str = "/usr/bin/ssh";
const KEYGEN: &str = "/usr/bin/ssh-keygen";
const APP: &str = "app-e2e";
/// The Mac's beat over ssh, in place of the app's 15 s. The remote drops a link
/// after three of them without a byte, and that must be longer than a loaded Mac
/// may hold a process up.
const BEAT_MS: u64 = 2_500;
const SILENCE: Duration = Duration::from_millis(BEAT_MS * 3);
/// The scripted command. It tells whose environment it runs in.
const WORK: &str = r#"echo made > made.txt; pwd; echo "home=$HOME shell=$SHELL""#;
/// In a prompt: it must never be on a command line.
const MARK: &str = "PROMPT-MARK-7f3a9c";

fn until<T>(what: &str, patience: Duration, mut f: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + patience;
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_default()
}

/// Past libtest's capture: a skip is never silent.
fn say(text: &str) {
    let _ = writeln!(std::io::stderr(), "claude_here: {text}");
}

struct Proc {
    pid: i32,
    ppid: i32,
    pgid: i32,
    command: String,
}

fn processes() -> Vec<Proc> {
    let out = Command::new("ps")
        .args(["-axww", "-o", "pid=,ppid=,pgid=,command="])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| {
            let mut rest = line.trim_start();
            let mut number = || {
                let (n, after) = rest.split_once(char::is_whitespace)?;
                rest = after.trim_start();
                n.parse().ok()
            };
            let (pid, ppid, pgid) = (number()?, number()?, number()?);
            Some(Proc {
                pid,
                ppid,
                pgid,
                command: rest.to_string(),
            })
        })
        .collect()
}

fn descendants(of: u32) -> Vec<Proc> {
    let mut left = processes();
    let mut found: Vec<Proc> = Vec::new();
    let mut parents = vec![of as i32];
    while let Some(parent) = parents.pop() {
        let (children, rest): (Vec<_>, Vec<_>) = left.into_iter().partition(|p| p.ppid == parent);
        parents.extend(children.iter().map(|p| p.pid));
        found.extend(children);
        left = rest;
    }
    found
}

fn kill(pid: i32) {
    // SAFETY: plain syscall, on a process this test started.
    unsafe { libc::kill(pid, libc::SIGKILL) };
}

fn alive(pid: i32) -> bool {
    // SAFETY: signal 0 only asks whether the process is there.
    unsafe { libc::kill(pid, 0) == 0 }
}

// ---- the private sshd ----

struct Sshd {
    child: Child,
    /// The wrapper the Runner and the header files run in place of `ssh`.
    ssh: PathBuf,
}

impl Sshd {
    /// `None` where a program it needs is missing, unless `HMUX_REQUIRE_SSHD` is
    /// set (as in CI). Anything else that goes wrong fails the test. What runs
    /// over it has `home` as its HOME.
    fn start(dir: &Path, home: &Path) -> Option<Sshd> {
        if let Some(missing) = [SSHD, SSH, KEYGEN].iter().find(|p| !Path::new(p).exists()) {
            let required = std::env::var_os("HMUX_REQUIRE_SSHD").is_some();
            assert!(!required, "{missing} is not here");
            say(&format!("SKIPPED: {missing} is not here"));
            return None;
        }
        fs::create_dir_all(dir).unwrap();
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
        let d = |name: &str| dir.join(name).display().to_string();
        for key in ["host_key", "client_key"] {
            let made = Command::new(KEYGEN)
                .args(["-q", "-t", "ed25519", "-N", "", "-f", &d(key)])
                .status()
                .unwrap();
            assert!(made.success(), "ssh-keygen failed");
        }
        fs::copy(dir.join("client_key.pub"), dir.join("authorized_keys")).unwrap();
        // Another program may take the port before sshd does: tried once more.
        let first = match Sshd::launch(dir, home) {
            Ok(sshd) => return Some(sshd),
            Err(why) => why,
        };
        match Sshd::launch(dir, home) {
            Ok(sshd) => Some(sshd),
            Err(why) => panic!("the private sshd does not work:\n{first}\nand again:\n{why}"),
        }
    }

    /// On a free port, or sshd's log.
    fn launch(dir: &Path, home: &Path) -> Result<Sshd, String> {
        let d = |name: &str| dir.join(name).display().to_string();
        let user = std::env::var("USER").expect("USER");
        let free = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = free.local_addr().unwrap().port();
        drop(free);
        fs::write(
            dir.join("sshd_config"),
            format!(
                "Port {port}\nListenAddress 127.0.0.1\nHostKey {host}\nPidFile {pid}\n\
                 AuthorizedKeysFile {keys}\nAllowUsers {user}\nUsePAM no\nStrictModes no\n\
                 AuthenticationMethods publickey\nPasswordAuthentication no\n\
                 KbdInteractiveAuthentication no\nAllowTcpForwarding no\n\
                 AllowStreamLocalForwarding no\nAllowAgentForwarding no\nX11Forwarding no\n\
                 PermitTunnel no\nPermitUserRC no\nPermitUserEnvironment no\n\
                 SetEnv HMUX_TEST_BEAT_MS={BEAT_MS} HOME={home} SHELL=/bin/sh\n",
                home = home.display(),
                host = d("host_key"),
                pid = d("sshd.pid"),
                keys = d("authorized_keys"),
            ),
        )
        .unwrap();
        let host_key = read(&dir.join("host_key.pub"));
        fs::write(
            dir.join("known_hosts"),
            format!("[127.0.0.1]:{port} {host_key}"),
        )
        .unwrap();
        fs::write(
            dir.join("ssh_config"),
            format!(
                "Host hmux-test\n  HostName 127.0.0.1\n  Port {port}\n  User {user}\n  \
                 IdentityFile {key}\n  IdentitiesOnly yes\n  IdentityAgent none\n  \
                 UserKnownHostsFile {known}\n  GlobalKnownHostsFile /dev/null\n  \
                 StrictHostKeyChecking yes\n  UpdateHostKeys no\n",
                key = d("client_key"),
                known = d("known_hosts"),
            ),
        )
        .unwrap();
        let ssh = dir.join("ssh");
        hmux_test_util::write_executable(
            &ssh,
            format!("#!/bin/sh\nexec {SSH} -F '{}' \"$@\"\n", d("ssh_config")),
        );
        let log = fs::File::create(dir.join("sshd.log")).unwrap();
        let child = Command::new(SSHD)
            .args(["-D", "-e", "-f", &d("sshd_config")])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(log)
            .spawn()
            .unwrap();
        let mut sshd = Sshd { child, ssh };
        let end = Instant::now() + Duration::from_secs(5);
        loop {
            let up = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_ok();
            let works = up
                && Command::new(&sshd.ssh)
                    .args(["-o", "BatchMode=yes", "--", "hmux-test", "true"])
                    .stdin(Stdio::null())
                    .status()
                    .is_ok_and(|s| s.success());
            if works {
                return Ok(sshd);
            }
            if Instant::now() > end || !matches!(sshd.child.try_wait(), Ok(None)) {
                return Err(read(&dir.join("sshd.log")));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// Cut every connection, as a lost network does: only sshd's own processes
    /// go, what ran over them is left to notice.
    fn cut(&self) -> usize {
        let theirs: Vec<Proc> = descendants(self.child.id())
            .into_iter()
            .filter(|p| p.command.contains("sshd"))
            .collect();
        theirs.iter().for_each(|p| kill(p.pid));
        theirs.len()
    }
}

/// This Mac's ssh clients stopped, as when it sleeps: nothing is closed, and
/// nothing more comes. They go on when it is dropped.
struct Frozen(Vec<i32>);

impl Frozen {
    fn all(world: &World) -> Frozen {
        let config = world.path("ssh/ssh_config").display().to_string();
        let frozen = Frozen(
            processes()
                .into_iter()
                .filter(|p| p.command.starts_with(SSH) && p.command.contains(&config))
                .map(|p| p.pid)
                .collect(),
        );
        frozen.signal(libc::SIGSTOP);
        frozen
    }

    fn signal(&self, signal: i32) {
        // SAFETY: plain syscall, on processes this test started.
        self.0.iter().for_each(|p| unsafe {
            libc::kill(*p, signal);
        });
    }
}

impl Drop for Frozen {
    fn drop(&mut self) {
        self.signal(libc::SIGCONT);
    }
}

impl Drop for Sshd {
    fn drop(&mut self) {
        let all = descendants(self.child.id());
        let _ = self.child.kill();
        let _ = self.child.wait();
        all.iter().for_each(|p| kill(p.pid));
    }
}

// ---- the remote: a real daemon ----

/// The two machines' folders, the daemon and the sshd. Dropped on a panic too.
struct World {
    daemon: Child,
    addr: SocketAddr,
    socket: String,
    sshd: Sshd,
    /// Pids of commands the test started on the remote.
    commands: Vec<i32>,
    dir: tempfile::TempDir,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
        // Short on purpose: hmux's tmux config refuses the full `kill-server`.
        let _ = Command::new("tmux")
            .args(["-L", &self.socket, "kill-serv"])
            .output();
        self.commands.iter().for_each(|p| kill(*p));
        // Anything left that runs out of these folders.
        let mine = self.dir.path().display().to_string();
        for p in processes() {
            if p.command.contains(&mine) && p.pid != std::process::id() as i32 {
                kill(p.pid);
            }
        }
    }
}

/// `hmux-hook`, built now: cargo does not build another package's program for
/// this test, and what is there may be old or a placeholder.
fn built_hook() -> PathBuf {
    hmux_test_util::built_program(|| Some(build_hook())).unwrap()
}

fn build_hook() -> PathBuf {
    let mut cargo = Command::new(env!("CARGO"));
    cargo
        .args(["build", "-q", "-p", "hmux-hook", "-j", "4"])
        .args(["--bin", "hmux-hook", "--message-format=json"])
        .stderr(Stdio::inherit());
    if !cfg!(debug_assertions) {
        cargo.arg("--release");
    }
    let built = cargo.output().unwrap();
    assert!(built.status.success(), "hmux-hook did not build");
    // Where it is depends on the target and its folder: cargo says.
    String::from_utf8_lossy(&built.stdout)
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .find_map(|v| v["executable"].as_str().map(PathBuf::from))
        .expect("cargo named no hmux-hook")
}

impl World {
    fn start() -> Option<World> {
        // Canonical: hmux and the tools report paths without the /var link.
        let dir = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
        let d = dir.path().to_path_buf();
        let home = d.join("remote/home");
        fs::create_dir_all(&home).unwrap();
        let sshd = Sshd::start(&d.join("ssh"), &home)?;
        let hook = built_hook();
        for side in ["remote", "mac"] {
            fs::create_dir_all(d.join(side)).unwrap();
            hmux_test_util::copy_executable(&hook, d.join(side).join("hmux-hook"));
        }
        let bin = d.join("remote/hmux-daemon");
        hmux_test_util::copy_executable(env!("CARGO_BIN_EXE_hmux-daemon"), &bin);
        let project = d.join("remote/project");
        fs::create_dir_all(&project).unwrap();
        fs::write(project.join("notes.txt"), "alpha\n").unwrap();
        fs::write(
            project.join("CLAUDE.md"),
            "Rule of this project: RULE-41d.\n",
        )
        .unwrap();

        let socket = format!("hmux-test-here-{}", std::process::id());
        let mut command = Command::new(&bin);
        command
            .args(["serve", "--port", "0", "--data-dir"])
            .arg(d.join("remote/data"))
            .env("HOME", &home)
            .env("HMUX_TMUX_SOCKET", &socket)
            .env_remove("HMUX_CLAUDE_SETTINGS")
            .env_remove("HMUX_DATA_DIR")
            .env_remove("CLAUDE_CONFIG_DIR")
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut daemon = command.spawn().unwrap();
        let mut lines = BufReader::new(daemon.stdout.take().unwrap()).lines();
        let first = lines.next().and_then(Result::ok);
        // In the World before anything can panic.
        let mut world = World {
            daemon,
            addr: (Ipv4Addr::LOCALHOST, 0).into(),
            socket,
            sshd,
            commands: Vec::new(),
            dir,
        };
        world.addr = first
            .as_deref()
            .and_then(|l| l.strip_prefix("listening "))
            .and_then(|a| a.parse().ok())
            .expect("the daemon did not start");
        std::thread::spawn(move || for _ in lines {});
        Some(world)
    }

    fn path(&self, p: &str) -> PathBuf {
        self.dir.path().join(p)
    }
}

// ---- a client of the daemon ----

struct Client {
    ws: WebSocket<TcpStream>,
    id: u64,
    events: Vec<(String, Value)>,
}

impl Client {
    fn connect(world: &World) -> Client {
        let token = read(&world.path("remote/data/daemon-token"));
        let stream = TcpStream::connect(world.addr).unwrap();
        stream.set_read_timeout(Some(PATIENCE)).unwrap();
        let (ws, _) = tungstenite::client(format!("ws://{}", world.addr), stream).unwrap();
        let mut c = Client {
            ws,
            id: 0,
            events: Vec::new(),
        };
        c.send(ClientFrame::Hello {
            protocol: PROTOCOL_VERSION,
            token: token.trim().into(),
            client: "claude-here".into(),
        });
        assert!(matches!(c.recv(), ServerFrame::Welcome { .. }));
        c.send(ClientFrame::Subscribe);
        c
    }

    fn send(&mut self, f: ClientFrame) {
        let text = serde_json::to_string(&f).unwrap();
        self.ws.send(Message::Text(text.into())).unwrap();
    }

    fn recv(&mut self) -> ServerFrame {
        loop {
            if let Message::Text(t) = self.ws.read().unwrap() {
                return serde_json::from_str(&t).unwrap();
            }
        }
    }

    fn call(&mut self, method: &str, args: Value) -> Value {
        self.id += 1;
        self.send(ClientFrame::Call {
            id: self.id,
            method: method.into(),
            args,
        });
        loop {
            match self.recv() {
                ServerFrame::Event { event, data } => self.events.push((event, data)),
                ServerFrame::Result { id, ok } if id == self.id => return ok,
                f => panic!("{method}: {f:?}"),
            }
        }
    }

    fn state(&mut self, agent: &str) -> Value {
        self.call("acp_state", json!({"agentId": agent}))
    }

    fn wait_state(&mut self, agent: &str, state: &str) -> Value {
        let end = Instant::now() + PATIENCE;
        loop {
            let now = self.state(agent);
            if now["type"] == state {
                return now;
            }
            assert!(Instant::now() < end, "waiting for {state}, still {now}");
            std::thread::sleep(Duration::from_millis(30));
        }
    }

    /// The `claude-wanted` for the tab, taken from the events.
    fn wanted_event(&mut self, agent: &str) {
        let end = Instant::now() + PATIENCE;
        loop {
            let at = self.events.iter().position(|(e, d)| {
                e == "claude-wanted" && d["agentId"] == agent && d["appId"] == APP
            });
            if let Some(at) = at {
                self.events.remove(at);
                return;
            }
            assert!(Instant::now() < end, "no claude-wanted");
            std::thread::sleep(Duration::from_millis(30));
            self.call("acp_state", json!({"agentId": agent}));
        }
    }

    fn blocks(&mut self, agent: &str) -> String {
        self.call("acp_blocks", json!({"agentId": agent, "from": 0}))["blocks"].to_string()
    }

    fn prompt(&mut self, agent: &str, text: &str) {
        self.call("acp_prompt", json!({"agentId": agent, "text": text}));
    }

    fn open_tab(&mut self, project: &Path) -> String {
        let ws = self.call(
            "create_workspace",
            json!({"name": "Project", "path": project}),
        );
        let ws = ws["id"].as_str().unwrap().to_string();
        self.call("trust_workspace", json!({"workspaceId": ws}));
        let agent = self.call(
            "create_agent",
            json!({"workspaceId": ws, "name": null, "kind": "acp", "acpAgent": "claude",
                   "runOn": {"appId": APP, "name": "Studio"}}),
        );
        agent["id"].as_str().unwrap().to_string()
    }
}

// ---- this Mac: the app's side ----

struct Mac {
    runner: Runner,
    ends: mpsc::Receiver<End>,
    starts: u64,
}

impl Mac {
    fn new(world: &World) -> Mac {
        let (tx, ends) = mpsc::channel();
        let log = world.path("mac/log");
        let on_end: OnEnd = Arc::new(move |_, _, _, end| {
            note(&log, json!({"kind": "end", "why": format!("{end:?}")}));
            let _ = tx.send(end);
        });
        let runner = Runner::new(world.path("mac/data"), world.path("mac/hmux-hook"), on_end)
            .with_ssh(world.sshd.ssh.clone())
            .with_beat(Duration::from_millis(BEAT_MS));
        Mac {
            runner,
            ends,
            starts: 0,
        }
    }

    /// Answer the remote's ask as the app does, and return what it asked for.
    fn run(&mut self, client: &mut Client, agent: &str, adapter: Command) -> Wanted {
        client.wanted_event(agent);
        let list = client.call("claude_wanted", json!({"appId": APP}));
        let list: Vec<Wanted> = serde_json::from_value(list).unwrap();
        let wanted = list.into_iter().find(|w| w.agent_id == agent).unwrap();
        let target = Target {
            host: "hmux-test".into(),
            user: None,
            daemon_port: 1,
        };
        self.starts += 1;
        self.runner
            .start("r1", target, wanted.clone(), self.starts, adapter)
            .unwrap();
        wanted
    }
}

/// This test binary as the adapter; `log` is the folder it writes to.
fn scripted_adapter(log: &Path) -> Command {
    let mut c = Command::new(std::env::current_exe().unwrap());
    c.args(["--exact", "child_adapter", "--ignored", "--nocapture"])
        .env("HMUX_TEST_ADAPTER", log)
        .env("HMUX_TEST_BEAT_MS", BEAT_MS.to_string());
    c
}

/// The lines a command line must never hold, seen while the run lasts.
struct Watch {
    stop: Arc<AtomicBool>,
    seen: Arc<Mutex<Vec<String>>>,
    secrets: Arc<Mutex<Vec<String>>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Watch {
    fn start(secrets: Vec<String>) -> Watch {
        let stop = Arc::new(AtomicBool::new(false));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let secrets = Arc::new(Mutex::new(secrets));
        let (s, out, what) = (stop.clone(), seen.clone(), secrets.clone());
        let thread = std::thread::spawn(move || {
            while !s.load(Ordering::SeqCst) {
                let what: Vec<String> = what.lock().unwrap().clone();
                for p in processes() {
                    if what.iter().any(|w| p.command.contains(w.as_str())) {
                        out.lock().unwrap().push(p.command);
                    }
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        });
        Watch {
            stop,
            seen,
            secrets,
            thread: Some(thread),
        }
    }

    /// Look out for this run's token too.
    fn add(&self, wanted: &Wanted) {
        let token = wanted.mcp_env["HMUX_MCP_TOKEN"].clone();
        self.secrets.lock().unwrap().push(token);
    }

    /// The secrets found on a command line: how many, never which.
    fn finish(mut self) -> usize {
        self.stop.store(true, Ordering::SeqCst);
        self.thread.take().unwrap().join().unwrap();
        let n = self.seen.lock().unwrap().len();
        n
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

fn header_files(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(header_files(&path));
        } else if path.to_string_lossy().ends_with(".header.json") {
            found.push(path);
        }
    }
    found
}

/// The adapter's notes of one kind, oldest first.
fn noted(log: &Path, kind: &str) -> Vec<Value> {
    read(&log.join("notes.jsonl"))
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|v| v["kind"] == kind)
        .collect()
}

/// Told when the test fails, while its processes still run: enough to see which
/// side hung. Nothing here may panic.
struct OnFailure {
    /// The test's folder.
    dir: PathBuf,
    /// The adapter's.
    log: PathBuf,
    /// The Runner's, for this tab.
    relay: PathBuf,
}

impl Drop for OnFailure {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            return;
        }
        say(&format!("FAILED, report:\n{}", self.report()));
    }
}

/// The last `n` lines, or all of them.
fn tail(text: &str, n: usize) -> Vec<&str> {
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(n)..].to_vec()
}

fn or_none(lines: Vec<&str>) -> String {
    if lines.is_empty() {
        "(none)".into()
    } else {
        lines.join("\n")
    }
}

impl OnFailure {
    fn report(&self) -> String {
        let mut out = Vec::new();
        let mut part = |name: &str, body: String| out.push(format!("== {name}\n{body}"));
        let notes = read(&self.log.join("notes.jsonl"));
        part("adapter notes", or_none(notes.lines().collect()));
        let mut stderrs: Vec<PathBuf> = fs::read_dir(&self.log)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "stderr"))
            .collect();
        stderrs.sort();
        let stderrs: Vec<String> = stderrs
            .iter()
            .map(|p| {
                let name = p.file_name().unwrap_or_default().to_string_lossy();
                format!("-- {name}\n{}", or_none(read(p).lines().collect()))
            })
            .collect();
        part(
            "MCP servers' stderr",
            or_none(stderrs.iter().map(String::as_str).collect()),
        );
        // `>` is from the adapter, `<` is hmux's answer.
        let relay = read(&self.relay.join("log.jsonl"));
        part(
            "permission lines in the relay's log",
            or_none(relay.lines().filter(|l| l.contains("optionId")).collect()),
        );
        let events = read(&self.dir.join("remote/data/events.log"));
        part("daemon events", or_none(tail(&events, 40)));
        let files: Vec<String> = ["made.txt", "sleep.pid"]
            .iter()
            .map(|name| {
                let file = self.dir.join("remote/project").join(name);
                match fs::metadata(file).and_then(|m| m.modified()) {
                    Ok(at) => {
                        let ms = at.duration_since(std::time::UNIX_EPOCH);
                        let ms = ms.unwrap_or_default().as_millis() as u64;
                        let at = hmux_runtime::eventlog::iso8601(ms);
                        format!("{name}: modified {at}")
                    }
                    Err(_) => format!("{name}: (none)"),
                }
            })
            .collect();
        part("remote command", files.join("\n"));
        part("processes", self.processes());
        let sshd = read(&self.dir.join("ssh/sshd.log"));
        part("sshd", or_none(tail(&sshd, 20)));
        out.join("\n")
    }

    /// Those that name the test's folder, and all they started.
    fn processes(&self) -> String {
        let mine = self.dir.display().to_string();
        let mut found = std::collections::BTreeMap::new();
        for p in processes() {
            if p.command.contains(&mine) {
                for q in descendants(p.pid as u32) {
                    found.insert(q.pid, q);
                }
                found.insert(p.pid, p);
            }
        }
        let lines: Vec<String> = found
            .values()
            .map(|p| format!("{} {} {} {}", p.pid, p.ppid, p.pgid, p.command))
            .collect();
        or_none(lines.iter().map(String::as_str).collect())
    }
}

#[test]
fn a_remote_tab_runs_its_claude_here() {
    let began = Instant::now();
    let Some(mut world) = World::start() else {
        return;
    };
    say(&format!(
        "RUNNING over a private sshd, set up in {:?}",
        began.elapsed()
    ));
    let project = world.path("remote/project");
    let log = world.path("mac/log");
    fs::create_dir_all(&log).unwrap();
    let daemon_token = read(&world.path("remote/data/daemon-token"));
    let watch = Watch::start(vec![daemon_token.trim().into(), MARK.into()]);
    let mut client = Client::connect(&world);
    let mut mac = Mac::new(&world);
    let agent = client.open_tab(&project);

    // 1. The first message asks this Mac for a Claude, and is answered by it.
    client.prompt(&agent, &format!("hello {MARK}"));
    let wanted = mac.run(&mut client, &agent, scripted_adapter(&log));
    // Declared after `world` and `mac`: dropped before them.
    let _told = OnFailure {
        dir: world.dir.path().into(),
        log: log.clone(),
        relay: PathBuf::from(&wanted.dir),
    };
    watch.add(&wanted);
    assert_eq!(wanted.root, project.to_str().unwrap());
    client.wait_state(&agent, "ready");
    assert!(client.blocks(&agent).contains("done: hello"));
    let setup = &noted(&log, "setup")[0];
    let cwd = PathBuf::from(setup["cwd"].as_str().unwrap());
    assert!(cwd.starts_with(world.path("mac/data")), "{cwd:?}");
    let rules = setup["append"].as_str().unwrap();
    assert!(rules.contains("RULE-41d") && rules.contains(project.to_str().unwrap()));
    // Both servers answered over ssh: the file tools and hmux's own.
    let servers = noted(&log, "server");
    assert_eq!(servers.len(), 2, "{servers:?}");
    for server in &servers {
        assert!(!server["tools"].as_array().unwrap().is_empty(), "{server}");
    }
    say("1 ok: claude-wanted, run started, tab ready, prompt answered");

    // 2 and 3. A read asks nobody; an edit and a command act on the remote,
    // the command once the owner allows it.
    client.prompt(&agent, &format!("work {MARK}"));
    for (tool, asks) in [("Edit", "Edit notes.txt"), ("Bash", WORK)] {
        let card = client.wait_state(&agent, "permission");
        assert_eq!(card["title"], asks);
        client.call(
            "acp_permission",
            json!({"agentId": agent, "requestId": card["request_id"], "optionId": "once"}),
        );
        until(tool, PATIENCE, || {
            (noted(&log, "did").iter().any(|d| d["tool"] == tool)).then_some(())
        });
    }
    client.wait_state(&agent, "ready");
    let answers: Vec<Value> = noted(&log, "answer");
    assert_eq!(answers.len(), 3, "{answers:?}");
    for answer in &answers {
        assert_eq!(answer["outcome"]["optionId"], "once", "{answer}");
    }
    assert_eq!(read(&project.join("notes.txt")), "beta\n");
    assert_eq!(read(&project.join("made.txt")), "made\n");
    let ran = noted(&log, "did");
    let ran = ran.iter().find(|d| d["tool"] == "Bash").unwrap();
    assert!(
        ran["result"]
            .to_string()
            .contains(project.to_str().unwrap()),
        "{ran}"
    );
    let env = format!("home={} shell=/bin/sh", world.path("remote/home").display());
    assert!(ran["result"].to_string().contains(&env), "{ran}");
    assert_eq!(fs::read_dir(&cwd).unwrap().count(), 0, "stand-in folder");
    say("2 ok: edit and command ran in the remote project, with the test's HOME");
    say("3 ok: cards reached the daemon's client, answers reached the adapter; Read asked nobody");

    // 4. The network goes while a command runs.
    client.prompt(&agent, &format!("sleep {MARK}"));
    let card = client.wait_state(&agent, "permission");
    client.call(
        "acp_permission",
        json!({"agentId": agent, "requestId": card["request_id"], "optionId": "once"}),
    );
    let sleep: i32 = until("the sleep", PATIENCE, || {
        read(&project.join("sleep.pid")).trim().parse().ok()
    });
    world.commands.push(sleep);
    let adapter = noted(&log, "setup").last().unwrap()["pid"]
        .as_i64()
        .unwrap() as i32;
    let group = || -> Vec<String> {
        processes()
            .into_iter()
            .filter(|p| p.pgid == adapter)
            .map(|p| p.command)
            .collect()
    };
    assert!(group().len() >= 3, "adapter and MCP servers: {:?}", group());
    assert_eq!(header_files(&world.path("mac/data")).len(), 2);
    // Long enough for the watch to look at everything that runs.
    std::thread::sleep(Duration::from_millis(300));
    let cut = Instant::now();
    assert!(world.sshd.cut() > 0, "no connection to cut");
    until("the sleep to end", Duration::from_secs(8), || {
        (!alive(sleep)).then_some(())
    });
    let slept = cut.elapsed();
    // Its id may be another program's from here on.
    world.commands.clear();
    let card = client.wait_state(&agent, "waiting_for_app");
    assert_eq!(card["name"], "Studio");
    until("the adapter's group to go", PATIENCE, || {
        group().is_empty().then_some(())
    });
    until("the header files to go", PATIENCE, || {
        header_files(&world.path("mac/data"))
            .is_empty()
            .then_some(())
    });
    assert_eq!(mac.ends.recv_timeout(PATIENCE).unwrap(), End::Closed);
    say(&format!(
        "4 ok: ssh cut, sleep ended after {slept:?}, waiting_for_app, adapter group and headers gone"
    ));

    // 5. The next message asks again, and the conversation goes on.
    client.events.clear();
    client.prompt(&agent, &format!("again {MARK}"));
    let wanted = mac.run(&mut client, &agent, scripted_adapter(&log));
    watch.add(&wanted);
    client.wait_state(&agent, "ready");
    assert!(client.blocks(&agent).contains("done: again"));
    let made = noted(&log, "new");
    let loaded = noted(&log, "load");
    assert_eq!((made.len(), loaded.len()), (1, 1), "{made:?} {loaded:?}");
    assert_eq!(made[0]["session"], loaded[0]["session"]);
    say("5 ok: claude-wanted again, the same session loaded and answered");

    // 6. This Mac sleeps while a command runs: no connection is closed. In a
    // release build the beat is the real one, and this would take a minute.
    if cfg!(debug_assertions) {
        fs::remove_file(project.join("sleep.pid")).unwrap();
        client.prompt(&agent, &format!("sleep {MARK}"));
        let card = client.wait_state(&agent, "permission");
        client.call(
            "acp_permission",
            json!({"agentId": agent, "requestId": card["request_id"], "optionId": "once"}),
        );
        let sleep: i32 = until("the sleep", PATIENCE, || {
            read(&project.join("sleep.pid")).trim().parse().ok()
        });
        world.commands.push(sleep);
        // Quiet for longer than the remote waits: the beats keep it.
        std::thread::sleep(Duration::from_millis(BEAT_MS * 4));
        assert!(alive(sleep), "ended though the link was fine");
        assert_eq!(client.state(&agent)["type"], "running");

        let began = Instant::now();
        let frozen = Frozen::all(&world);
        assert!(
            frozen.0.len() >= 3,
            "a join and two servers: {:?}",
            frozen.0
        );
        until("the sleep to end", SILENCE + Duration::from_secs(6), || {
            (!alive(sleep)).then_some(())
        });
        let slept = began.elapsed();
        world.commands.clear();
        client.wait_state(&agent, "waiting_for_app");
        assert_eq!(mac.ends.try_recv(), Err(mpsc::TryRecvError::Empty));
        drop(frozen);
        assert_eq!(mac.ends.recv_timeout(PATIENCE).unwrap(), End::Closed);

        client.events.clear();
        client.prompt(&agent, &format!("again {MARK}"));
        let wanted = mac.run(&mut client, &agent, scripted_adapter(&log));
        watch.add(&wanted);
        client.wait_state(&agent, "ready");
        assert_eq!(noted(&log, "load").len(), 2);
        say(&format!(
            "6 ok: ssh frozen, sleep ended after {slept:?}, waiting_for_app, and the next message went on"
        ));
    }

    mac.runner.stop_all();
    assert_eq!(watch.finish(), 0, "a token or prompt was on a command line");
    say(&format!(
        "7 ok: no token or prompt on a command line. All in {:?}",
        began.elapsed()
    ));
}

// ---- the real adapter, by hand ----

/// This test binary between the Runner and the real adapter: it picks the model
/// and notes what hmux is to show, and nothing else of what is said.
fn proxied_adapter(real: &Path, claude: &Path, log: &Path) -> Command {
    let mut c = Command::new(std::env::current_exe().unwrap());
    c.args(["--exact", "child_adapter", "--ignored", "--nocapture"]);
    // Run from inside Claude Code, its variables must not reach this one.
    for (k, _) in std::env::vars_os() {
        let k = k.to_string_lossy().into_owned();
        if k.starts_with("CLAUDE") || k.starts_with("ANTHROPIC") || k.starts_with("HMUX_") {
            c.env_remove(k);
        }
    }
    c.env("HMUX_TEST_PROXY", real)
        .env("HMUX_TEST_NOTES", log)
        .env("CLAUDE_CODE_EXECUTABLE", claude);
    c
}

fn noted_of_it(v: &Value) -> Option<Value> {
    let params = &v["params"];
    if let Some(mode) = v["result"]["configOptions"]
        .as_array()
        .and_then(|all| all.iter().find(|o| o["id"] == "mode"))
    {
        return Some(json!({"kind": "answered", "mode": mode["currentValue"]}));
    }
    if v["method"] == "session/request_permission" {
        return Some(
            json!({"kind": "permission", "title": params["toolCall"]["title"],
                           "options": params["options"]}),
        );
    }
    let u = &params["update"];
    match u["sessionUpdate"].as_str()? {
        "config_option_update" | "current_mode_update" => {
            let mode = u["configOptions"].as_array().into_iter().flatten();
            let mode = mode
                .filter(|o| o["id"] == "mode")
                .map(|o| o["currentValue"].clone())
                .next();
            Some(json!({"kind": u["sessionUpdate"], "mode": mode,
                        "current": u["currentModeId"]}))
        }
        "tool_call" => Some(json!({"kind": "tool",
                                   "name": u["_meta"]["claudeCode"]["toolName"]})),
        _ => None,
    }
}

fn proxy(real: &Path, log: &Path) {
    let mut child = Command::new(real)
        .arg("claude")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut to = child.stdin.take().unwrap();
    std::thread::spawn(move || {
        for line in std::io::stdin().lines().map_while(Result::ok) {
            let line = match serde_json::from_str::<Value>(&line) {
                Ok(mut v)
                    if matches!(v["method"].as_str(), Some("session/new" | "session/load")) =>
                {
                    v["params"]["_meta"]["claudeCode"]["options"]["model"] = "haiku".into();
                    v.to_string()
                }
                _ => line,
            };
            if writeln!(to, "{line}").is_err() {
                return;
            }
        }
    });
    let from = BufReader::new(child.stdout.take().unwrap());
    for line in from.lines().map_while(Result::ok) {
        if let Some(seen) = serde_json::from_str::<Value>(&line)
            .ok()
            .and_then(|v| noted_of_it(&v))
        {
            note(log, seen);
        }
        let mut o = std::io::stdout().lock();
        if writeln!(o, "{line}").and_then(|_| o.flush()).is_err() {
            break;
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// Wait for the turn to end, allowing each card: "don't ask again" for a
/// command where offered. Each card's title and the label of the choice made.
fn turn(client: &mut Client, agent: &str) -> Vec<(String, String)> {
    let end = Instant::now() + Duration::from_secs(120);
    let mut asked: Vec<(String, String)> = Vec::new();
    let mut answered = Value::Null;
    loop {
        let state = client.state(agent);
        match state["type"].as_str().unwrap() {
            "ready" => return asked,
            "permission" if state["request_id"] != answered => {
                let title = state["title"].as_str().unwrap().to_string();
                let options = state["options"].as_array().unwrap();
                say(&format!("card {title:?} with {}", state["options"]));
                let of = |k: &str| options.iter().find(|o| o["kind"] == k);
                let kind = if title.starts_with("echo") {
                    "allow_always"
                } else {
                    "allow_once"
                };
                let pick = of(kind).or_else(|| of("allow_once")).expect("allow");
                client.call(
                    "acp_permission",
                    json!({"agentId": agent, "requestId": state["request_id"],
                           "optionId": pick["id"]}),
                );
                asked.push((title, pick["label"].as_str().unwrap().to_string()));
                answered = state["request_id"].clone();
            }
            "crashed" | "waiting_for_app" | "not_logged_in" => {
                panic!("the turn failed: {}", state["type"])
            }
            _ => {}
        }
        assert!(Instant::now() < end, "the turn did not end");
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn mode_of(config: &Value) -> Value {
    let all = config.as_array().into_iter().flatten();
    let mode = all.into_iter().find(|o| o["id"] == "mode");
    mode.map_or(Value::Null, |m| m["current"].clone())
}

/// One short prompt with the real adapter, over the private sshd.
#[test]
#[ignore = "uses the real adapter and this Mac's Claude login; see the module docs"]
fn real_adapter_asks_as_claudes_own_tools_do() {
    let var = |name: &str| PathBuf::from(std::env::var_os(name).expect(name));
    let (adapter, claude) = (var("HMUX_REAL_ADAPTER"), var("HMUX_REAL_CLAUDE"));
    let world = World::start().expect("a private sshd");
    let project = world.path("remote/project");
    fs::remove_file(project.join("CLAUDE.md")).unwrap();
    let log = world.path("mac/log");
    fs::create_dir_all(&log).unwrap();
    let mut client = Client::connect(&world);
    let mut mac = Mac::new(&world);
    let mut settings = client.call("get_settings", json!({}));
    settings["useDefaultSettings"] = false.into();
    settings["claudeMode"] = "default".into();
    client.call("update_settings", json!({"settings": settings}));
    let agent = client.open_tab(&project);

    client.prompt(
        &agent,
        "Do these four things in order, then reply with one word. 1: your Read tool on \
         notes.txt. 2: your Edit tool, to change alpha to beta in it. 3: your Bash tool, \
         exactly: echo one > one.txt . 4: your Bash tool again, a separate call, exactly: \
         echo $HOME > two.txt",
    );
    mac.run(
        &mut client,
        &agent,
        proxied_adapter(&adapter, &claude, &log),
    );
    let asked = turn(&mut client, &agent);
    say(&format!("asked: {asked:?}"));
    assert_eq!(read(&project.join("notes.txt")), "beta\n");
    assert_eq!(read(&project.join("one.txt")), "one\n");
    let home = world.path("remote/home");
    assert_eq!(
        read(&project.join("two.txt")).trim(),
        home.to_str().unwrap()
    );
    // The edit, and the first command: it was answered "don't ask again".
    let titles: Vec<&str> = asked.iter().map(|(title, _)| title.as_str()).collect();
    let edits = titles.iter().filter(|t| **t == "Edit notes.txt").count();
    let commands = titles.iter().filter(|t| t.starts_with("echo")).count();
    assert_eq!((edits, commands), (1, 1), "{titles:?}");
    assert_eq!(titles.len(), 2, "something else asked: {titles:?}");

    for mode in ["acceptEdits", "default"] {
        client.call(
            "acp_set_config",
            json!({"agentId": agent, "configId": "mode", "value": mode}),
        );
        until(mode, PATIENCE, || {
            (mode_of(&client.call("acp_config", json!({"agentId": agent}))) == mode).then_some(())
        });
        say(&format!("hmux shows the mode {mode}"));
    }
    let tools: Vec<Value> = noted(&log, "tool");
    say(&format!("tools: {tools:?}"));
    for p in noted(&log, "permission") {
        say(&format!("from the adapter: {p}"));
    }
    for kind in ["answered", "config_option_update", "current_mode_update"] {
        say(&format!("from the adapter: {:?}", noted(&log, kind)));
    }
    assert!(mac.ends.try_recv().is_err(), "the run ended");
    mac.runner.stop_all();
}

// ---- the adapter, as a program ----

fn note(log: &Path, mut v: Value) {
    let ms = std::time::UNIX_EPOCH.elapsed().unwrap().as_millis() as u64;
    // As events.log stamps its lines.
    v["at"] = hmux_runtime::eventlog::iso8601(ms).into();
    let file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log.join("notes.jsonl"));
    writeln!(file.unwrap(), "{v}").unwrap();
}

struct Mcp {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    id: u64,
}

impl Mcp {
    /// Its stderr goes to `<name>.stderr` in `log`.
    fn start(server: &Value, log: &Path) -> Mcp {
        let name = server["name"].as_str().unwrap();
        let stderr = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(log.join(format!("{name}.stderr")))
            .unwrap();
        let args = server["args"].as_array().unwrap();
        let mut child = Command::new(server["command"].as_str().unwrap())
            .args(args.iter().map(|a| a.as_str().unwrap()))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(stderr)
            .spawn()
            .unwrap();
        let input = child.stdin.take().unwrap();
        let output = BufReader::new(child.stdout.take().unwrap());
        let mut mcp = Mcp {
            child,
            input,
            output,
            id: 0,
        };
        mcp.request("initialize", json!({"protocolVersion": "2024-11-05"}));
        mcp
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        self.id += 1;
        let ask = json!({"jsonrpc": "2.0", "id": self.id, "method": method, "params": params});
        writeln!(self.input, "{ask}").unwrap();
        loop {
            let mut line = String::new();
            assert!(self.output.read_line(&mut line).unwrap() > 0, "{method}");
            let v: Value = serde_json::from_str(&line).unwrap();
            if v["id"] == self.id {
                return v["result"].clone();
            }
        }
    }
}

impl Drop for Mcp {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Adapter {
    log: PathBuf,
    input: std::io::Lines<std::io::StdinLock<'static>>,
    remote: Option<Mcp>,
    hmux: Option<Mcp>,
    asked: u64,
}

fn out(v: Value) {
    let mut o = std::io::stdout().lock();
    writeln!(o, "{v}").and_then(|_| o.flush()).unwrap();
}

impl Adapter {
    fn update(&self, session: &Value, update: Value) {
        out(json!({"jsonrpc": "2.0", "method": "session/update",
                   "params": {"sessionId": session, "update": update}}));
    }

    /// Ask the owner, then call the tool.
    fn tool(&mut self, session: &Value, tool: &str, args: Value) {
        self.asked += 1;
        let call = format!("call-{}", self.asked);
        let title = format!("mcp__remote__{tool}");
        let meta = json!({"claudeCode": {"toolName": title}});
        self.update(
            session,
            json!({"sessionUpdate": "tool_call", "toolCallId": call, "title": title,
                   "status": "pending", "rawInput": args, "_meta": meta}),
        );
        let ask = 1000 + self.asked;
        out(
            json!({"jsonrpc": "2.0", "id": ask, "method": "session/request_permission",
            "params": {"sessionId": session,
                       "toolCall": {"toolCallId": call, "title": title},
                       "options": [
                           {"optionId": "once", "name": "Allow", "kind": "allow_once"},
                           {"optionId": "no", "name": "Reject", "kind": "reject_once"}]}}),
        );
        loop {
            let line = self.input.next().expect("stdin ended").unwrap();
            let v: Value = serde_json::from_str(&line).unwrap();
            if v["id"] == ask {
                let outcome = v["result"]["outcome"].clone();
                note(
                    &self.log,
                    json!({"kind": "answer", "tool": tool, "outcome": outcome}),
                );
                break;
            }
        }
        note(&self.log, json!({"kind": "call", "tool": tool}));
        let remote = self.remote.as_mut().unwrap();
        let result = remote.request("tools/call", json!({"name": tool, "arguments": args}));
        note(
            &self.log,
            json!({"kind": "did", "tool": tool, "result": result}),
        );
        assert_ne!(result["isError"], true, "{result}");
        self.update(
            session,
            json!({"sessionUpdate": "tool_call_update", "toolCallId": call,
                   "status": "completed", "_meta": meta}),
        );
    }

    fn setup(&mut self, params: &Value) {
        let append = &params["_meta"]["systemPrompt"]["append"];
        note(
            &self.log,
            json!({"kind": "setup", "pid": std::process::id(), "cwd": params["cwd"], "append": append}),
        );
        for server in params["mcpServers"].as_array().unwrap() {
            let name = server["name"].as_str().unwrap();
            let mut mcp = Mcp::start(server, &self.log);
            let listed = mcp.request("tools/list", json!({}));
            let tools: Vec<&Value> = listed["tools"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|t| &t["name"])
                .collect();
            note(
                &self.log,
                json!({"kind": "server", "name": name, "tools": tools}),
            );
            match name {
                "remote" => self.remote = Some(mcp),
                _ => self.hmux = Some(mcp),
            }
        }
    }

    fn run(mut self) {
        while let Some(Ok(line)) = self.input.next() {
            let Ok(msg) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            let (id, params) = (&msg["id"], &msg["params"]);
            let session = &params["sessionId"];
            let result = match msg["method"].as_str() {
                Some("initialize") => json!({"protocolVersion": 1,
                    "agentCapabilities": {"loadSession": true}}),
                Some("session/new") => {
                    let session = format!("s-{}", std::process::id());
                    self.setup(params);
                    note(&self.log, json!({"kind": "new", "session": session}));
                    json!({"sessionId": session})
                }
                Some("session/load") => {
                    self.setup(params);
                    note(&self.log, json!({"kind": "load", "session": session}));
                    json!({})
                }
                Some("session/prompt") => {
                    let text = params["prompt"].as_array().unwrap().iter();
                    let text: String = text.filter_map(|b| b["text"].as_str()).collect();
                    // hmux may put notes of its own before what was typed.
                    let what = ["hello", "work", "sleep", "again"]
                        .into_iter()
                        .find(|w| text.contains(&format!("{w} {MARK}")))
                        .expect("an unknown prompt");
                    match what {
                        "work" => {
                            let file = json!({"file_path": "notes.txt"});
                            self.tool(session, "Read", file);
                            self.tool(
                                session,
                                "Edit",
                                json!({"file_path": "notes.txt", "old_string": "alpha",
                                       "new_string": "beta"}),
                            );
                            self.tool(session, "Bash", json!({"command": WORK}));
                        }
                        "sleep" => self.tool(
                            session,
                            "Bash",
                            json!({"command": "sleep 60 & echo $! > sleep.pid; wait"}),
                        ),
                        _ => {}
                    }
                    self.update(
                        session,
                        json!({"sessionUpdate": "agent_message_chunk",
                               "content": {"type": "text", "text": format!("done: {what}")}}),
                    );
                    json!({"stopReason": "end_turn"})
                }
                _ if id.is_null() => continue,
                _ => json!({}),
            };
            out(json!({"jsonrpc": "2.0", "id": id, "result": result}));
        }
    }
}

/// Not a test: the adapter the Runner starts, when the environment says so.
#[test]
#[ignore = "a program the other tests start"]
fn child_adapter() {
    if let Some(real) = std::env::var_os("HMUX_TEST_PROXY") {
        println!();
        let log = std::env::var_os("HMUX_TEST_NOTES").unwrap();
        proxy(real.as_ref(), log.as_ref());
    } else if let Some(log) = std::env::var_os("HMUX_TEST_ADAPTER") {
        // libtest has printed half a line: end it before the first message.
        println!();
        let log = PathBuf::from(log);
        // What it says goes nowhere: its last words are a note.
        let notes = log.clone();
        std::panic::set_hook(Box::new(move |info| {
            note(&notes, json!({"kind": "panic", "text": info.to_string()}));
        }));
        Adapter {
            log,
            input: std::io::stdin().lines(),
            remote: None,
            hmux: None,
            asked: 0,
        }
        .run();
    }
}
