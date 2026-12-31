//! Runs each Claude tab's adapter inside its own tmux session, behind the
//! `hmux-hook acp-host` relay, so it outlives the app. The app talks to the
//! relay over `<dir>/host.sock` (see `crates/hmux-hook/src/acp_host.rs`).
//! Session names start `hmc-`, which no terminal-session prefix matches.

use std::io::{Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use hmux_core::flavor::Flavor;
use hmux_core::paths::MAX_SOCKET_PATH;
use hmux_core::tmux::{SessionSpec, Tmux};

use super::launch::{bridge_spec, LaunchError, LaunchSpec};
use super::{Bridge, Launcher, Spawned};

// The app's limit is 5 s; tests run beside many others on a busy machine.
const SOCKET_WAIT: Duration = Duration::from_secs(if cfg!(test) { 30 } else { 5 });
const HELLO_WAIT: Duration = Duration::from_secs(if cfg!(test) { 30 } else { 5 });

/// The tmux session holding `agent_id`'s adapter.
pub fn session_name(agent_id: &str) -> String {
    format!("hmc-{agent_id}")
}

/// What tmux says of an agent's host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Life {
    Live,
    /// No server, no session, or only a dead pane (hmux's tmux.conf keeps
    /// those around).
    Dead,
    /// tmux gave no clear answer: the host may well be running.
    Unknown,
}

pub struct Host {
    tmux: Tmux,
    /// `<data dir>/acp`.
    root: PathBuf,
    /// The `hmux-hook` executable.
    hook: PathBuf,
}

impl Host {
    pub fn new(tmux: Tmux, root: PathBuf, hook: PathBuf) -> Host {
        Host { tmux, root, hook }
    }

    /// What starts the bridge of a tab whose Claude runs on the app's Mac, in
    /// the same kind of host an adapter gets.
    pub fn bridge(host: Arc<Host>) -> Bridge {
        let (hook, dirs) = (host.hook.clone(), host.clone());
        Bridge {
            hook,
            dir: Arc::new(move |agent_id: &str| dirs.dir(agent_id)),
            launcher: Arc::new(move |agent_id: &str, cwd: &Path, _: &str| {
                let spec = bridge_spec(&host.hook, &host.dir(agent_id), cwd);
                host.launch(agent_id, &spec, cwd)
            }),
        }
    }

    /// `<root>/<agent>`, or a short stable `/tmp` path when `host.sock`
    /// would not fit a unix socket.
    fn dir(&self, agent_id: &str) -> PathBuf {
        let preferred = self.root.join(agent_id);
        if preferred.join("host.sock").as_os_str().len() <= MAX_SOCKET_PATH {
            return preferred;
        }
        let mut h: u64 = 0xcbf29ce484222325;
        for b in preferred.as_os_str().as_encoded_bytes() {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0x100000001b3);
        }
        PathBuf::from(format!("/tmp/hmux-acp-{h:016x}"))
    }

    fn life(&self, agent_id: &str) -> Life {
        match self.tmux.list_panes(&session_name(agent_id)) {
            Ok(panes) if panes.iter().any(|p| !p.dead) => Life::Live,
            Ok(_) => Life::Dead,
            Err(e) => {
                crate::eventlog::log(format!("acp {agent_id} host not looked at: {e:#}"));
                Life::Unknown
            }
        }
    }

    #[cfg(test)]
    pub fn is_live(&self, agent_id: &str) -> bool {
        self.life(agent_id) == Life::Live
    }

    /// End the agent's session; whether it is gone for certain. A kill can fail
    /// and still have done its work, so that is looked up.
    fn end_session(&self, agent_id: &str) -> bool {
        let name = session_name(agent_id);
        let Err(e) = self.tmux.kill_session_if_exists(&name) else {
            return true;
        };
        let gone = self.tmux.list_panes(&name).is_ok_and(|p| p.is_empty());
        if !gone {
            crate::eventlog::log(format!("acp {agent_id} host not ended: {e:#}"));
        }
        gone
    }

    /// End the agent's host for good: its session, then its tab dir (the log
    /// holds the whole conversation). Not for quitting, which leaves it running.
    pub fn kill(&self, agent_id: &str) {
        kill_host(&self.tmux, &self.dir(agent_id), agent_id);
    }

    /// Startup clean-up: end every `hmc-` session whose relay is dead or whose
    /// agent `keep` rejects, and remove every tab dir under the root that
    /// `keep` rejects. `keep` is true for agents hmux is connected to.
    /// Once tmux gives no clear answer, everything left stays for the next start:
    /// it may be running, and asking on could take 10 s for each.
    pub fn sweep(&self, keep: &dyn Fn(&str) -> bool) -> usize {
        let mut n = 0;
        let sessions = match self.tmux.list_sessions() {
            Ok(s) => s,
            Err(e) => {
                crate::eventlog::log(format!("acp hosts not swept: {e:#}"));
                return n;
            }
        };
        for agent in sessions.iter().filter_map(|s| s.strip_prefix("hmc-")) {
            match self.life(agent) {
                Life::Live if keep(agent) => continue,
                Life::Live | Life::Dead if self.end_session(agent) => {
                    let _ = std::fs::remove_dir_all(self.dir(agent));
                    n += 1;
                }
                _ => return n,
            }
        }
        if let Ok(entries) = std::fs::read_dir(&self.root) {
            for e in entries.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if e.file_type().is_ok_and(|t| t.is_dir()) && !keep(&name) {
                    let _ = std::fs::remove_dir_all(e.path());
                }
            }
        }
        n
    }

    /// Create `dir` (and its parent) private to this user; refuse a dir that
    /// someone else owns (the `/tmp` fallback is shared space).
    fn private_dir(dir: &Path) -> std::io::Result<()> {
        let mut b = std::fs::DirBuilder::new();
        b.recursive(true).mode(0o700);
        if let Some(parent) = dir.parent() {
            b.create(parent)?;
        }
        b.create(dir)?;
        let m = std::fs::metadata(dir)?;
        // SAFETY: plain syscall.
        if m.uid() != unsafe { libc::getuid() } {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "directory owned by another user",
            ));
        }
        std::fs::set_permissions(dir, std::os::unix::fs::PermissionsExt::from_mode(0o700))
    }

    /// Start a fresh host for `agent_id` (replacing any old one).
    pub fn launch(
        &self,
        agent_id: &str,
        spec: &LaunchSpec,
        cwd: &Path,
    ) -> Result<Spawned, LaunchError> {
        self.launch_inner(agent_id, spec, cwd).map(|(s, _)| s)
    }

    /// [`Host::launch`], also returning the adapter's pid from the hello.
    fn launch_inner(
        &self,
        agent_id: &str,
        spec: &LaunchSpec,
        cwd: &Path,
    ) -> Result<(Spawned, u32), LaunchError> {
        let missing = |what: String| LaunchError::AdapterMissing(PathBuf::from(what));
        let name = session_name(agent_id);
        let dir = self.dir(agent_id);
        let sock = dir.join("host.sock");
        // It may still run, and needs its files.
        if !self.end_session(agent_id) {
            return Err(missing("tmux: the old one could not be ended".into()));
        }
        // The old relay unlinks its socket as it exits; let it finish before
        // the directory is reused.
        let gone = Instant::now() + Duration::from_secs(3);
        while sock.exists() && UnixStream::connect(&sock).is_ok() && Instant::now() < gone {
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = std::fs::remove_dir_all(&dir);
        Self::private_dir(&dir).map_err(|e| missing(format!("{}: {e}", dir.display())))?;
        // The adapter's whole environment goes in a private file the relay
        // reads and deletes, not on argv or into tmux's environment.
        let env_file = dir.join("env");
        let mut data = Vec::new();
        for (k, v) in &spec.env {
            data.extend_from_slice(k.as_bytes());
            data.push(b'=');
            data.extend_from_slice(v.as_bytes());
            data.push(0);
        }
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&env_file)
            .and_then(|mut f| f.write_all(&data))
            .map_err(|e| missing(format!("{}: {e}", env_file.display())))?;
        let command: Vec<String> = vec![
            self.hook.to_string_lossy().into_owned(),
            "acp-host".into(),
            "--dir".into(),
            dir.to_string_lossy().into_owned(),
            "--env-file".into(),
            env_file.to_string_lossy().into_owned(),
            "--".into(),
            spec.program.to_string_lossy().into_owned(),
        ]
        .into_iter()
        .chain(spec.args.iter().map(|a| a.to_string_lossy().into_owned()))
        .collect();
        // The relay deletes the env file once it starts; on any failure
        // before that, do it here.
        if let Err(e) = self.tmux.new_session(&SessionSpec {
            name: name.clone(),
            cwd: cwd.to_path_buf(),
            env: Vec::new(),
            command,
        }) {
            let _ = std::fs::remove_file(&env_file);
            return Err(missing(format!("tmux: {e}")));
        }
        // hmux's tmux.conf keeps exited panes (`remain-on-exit on`) for terminal
        // tabs; a host's session must end with its relay instead.
        if let Err(e) = self.tmux.raw(&[
            "set-option",
            "-w",
            "-t",
            &format!("={name}:"),
            "remain-on-exit",
            "off",
        ]) {
            crate::eventlog::log(format!("acp {agent_id} remain-on-exit off failed: {e:#}"));
        }
        let deadline = Instant::now() + SOCKET_WAIT;
        let stream = loop {
            if let Ok(s) = UnixStream::connect(&sock) {
                break s;
            }
            if Instant::now() >= deadline {
                self.kill(agent_id);
                return Err(missing(sock.display().to_string()));
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        self.finish(agent_id, stream).ok_or_else(|| {
            self.kill(agent_id);
            missing(sock.display().to_string())
        })
    }

    /// Reconnect to a running host: its log replays, then goes live. When tmux
    /// gives no clear answer, the host's own socket does.
    pub fn attach(&self, agent_id: &str) -> Option<Spawned> {
        if self.life(agent_id) == Life::Dead {
            return None;
        }
        let stream = UnixStream::connect(self.dir(agent_id).join("host.sock")).ok()?;
        self.finish(agent_id, stream).map(|(s, _)| s)
    }

    /// Say hello, consume the host's hello, and wrap the stream.
    fn finish(&self, agent_id: &str, stream: UnixStream) -> Option<(Spawned, u32)> {
        stream.set_read_timeout(Some(HELLO_WAIT)).ok()?;
        let mut w = stream.try_clone().ok()?;
        w.write_all(b"{\"hello\":1}\n").ok()?;
        let mut r = stream.try_clone().ok()?;
        let hello = read_line(&mut r)?;
        let v: serde_json::Value = serde_json::from_str(&hello).ok()?;
        v.get("hello")?;
        let pid = v.get("pid").and_then(|p| p.as_u64()).unwrap_or(0) as u32;
        stream.set_read_timeout(None).ok()?;
        let tmux = self.tmux.clone();
        let agent = agent_id.to_string();
        let dir = self.dir(agent_id);
        let spawned = Spawned {
            stdin: Box::new(w),
            stdout: Box::new(r),
            stderr: Box::new(std::io::empty()),
            kill: Box::new(move || kill_host(&tmux, &dir, &agent)),
            persistent: true,
            host_pid: pid,
        };
        Some((spawned, pid))
    }
}

fn kill_host(tmux: &Tmux, dir: &Path, agent_id: &str) {
    let name = session_name(agent_id);
    if let Err(e) = tmux.kill_session_if_exists(&name) {
        // Its files stay with one that still runs: the next start clears both.
        if !tmux.list_panes(&name).is_ok_and(|p| p.is_empty()) {
            return crate::eventlog::log(format!("acp {agent_id} host not ended: {e:#}"));
        }
    }
    // The relay may still be ending the adapter; it only appends to files it
    // already has open, so the dir can go now.
    let _ = std::fs::remove_dir_all(dir);
}

/// One line, byte by byte so nothing past the newline is consumed.
fn read_line(r: &mut impl Read) -> Option<String> {
    let mut out = Vec::new();
    let mut b = [0u8; 1];
    loop {
        match r.read(&mut b) {
            Ok(1) if b[0] == b'\n' => return String::from_utf8(out).ok(),
            Ok(1) => out.push(b[0]),
            _ => return None,
        }
    }
}

/// Starts the bundled adapter (or the Dev/QA override) in a tmux host.
pub fn host_launcher(host: Arc<Host>, flavor: Flavor, data_dir: PathBuf) -> Launcher {
    host_launcher_with(host, move |cwd, acp_agent| {
        super::app::spec_for(flavor, &data_dir, cwd, acp_agent)
    })
}

/// Simulators the agent starts are its own (see [`crate::machine`]). hmux's own
/// mark, when it was itself started in a tab, must not win.
fn mark_simulators(env: &mut Vec<(std::ffi::OsString, std::ffi::OsString)>, agent_id: &str) {
    env.retain(|(k, _)| k != crate::machine::SIM_ENV);
    env.push((crate::machine::SIM_ENV.into(), agent_id.into()));
}

/// A launcher running whatever `spec` builds for the folder in a tmux host.
pub fn host_launcher_with(
    host: Arc<Host>,
    spec: impl Fn(&Path, &str) -> Result<LaunchSpec, LaunchError> + Send + Sync + 'static,
) -> Launcher {
    Arc::new(move |agent_id: &str, cwd: &Path, acp_agent: &str| {
        let mut spec = spec(cwd, acp_agent)?;
        mark_simulators(&mut spec.env, agent_id);
        host.launch(agent_id, &spec, cwd)
    })
}

/// The real `hmux-hook`, for tests that run real relays. `target/debug/hmux-hook`
/// is no use: building this crate makes tauri-build overwrite it with a
/// placeholder, so the tests build their own copy in a separate target dir
/// (once). `None` (the test skips) when it can't be built, except under CI.
#[cfg(test)]
pub(crate) fn test_hook_bin() -> Option<PathBuf> {
    static BIN: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    BIN.get_or_init(|| {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let target = root.join("target/acp-host-test");
        let built = hmux_test_util::built_program(|| {
            let ok = std::process::Command::new(
                std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()),
            )
            .args(["build", "-q", "-p", "hmux-hook", "--target-dir"])
            .arg(&target)
            .current_dir(&root)
            .status()
            .is_ok_and(|s| s.success());
            let bin = target.join("debug/hmux-hook");
            (ok && bin.is_file()).then_some(bin)
        });
        // macOS scans a freshly linked program on its first run, which can
        // take seconds under load. Run it once here (no agent id → instant
        // no-op) so no test's timed wait pays for it.
        let warm = |bin: &PathBuf| {
            std::process::Command::new(bin)
                .arg("Stop")
                .env_remove("HMUX_AGENT_ID")
                .env_remove("MAVVY_AGENT_ID")
                .env_remove("AGMEN_AGENT_ID")
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        };
        let bin = built.filter(warm);
        if bin.is_some() {
            bin
        } else {
            assert!(
                std::env::var_os("CI").is_none(),
                "could not build hmux-hook"
            );
            eprintln!("skipping: could not build hmux-hook");
            None
        }
    })
    .clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Fx {
        host: Host,
        tmux: Tmux,
        dir: tempfile::TempDir,
    }
    impl Drop for Fx {
        fn drop(&mut self) {
            let _ = self.tmux.kill_server();
        }
    }

    fn fx() -> Option<Fx> {
        static N: AtomicUsize = AtomicUsize::new(0);
        let hook = test_hook_bin()?;
        let dir = tempfile::tempdir().unwrap();
        let paths = hmux_core::paths::Paths::at(dir.path());
        paths.ensure().unwrap();
        hmux_core::tmux::sweep_dead_test_servers();
        let socket = format!(
            "hmux-test-acphost-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        );
        let tmux = Tmux::for_tests(&socket, paths.tmux_conf.clone()).unwrap();
        let host = Host::new(tmux.clone(), dir.path().join("acp"), hook);
        Some(Fx { host, tmux, dir })
    }

    /// An adapter that echoes every stdin line.
    fn echo_spec(dir: &Path) -> LaunchSpec {
        let p = dir.join("echo-adapter.sh");
        hmux_test_util::write_executable(
            &p,
            "#!/bin/sh\nwhile IFS= read -r l; do printf '%s\\n' \"$l\"; done\n",
        );
        LaunchSpec {
            program: p,
            args: vec![],
            cwd: dir.to_path_buf(),
            env: vec![("PATH".into(), "/usr/bin:/bin".into())],
        }
    }

    fn lines(sp: &mut Spawned, n: usize) -> Vec<String> {
        let mut r = BufReader::new(&mut sp.stdout);
        (0..n)
            .map(|_| {
                let mut l = String::new();
                r.read_line(&mut l).unwrap();
                l.trim_end().to_string()
            })
            .collect()
    }

    #[test]
    fn launch_starts_a_session_and_talks() {
        let Some(f) = fx() else { return };
        let spec = echo_spec(f.dir.path());
        let mut sp = f.host.launch("a1", &spec, f.dir.path()).unwrap();
        assert!(f.tmux.has_session("hmc-a1").unwrap());
        assert!(sp.persistent);
        sp.stdin.write_all(b"{\"x\":1}\n").unwrap();
        assert_eq!(lines(&mut sp, 2), vec![r#"{"live":true}"#, r#">{"x":1}"#]);
        f.host.kill("a1");
    }

    #[test]
    fn attach_after_drop_replays_the_log() {
        let Some(f) = fx() else { return };
        let spec = echo_spec(f.dir.path());
        let mut sp = f.host.launch("a1", &spec, f.dir.path()).unwrap();
        sp.stdin.write_all(b"{\"x\":1}\n").unwrap();
        assert_eq!(lines(&mut sp, 2)[1], r#">{"x":1}"#);
        drop(sp);
        let mut again = f.host.attach("a1").expect("host still running");
        assert_eq!(
            lines(&mut again, 3),
            vec![r#"<{"x":1}"#, r#">{"x":1}"#, r#"{"live":true}"#]
        );
        f.host.kill("a1");
    }

    fn alive(pid: u32) -> bool {
        // SAFETY: signal 0 only checks existence.
        unsafe { libc::kill(pid as i32, 0) == 0 }
    }

    #[test]
    fn kill_ends_the_session() {
        let Some(f) = fx() else { return };
        let spec = echo_spec(f.dir.path());
        let (sp, pid) = f.host.launch_inner("a1", &spec, f.dir.path()).unwrap();
        assert!(pid > 0 && alive(pid));
        assert!(f.host.is_live("a1"));
        f.host.kill("a1");
        assert!(!f.host.is_live("a1"));
        assert!(f.host.attach("a1").is_none());
        let t = Instant::now();
        while alive(pid) {
            assert!(
                t.elapsed() < Duration::from_secs(3),
                "adapter {pid} survived kill"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        drop(sp);
    }

    #[test]
    fn a_failed_launch_leaves_no_env_file() {
        let Some(f) = fx() else { return };
        let spec = echo_spec(f.dir.path());
        let gone = f.dir.path().join("no-such-dir");
        assert!(f.host.launch("a1", &spec, &gone).is_err());
        assert!(!f.host.dir("a1").join("env").exists());
    }

    #[test]
    fn relaunch_keeps_the_new_socket() {
        let Some(f) = fx() else { return };
        let spec = echo_spec(f.dir.path());
        let first = f.host.launch("a1", &spec, f.dir.path()).unwrap();
        let second = f.host.launch("a1", &spec, f.dir.path()).unwrap();
        std::thread::sleep(Duration::from_millis(500));
        assert!(
            f.host.attach("a1").is_some(),
            "old relay unlinked the new socket"
        );
        drop((first, second));
        f.host.kill("a1");
    }

    #[test]
    fn adapter_gets_exactly_the_spec_env_and_the_env_file_is_consumed() {
        let Some(f) = fx() else { return };
        let p = f.dir.path().join("env-adapter.sh");
        hmux_test_util::write_executable(&p, "#!/bin/sh\nprintf 'VAR=%s\\nTMUX=%s\\nTERM_PROGRAM=%s\\nPANE=%s\\nEND\\n' \"$HMUX_TEST_VAR\" \"${TMUX-unset}\" \"${TERM_PROGRAM-unset}\" \"${TMUX_PANE-unset}\"\nexec cat\n");
        let spec = LaunchSpec {
            program: p,
            args: vec![],
            cwd: f.dir.path().to_path_buf(),
            env: vec![
                ("PATH".into(), "/usr/bin:/bin".into()),
                ("HMUX_TEST_VAR".into(), "yes".into()),
            ],
        };
        let mut sp = f.host.launch("a1", &spec, f.dir.path()).unwrap();
        assert!(!f.host.dir("a1").join("env").exists());
        let mut got = Vec::new();
        // One reader throughout: a fresh BufReader per line would drop what
        // the previous one buffered.
        let mut r = BufReader::new(&mut sp.stdout);
        loop {
            let mut l = String::new();
            assert!(
                r.read_line(&mut l).unwrap() > 0,
                "stream ended before END: {got:?}"
            );
            let l = l.trim_end().to_string();
            if l == ">END" {
                break;
            }
            if l != r#"{"live":true}"# {
                got.push(l);
            }
        }
        assert_eq!(
            got,
            vec![
                ">VAR=yes",
                ">TMUX=unset",
                ">TERM_PROGRAM=unset",
                ">PANE=unset"
            ]
        );
        f.host.kill("a1");
    }

    #[test]
    fn a_launched_agent_marks_the_simulators_it_starts() {
        let mark = std::ffi::OsString::from(crate::machine::SIM_ENV);
        let mut env = vec![
            ("PATH".into(), "/bin".into()),
            (mark.clone(), "outer".into()),
        ];
        mark_simulators(&mut env, "a1");
        assert_eq!(
            env,
            vec![("PATH".into(), "/bin".into()), (mark, "a1".into())]
        );
    }

    fn wait_until(what: &str, f: impl Fn() -> bool) {
        let t = Instant::now();
        while !f() {
            assert!(t.elapsed() < SOCKET_WAIT, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// An adapter that exits after its first line.
    fn one_line_spec(dir: &Path) -> LaunchSpec {
        let p = dir.join("one-line-adapter.sh");
        hmux_test_util::write_executable(&p, "#!/bin/sh\nread l\nexit 0\n");
        LaunchSpec {
            program: p,
            args: vec![],
            cwd: dir.to_path_buf(),
            env: vec![("PATH".into(), "/usr/bin:/bin".into())],
        }
    }

    #[test]
    fn the_session_ends_with_its_relay_despite_remain_on_exit() {
        let Some(f) = fx() else { return };
        let mut sp = f
            .host
            .launch("a1", &one_line_spec(f.dir.path()), f.dir.path())
            .unwrap();
        sp.stdin.write_all(b"{}\n").unwrap();
        // Its server exits with its only session; a query racing that shutdown errors.
        wait_until("session gone", || {
            !matches!(f.tmux.has_session("hmc-a1"), Ok(true))
        });
    }

    #[test]
    fn a_dead_pane_is_not_live() {
        let Some(f) = fx() else { return };
        // A session as an older build left it: the relay gone, the pane kept.
        f.tmux
            .raw(&["new-session", "-d", "-s", "hmc-a1", "true"])
            .unwrap();
        wait_until("pane dead", || f.tmux.live_sessions().unwrap().is_empty());
        assert!(f.tmux.has_session("hmc-a1").unwrap());
        assert_eq!(f.host.life("a1"), Life::Dead);
        assert!(f.host.attach("a1").is_none());
    }

    #[test]
    fn no_session_and_no_server_are_dead_but_no_answer_is_unknown() {
        let Some(f) = fx() else { return };
        assert_eq!(f.host.life("a1"), Life::Dead, "no server yet");
        f.tmux
            .raw(&["new-session", "-d", "-s", "hmux-other", "sleep 30"])
            .unwrap();
        assert_eq!(f.host.life("a1"), Life::Dead, "no such session");
        assert_eq!(hung_on(&f, "list-panes").life("a1"), Life::Unknown);
        // tmux cannot be run at all.
        let conf = f.dir.path().join("conf");
        let tmux = Tmux::with_bin(f.tmux.socket_name(), conf, f.dir.path().join("no-tmux"));
        let host = Host::new(tmux, f.host.root.clone(), f.host.hook.clone());
        assert_eq!(host.life("a1"), Life::Unknown);
        f.tmux.kill_server().unwrap();
        assert_eq!(f.host.life("a1"), Life::Dead, "server gone");
    }

    #[test]
    fn kill_removes_the_tab_dir() {
        let Some(f) = fx() else { return };
        let mut sp = f
            .host
            .launch("a1", &echo_spec(f.dir.path()), f.dir.path())
            .unwrap();
        sp.stdin.write_all(b"{\"secret\":1}\n").unwrap();
        assert_eq!(lines(&mut sp, 2)[1], r#">{"secret":1}"#);
        assert!(f.host.dir("a1").join("log.jsonl").exists());
        f.host.kill("a1");
        assert!(!f.host.is_live("a1"));
        assert!(!f.host.dir("a1").exists(), "log left behind");
    }

    #[test]
    fn the_connection_kill_removes_the_tab_dir_too() {
        let Some(f) = fx() else { return };
        let mut sp = f
            .host
            .launch("a1", &echo_spec(f.dir.path()), f.dir.path())
            .unwrap();
        (sp.kill)();
        assert!(!f.tmux.has_session("hmc-a1").unwrap());
        assert!(!f.host.dir("a1").exists());
    }

    #[test]
    fn sweep_ends_dead_and_unwanted_hosts_and_stray_dirs() {
        let Some(f) = fx() else { return };
        let spec = echo_spec(f.dir.path());
        let kept = f.host.launch("keep", &spec, f.dir.path()).unwrap();
        let unwanted = f.host.launch("gone", &spec, f.dir.path()).unwrap();
        f.tmux
            .raw(&["new-session", "-d", "-s", "hmc-dead", "true"])
            .unwrap();
        wait_until("pane dead", || !f.host.is_live("dead"));
        std::fs::create_dir_all(f.dir.path().join("acp/stray")).unwrap();
        let other = f
            .tmux
            .raw(&["new-session", "-d", "-s", "hmux-other", "sleep 30"]);
        assert_eq!(f.host.sweep(&|id| id == "keep"), 2);
        assert!(f.host.is_live("keep"));
        assert!(f.host.dir("keep").exists());
        for gone in ["gone", "dead"] {
            assert!(
                !f.tmux.has_session(&session_name(gone)).unwrap(),
                "{gone} survived"
            );
        }
        assert!(!f.host.dir("gone").exists());
        assert!(!f.dir.path().join("acp/stray").exists());
        if other.is_ok() {
            assert!(
                f.tmux.has_session("hmux-other").unwrap(),
                "only hmc- sessions are swept"
            );
        }
        drop((kept, unwanted));
    }

    /// `f`'s host over a tmux that never answers `verb`; everything else works.
    fn hung_on(f: &Fx, verb: &str) -> Host {
        let bin = f.dir.path().join(format!("tmux-hung-{verb}"));
        let real = f.tmux.bin().display();
        let script = format!(
            "#!/bin/sh\nfor a in \"$@\"; do [ \"$a\" = {verb} ] && exec sleep 30; done\nexec '{real}' \"$@\"\n"
        );
        hmux_test_util::write_executable(&bin, script);
        let conf = hmux_core::paths::Paths::at(f.dir.path()).tmux_conf;
        let mut tmux = Tmux::with_bin(f.tmux.socket_name(), conf, bin);
        tmux.set_timeout(Duration::from_secs(1));
        Host::new(tmux, f.host.root.clone(), f.host.hook.clone())
    }

    #[test]
    fn sweep_leaves_a_host_alone_when_tmux_does_not_answer() {
        let Some(f) = fx() else { return };
        let spec = echo_spec(f.dir.path());
        let sp = f.host.launch("a1", &spec, f.dir.path()).unwrap();
        for verb in ["list-panes", "list-sessions", "kill-session"] {
            let hung = hung_on(&f, verb);
            // Connected to it or not.
            for keep in [true, false] {
                assert_eq!(hung.sweep(&|_| keep), 0, "{verb} {keep}");
                assert!(f.host.is_live("a1"), "{verb} {keep}: host ended");
                let log = f.host.dir("a1").join("log.jsonl");
                assert!(log.exists(), "{verb} {keep}: files gone");
            }
        }
        // The next start, with a tmux that answers, clears it away.
        assert_eq!(f.host.sweep(&|_| false), 1);
        assert!(!f.host.dir("a1").exists());
        drop(sp);
    }

    #[test]
    fn a_host_that_could_not_be_ended_keeps_its_folder() {
        let Some(f) = fx() else { return };
        let spec = echo_spec(f.dir.path());
        let sp = f.host.launch("a1", &spec, f.dir.path()).unwrap();
        hung_on(&f, "kill-session").kill("a1");
        assert!(f.host.is_live("a1"));
        assert!(f.host.dir("a1").join("log.jsonl").exists());
        f.host.kill("a1");
        assert!(!f.host.dir("a1").exists());
        drop(sp);
    }

    #[test]
    fn attach_asks_the_host_itself_when_tmux_does_not_answer() {
        let Some(f) = fx() else { return };
        let hung = hung_on(&f, "list-panes");
        assert!(hung.attach("a1").is_none());
        let spec = echo_spec(f.dir.path());
        drop(f.host.launch("a1", &spec, f.dir.path()).unwrap());
        assert!(hung.attach("a1").is_some());
        f.host.kill("a1");
    }

    #[test]
    fn launch_starts_nothing_beside_a_host_it_could_not_end() {
        let Some(f) = fx() else { return };
        let spec = echo_spec(f.dir.path());
        let (sp, pid) = f.host.launch_inner("a1", &spec, f.dir.path()).unwrap();
        let start = Instant::now();
        let hung = hung_on(&f, "kill-session");
        assert!(hung.launch("a1", &spec, f.dir.path()).is_err());
        assert!(start.elapsed() < Duration::from_secs(8));
        // The old one is as it was.
        drop(sp);
        let again = f.host.attach("a1").expect("the old host is out of reach");
        assert_eq!(again.host_pid, pid);
        f.host.kill("a1");
    }

    #[test]
    fn a_run_on_tabs_bridge_listens_in_its_host_folder() {
        let Some(f) = fx() else { return };
        let host = Host::new(f.tmux.clone(), f.host.root.clone(), f.host.hook.clone());
        let bridge = Host::bridge(Arc::new(host));
        let sp = (bridge.launcher)("a1", f.dir.path(), "claude").unwrap();
        assert!(sp.persistent);
        assert_eq!(bridge.hook, f.host.hook);
        assert_eq!((bridge.dir)("a1"), f.host.dir("a1"));
        wait_until("bridge.sock", || {
            f.host.dir("a1").join("bridge.sock").exists()
        });
        f.host.kill("a1");
    }

    #[test]
    fn session_names_are_not_terminal_sessions() {
        assert!(!hmux_core::ids::is_session_name(&session_name("a1")));
    }

    #[test]
    fn socket_path_fits() {
        let h = Host::new(
            Tmux::new("hmux-test-unused", PathBuf::from("/nonexistent/tmux.conf")).unwrap(),
            PathBuf::from("/Users/someone/Library/Application Support/hmux/acp"),
            PathBuf::from("/x/hmux-hook"),
        );
        let id = "a".repeat(40);
        let p = h.dir(&id).join("host.sock");
        assert!(p.as_os_str().len() <= MAX_SOCKET_PATH, "{}", p.display());
    }
}
