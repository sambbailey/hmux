//! End-to-end: tmux (private test socket) + fake-claude + hmux-hook + HookServer.

use hmux_core::hook_event::{HookEvent, HookMessage};
use hmux_core::ipc::HookServer;
use hmux_core::spool;
use hmux_core::status::{transition, Alert, Status, ViewCtx};
use hmux_core::tmux::{SessionSpec, Tmux};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const AGENT: &str = "a000001";

/// Env vars the hook reads (current and pre-rename names); always cleared
/// so a test run inside a real hmux/Agmen agent never talks to (or
/// relaunches) the real app.
const HOOK_ENV: [&str; 18] = [
    "HMUX_AGENT_ID",
    "HMUX_SOCKET",
    "HMUX_SPOOL",
    "HMUX_RELAUNCH_CMD",
    "HMUX_RELAUNCH_ATTEMPTS",
    "HMUX_APP_BIN",
    "MAVVY_AGENT_ID",
    "MAVVY_SOCKET",
    "MAVVY_SPOOL",
    "MAVVY_RELAUNCH_CMD",
    "MAVVY_RELAUNCH_ATTEMPTS",
    "MAVVY_APP_BIN",
    "AGMEN_AGENT_ID",
    "AGMEN_SOCKET",
    "AGMEN_SPOOL",
    "AGMEN_RELAUNCH_CMD",
    "AGMEN_RELAUNCH_ATTEMPTS",
    "AGMEN_APP_BIN",
];

/// Serialises every process spawn in this test binary.
///
/// On macOS std creates pipes with `pipe()` + a separate `FD_CLOEXEC`
/// (there is no `pipe2`), so a child forked by one test thread in between
/// inherits another thread's pipe ends. When that child is long-lived (the
/// tmux server, a relaunch worker running `sleep 5`) and the fd is a hook's
/// stdin write end, that hook never sees EOF and the event is lost; this
/// made the hook tests flaky under parallel `cargo test`. Holding this lock
/// around each spawn closes the window.
static SPAWN_LOCK: Mutex<()> = Mutex::new(());

fn spawn_lock() -> std::sync::MutexGuard<'static, ()> {
    SPAWN_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn spawn(c: &mut Command) -> Child {
    let _g = spawn_lock();
    c.spawn().unwrap()
}

/// `hmux-hook` lives in another package, so `CARGO_BIN_EXE_*` is unavailable:
/// build it (same profile as this test) and take its path from Cargo's own
/// report, which holds whatever the target/build-dir layout is.
fn hook_bin() -> &'static Path {
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    BIN.get_or_init(|| {
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
        let mut c = Command::new(cargo);
        c.args(["build", "-q", "-p", "hmux-hook", "--message-format=json"])
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .stdout(Stdio::piped());
        if !cfg!(debug_assertions) {
            c.arg("--release");
        }
        let out = c.output().expect("run cargo build -p hmux-hook");
        assert!(out.status.success(), "cargo build -p hmux-hook failed");
        let bin = String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
            .filter(|m| m["reason"] == "compiler-artifact" && m["target"]["name"] == "hmux-hook")
            .find_map(|m| m["executable"].as_str().map(PathBuf::from))
            .expect("cargo reported no hmux-hook executable");
        assert!(bin.is_file(), "{} missing", bin.display());
        // The build usually relinks the binary, and the first exec of a
        // freshly linked binary is slowed by macOS's security scan. Pay that
        // once here (no HMUX_AGENT_ID → instant no-op) so no test's timed
        // section does.
        let st = spawn(
            Command::new(&bin)
                .arg("Stop")
                .env_remove("HMUX_AGENT_ID")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null()),
        )
        .wait()
        .expect("warm-up exec of hmux-hook");
        assert!(st.success(), "warm-up exec of hmux-hook failed");
        bin
    })
}

fn fake_claude() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/fake-claude.sh")
}

/// Run `hmux-hook <event>` with `stdin` and exactly the given HMUX_* env.
fn run_hook(event: &str, stdin: &str, env: &[(&str, String)]) -> Output {
    let mut c = Command::new(hook_bin());
    c.arg(event)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for k in HOOK_ENV {
        c.env_remove(k);
    }
    for (k, v) in env {
        c.env(k, v);
    }
    let mut child = spawn(&mut c);
    let mut input = child.stdin.take().unwrap();
    let sent = input.write_all(stdin.as_bytes());
    drop(input);
    // A hook with nothing to do exits without reading its input, and may be gone
    // before this write: no harm. Any other failure is.
    if let Err(e) = sent {
        assert_eq!(e.kind(), std::io::ErrorKind::BrokenPipe, "{event}: {e}");
    }
    child.wait_with_output().unwrap()
}

fn collect(server: HookServer) -> mpsc::Receiver<HookMessage> {
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let _h = server.spawn(move |m| {
        let _ = tx.lock().unwrap().send(m);
    });
    rx
}

fn recv_n(rx: &mpsc::Receiver<HookMessage>, n: usize, within: Duration) -> Vec<HookMessage> {
    let deadline = Instant::now() + within;
    let mut got = vec![];
    while got.len() < n {
        let left = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok(m) => got.push(m),
            Err(_) => break,
        }
    }
    got
}

fn wait_for(cond: impl Fn() -> bool, within: Duration) -> bool {
    let deadline = Instant::now() + within;
    while Instant::now() < deadline {
        if cond() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    cond()
}

fn rand_hex() -> String {
    let mut b = [0u8; 4];
    getrandom::fill(&mut b).unwrap();
    b.iter().map(|x| format!("{x:02x}")).collect()
}

const EVENTS: [(&str, &str); 8] = [
    ("SessionStart", r#"{"session_id":"s-1"}"#),
    ("UserPromptSubmit", r#"{"prompt":"hi"}"#),
    ("PreToolUse", r#"{"tool_name":"Read"}"#),
    ("PostToolUse", "{}"),
    ("PermissionRequest", r#"{"tool_name":"Bash"}"#),
    (
        "Notification",
        r#"{"notification_type":"permission_prompt","message":"m"}"#,
    ),
    ("Stop", r#"{"last_assistant_message":"done"}"#),
    ("SessionEnd", r#"{"reason":"exit"}"#),
];

#[test]
fn noop_without_agent_id() {
    let dir = tempfile::tempdir().unwrap();
    let sock = dir.path().join("hmux.sock");
    let spool_path = dir.path().join("spool.jsonl");
    let marker = dir.path().join("relaunched");
    let rx = collect(HookServer::bind(&sock).unwrap());
    for (ev, payload) in EVENTS {
        for agent in [None, Some("")] {
            let mut env = vec![
                ("HMUX_SOCKET", sock.display().to_string()),
                ("HMUX_SPOOL", spool_path.display().to_string()),
                ("HMUX_RELAUNCH_CMD", format!("touch '{}'", marker.display())),
            ];
            if let Some(a) = agent {
                env.push(("HMUX_AGENT_ID", a.to_string()));
            }
            let out = run_hook(ev, payload, &env);
            assert!(out.status.success(), "{ev}");
            assert!(out.stdout.is_empty(), "{ev}: stdout {:?}", out.stdout);
            assert!(out.stderr.is_empty(), "{ev}: stderr {:?}", out.stderr);
        }
    }
    // With no env at all, too.
    let out = run_hook("Stop", "{}", &[]);
    assert!(out.status.success() && out.stdout.is_empty() && out.stderr.is_empty());
    assert!(
        rx.recv_timeout(Duration::from_millis(300)).is_err(),
        "socket traffic"
    );
    assert!(!spool_path.exists());
    assert!(!marker.exists());
}

#[test]
fn hook_forwards_the_subagent_identity_but_not_for_the_lead() {
    let dir = tempfile::tempdir().unwrap();
    let sock = dir.path().join("hmux.sock");
    let rx = collect(HookServer::bind(&sock).unwrap());
    let env = [
        ("HMUX_AGENT_ID", AGENT.to_string()),
        ("HMUX_SOCKET", sock.display().to_string()),
        (
            "HMUX_SPOOL",
            dir.path().join("spool.jsonl").display().to_string(),
        ),
        ("HMUX_RELAUNCH_CMD", "true".to_string()),
    ];
    run_hook(
        "PreToolUse",
        r#"{"tool_name":"Bash","agent_id":"a77","agent_type":"Explore"}"#,
        &env,
    );
    run_hook("PreToolUse", r#"{"tool_name":"Bash"}"#, &env);
    run_hook(
        "SubagentStart",
        r#"{"agent_id":"a78","agent_type":"general-purpose"}"#,
        &env,
    );
    let got = recv_n(&rx, 3, Duration::from_secs(5));
    assert_eq!(
        got[0]
            .sub
            .as_ref()
            .map(|s| (s.id.as_str(), s.agent_type.as_str())),
        Some(("a77", "Explore"))
    );
    assert_eq!(got[1].sub, None);
    assert_eq!(got[2].event, HookEvent::SubagentStarted);
    assert_eq!(got[2].sub.as_ref().map(|s| s.id.as_str()), Some("a78"));
}

#[test]
fn hook_forwards_its_tmux_pane() {
    let dir = tempfile::tempdir().unwrap();
    let sock = dir.path().join("hmux.sock");
    let rx = collect(HookServer::bind(&sock).unwrap());
    let env = |pane: &'static str| {
        [
            ("HMUX_AGENT_ID", AGENT.to_string()),
            ("HMUX_SOCKET", sock.display().to_string()),
            (
                "HMUX_SPOOL",
                dir.path().join("spool.jsonl").display().to_string(),
            ),
            ("HMUX_RELAUNCH_CMD", "true".to_string()),
            ("TMUX_PANE", pane.to_string()),
        ]
    };
    run_hook("UserPromptSubmit", "{}", &env("%4"));
    run_hook("UserPromptSubmit", "{}", &env(""));
    let got = recv_n(&rx, 2, Duration::from_secs(5));
    assert_eq!(got[0].pane.as_deref(), Some("%4"));
    assert_eq!(got[1].pane, None, "an empty TMUX_PANE is no pane");
}

#[test]
fn stdout_always_empty() {
    let dir = tempfile::tempdir().unwrap();
    let sock = dir.path().join("hmux.sock");
    let spool_path = dir.path().join("spool.jsonl");
    let rx = collect(HookServer::bind(&sock).unwrap());
    let env = [
        ("HMUX_AGENT_ID", AGENT.to_string()),
        ("HMUX_SOCKET", sock.display().to_string()),
        ("HMUX_SPOOL", spool_path.display().to_string()),
        ("HMUX_RELAUNCH_CMD", "true".to_string()),
    ];
    for (ev, payload) in EVENTS {
        let out = run_hook(ev, payload, &env);
        assert!(out.status.success(), "{ev}");
        assert!(out.stdout.is_empty(), "{ev}: stdout {:?}", out.stdout);
    }
    // Garbage / unknown input still exits 0 silently.
    for (ev, payload) in [("Stop", "not json"), ("Bogus", "{}"), ("Stop", "")] {
        let out = run_hook(ev, payload, &env);
        assert!(out.status.success(), "{ev} {payload:?}");
        assert!(out.stdout.is_empty(), "{ev} {payload:?}");
    }
    let got = recv_n(&rx, EVENTS.len(), Duration::from_secs(2));
    assert_eq!(got.len(), EVENTS.len());
    assert!(got.iter().all(|m| m.agent_id == AGENT && m.ts_ms > 0));
    assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
    assert!(!spool_path.exists(), "server up: nothing spooled");
}

/// Sessions started before the rename carry only `AGMEN_*`; the new hook
/// must still deliver for them, spool when the app is down, and relaunch.
#[test]
fn legacy_agmen_env_still_works() {
    let dir = tempfile::tempdir().unwrap();
    let sock = dir.path().join("agmen.sock");
    let spool_path = dir.path().join("spool.jsonl");
    let marker = dir.path().join("relaunched");
    let env = [
        ("AGMEN_AGENT_ID", AGENT.to_string()),
        ("AGMEN_SOCKET", sock.display().to_string()),
        ("AGMEN_SPOOL", spool_path.display().to_string()),
        (
            "AGMEN_RELAUNCH_CMD",
            format!("touch '{}'", marker.display()),
        ),
    ];
    // App down: spooled + relaunched via the legacy names.
    let out = run_hook("PermissionRequest", r#"{"tool_name":"Bash"}"#, &env);
    assert!(out.status.success() && out.stdout.is_empty());
    assert!(
        wait_for(|| marker.exists(), Duration::from_secs(2)),
        "relaunch marker"
    );
    let spooled = spool::drain(&spool_path).unwrap();
    assert_eq!(spooled.len(), 1);
    assert_eq!(spooled[0].agent_id, AGENT);

    // App up: delivered over the legacy socket path.
    let rx = collect(HookServer::bind(&sock).unwrap());
    let out = run_hook("Stop", r#"{"last_assistant_message":"done"}"#, &env);
    assert!(out.status.success() && out.stdout.is_empty());
    let got = recv_n(&rx, 1, Duration::from_secs(2));
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].agent_id, AGENT);

    // New names win over legacy ones when both are set.
    let other = dir.path().join("hmux.sock");
    let rx2 = collect(HookServer::bind(&other).unwrap());
    let mut both = env.to_vec();
    both.push(("HMUX_AGENT_ID", "a000002".to_string()));
    both.push(("HMUX_SOCKET", other.display().to_string()));
    let out = run_hook("Stop", "{}", &both);
    assert!(out.status.success());
    let got = recv_n(&rx2, 1, Duration::from_secs(2));
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].agent_id, "a000002");
    assert!(
        rx.recv_timeout(Duration::from_millis(200)).is_err(),
        "legacy socket unused"
    );
}

/// Sessions started by Mavvy carry only `MAVVY_*`; the hook delivers and
/// spools for them, and `MAVVY_*` wins over `AGMEN_*` but loses to `HMUX_*`.
#[test]
fn legacy_mavvy_env_still_works() {
    let dir = tempfile::tempdir().unwrap();
    let sock = dir.path().join("mavvy.sock");
    let spool_path = dir.path().join("spool.jsonl");
    let marker = dir.path().join("relaunched");
    let env = [
        ("MAVVY_AGENT_ID", AGENT.to_string()),
        ("MAVVY_SOCKET", sock.display().to_string()),
        ("MAVVY_SPOOL", spool_path.display().to_string()),
        (
            "MAVVY_RELAUNCH_CMD",
            format!("touch '{}'", marker.display()),
        ),
    ];
    // App down: spooled + relaunched via the Mavvy names.
    let out = run_hook("PermissionRequest", r#"{"tool_name":"Bash"}"#, &env);
    assert!(out.status.success() && out.stdout.is_empty());
    assert!(
        wait_for(|| marker.exists(), Duration::from_secs(2)),
        "relaunch marker"
    );
    let spooled = spool::drain(&spool_path).unwrap();
    assert_eq!(spooled.len(), 1);
    assert_eq!(spooled[0].agent_id, AGENT);

    // App up: delivered over the Mavvy socket path, even with stale
    // AGMEN_* also present.
    let rx = collect(HookServer::bind(&sock).unwrap());
    let agmen_sock = dir.path().join("agmen.sock");
    let rx_agmen = collect(HookServer::bind(&agmen_sock).unwrap());
    let mut with_agmen = env.to_vec();
    with_agmen.push(("AGMEN_AGENT_ID", "a000003".to_string()));
    with_agmen.push(("AGMEN_SOCKET", agmen_sock.display().to_string()));
    let out = run_hook("Stop", r#"{"last_assistant_message":"done"}"#, &with_agmen);
    assert!(out.status.success() && out.stdout.is_empty());
    let got = recv_n(&rx, 1, Duration::from_secs(2));
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].agent_id, AGENT);
    assert!(
        rx_agmen.recv_timeout(Duration::from_millis(200)).is_err(),
        "agmen socket unused"
    );

    // HMUX_* wins over MAVVY_*.
    let other = dir.path().join("hmux.sock");
    let rx2 = collect(HookServer::bind(&other).unwrap());
    let mut both = env.to_vec();
    both.push(("HMUX_AGENT_ID", "a000002".to_string()));
    both.push(("HMUX_SOCKET", other.display().to_string()));
    let out = run_hook("Stop", "{}", &both);
    assert!(out.status.success());
    let got = recv_n(&rx2, 1, Duration::from_secs(2));
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].agent_id, "a000002");
    assert!(
        rx.recv_timeout(Duration::from_millis(200)).is_err(),
        "mavvy socket unused"
    );
}

struct TmuxGuard(Tmux);
impl Drop for TmuxGuard {
    fn drop(&mut self) {
        let _g = spawn_lock();
        let _ = self.0.kill_server();
    }
}

#[test]
fn end_to_end_via_tmux() {
    let hook = hook_bin().to_path_buf();
    let dir = tempfile::tempdir().unwrap();
    let sock = dir.path().join("hmux.sock");
    let spool_path = dir.path().join("spool.jsonl");
    let rx = collect(HookServer::bind(&sock).unwrap());

    let conf = dir.path().join("hmux.tmux.conf");
    std::fs::write(&conf, include_str!("../assets/hmux.tmux.conf")).unwrap();
    hmux_core::tmux::sweep_dead_test_servers();
    let name = format!("hmux-test-pipe-{}-{}", std::process::id(), rand_hex());
    let tmux = TmuxGuard(Tmux::for_tests(&name, conf).unwrap());
    let spawning = spawn_lock(); // tmux forks its long-lived server here
    tmux.0
        .new_session(&SessionSpec {
            name: "hmx-wtest01-a000001".into(),
            cwd: dir.path().to_path_buf(),
            env: vec![
                ("HMUX_AGENT_ID".into(), AGENT.into()),
                ("HMUX_SOCKET".into(), sock.display().to_string()),
                ("HMUX_SPOOL".into(), spool_path.display().to_string()),
                ("HMUX_RELAUNCH_CMD".into(), "true".into()),
            ],
            command: vec![
                "sh".into(),
                fake_claude().display().to_string(),
                hook.display().to_string(),
            ],
        })
        .unwrap();
    drop(spawning);

    let got = recv_n(&rx, 5, Duration::from_secs(3));
    assert_eq!(got.len(), 5, "got {got:?}");
    assert!(got.iter().all(|m| m.agent_id == AGENT));

    let mut status = Status::Idle;
    let mut statuses = vec![];
    let mut alerts = vec![];
    for m in &got {
        let (s, a) = transition(status, &m.event, ViewCtx::default());
        status = s;
        statuses.push(s);
        alerts.extend(a);
    }
    assert_eq!(
        statuses,
        [
            Status::Idle,
            Status::Running,
            Status::NeedsYou,
            Status::Running,
            Status::Done
        ]
    );
    assert_eq!(
        alerts,
        [
            Alert::NeedsYou {
                reason: "Needs permission: Bash".into()
            },
            Alert::Done {
                summary: Some("All tests pass".into())
            }
        ]
    );
    assert_eq!(
        got[0].event,
        HookEvent::SessionStart {
            claude_session_id: "s-1".into()
        }
    );
    assert!(!spool_path.exists());
}

/// `open` silently drops a launch issued while a just-quit instance is still
/// deregistering, so the relaunch worker must retry until the socket answers.
#[test]
fn relaunch_retries_until_app_answers() {
    let dir = tempfile::tempdir().unwrap();
    let sock = dir.path().join("hmux.sock"); // never comes up
    let counter = dir.path().join("attempts");
    let env = [
        ("HMUX_AGENT_ID", AGENT.to_string()),
        ("HMUX_SOCKET", sock.display().to_string()),
        (
            "HMUX_SPOOL",
            dir.path().join("spool.jsonl").display().to_string(),
        ),
        (
            "HMUX_RELAUNCH_CMD",
            format!("echo x >> '{}'", counter.display()),
        ),
        ("HMUX_RELAUNCH_ATTEMPTS", "3".to_string()),
    ];
    hook_bin(); // build + warm-up outside the timed section
    let start = Instant::now();
    let out = run_hook("PermissionRequest", r#"{"tool_name":"Bash"}"#, &env);
    assert!(out.status.success() && out.stdout.is_empty());
    assert!(
        start.elapsed() < Duration::from_secs(1),
        "hook must not wait for the worker"
    );
    let count = || std::fs::read_to_string(&counter).map_or(0, |s| s.lines().count());
    assert!(
        wait_for(|| count() == 3, Duration::from_secs(10)),
        "3 attempts, got {}",
        count()
    );
    std::thread::sleep(Duration::from_millis(2500));
    assert_eq!(count(), 3, "worker stops after HMUX_RELAUNCH_ATTEMPTS");
}

#[test]
fn spools_and_relaunches_when_app_down() {
    let dir = tempfile::tempdir().unwrap();
    let sock = dir.path().join("hmux.sock"); // nothing listening
    let spool_path = dir.path().join("spool.jsonl");
    let marker = dir.path().join("relaunched");
    let env = [
        ("HMUX_AGENT_ID", AGENT.to_string()),
        ("HMUX_SOCKET", sock.display().to_string()),
        ("HMUX_SPOOL", spool_path.display().to_string()),
        ("HMUX_RELAUNCH_CMD", format!("touch '{}'", marker.display())),
    ];

    let out = run_hook("PermissionRequest", r#"{"tool_name":"Bash"}"#, &env);
    assert!(out.status.success() && out.stdout.is_empty());
    assert!(
        wait_for(|| marker.exists(), Duration::from_secs(2)),
        "relaunch marker"
    );
    let lines = |p: &Path| std::fs::read_to_string(p).unwrap().lines().count();
    assert_eq!(lines(&spool_path), 1);

    // Non-attention event: spooled, but no relaunch.
    std::fs::remove_file(&marker).unwrap();
    let out = run_hook("UserPromptSubmit", r#"{"prompt":"hi"}"#, &env);
    assert!(out.status.success() && out.stdout.is_empty());
    std::thread::sleep(Duration::from_millis(500));
    assert!(!marker.exists(), "no relaunch for non-attention event");
    let spooled = spool::drain(&spool_path).unwrap();
    assert_eq!(spooled.len(), 2, "spool grows: {spooled:?}");
    assert_eq!(
        spooled[0].event,
        HookEvent::PermissionRequested {
            tool_name: "Bash".into()
        }
    );
    assert_eq!(spooled[1].event, HookEvent::PromptSubmitted);
    assert!(spooled.iter().all(|m| m.agent_id == AGENT));
}

#[test]
fn hook_is_fast() {
    let dir = tempfile::tempdir().unwrap();
    let env = [
        ("HMUX_AGENT_ID", AGENT.to_string()),
        (
            "HMUX_SOCKET",
            dir.path().join("hmux.sock").display().to_string(),
        ),
        (
            "HMUX_SPOOL",
            dir.path().join("spool.jsonl").display().to_string(),
        ),
        ("HMUX_RELAUNCH_CMD", "sleep 5".to_string()),
    ];
    hook_bin(); // build + warm-up outside the timed region
    for (ev, payload) in EVENTS {
        let t = Instant::now();
        let out = run_hook(ev, payload, &env);
        let took = t.elapsed();
        assert!(out.status.success(), "{ev}");
        assert!(took < Duration::from_secs(1), "{ev} took {took:?}");
    }
}

#[test]
fn hook_does_not_hang_on_open_stdin() {
    // Claude normally closes stdin; if it ever doesn't, the hook must still
    // finish (500 ms stdin idle window) instead of blocking the agent.
    let dir = tempfile::tempdir().unwrap();
    let mut c = Command::new(hook_bin());
    c.arg("Stop")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    for k in HOOK_ENV {
        c.env_remove(k);
    }
    c.env("HMUX_AGENT_ID", AGENT)
        .env("HMUX_SOCKET", dir.path().join("hmux.sock"))
        .env("HMUX_SPOOL", dir.path().join("spool.jsonl"))
        .env("HMUX_RELAUNCH_CMD", "true");
    let t = Instant::now();
    let mut child = spawn(&mut c);
    let _stdin = child.stdin.take().unwrap(); // held open, never written
    let child = Mutex::new(child);
    let ok = wait_for(
        || child.lock().unwrap().try_wait().unwrap().is_some(),
        Duration::from_secs(2),
    );
    let mut child = child.into_inner().unwrap();
    if !ok {
        let _ = child.kill();
    }
    assert!(ok, "hook hung on open stdin");
    assert!(t.elapsed() < Duration::from_secs(1), "{:?}", t.elapsed());
    assert!(child.wait().unwrap().success());
}

#[test]
fn large_payload_still_delivered() {
    // > 1 MiB tool_input (a big Write) must not drop the PermissionRequest.
    let dir = tempfile::tempdir().unwrap();
    let sock = dir.path().join("hmux.sock");
    let rx = collect(HookServer::bind(&sock).unwrap());
    let env = [
        ("HMUX_AGENT_ID", AGENT.to_string()),
        ("HMUX_SOCKET", sock.display().to_string()),
        (
            "HMUX_SPOOL",
            dir.path().join("spool.jsonl").display().to_string(),
        ),
        ("HMUX_RELAUNCH_CMD", "true".to_string()),
    ];
    let big = format!(
        r#"{{"tool_name":"Write","tool_input":{{"file_path":"/x","content":"{}"}}}}"#,
        "a".repeat(2_200_000)
    );
    let out = run_hook("PermissionRequest", &big, &env);
    assert!(out.status.success() && out.stdout.is_empty(), "{out:?}");
    let got = recv_n(&rx, 1, Duration::from_secs(2));
    assert_eq!(
        got.len(),
        1,
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        got[0].event,
        HookEvent::PermissionRequested {
            tool_name: "Write".into()
        }
    );

    // A huge last_assistant_message is delivered, trimmed.
    let stop = format!(
        r#"{{"last_assistant_message":"{}"}}"#,
        "b".repeat(1_500_000)
    );
    let out = run_hook("Stop", &stop, &env);
    assert!(out.status.success());
    let got = recv_n(&rx, 1, Duration::from_secs(2));
    assert_eq!(
        got.len(),
        1,
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    match &got[0].event {
        HookEvent::Stopped {
            last_message: Some(m),
        } => assert!(m.len() <= 8192 && m.starts_with("bbb")),
        e => panic!("unexpected {e:?}"),
    }
}

/// Under load (parallel tests, busy machine) a multi-MiB payload can take
/// longer than the stdin idle window to stream through the pipe. As long as
/// bytes keep arriving the hook must keep reading, not drop the event.
#[test]
fn slowly_streamed_payload_still_delivered() {
    let dir = tempfile::tempdir().unwrap();
    let sock = dir.path().join("hmux.sock");
    let rx = collect(HookServer::bind(&sock).unwrap());
    let mut c = Command::new(hook_bin());
    c.arg("PermissionRequest")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for k in HOOK_ENV {
        c.env_remove(k);
    }
    c.env("HMUX_AGENT_ID", AGENT)
        .env("HMUX_SOCKET", &sock)
        .env("HMUX_SPOOL", dir.path().join("spool.jsonl"))
        .env("HMUX_RELAUNCH_CMD", "true");
    let mut child = spawn(&mut c);
    let mut stdin = child.stdin.take().unwrap();
    let big = format!(
        r#"{{"tool_name":"Write","tool_input":{{"file_path":"/x","content":"{}"}}}}"#,
        "a".repeat(1_000_000)
    );
    // ~1 s in total, but never more than 150 ms without a byte.
    for part in big.as_bytes().chunks(big.len() / 8 + 1) {
        stdin.write_all(part).unwrap();
        std::thread::sleep(Duration::from_millis(150));
    }
    drop(stdin);
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success() && out.stdout.is_empty(), "{out:?}");
    let got = recv_n(&rx, 1, Duration::from_secs(2));
    assert_eq!(
        got.len(),
        1,
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        got[0].event,
        HookEvent::PermissionRequested {
            tool_name: "Write".into()
        }
    );
}

/// Claude closes stdin after writing the payload; if it (or a leaked copy of
/// the pipe) ever keeps it open, a complete JSON object is still delivered,
/// promptly, rather than dropped when the idle window expires.
#[test]
fn complete_payload_delivered_without_eof() {
    let dir = tempfile::tempdir().unwrap();
    let sock = dir.path().join("hmux.sock");
    let rx = collect(HookServer::bind(&sock).unwrap());
    let mut c = Command::new(hook_bin());
    c.arg("PermissionRequest")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    for k in HOOK_ENV {
        c.env_remove(k);
    }
    c.env("HMUX_AGENT_ID", AGENT)
        .env("HMUX_SOCKET", &sock)
        .env("HMUX_SPOOL", dir.path().join("spool.jsonl"))
        .env("HMUX_RELAUNCH_CMD", "true");
    let mut child = spawn(&mut c);
    let mut stdin = child.stdin.take().unwrap();
    // A chunk ending in a `}` that is inside a string must not end the read.
    stdin
        .write_all(br#"{"tool_input":{"command":"echo }"#)
        .unwrap();
    std::thread::sleep(Duration::from_millis(100));
    stdin.write_all(br#""},"tool_name":"Bash"}"#).unwrap();
    // stdin is held open from here on: no EOF until the end of the test.
    let got = recv_n(&rx, 1, Duration::from_secs(2));
    assert_eq!(got.len(), 1, "not delivered without EOF");
    assert_eq!(
        got[0].event,
        HookEvent::PermissionRequested {
            tool_name: "Bash".into()
        }
    );
    let child = Mutex::new(child);
    assert!(wait_for(
        || child.lock().unwrap().try_wait().unwrap().is_some(),
        Duration::from_secs(2)
    ));
    drop(stdin);
}

#[test]
fn truncated_json_falls_back_to_lenient_scan() {
    let dir = tempfile::tempdir().unwrap();
    let sock = dir.path().join("hmux.sock"); // app down → spool + relaunch
    let spool_path = dir.path().join("spool.jsonl");
    let marker = dir.path().join("relaunched");
    let env = [
        ("HMUX_AGENT_ID", AGENT.to_string()),
        ("HMUX_SOCKET", sock.display().to_string()),
        ("HMUX_SPOOL", spool_path.display().to_string()),
        ("HMUX_RELAUNCH_CMD", format!("touch '{}'", marker.display())),
    ];
    let out = run_hook(
        "PermissionRequest",
        r#"{"session_id":"s","tool_name":"Edit","tool_input":{"old_string":"aaaa"#,
        &env,
    );
    assert!(out.status.success() && out.stdout.is_empty());
    assert!(
        wait_for(|| marker.exists(), Duration::from_secs(2)),
        "relaunch marker"
    );
    let spooled = spool::drain(&spool_path).unwrap();
    assert_eq!(spooled.len(), 1);
    assert_eq!(
        spooled[0].event,
        HookEvent::PermissionRequested {
            tool_name: "Edit".into()
        }
    );
}
