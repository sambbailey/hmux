//! Runs each Claude tab's adapter inside its own tmux session, behind the
//! `hmux-hook acp-host` relay, so it outlives the app. The app talks to the
//! relay over `<dir>/host.sock` (see `crates/hmux-hook/src/acp_host.rs`).
//! Session names start `hmc-`, which no terminal-session prefix matches.

use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use hmux_core::flavor::Flavor;
use hmux_core::paths::MAX_SOCKET_PATH;
use hmux_core::tmux::{SessionSpec, Tmux};

use super::launch::{LaunchError, LaunchSpec};
use super::{Launcher, Spawned};

const SOCKET_WAIT: Duration = Duration::from_secs(5);
const HELLO_WAIT: Duration = Duration::from_secs(5);

/// The tmux session holding `agent_id`'s adapter.
pub fn session_name(agent_id: &str) -> String {
    format!("hmc-{agent_id}")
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

    pub fn is_live(&self, agent_id: &str) -> bool {
        self.tmux.has_session(&session_name(agent_id)).unwrap_or(false)
    }

    pub fn kill(&self, agent_id: &str) {
        kill_session(&self.tmux, agent_id);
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
            return Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "directory owned by another user"));
        }
        std::fs::set_permissions(dir, std::os::unix::fs::PermissionsExt::from_mode(0o700))
    }

    /// Start a fresh host for `agent_id` (replacing any old one).
    pub fn launch(&self, agent_id: &str, spec: &LaunchSpec, cwd: &Path) -> Result<Spawned, LaunchError> {
        self.launch_inner(agent_id, spec, cwd).map(|(s, _)| s)
    }

    /// [`Host::launch`], also returning the adapter's pid from the hello.
    fn launch_inner(&self, agent_id: &str, spec: &LaunchSpec, cwd: &Path) -> Result<(Spawned, u32), LaunchError> {
        let missing = |what: String| LaunchError::AdapterMissing(PathBuf::from(what));
        let name = session_name(agent_id);
        let dir = self.dir(agent_id);
        let sock = dir.join("host.sock");
        let _ = self.tmux.kill_session_if_exists(&name);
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
        ];
        // The relay deletes the env file once it starts; on any failure
        // before that, do it here.
        if let Err(e) = self.tmux.new_session(&SessionSpec { name: name.clone(), cwd: cwd.to_path_buf(), env: Vec::new(), command }) {
            let _ = std::fs::remove_file(&env_file);
            return Err(missing(format!("tmux: {e}")));
        }
        let deadline = Instant::now() + SOCKET_WAIT;
        let stream = loop {
            if let Ok(s) = UnixStream::connect(&sock) {
                break s;
            }
            if Instant::now() >= deadline {
                kill_session(&self.tmux, agent_id);
                let _ = std::fs::remove_file(&env_file);
                return Err(missing(sock.display().to_string()));
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        self.finish(agent_id, stream).ok_or_else(|| {
            kill_session(&self.tmux, agent_id);
            let _ = std::fs::remove_file(&env_file);
            missing(sock.display().to_string())
        })
    }

    /// Reconnect to a running host: its log replays, then goes live.
    pub fn attach(&self, agent_id: &str) -> Option<Spawned> {
        if !self.is_live(agent_id) {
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
        let spawned = Spawned {
            stdin: Box::new(w),
            stdout: Box::new(r),
            stderr: Box::new(std::io::empty()),
            kill: Box::new(move || kill_session(&tmux, &agent)),
            persistent: true,
        };
        Some((spawned, pid))
    }
}

fn kill_session(tmux: &Tmux, agent_id: &str) {
    let _ = tmux.kill_session_if_exists(&session_name(agent_id));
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
pub fn host_launcher(host: Arc<Host>, flavor: Flavor) -> Launcher {
    Arc::new(move |agent_id: &str, cwd: &Path| {
        let spec = super::app::build_spec(flavor, cwd)?;
        host.launch(agent_id, &spec, cwd)
    })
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

    /// The real `hmux-hook`. `target/debug/hmux-hook` is no use: building
    /// this crate makes tauri-build overwrite it with a placeholder, so the
    /// tests build their own copy in a separate target dir (once).
    fn hook_bin() -> Option<PathBuf> {
        static BIN: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
        BIN.get_or_init(|| {
            let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
            let target = root.join("target/acp-host-test");
            let ok = std::process::Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
                .args(["build", "-q", "-p", "hmux-hook", "--target-dir"])
                .arg(&target)
                .current_dir(&root)
                .status()
                .is_ok_and(|s| s.success());
            let bin = target.join("debug/hmux-hook");
            if ok && bin.is_file() {
                Some(bin)
            } else {
                eprintln!("skipping: could not build hmux-hook");
                None
            }
        })
        .clone()
    }

    fn fx() -> Option<Fx> {
        static N: AtomicUsize = AtomicUsize::new(0);
        let hook = hook_bin()?;
        let dir = tempfile::tempdir().unwrap();
        let paths = hmux_core::paths::Paths::at(dir.path());
        paths.ensure().unwrap();
        let socket = format!("hmux-test-acphost-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst));
        let tmux = Tmux::new(&socket, paths.tmux_conf.clone()).unwrap();
        let host = Host::new(tmux.clone(), dir.path().join("acp"), hook);
        Some(Fx { host, tmux, dir })
    }

    /// An adapter that echoes every stdin line.
    fn echo_spec(dir: &Path) -> LaunchSpec {
        use std::os::unix::fs::PermissionsExt;
        let p = dir.join("echo-adapter.sh");
        std::fs::write(&p, "#!/bin/sh\nwhile IFS= read -r l; do printf '%s\\n' \"$l\"; done\n").unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        LaunchSpec { program: p, cwd: dir.to_path_buf(), env: vec![("PATH".into(), "/usr/bin:/bin".into())] }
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
        assert_eq!(lines(&mut again, 3), vec![r#"<{"x":1}"#, r#">{"x":1}"#, r#"{"live":true}"#]);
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
            assert!(t.elapsed() < Duration::from_secs(3), "adapter {pid} survived kill");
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
        assert!(f.host.attach("a1").is_some(), "old relay unlinked the new socket");
        drop((first, second));
        f.host.kill("a1");
    }

    #[test]
    fn adapter_gets_exactly_the_spec_env_and_the_env_file_is_consumed() {
        let Some(f) = fx() else { return };
        use std::os::unix::fs::PermissionsExt;
        let p = f.dir.path().join("env-adapter.sh");
        std::fs::write(&p, "#!/bin/sh\nprintf 'VAR=%s\\nTMUX=%s\\nTERM_PROGRAM=%s\\nPANE=%s\\nEND\\n' \"$HMUX_TEST_VAR\" \"${TMUX-unset}\" \"${TERM_PROGRAM-unset}\" \"${TMUX_PANE-unset}\"\nexec cat\n").unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        let spec = LaunchSpec {
            program: p,
            cwd: f.dir.path().to_path_buf(),
            env: vec![("PATH".into(), "/usr/bin:/bin".into()), ("HMUX_TEST_VAR".into(), "yes".into())],
        };
        let mut sp = f.host.launch("a1", &spec, f.dir.path()).unwrap();
        assert!(!f.host.dir("a1").join("env").exists());
        let mut got = Vec::new();
        // One reader throughout: a fresh BufReader per line would drop what
        // the previous one buffered.
        let mut r = BufReader::new(&mut sp.stdout);
        loop {
            let mut l = String::new();
            assert!(r.read_line(&mut l).unwrap() > 0, "stream ended before END: {got:?}");
            let l = l.trim_end().to_string();
            if l == ">END" {
                break;
            }
            if l != r#"{"live":true}"# {
                got.push(l);
            }
        }
        assert_eq!(got, vec![">VAR=yes", ">TMUX=unset", ">TERM_PROGRAM=unset", ">PANE=unset"]);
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
