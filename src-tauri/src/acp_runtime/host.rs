//! Runs each Claude tab's adapter inside its own tmux session, behind the
//! `hmux-hook acp-host` relay, so it outlives the app. The app talks to the
//! relay over `<dir>/host.sock` (see `crates/hmux-hook/src/acp_host.rs`).
//! Session names start `hmc-`, which no terminal-session prefix matches.

use std::ffi::OsString;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use hmux_core::flavor::Flavor;
use hmux_core::paths::MAX_SOCKET_PATH;
use hmux_core::tmux::{SessionSpec, Tmux};

use super::launch::{adapter_spec, dev_override_for, LaunchError, LaunchInputs, LaunchSpec, ADAPTER_OVERRIDE_ENV};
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

    /// Start a fresh host for `agent_id` (replacing any old one).
    pub fn launch(&self, agent_id: &str, spec: &LaunchSpec, cwd: &Path) -> Result<Spawned, LaunchError> {
        let missing = |what: String| LaunchError::AdapterMissing(PathBuf::from(what));
        let name = session_name(agent_id);
        let dir = self.dir(agent_id);
        let _ = self.tmux.kill_session_if_exists(&name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|e| missing(format!("{}: {e}", dir.display())))?;
        let command: Vec<String> = vec![
            self.hook.to_string_lossy().into_owned(),
            "acp-host".into(),
            "--dir".into(),
            dir.to_string_lossy().into_owned(),
            "--".into(),
            spec.program.to_string_lossy().into_owned(),
        ];
        let env = spec
            .env
            .iter()
            .map(|(k, v): &(OsString, OsString)| (k.to_string_lossy().into_owned(), v.to_string_lossy().into_owned()))
            .collect();
        self.tmux
            .new_session(&SessionSpec { name: name.clone(), cwd: cwd.to_path_buf(), env, command })
            .map_err(|e| missing(format!("tmux: {e}")))?;
        let sock = dir.join("host.sock");
        let deadline = Instant::now() + SOCKET_WAIT;
        let stream = loop {
            if let Ok(s) = UnixStream::connect(&sock) {
                break s;
            }
            if Instant::now() >= deadline {
                kill_session(&self.tmux, agent_id);
                return Err(missing(sock.display().to_string()));
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        self.finish(agent_id, stream).ok_or_else(|| {
            kill_session(&self.tmux, agent_id);
            missing(sock.display().to_string())
        })
    }

    /// Reconnect to a running host: its log replays, then goes live.
    pub fn attach(&self, agent_id: &str) -> Option<Spawned> {
        if !self.is_live(agent_id) {
            return None;
        }
        let stream = UnixStream::connect(self.dir(agent_id).join("host.sock")).ok()?;
        self.finish(agent_id, stream)
    }

    /// Say hello, consume the host's hello, and wrap the stream.
    fn finish(&self, agent_id: &str, stream: UnixStream) -> Option<Spawned> {
        stream.set_read_timeout(Some(HELLO_WAIT)).ok()?;
        let mut w = stream.try_clone().ok()?;
        w.write_all(b"{\"hello\":1}\n").ok()?;
        let mut r = stream.try_clone().ok()?;
        let hello = read_line(&mut r)?;
        let v: serde_json::Value = serde_json::from_str(&hello).ok()?;
        v.get("hello")?;
        stream.set_read_timeout(None).ok()?;
        let tmux = self.tmux.clone();
        let agent = agent_id.to_string();
        Some(Spawned {
            stdin: Box::new(w),
            stdout: Box::new(r),
            stderr: Box::new(std::io::empty()),
            kill: Box::new(move || kill_session(&tmux, &agent)),
            persistent: true,
        })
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
        let exe = std::env::current_exe().map_err(|_| LaunchError::AdapterMissing("hmux executable".into()))?;
        let exe_dir = exe.parent().map(Path::to_path_buf).unwrap_or_default();
        let dev = dev_override_for(flavor, std::env::var_os(ADAPTER_OVERRIDE_ENV));
        let path = hmux_core::paths::login_path();
        let home = dirs::home_dir();
        let spec = adapter_spec(&LaunchInputs {
            exe_dir: &exe_dir,
            dev_override: dev.as_deref(),
            cwd,
            base_env: std::env::vars_os().collect(),
            path_env: Some(std::ffi::OsStr::new(&path)),
            home: home.as_deref(),
        })?;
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

    #[test]
    fn kill_ends_the_session() {
        let Some(f) = fx() else { return };
        let spec = echo_spec(f.dir.path());
        let sp = f.host.launch("a1", &spec, f.dir.path()).unwrap();
        assert!(f.host.is_live("a1"));
        f.host.kill("a1");
        assert!(!f.host.is_live("a1"));
        assert!(f.host.attach("a1").is_none());
        drop(sp);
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
