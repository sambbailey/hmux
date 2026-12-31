//! The app under test: built with the owner's toolchains, then started in an
//! environment of its own and stopped with nothing left behind.

use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use hmux_core::full_run::Slot;
use serde::{Deserialize, Serialize};

use super::checks::{self, CheckOutcome};

const READY_LIMIT: Duration = Duration::from_secs(60);
const STOP_CMD_LIMIT: Duration = Duration::from_secs(30);
const TERM_GRACE: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(50);
const LOG_TAIL: u64 = 4000;
const LOW_PRIORITY: &str = "renice -n 10 -p $$ >/dev/null 2>&1";

/// Run the build command in `cwd`. It must leave its result in `out`.
pub fn build(turn: &Slot, cmd: &str, cwd: &Path, out: &Path, timeout: Duration) -> CheckOutcome {
    let failed = |output_tail: String| CheckOutcome {
        exit_code: Some(1),
        timed_out: false,
        output_tail,
        duration_ms: 0,
        stopped: false,
    };
    if let Err(e) = fs::create_dir_all(out) {
        return failed(format!("cannot create {}: {e}", out.display()));
    }
    let out_text = out.to_string_lossy();
    let mut outcome = checks::run_in(
        Some(turn),
        None,
        &format!("{LOW_PRIORITY}\n{cmd}"),
        cwd,
        timeout,
        16_384,
        &[("HMUX_PROOF_OUT", &out_text)],
        &|| false,
    );
    let empty = fs::read_dir(out).map_or(true, |mut d| d.next().is_none());
    if outcome.exit_code == Some(0) && !outcome.timed_out && empty {
        outcome.exit_code = Some(1);
        outcome.output_tail = format!(
            "{}\nthe build left nothing in HMUX_PROOF_OUT",
            outcome.output_tail
        )
        .trim_start()
        .to_string();
    }
    outcome
}

/// What `env.json` keeps, so a restarted hmux can stop what it left.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Record {
    pgid: i32,
    leader_start: String,
    port: u16,
    out: PathBuf,
    stop_cmd: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Ready {
    url: String,
    #[serde(default)]
    init_script: Option<PathBuf>,
}

/// A started app.
#[derive(Debug)]
pub struct AppEnv {
    pub url: String,
    pub init_script: Option<PathBuf>,
    pub dir: PathBuf,
    port: u16,
    out: PathBuf,
    child: Option<Child>,
    pgid: i32,
}

impl Drop for AppEnv {
    /// An environment nobody stopped (a panic, an early return) is killed.
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            signal(self.pgid, libc::SIGKILL);
            let _ = child.wait();
        }
    }
}

#[derive(Debug)]
pub struct StartError {
    pub message: String,
    /// The last bytes of the app's log.
    pub log: String,
}

impl std::fmt::Display for StartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}\n{}", self.message, self.log)
    }
}

/// Start the app from the build's folder, in the environment under `dir`.
pub fn start(cmd: &str, out: &Path, dir: &Path, stop_cmd: &str) -> Result<AppEnv, StartError> {
    start_within(cmd, out, dir, stop_cmd, READY_LIMIT)
}

/// The whole environment of the app and its stop command: nothing of hmux's.
fn app_command(cmd: &str, out: &Path, dir: &Path, port: u16) -> Command {
    let var = |name: &str, or: &str| std::env::var(name).unwrap_or_else(|_| or.to_string());
    let mut c = Command::new("/bin/sh");
    c.arg("-c")
        .arg(format!("{LOW_PRIORITY}\n{cmd}"))
        .current_dir(out)
        .env_clear()
        .env("HOME", dir.join("home"))
        .env("TMPDIR", dir.join("tmp"))
        .env("USER", var("USER", "proof"))
        .env("LANG", var("LANG", "en_US.UTF-8"))
        .env("SHELL", var("SHELL", "/bin/sh"))
        .env("PATH", hmux_core::paths::login_path())
        .env("HMUX_PROOF_OUT", out)
        .env("HMUX_PROOF_DIR", dir.join("data"))
        .env("HMUX_PROOF_PORT", port.to_string())
        .env("HMUX_PROOF_READY", dir.join("ready.json"))
        .stdin(Stdio::null())
        .process_group(0);
    c
}

fn free_port() -> std::io::Result<u16> {
    Ok(TcpListener::bind("127.0.0.1:0")?.local_addr()?.port())
}

fn start_within(
    cmd: &str,
    out: &Path,
    dir: &Path,
    stop_cmd: &str,
    limit: Duration,
) -> Result<AppEnv, StartError> {
    let cannot = |message: String| StartError {
        message,
        log: String::new(),
    };
    let io = |e: std::io::Error| cannot(format!("cannot start the app: {e}"));
    for sub in ["home", "tmp", "data"] {
        fs::create_dir_all(dir.join(sub)).map_err(io)?;
    }
    let ready_file = dir.join("ready.json");
    let _ = fs::remove_file(&ready_file);
    let port = free_port().map_err(io)?;
    let log = fs::File::create(dir.join("app.log")).map_err(io)?;
    let child = app_command(cmd, out, dir, port)
        .stdout(log.try_clone().map_err(io)?)
        .stderr(log)
        .spawn()
        .map_err(io)?;
    let pgid = child.id() as i32;
    let mut env = AppEnv {
        url: String::new(),
        init_script: None,
        dir: dir.to_path_buf(),
        port,
        out: out.to_path_buf(),
        child: Some(child),
        pgid,
    };
    let record = Record {
        pgid,
        leader_start: start_time(pgid).unwrap_or_default(),
        port,
        out: out.to_path_buf(),
        stop_cmd: stop_cmd.to_string(),
    };
    let text = serde_json::to_string(&record).map_err(|e| cannot(e.to_string()))?;
    fs::write(dir.join("env.json"), text).map_err(io)?;

    let began = Instant::now();
    let message = loop {
        let ready = fs::read_to_string(&ready_file)
            .ok()
            .and_then(|t| serde_json::from_str::<Ready>(&t).ok());
        if let Some(ready) = ready {
            if answers(&ready.url) {
                env.url = ready.url;
                env.init_script = ready.init_script;
                return Ok(env);
            }
        }
        if let Some(child) = env.child.as_mut() {
            let exited = child.try_wait().ok().flatten();
            // A command that exits after starting the app in its group is fine.
            if exited.is_some() && !group_alive(pgid) {
                break "the app exited before it was ready".to_string();
            }
        }
        if began.elapsed() >= limit {
            break format!("the app was not ready after {} s", limit.as_secs());
        }
        thread::sleep(POLL);
    };
    let log = log_tail(dir);
    let _ = stop(env, stop_cmd);
    Err(StartError { message, log })
}

fn log_tail(dir: &Path) -> String {
    let mut bytes = Vec::new();
    if let Ok(mut f) = fs::File::open(dir.join("app.log")) {
        use std::io::{Seek, SeekFrom};
        let len = f.metadata().map(|m| m.len()).unwrap_or(0);
        let _ = f.seek(SeekFrom::Start(len.saturating_sub(LOG_TAIL)));
        let _ = f.read_to_end(&mut bytes);
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn address(url: &str) -> Option<(SocketAddr, String)> {
    let rest = url.split_once("://")?.1;
    let host = rest.split(['/', '?', '#']).next()?;
    let with_port = if host
        .rsplit_once(':')
        .is_some_and(|(_, p)| p.parse::<u16>().is_ok())
    {
        host.to_string()
    } else if url.starts_with("https") {
        format!("{host}:443")
    } else {
        format!("{host}:80")
    };
    Some((with_port.to_socket_addrs().ok()?.next()?, host.to_string()))
}

/// Whether something serves `url` now. Plain HTTP is asked for a reply; for
/// anything else an open port is enough.
fn answers(url: &str) -> bool {
    let Some((addr, host)) = address(url) else {
        return false;
    };
    let Ok(mut s) = TcpStream::connect_timeout(&addr, Duration::from_secs(1)) else {
        return false;
    };
    if !url.starts_with("http://") {
        return true;
    }
    let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
    let path = url["http://".len() + host.len()..].to_string();
    let path = if path.starts_with('/') {
        path
    } else {
        "/".into()
    };
    let request = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
    if s.write_all(request.as_bytes()).is_err() {
        return false;
    }
    let mut head = [0u8; 5];
    s.read_exact(&mut head).is_ok() && &head == b"HTTP/"
}

fn port_open(port: u16) -> bool {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    TcpStream::connect_timeout(&addr, Duration::from_millis(500)).is_ok()
}

fn signal(pgid: i32, sig: i32) {
    if pgid > 1 {
        // SAFETY: plain syscall; a dead group just yields ESRCH.
        unsafe {
            libc::kill(-pgid, sig);
        }
    }
}

fn group_alive(pgid: i32) -> bool {
    // SAFETY: signal 0 only asks whether the group exists.
    pgid > 1 && unsafe { libc::kill(-pgid, 0) } == 0
}

fn start_time(pid: i32) -> Option<String> {
    let out = Command::new("ps")
        .args(["-o", "lstart=", "-p", &pid.to_string()])
        .env("LC_ALL", "C")
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!text.is_empty()).then_some(text)
}

fn run_stop_command(cmd: &str, out: &Path, dir: &Path, port: u16) {
    if cmd.trim().is_empty() {
        return;
    }
    let spawned = app_command(cmd, out, dir, port)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = spawned else { return };
    let pgid = child.id() as i32;
    let began = Instant::now();
    while matches!(child.try_wait(), Ok(None)) {
        if began.elapsed() >= STOP_CMD_LIMIT {
            signal(pgid, libc::SIGKILL);
            let _ = child.wait();
            return;
        }
        thread::sleep(POLL);
    }
}

/// SIGTERM, then SIGKILL after [`TERM_GRACE`]. `reap` collects our own child
/// so it does not count as alive.
fn end_group(pgid: i32, mut reap: impl FnMut()) -> bool {
    for (sig, wait) in [(libc::SIGTERM, TERM_GRACE), (libc::SIGKILL, TERM_GRACE)] {
        reap();
        if !group_alive(pgid) {
            return true;
        }
        signal(pgid, sig);
        let began = Instant::now();
        while began.elapsed() < wait {
            reap();
            if !group_alive(pgid) {
                return true;
            }
            thread::sleep(POLL);
        }
    }
    false
}

/// The port closes a moment after its process goes.
fn port_closes(port: u16) -> bool {
    let began = Instant::now();
    while port_open(port) {
        if began.elapsed() >= Duration::from_secs(2) {
            return false;
        }
        thread::sleep(POLL);
    }
    true
}

#[cfg(test)]
impl AppEnv {
    /// As a killed hmux leaves it: running, with nobody to stop it. It is
    /// still reaped, as the system would. Returns its port.
    pub(super) fn abandon(mut self) -> (u16, thread::JoinHandle<()>) {
        let mut child = self.child.take().unwrap();
        let waiter = thread::spawn(move || {
            let _ = child.wait();
        });
        (self.port, waiter)
    }
}

/// Stop the app. An error names what is left.
pub fn stop(mut env: AppEnv, stop_cmd: &str) -> Result<(), String> {
    run_stop_command(stop_cmd, &env.out, &env.dir, env.port);
    let mut child = env.child.take();
    let gone = end_group(env.pgid, || {
        if let Some(c) = child.as_mut() {
            let _ = c.try_wait();
        }
    });
    if !gone {
        return Err(format!("process group {} is still running", env.pgid));
    }
    // macOS calls a group of zombies gone, maybe before the last `try_wait`.
    if let Some(mut c) = child {
        let _ = c.wait();
    }
    if let Some((addr, _)) = address(&env.url) {
        if addr.ip().is_loopback() && !port_closes(addr.port()) {
            return Err(format!("port {} still answers", addr.port()));
        }
    }
    if !port_closes(env.port) {
        return Err(format!("port {} still answers", env.port));
    }
    let _ = fs::remove_file(env.dir.join("env.json"));
    Ok(())
}

/// Stop what a killed hmux left in `dir`. The group is signalled only while
/// its leader is the same process as when it started.
pub fn stop_left_over(dir: &Path) {
    let Some(record) = fs::read_to_string(dir.join("env.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<Record>(&t).ok())
    else {
        return;
    };
    if record.out.is_dir() {
        run_stop_command(&record.stop_cmd, &record.out, dir, record.port);
    }
    let same = start_time(record.pgid).is_some_and(|t| t == record.leader_start);
    if same {
        end_group(record.pgid, || {});
    }
    let _ = fs::remove_file(dir.join("env.json"));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stand-in app: says where it is, then serves its folder.
    const SERVE: &str = "printf '{\"url\":\"http://127.0.0.1:%s/\"}' $HMUX_PROOF_PORT \
        > $HMUX_PROOF_READY\nexec python3 -m http.server $HMUX_PROOF_PORT --bind 127.0.0.1";

    struct Folders {
        _tmp: tempfile::TempDir,
        out: PathBuf,
        dir: PathBuf,
    }

    fn folders() -> Folders {
        let tmp = tempfile::tempdir().unwrap();
        let out = tmp.path().join("out");
        fs::create_dir_all(&out).unwrap();
        let dir = tmp.path().join("run");
        Folders {
            out,
            dir,
            _tmp: tmp,
        }
    }

    fn turn() -> Slot {
        checks::slot("a proof build", || true).unwrap()
    }

    fn until(mut what: impl FnMut() -> bool) -> bool {
        let began = Instant::now();
        while !what() {
            if began.elapsed() > Duration::from_secs(10) {
                return false;
            }
            thread::sleep(POLL);
        }
        true
    }

    fn pid_in(path: &Path) -> i32 {
        fs::read_to_string(path).unwrap().trim().parse().unwrap()
    }

    fn alive(pid: i32) -> bool {
        // SAFETY: signal 0 only asks whether the process exists.
        unsafe { libc::kill(pid, 0) == 0 }
    }

    #[test]
    fn a_build_gets_the_out_folder_and_must_fill_it() {
        let f = folders();
        let out = f.out.join("built");
        let ok = build(
            &turn(),
            "echo x > $HMUX_PROOF_OUT/app",
            &f.out,
            &out,
            Duration::from_secs(20),
        );
        assert_eq!(ok.exit_code, Some(0), "{}", ok.output_tail);
        let empty = build(
            &turn(),
            "true",
            &f.out,
            &f.out.join("none"),
            Duration::from_secs(20),
        );
        assert_eq!(empty.exit_code, Some(1));
        assert!(empty.output_tail.contains("left nothing in HMUX_PROOF_OUT"));
    }

    #[test]
    fn start_runs_in_the_build_folder_with_an_environment_of_its_own() {
        let f = folders();
        let env = start(
            &format!("env > env.txt\npwd > cwd.txt\n{SERVE}"),
            &f.out,
            &f.dir,
            "",
        )
        .unwrap();
        let vars = fs::read_to_string(f.out.join("env.txt")).unwrap();
        let mut ours: Vec<&str> = vars
            .lines()
            .filter(|l| l.starts_with("HMUX_"))
            .map(|l| l.split('=').next().unwrap())
            .collect();
        ours.sort();
        assert_eq!(
            ours,
            [
                "HMUX_PROOF_DIR",
                "HMUX_PROOF_OUT",
                "HMUX_PROOF_PORT",
                "HMUX_PROOF_READY"
            ]
        );
        let home = format!("HOME={}", f.dir.join("home").display());
        assert!(vars.lines().any(|l| l == home), "{vars}");
        let cwd = fs::read_to_string(f.out.join("cwd.txt")).unwrap();
        assert_eq!(
            fs::canonicalize(cwd.trim()).unwrap(),
            fs::canonicalize(&f.out).unwrap()
        );
        stop(env, "").unwrap();
    }

    #[test]
    fn ready_is_waited_for() {
        let f = folders();
        let env = start(&format!("sleep 1\n{SERVE}"), &f.out, &f.dir, "").unwrap();
        assert!(answers(&env.url));
        stop(env, "").unwrap();
    }

    #[test]
    fn an_app_that_exits_gives_its_log() {
        let f = folders();
        let began = Instant::now();
        let err = start("echo no database; exit 1", &f.out, &f.dir, "").unwrap_err();
        assert!(err.log.contains("no database"), "{err}");
        assert!(began.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn an_app_that_is_never_ready_is_stopped() {
        let f = folders();
        let err = start_within(
            "echo $$ > pid; sleep 30",
            &f.out,
            &f.dir,
            "",
            Duration::from_secs(1),
        )
        .unwrap_err();
        assert!(err.message.contains("not ready"), "{err}");
        assert!(until(|| !alive(pid_in(&f.out.join("pid")))));
    }

    #[test]
    fn stop_ends_a_grandchild_and_closes_the_port() {
        let f = folders();
        let env = start(
            &format!("sh -c 'sleep 30 & echo $! > child; wait' &\n{SERVE}"),
            &f.out,
            &f.dir,
            "",
        )
        .unwrap();
        assert!(until(|| f.out.join("child").exists()
            && !fs::read_to_string(f.out.join("child")).unwrap().is_empty()));
        let grandchild = pid_in(&f.out.join("child"));
        let port = env.port;
        stop(env, "touch $HMUX_PROOF_OUT/stopped").unwrap();
        assert!(f.out.join("stopped").exists());
        assert!(!port_open(port));
        assert!(until(|| !alive(grandchild)));
    }

    #[test]
    fn stop_left_over_ends_a_group_a_killed_hmux_left() {
        let f = folders();
        let mut env = start(SERVE, &f.out, &f.dir, "").unwrap();
        let port = env.port;
        let mut child = env.child.take().unwrap();
        let waiter = thread::spawn(move || child.wait());
        stop_left_over(&f.dir);
        assert!(port_closes(port));
        assert!(!f.dir.join("env.json").exists());
        waiter.join().unwrap().unwrap();
    }

    #[test]
    fn stop_left_over_leaves_a_group_with_another_start_time() {
        let f = folders();
        let env = start(SERVE, &f.out, &f.dir, "").unwrap();
        let record = f.dir.join("env.json");
        let text = fs::read_to_string(&record).unwrap();
        let mut value: serde_json::Value = serde_json::from_str(&text).unwrap();
        value["leaderStart"] = "Thu Jan  1 00:00:00 1970".into();
        fs::write(&record, value.to_string()).unwrap();
        stop_left_over(&f.dir);
        assert!(port_open(env.port));
        stop(env, "").unwrap();
    }
}
