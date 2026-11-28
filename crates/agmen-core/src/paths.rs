//! Data-dir layout and the user's login-shell PATH.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use anyhow::Context;

const TMUX_CONF: &str = include_str!("../assets/agmen.tmux.conf");

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    pub data_dir: PathBuf,
    pub store: PathBuf,
    pub socket: PathBuf,
    pub spool: PathBuf,
    pub tmux_conf: PathBuf,
    pub event_log: PathBuf,
}

impl Paths {
    /// `AGMEN_DATA_DIR` if set and non-empty, else `dirs::data_dir()/Agmen`.
    pub fn from_env() -> anyhow::Result<Paths> {
        if let Some(dir) = std::env::var_os("AGMEN_DATA_DIR").filter(|d| !d.is_empty()) {
            return Ok(Paths::at(Path::new(&dir)));
        }
        let base = dirs::data_dir().context("could not determine the user data directory")?;
        Ok(Paths::at(&base.join("Agmen")))
    }

    pub fn at(dir: &Path) -> Paths {
        Paths {
            data_dir: dir.to_path_buf(),
            store: dir.join("store.json"),
            socket: dir.join("agmen.sock"),
            spool: dir.join("spool.jsonl"),
            tmux_conf: dir.join("agmen.tmux.conf"),
            event_log: dir.join("events.log"),
        }
    }

    /// Creates the data dir and (always) rewrites the bundled tmux config.
    pub fn ensure(&self) -> anyhow::Result<()> {
        std::fs::create_dir_all(&self.data_dir)
            .with_context(|| format!("creating {}", self.data_dir.display()))?;
        std::fs::write(&self.tmux_conf, TMUX_CONF)
            .with_context(|| format!("writing {}", self.tmux_conf.display()))?;
        Ok(())
    }
}

const LOGIN_PATH_TIMEOUT: Duration = Duration::from_secs(3);
/// Marks where `$PATH` starts so rc-file chatter on stdout is ignored.
const MARKER: &str = "__AGMEN_PATH__=";

/// The user's login-shell `PATH` (apps launched from Finder only get
/// `/usr/bin:/bin:/usr/sbin:/sbin`). Computed once per process.
pub fn login_path() -> String {
    static CACHE: OnceLock<String> = OnceLock::new();
    CACHE
        .get_or_init(|| query_login_path().unwrap_or_else(fallback_path))
        .clone()
}

fn fallback_path() -> String {
    let current = std::env::var("PATH").unwrap_or_default();
    if current.is_empty() {
        "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin".to_string()
    } else {
        format!("/opt/homebrew/bin:/usr/local/bin:{current}")
    }
}

fn query_login_path() -> Option<String> {
    let shell = std::env::var("SHELL")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/bin/zsh".to_string());
    let mut child = Command::new(&shell)
        .arg("-l")
        .arg("-c")
        .arg(format!("printf '{MARKER}%s' \"$PATH\""))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;

    // Read stdout on a thread so a chatty shell can't block on a full pipe.
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut out = String::new();
        let _ = stdout.read_to_string(&mut out);
        out
    });

    let deadline = Instant::now() + LOGIN_PATH_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    if !status.success() {
        return None;
    }
    let out = reader.join().ok()?;
    let path = out.rsplit_once(MARKER)?.1.trim();
    (!path.is_empty()).then(|| path.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn at_layout() {
        let p = Paths::at(Path::new("/x"));
        assert_eq!(p.data_dir, PathBuf::from("/x"));
        assert_eq!(p.socket, PathBuf::from("/x/agmen.sock"));
        assert_eq!(p.spool, PathBuf::from("/x/spool.jsonl"));
        assert_eq!(p.store, PathBuf::from("/x/store.json"));
        assert_eq!(p.tmux_conf, PathBuf::from("/x/agmen.tmux.conf"));
        assert_eq!(p.event_log, PathBuf::from("/x/events.log"));
    }

    #[test]
    fn from_env_honours_override() {
        let tmp = tempfile::tempdir().unwrap();
        // Only this test touches AGMEN_DATA_DIR.
        std::env::set_var("AGMEN_DATA_DIR", tmp.path());
        let p = Paths::from_env().unwrap();
        std::env::remove_var("AGMEN_DATA_DIR");
        assert_eq!(p.data_dir, tmp.path());
        assert_eq!(p.socket, tmp.path().join("agmen.sock"));
    }

    #[test]
    fn ensure_writes_conf() {
        let tmp = tempfile::tempdir().unwrap();
        let p = Paths::at(&tmp.path().join("nested").join("Agmen"));
        p.ensure().unwrap();
        assert!(p.data_dir.is_dir());
        let conf = std::fs::read_to_string(&p.tmux_conf).unwrap();
        assert!(conf.contains("remain-on-exit on"));
        // Always overwritten so config updates ship.
        std::fs::write(&p.tmux_conf, "stale").unwrap();
        p.ensure().unwrap();
        assert!(std::fs::read_to_string(&p.tmux_conf).unwrap().contains("remain-on-exit on"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn login_path_contains_homebrew() {
        let path = login_path();
        assert!(path.contains("/opt/homebrew/bin"), "login PATH was: {path}");
        // Cached: same value on second call.
        assert_eq!(login_path(), path);
    }
}
