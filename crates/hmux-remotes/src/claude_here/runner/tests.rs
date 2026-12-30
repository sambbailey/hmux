use super::*;
use std::os::unix::fs::symlink;
use std::sync::mpsc;
use std::time::Instant;

mod real;

// Waits for what must happen are long: they are there to catch a hang, not load.
const PATIENCE: Duration = Duration::from_secs(60);
/// The number the tests give a start.
const RUN: u64 = 7;

/// A stand-in for ssh: it notes its arguments and runs the remote command here.
const SSH: &str = r#"#!/bin/sh
dir=$(dirname "$0")
echo "$$" > "$dir/ssh.pid"
printf '%s\n' "$*" >> "$dir/ssh.args"
for last; do :; done
exec sh -c "$last"
"#;

/// The remote's `hmux-hook`, for `acp-join --dir D`: what is appended to
/// `D/in` goes to the Mac, and what comes back is appended to `D/out`. While
/// `D/refuse` holds a number, that many joins fail first. With `D/deaf` there,
/// it stops listening to the Mac and goes on talking.
const REMOTE_HOOK: &str = r#"#!/bin/sh
d=$3
echo x >> "$d/joins"
if [ -s "$d/refuse" ] && [ "$(wc -l < "$d/joins")" -le "$(cat "$d/refuse")" ]; then exit 75; fi
if [ -e "$d/deaf" ]; then exec tail -n +1 -f "$d/in" 0<&-; fi
tail -n +1 -f "$d/in" &
exec cat >> "$d/out"
"#;

/// Answers as far as the tests need, and notes what it was given. It leaves a
/// child behind it, as an adapter does.
const ADAPTER: &str = r#"#!/bin/sh
d=$1
env > "$d/env"
pwd > "$d/pwd"
sleep 100 &
echo "$!" > "$d/child.pid"
echo "$$" > "$d/adapter.pid"
while read -r line; do
  printf '%s\n' "$line" >> "$d/got"
  case $line in
    *'"initialize"'*) echo '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}' ;;
    *'"session/new"'*)
      echo '{"jsonrpc":"2.0","id":2,"result":{"sessionId":"s-1"}}'
      echo '{"jsonrpc":"2.0","id":"a1","method":"fs/read_text_file","params":{}}' ;;
    *'"session/load"'*) echo '{"jsonrpc":"2.0","id":3,"result":{"sessionId":"s-1"}}' ;;
    *die*) echo 'out of cheese' >&2; exit 3 ;;
  esac
done
"#;

/// Goes on when asked to leave, noting that it was.
const STUBBORN: &str = r#"#!/bin/sh
d=$1
trap 'echo x >> "$d/term"' TERM
echo "$$" > "$d/adapter.pid"
while :; do
  if read -r line; then
    case $line in
      *'"initialize"'*) echo '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}' ;;
      *'"session/new"'*) echo '{"jsonrpc":"2.0","id":2,"result":{"sessionId":"s-1"}}' ;;
    esac
  else
    sleep 0.05
  fi
done
"#;

/// Never stops talking.
const STREAMER: &str = r#"#!/bin/sh
read -r line
while :; do
  echo '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s-1","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"x"}}}}'
  sleep 0.02
done
"#;

/// Says nothing.
const SILENT: &str = "#!/bin/sh\nexec sleep 100\n";

/// Stops listening, then dies a little later.
const DEAF_THEN_DEAD: &str = r#"#!/bin/sh
read -r line
exec 0<&-
echo '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}'
sleep 0.5
exit 3
"#;

const INITIALIZE: &str =
    r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1}}"#;
const NEW: &str = r#"{"jsonrpc":"2.0","id":2,"method":"session/new","params":{}}"#;

fn script(path: &Path, text: &str) {
    fs::write(path, text).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

fn until<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + PATIENCE;
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_default()
}

fn pid(path: &Path) -> i32 {
    until("a pid", || read(path).trim().parse().ok())
}

fn alive(pid: i32) -> bool {
    // SAFETY: signal 0 only asks whether the process is there.
    unsafe { libc::kill(pid, 0) == 0 }
}

/// A Mac and a remote in one folder.
struct Rig {
    tmp: tempfile::TempDir,
    runner: Runner,
    ends: mpsc::Receiver<(String, String, u64, End)>,
}

impl Rig {
    fn new() -> Rig {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path();
        script(&d.join("ssh"), SSH);
        script(&d.join("remote hook's"), REMOTE_HOOK);
        script(&d.join("adapter"), ADAPTER);
        script(&d.join("stubborn"), STUBBORN);
        script(&d.join("streamer"), STREAMER);
        script(&d.join("silent"), SILENT);
        script(&d.join("deaf-then-dead"), DEAF_THEN_DEAD);
        let (runner, ends) = Rig::runner(d);
        Rig { tmp, runner, ends }
    }

    fn runner(d: &Path) -> (Runner, mpsc::Receiver<(String, String, u64, End)>) {
        let (tx, ends) = mpsc::channel();
        let on_end: OnEnd = Arc::new(move |remote, agent, run, end| {
            let _ = tx.send((remote.to_string(), agent.to_string(), run, end));
        });
        let runner =
            Runner::new(d.join("data"), "/opt/hmux-hook".into(), on_end).with_ssh(d.join("ssh"));
        (runner, ends)
    }

    fn path(&self, p: &str) -> PathBuf {
        self.tmp.path().join(p)
    }

    /// The remote tab's folder, fresh.
    fn remote(&self, name: &str) -> PathBuf {
        let d = self.path(name);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("in"), "").unwrap();
        d
    }

    fn wanted(&self, dir: &Path) -> Wanted {
        Wanted {
            agent_id: "agent-1".into(),
            root: "/srv/project".into(),
            dir: dir.to_string_lossy().into(),
            hook: self.path("remote hook's").to_string_lossy().into(),
            mcp_env: [("HMUX_MCP_TOKEN".to_string(), "s3cret".to_string())].into(),
            project_rules: "Use tabs.".into(),
        }
    }

    /// The fake adapter, writing what it sees into `name`.
    fn adapter(&self, name: &str) -> Command {
        self.adapter_of("adapter", name)
    }

    /// The fake adapter `script`, writing what it sees into `name`.
    fn adapter_of(&self, script: &str, name: &str) -> Command {
        let d = self.path(name);
        fs::create_dir_all(&d).unwrap();
        let mut c = Command::new(self.path(script));
        c.arg(d);
        c
    }

    fn start(&self, w: Wanted, adapter: Command) -> Result<(), String> {
        start_on(&self.runner, w, adapter)
    }

    fn tab(&self) -> PathBuf {
        self.path("data/remote-claude/r1/agent-1")
    }
}

/// A start as [`Rig::start`] makes it, for use from another thread.
fn start_on(runner: &Runner, w: Wanted, adapter: Command) -> Result<(), String> {
    let target = Target {
        host: "box".into(),
        user: Some("sam".into()),
        daemon_port: 7777,
    };
    runner.start("r1", target, w, RUN, adapter)
}

/// A line from the remote's hmux.
fn say(dir: &Path, line: &str) {
    let mut f = fs::OpenOptions::new()
        .append(true)
        .open(dir.join("in"))
        .unwrap();
    writeln!(f, "{line}").unwrap();
}

/// The first line with `part` in `path`, once there is one.
fn line_with(path: &Path, part: &str) -> String {
    until(part, || {
        read(path)
            .lines()
            .find(|l| l.contains(part))
            .map(String::from)
    })
}

/// Start a tab and open a conversation in it.
fn open(rig: &Rig, remote: &str, mac: &str) -> PathBuf {
    open_with(rig, "adapter", "agent-1", remote, mac)
}

fn open_with(rig: &Rig, script: &str, agent: &str, remote: &str, mac: &str) -> PathBuf {
    let dir = rig.remote(remote);
    let mut w = rig.wanted(&dir);
    w.agent_id = agent.into();
    rig.start(w, rig.adapter_of(script, mac)).unwrap();
    say(&dir, INITIALIZE);
    say(&dir, NEW);
    line_with(&dir.join("out"), r#""sessionId":"s-1""#);
    dir
}

#[test]
fn joins_the_adapter_to_the_bridge() {
    let rig = Rig::new();
    let dir = open(&rig, "far", "mac");
    line_with(&dir.join("out"), r#""protocolVersion":1"#);

    let new = line_with(&rig.path("mac/got"), "session/new");
    let new: serde_json::Value = serde_json::from_str(&new).unwrap();
    let cwd = rig.tab().join("cwd");
    assert_eq!(new["params"]["cwd"], cwd.to_str().unwrap());
    let servers = new["params"]["mcpServers"].as_array().unwrap();
    assert_eq!(servers[0]["command"], "/opt/hmux-hook");
    assert_eq!(servers[1]["name"], "hmux");

    // The adapter's own request that the guard refuses is answered.
    line_with(&rig.path("mac/got"), r#""id":"a1""#);
    // And so is the remote's.
    say(&dir, r#"{"jsonrpc":"2.0","id":9,"method":"fs/read"}"#);
    line_with(&dir.join("out"), r#""id":9"#);

    let env = read(&rig.path("mac/env"));
    for (k, v) in ADAPTER_ENV {
        assert!(env.lines().any(|l| l == format!("{k}={v}")), "{k}");
    }
    let pwd = read(&rig.path("mac/pwd"));
    assert_eq!(
        fs::canonicalize(pwd.trim()).unwrap(),
        fs::canonicalize(&cwd).unwrap()
    );
    assert_eq!(fs::read_dir(&cwd).unwrap().count(), 0);
    for d in [cwd, rig.tab(), rig.path("data/remote-claude/r1")] {
        let mode = fs::metadata(&d).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700, "{}", d.display());
    }
    let args = read(&rig.path("ssh.args"));
    for want in [
        "-o BatchMode=yes",
        "-o ConnectTimeout=10",
        "-o ServerAliveInterval=5",
        "-o ServerAliveCountMax=3",
        "-T -a -x",
        " -- sam@box ",
    ] {
        assert!(args.contains(want), "{want} in {args}");
    }
}

#[test]
fn a_join_refused_at_first_is_tried_again() {
    let rig = Rig::new();
    let dir = rig.remote("far");
    fs::write(dir.join("refuse"), "2").unwrap();
    rig.start(rig.wanted(&dir), rig.adapter("mac")).unwrap();
    say(&dir, INITIALIZE);
    line_with(&dir.join("out"), r#""protocolVersion":1"#);
    assert_eq!(read(&dir.join("joins")).lines().count(), 3);
    assert!(rig.ends.try_recv().is_err());
}

#[test]
fn a_join_that_never_works_gives_up_without_starting_the_adapter() {
    let rig = Rig::new();
    let dir = rig.remote("far");
    fs::write(dir.join("refuse"), "1000").unwrap();
    let started = Instant::now();
    rig.start(rig.wanted(&dir), rig.adapter("mac")).unwrap();
    let (remote, agent, run, end) = rig.ends.recv_timeout(PATIENCE).unwrap();
    assert_eq!((remote.as_str(), agent.as_str()), ("r1", "agent-1"));
    assert_eq!(run, RUN);
    assert!(matches!(end, End::LinkLost));
    assert!(started.elapsed() >= JOIN_FOR - JOIN_PAUSE);
    assert!(!rig.path("mac/adapter.pid").exists());
    assert!(!rig.tab().join(TOOLS_HEADER).exists());
}

#[test]
fn losing_ssh_ends_the_adapter_group() {
    let rig = Rig::new();
    open(&rig, "far", "mac");
    let adapter = pid(&rig.path("mac/adapter.pid"));
    let child = pid(&rig.path("mac/child.pid"));
    // SAFETY: the fake ssh this test's runner started.
    unsafe { libc::kill(pid(&rig.path("ssh.pid")), libc::SIGKILL) };
    let (.., end) = rig.ends.recv_timeout(PATIENCE).unwrap();
    assert!(matches!(end, End::Closed));
    until("the group to end", || {
        (!alive(adapter) && !alive(child)).then_some(())
    });
}

#[test]
fn an_adapter_that_dies_reports_its_last_words() {
    let rig = Rig::new();
    let dir = open(&rig, "far", "mac");
    let ssh = pid(&rig.path("ssh.pid"));
    say(
        &dir,
        r#"{"jsonrpc":"2.0","id":4,"method":"session/prompt","params":{"sessionId":"s-1","prompt":[{"type":"text","text":"die"}]}}"#,
    );
    let (.., end) = rig.ends.recv_timeout(PATIENCE).unwrap();
    let End::Crashed { detail } = end else {
        panic!("not a crash");
    };
    assert!(detail.contains("out of cheese"), "{detail}");
    assert!(detail.len() <= STDERR_KEEP + 100);
    until("ssh to end", || (!alive(ssh)).then_some(()));
}

/// A dropped network ends the adapter's links to its MCP servers too, and it may
/// die of that before this link is seen to go: still a lost link, not a crash.
#[test]
fn an_adapter_that_dies_with_the_link_is_no_crash() {
    let rig = Rig::new();
    open(&rig, "far", "mac");
    let (adapter, ssh) = (pid(&rig.path("mac/adapter.pid")), pid(&rig.path("ssh.pid")));
    // SAFETY: the fake adapter and ssh this test's runner started.
    unsafe {
        libc::kill(adapter, libc::SIGKILL);
        libc::kill(ssh, libc::SIGKILL);
    }
    let (.., end) = rig.ends.recv_timeout(PATIENCE).unwrap();
    assert_eq!(end, End::Closed);
}

#[test]
fn an_adapter_that_cannot_start_is_a_crash() {
    let rig = Rig::new();
    let dir = rig.remote("far");
    rig.start(rig.wanted(&dir), Command::new(rig.path("nothing")))
        .unwrap();
    say(&dir, INITIALIZE);
    let (.., end) = rig.ends.recv_timeout(PATIENCE).unwrap();
    assert!(matches!(end, End::Crashed { .. }));
}

#[test]
fn a_line_over_the_cap_cuts_the_link() {
    let rig = Rig::new();
    let dir = open(&rig, "far", "mac");
    say(&dir, &"a".repeat(MAX_LINE + 1));
    let (.., end) = rig.ends.recv_timeout(PATIENCE).unwrap();
    assert!(matches!(end, End::Closed));
}

#[test]
fn a_run_is_joining_until_the_remote_speaks() {
    let rig = Rig::new();
    let dir = rig.remote("far");
    let w = rig.wanted(&dir);
    assert!(!rig.runner.is_joining("r1", &w), "no run yet");
    rig.start(w.clone(), rig.adapter("mac")).unwrap();
    assert!(rig.runner.is_joining("r1", &w));
    assert!(!rig.runner.is_joining("r2", &w));
    let mut other = w.clone();
    other.dir.push('x');
    assert!(!rig.runner.is_joining("r1", &other), "another ask");
    say(&dir, INITIALIZE);
    line_with(&dir.join("out"), r#""protocolVersion":1"#);
    assert!(!rig.runner.is_joining("r1", &w), "joined");
    rig.runner.stop_all();
    assert!(!rig.runner.is_joining("r1", &w), "stopped");
}

#[test]
fn starting_twice_replaces_the_first() {
    let rig = Rig::new();
    open(&rig, "far", "mac");
    let first = pid(&rig.path("mac/adapter.pid"));
    let child = pid(&rig.path("mac/child.pid"));
    open(&rig, "far2", "mac2");
    assert!(!alive(first), "the first adapter ran on");
    until("its child to end", || (!alive(child)).then_some(()));
    let second = pid(&rig.path("mac2/adapter.pid"));
    assert!(alive(second));
    assert!(rig.tab().join(TOOLS_HEADER).exists());

    rig.runner.stop("r1", "agent-1");
    assert!(!alive(second), "stop left it running");
    assert!(!rig.tab().join(TOOLS_HEADER).exists());
    assert!(rig.ends.recv_timeout(Duration::from_millis(300)).is_err());
}

#[test]
fn a_remote_has_at_most_32_runs() {
    let rig = Rig::new();
    let dir = rig.remote("far");
    let tab = |n: usize| {
        let mut w = rig.wanted(&dir);
        w.agent_id = format!("agent-{n}");
        w
    };
    let start = |n| rig.start(tab(n), rig.adapter_of("silent", "mac"));
    for n in 0..32 {
        start(n).unwrap();
    }
    assert_eq!(
        start(32).unwrap_err(),
        "this remote already runs 32 Claudes on this Mac: close one first"
    );
    // A tab's own run is replaced, not added.
    start(0).unwrap();
    // Another remote has its own places.
    let target = Target {
        host: "box".into(),
        user: None,
        daemon_port: 7777,
    };
    rig.runner
        .start("r2", target, tab(32), RUN, rig.adapter_of("silent", "mac"))
        .unwrap();
    rig.runner.stop("r1", "agent-1");
    start(32).unwrap();
    assert!(start(33).is_err());
}

#[test]
fn a_run_that_ends_by_itself_frees_its_place() {
    let rig = Rig::new();
    let dir = rig.remote("far");
    let start = |n: usize, script: &str| {
        let mut w = rig.wanted(&dir);
        w.agent_id = format!("agent-{n}");
        rig.start(w, rig.adapter_of(script, "mac"))
    };
    for n in 1..32 {
        start(n, "silent").unwrap();
    }
    // Its folder cannot be joined: it gives up.
    let mut gone = rig.wanted(&rig.path("nowhere"));
    gone.agent_id = "agent-0".into();
    rig.start(gone, rig.adapter_of("silent", "mac")).unwrap();
    assert!(start(32, "silent").is_err());
    assert_eq!(rig.ends.recv_timeout(PATIENCE).unwrap().1, "agent-0");
    start(32, "silent").unwrap();
}

#[test]
fn stop_remote_and_stop_all_end_their_tabs() {
    let rig = Rig::new();
    open(&rig, "far", "mac");
    let first = pid(&rig.path("mac/adapter.pid"));
    rig.runner.stop_remote("other");
    assert!(alive(first));
    rig.runner.stop_remote("r1");
    assert!(!alive(first));
    open(&rig, "far2", "mac2");
    let second = pid(&rig.path("mac2/adapter.pid"));
    rig.runner.stop_all();
    assert!(!alive(second));
    assert!(rig.ends.recv_timeout(Duration::from_millis(300)).is_err());
}

#[test]
fn no_secret_is_on_a_command_line() {
    let rig = Rig::new();
    open(&rig, "far", "mac");
    let header = rig.tab().join(HMUX_HEADER);
    let text = read(&header);
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["header"]["env"]["HMUX_MCP_TOKEN"], "s3cret");
    for elsewhere in [
        read(&rig.path("ssh.args")),
        read(&rig.tab().join(TOOLS_HEADER)),
        read(&rig.path("mac/got")),
        read(&rig.path("mac/env")),
        v["ssh"].to_string(),
    ] {
        assert!(!elsewhere.contains("s3cret"));
    }
}

#[test]
fn headers_run_the_tools_on_the_remote() {
    let rig = Rig::new();
    let dir = open(&rig, "far", "mac");
    let hook = shell_quote(&rig.wanted(&dir).hook);
    for (file, command, header) in [
        (
            TOOLS_HEADER,
            format!("{hook} remote-tools"),
            json!({"root": "/srv/project"}),
        ),
        (
            HMUX_HEADER,
            format!("{hook} mcp --header"),
            json!({"env": {"HMUX_MCP_TOKEN": "s3cret"}}),
        ),
    ] {
        let path = rig.tab().join(file);
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "{file}");
        let v: serde_json::Value = serde_json::from_str(&read(&path)).unwrap();
        assert_eq!(v["header"], header);
        let argv = v["ssh"].as_array().unwrap();
        assert_eq!(argv[0], rig.path("ssh").to_str().unwrap());
        assert_eq!(
            argv[argv.len() - 3..],
            [json!("--"), json!("sam@box"), json!(command)]
        );
    }
}

#[test]
fn a_bad_agent_id_is_refused() {
    let rig = Rig::new();
    let dir = rig.remote("far");
    let long = "a".repeat(65);
    for bad in ["", "..", "a/b", "a b", "a.b", long.as_str()] {
        let mut w = rig.wanted(&dir);
        w.agent_id = bad.into();
        assert!(rig.start(w, rig.adapter("mac")).is_err(), "agent {bad:?}");
        let target = Target {
            host: "box".into(),
            user: None,
            daemon_port: 1,
        };
        let remote = rig
            .runner
            .start(bad, target, rig.wanted(&dir), RUN, rig.adapter("mac"));
        assert!(remote.is_err(), "remote {bad:?}");
    }
    let target = Target {
        host: "-oProxyCommand=x".into(),
        user: None,
        daemon_port: 1,
    };
    assert!(rig
        .runner
        .start("r1", target, rig.wanted(&dir), RUN, rig.adapter("mac"))
        .is_err());
    assert!(!rig.path("data/remote-claude/r1").exists());
    assert!(!rig.path("ssh.args").exists());
}

#[test]
fn a_symlink_in_place_of_a_folder_is_refused() {
    for link in [
        "data/remote-claude",
        "data/remote-claude/r1",
        "data/remote-claude/r1/agent-1",
        "data/remote-claude/r1/agent-1/cwd",
    ] {
        let rig = Rig::new();
        let dir = rig.remote("far");
        let elsewhere = rig.path("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        let link = rig.path(link);
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        symlink(&elsewhere, &link).unwrap();
        assert!(rig.start(rig.wanted(&dir), rig.adapter("mac")).is_err());
        assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0);
    }
}

#[test]
fn known_sessions_survive_a_restart() {
    let rig = Rig::new();
    open(&rig, "far", "mac");
    rig.runner.stop_all();

    let (runner, _ends) = Rig::runner(rig.tmp.path());
    let dir = rig.remote("far2");
    let target = Target {
        host: "box".into(),
        user: None,
        daemon_port: 1,
    };
    runner
        .start("r1", target, rig.wanted(&dir), RUN, rig.adapter("mac2"))
        .unwrap();
    say(&dir, INITIALIZE);
    say(
        &dir,
        r#"{"jsonrpc":"2.0","id":3,"method":"session/load","params":{"sessionId":"s-1"}}"#,
    );
    line_with(&rig.path("mac2/got"), "session/load");
    say(
        &dir,
        r#"{"jsonrpc":"2.0","id":5,"method":"session/load","params":{"sessionId":"not-mine"}}"#,
    );
    let refused = line_with(&dir.join("out"), r#""id":5"#);
    assert!(refused.contains("error"), "{refused}");
}

#[test]
fn header_files_go_when_the_adapter_ends() {
    let rig = Rig::new();
    let dir = open(&rig, "far", "mac");
    let headers = [rig.tab().join(TOOLS_HEADER), rig.tab().join(HMUX_HEADER)];
    assert!(headers.iter().all(|h| h.exists()));
    say(
        &dir,
        r#"{"jsonrpc":"2.0","id":4,"method":"session/prompt","params":{"sessionId":"s-1","prompt":[{"type":"text","text":"die"}]}}"#,
    );
    rig.ends.recv_timeout(PATIENCE).unwrap();
    assert!(headers.iter().all(|h| !h.exists()));

    // And any left over when the app starts.
    for h in &headers {
        fs::write(h, "old").unwrap();
    }
    let _again = Rig::runner(rig.tmp.path());
    assert!(headers.iter().all(|h| !h.exists()));
    assert!(rig.tab().join("sessions").exists());
}

#[test]
fn the_remote_command_is_quoted() {
    assert_eq!(shell_quote("/a b/c"), "'/a b/c'");
    assert_eq!(shell_quote("x'; rm -rf ~; '"), r"'x'\''; rm -rf ~; '\'''");
}

/// A stubborn tab whose link has just gone, caught while it is being ended.
fn ending(rig: &Rig) {
    open_with(rig, "stubborn", "agent-1", "far", "mac");
    // SAFETY: the fake ssh this test's runner started.
    unsafe { libc::kill(pid(&rig.path("ssh.pid")), libc::SIGKILL) };
    until("the adapter to be asked to leave", || {
        rig.path("mac/term").exists().then_some(())
    });
}

#[test]
fn a_run_replaced_while_ending_does_not_report_its_end() {
    let rig = Rig::new();
    ending(&rig);
    let first = pid(&rig.path("mac/adapter.pid"));
    open(&rig, "far2", "mac2");
    assert!(!alive(first), "the first adapter ran on");
    assert!(rig.ends.recv_timeout(Duration::from_secs(1)).is_err());
    assert!(alive(pid(&rig.path("mac2/adapter.pid"))));
    assert!(rig.tab().join(TOOLS_HEADER).exists());
}

#[test]
fn a_run_stopped_while_ending_does_not_report_its_end() {
    let rig = Rig::new();
    ending(&rig);
    let first = pid(&rig.path("mac/adapter.pid"));
    rig.runner.stop("r1", "agent-1");
    assert!(!alive(first), "stop returned with it running");
    assert!(rig.ends.recv_timeout(Duration::from_secs(1)).is_err());
}

#[test]
fn a_remote_that_stops_listening_is_a_lost_link() {
    let rig = Rig::new();
    let dir = rig.remote("far");
    fs::write(dir.join("deaf"), "").unwrap();
    rig.start(rig.wanted(&dir), rig.adapter_of("streamer", "mac"))
        .unwrap();
    say(&dir, INITIALIZE);
    let (.., end) = rig.ends.recv_timeout(PATIENCE).unwrap();
    assert_eq!(end, End::Closed);
}

#[test]
fn an_adapter_that_stops_listening_and_dies_is_not_a_lost_link() {
    let rig = Rig::new();
    let dir = rig.remote("far");
    rig.start(rig.wanted(&dir), rig.adapter_of("deaf-then-dead", "mac"))
        .unwrap();
    say(&dir, INITIALIZE);
    line_with(&dir.join("out"), r#""protocolVersion":1"#);
    // More than the queue to the adapter holds.
    for n in 0..QUEUED + 3 {
        say(
            &dir,
            &format!(
                r#"{{"jsonrpc":"2.0","id":{},"method":"initialize"}}"#,
                n + 5
            ),
        );
    }
    let (.., end) = rig.ends.recv_timeout(PATIENCE).unwrap();
    assert!(matches!(end, End::Crashed { .. }), "{end:?}");
}

#[test]
fn a_start_that_fails_leaves_no_header() {
    let rig = Rig::new();
    let dir = rig.remote("far");
    // In the way of the second header.
    fs::create_dir_all(rig.tab().join(HMUX_HEADER)).unwrap();
    assert!(rig.start(rig.wanted(&dir), rig.adapter("mac")).is_err());
    assert!(!rig.tab().join(TOOLS_HEADER).exists());
}

#[test]
fn stopping_several_stubborn_adapters_takes_as_long_as_one() {
    let rig = Rig::new();
    let adapters: Vec<i32> = (0..4)
        .map(|n| {
            let (agent, mac) = (format!("agent-{n}"), format!("mac{n}"));
            open_with(&rig, "stubborn", &agent, &format!("far{n}"), &mac);
            pid(&rig.path(&mac).join("adapter.pid"))
        })
        .collect();
    let started = Instant::now();
    rig.runner.stop_all();
    let took = started.elapsed();
    assert!(adapters.iter().all(|a| !alive(*a)));
    assert!(took < GRACE * 2, "{took:?}");
}

/// A stubborn tab running, and the pid of its adapter.
fn stubborn(rig: &Rig) -> i32 {
    open_with(rig, "stubborn", "agent-1", "far", "mac");
    pid(&rig.path("mac/adapter.pid"))
}

fn asked_to_leave(rig: &Rig) {
    until("the adapter to be asked to leave", || {
        rig.path("mac/term").exists().then_some(())
    });
}

#[test]
fn a_start_during_a_stop_waits_for_the_old_adapter() {
    let rig = Rig::new();
    let first = stubborn(&rig);
    let dir = rig.remote("far2");
    let (w, adapter) = (rig.wanted(&dir), rig.adapter("mac2"));
    std::thread::scope(|s| {
        let runner = &rig.runner;
        s.spawn(move || runner.stop("r1", "agent-1"));
        asked_to_leave(&rig);
        start_on(&rig.runner, w, adapter).unwrap();
        assert!(!alive(first), "start returned with the old adapter running");
    });
}

#[test]
fn two_overlapping_starts_leave_one_adapter() {
    let rig = Rig::new();
    let first = stubborn(&rig);
    let (far2, far3) = (rig.remote("far2"), rig.remote("far3"));
    say(&far2, INITIALIZE);
    say(&far3, INITIALIZE);
    let (w, adapter) = (rig.wanted(&far2), rig.adapter_of("stubborn", "mac2"));
    std::thread::scope(|s| {
        let runner = &rig.runner;
        s.spawn(move || start_on(runner, w, adapter).unwrap());
        asked_to_leave(&rig);
        rig.start(rig.wanted(&far3), rig.adapter_of("stubborn", "mac3"))
            .unwrap();
        assert!(!alive(first), "start returned with the old adapter running");
    });
    line_with(&far3.join("out"), r#""protocolVersion":1"#);
    std::thread::sleep(Duration::from_millis(300));
    assert!(alive(pid(&rig.path("mac3/adapter.pid"))));
    assert!(!rig.path("mac2/adapter.pid").exists(), "both were started");
}

#[test]
fn stop_all_during_a_stop_waits_for_the_adapter() {
    let rig = Rig::new();
    let first = stubborn(&rig);
    std::thread::scope(|s| {
        let runner = &rig.runner;
        s.spawn(move || runner.stop("r1", "agent-1"));
        asked_to_leave(&rig);
        rig.runner.stop_all();
        assert!(!alive(first), "stop_all returned with it running");
    });
}

#[test]
fn stop_all_waits_for_a_stop_of_a_run_that_is_ending_itself() {
    let rig = Rig::new();
    ending(&rig);
    let first = pid(&rig.path("mac/adapter.pid"));
    std::thread::scope(|s| {
        let runner = &rig.runner;
        s.spawn(move || runner.stop("r1", "agent-1"));
        std::thread::sleep(GRACE / 5);
        rig.runner.stop_all();
        assert!(!alive(first), "stop_all returned with it running");
    });
    assert!(rig.ends.recv_timeout(Duration::from_secs(1)).is_err());
}

#[test]
fn on_end_may_stop_the_runner() {
    let rig = Rig::new();
    let (tx, done) = mpsc::channel();
    let own: Arc<std::sync::OnceLock<std::sync::Weak<Runner>>> = Arc::default();
    let inside = own.clone();
    let on_end: OnEnd = Arc::new(move |remote, agent, _, _| {
        let runner = inside.get().unwrap().upgrade().unwrap();
        runner.stop(remote, agent);
        runner.stop_all();
        let _ = tx.send(());
    });
    let runner = Runner::new(rig.path("data"), "/opt/hmux-hook".into(), on_end);
    let runner = Arc::new(runner.with_ssh(rig.path("ssh")));
    own.set(Arc::downgrade(&runner)).unwrap();
    let dir = rig.remote("far");
    start_on(&runner, rig.wanted(&dir), Command::new(rig.path("nothing"))).unwrap();
    say(&dir, INITIALIZE);
    done.recv_timeout(PATIENCE).expect("on_end did not return");
}

#[test]
fn a_refusal_that_cannot_be_sent_is_a_lost_link() {
    let rig = Rig::new();
    let dir = rig.remote("far");
    fs::write(dir.join("deaf"), "").unwrap();
    // Silent, so only the refusals are sent.
    rig.start(rig.wanted(&dir), rig.adapter_of("silent", "mac"))
        .unwrap();
    say(&dir, INITIALIZE);
    // More than the queue to the remote holds.
    for n in 0..QUEUED + 5 {
        say(
            &dir,
            &format!(r#"{{"jsonrpc":"2.0","id":{},"method":"fs/read"}}"#, n + 5),
        );
    }
    let (.., end) = rig.ends.recv_timeout(PATIENCE).unwrap();
    assert_eq!(end, End::Closed);
}

/// The same literal stands in `hmux-runtime`, which writes it.
const WANTED_JSON: &str = r#"{"agentId":"a1","root":"/srv/project","dir":"/data/acp/a1","hook":"/opt/hmux-hook","mcpEnv":{"HMUX_MCP_TOKEN":"t"},"projectRules":"Use tabs."}"#;

#[test]
fn wanted_has_the_json_a_remote_writes() {
    let w: Wanted = serde_json::from_str(WANTED_JSON).unwrap();
    assert_eq!(serde_json::to_string(&w).unwrap(), WANTED_JSON);
}

#[test]
fn a_quiet_run_beats_to_the_remote_and_never_to_the_adapter() {
    let mut rig = Rig::new();
    rig.runner = Rig::runner(rig.tmp.path())
        .0
        .with_beat(Duration::from_millis(50));
    let dir = rig.remote("remote");
    let beats = || read(&dir.join("out")).bytes().filter(|b| *b == 0).count();
    rig.start(rig.wanted(&dir), rig.adapter("mac")).unwrap();
    // Before the remote's hmux has said anything.
    until("a beat", || (beats() >= 2).then_some(()));
    say(&dir, INITIALIZE);
    say(&dir, NEW);
    let answer = line_with(&dir.join("out"), r#""sessionId":"s-1""#);
    let answer = answer.trim_start_matches('\0');
    assert!(serde_json::from_str::<serde_json::Value>(answer).is_ok());
    let before = beats();
    until("more beats", || (beats() >= before + 3).then_some(()));
    assert!(!read(&rig.path("mac/got")).contains('\0'));
}

#[test]
fn a_stopped_child_has_not_exited() {
    let mut child = Command::new("sleep").arg("60").spawn().unwrap();
    let signal = |s| unsafe { libc::kill(child.id() as i32, s) };
    signal(libc::SIGSTOP);
    std::thread::sleep(Duration::from_millis(100));
    let stopped = exited(&child);
    signal(libc::SIGKILL);
    until("the child to go", || exited(&child).then_some(()));
    child.wait().unwrap();
    assert!(!stopped);
}
