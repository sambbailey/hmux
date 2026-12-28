//! Data-dir layout and the user's login-shell PATH.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use anyhow::Context;

use crate::flavor::Flavor;

/// An empty file in the data folder of a background server: it opens the app
/// when an agent needs the owner, so `hmux-hook` does not.
pub const SERVER_OWNED: &str = "server-owned";

const TMUX_CONF: &str = include_str!("../assets/hmux.tmux.conf");

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    pub data_dir: PathBuf,
    pub store: PathBuf,
    pub settings: PathBuf,
    pub socket: PathBuf,
    pub spool: PathBuf,
    pub tmux_conf: PathBuf,
    pub event_log: PathBuf,
    /// Latest Claude plan usage (`hmux-hook usage` / the app).
    pub usage: PathBuf,
    /// The user's own Claude Code `statusLine`, saved while hmux's is
    /// installed (restored when it is turned off).
    pub statusline_backup: PathBuf,
}

/// Unix socket paths are limited (`sun_path`, 104 bytes on macOS incl. NUL).
pub const MAX_SOCKET_PATH: usize = 100;

/// `<dir>/hmux.sock`, or — when that is too long for a unix socket — a short,
/// stable path under `/tmp` derived from a hash of `dir`, so a deep data dir
/// can never stop the app from starting. The socket is chmod 0600 on bind.
pub fn socket_path(dir: &Path) -> PathBuf {
    let preferred = dir.join("hmux.sock");
    if preferred.as_os_str().len() <= MAX_SOCKET_PATH {
        return preferred;
    }
    // FNV-1a 64: stable across runs and processes (the hook recomputes nothing —
    // it gets HMUX_SOCKET — but the app must find the same path every launch).
    let mut h: u64 = 0xcbf29ce484222325;
    for b in dir.as_os_str().as_encoded_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x100000001b3);
    }
    PathBuf::from(format!("/tmp/hmux-{h:016x}.sock"))
}

/// The tmux socket (`tmux -L <name>`) agents live on: `HMUX_TMUX_SOCKET`
/// when set and non-blank, else `hmux`. The override lets the e2e script run
/// on a throwaway server instead of the user's live one.
pub fn tmux_socket_name(env: Option<std::ffi::OsString>) -> String {
    tmux_socket_name_for(env, Flavor::Prod)
}

/// [`tmux_socket_name`] with the flavour's default (`hmux` / `hmux-dev`).
pub fn tmux_socket_name_for(env: Option<std::ffi::OsString>, flavor: Flavor) -> String {
    env.and_then(|v| v.into_string().ok())
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| flavor.tmux_socket().into())
}

impl Paths {
    /// `HMUX_DATA_DIR` if set and non-empty, else `dirs::data_dir()/hmux`.
    pub fn from_env() -> anyhow::Result<Paths> {
        Paths::from_env_for(Flavor::Prod)
    }

    /// `HMUX_DATA_DIR` if set and non-empty, else the flavour's dir under
    /// `dirs::data_dir()` (`hmux` / `hmux-dev`).
    pub fn from_env_for(flavor: Flavor) -> anyhow::Result<Paths> {
        Paths::resolve(std::env::var_os("HMUX_DATA_DIR"), dirs::data_dir(), flavor)
    }

    /// [`Paths::from_env_for`] over explicit inputs (testable without the
    /// process env): `over` wins when non-empty, else `<base>/<flavour dir>`.
    pub fn resolve(
        over: Option<std::ffi::OsString>,
        base: Option<PathBuf>,
        flavor: Flavor,
    ) -> anyhow::Result<Paths> {
        if let Some(dir) = over.filter(|d| !d.is_empty()) {
            return Ok(Paths::at(Path::new(&dir)));
        }
        let base = base.context("could not determine the user data directory")?;
        Ok(Paths::at(&base.join(flavor.data_dir_name())))
    }

    pub fn at(dir: &Path) -> Paths {
        Paths {
            data_dir: dir.to_path_buf(),
            store: dir.join("store.json"),
            settings: dir.join("settings.json"),
            socket: socket_path(dir),
            spool: dir.join("spool.jsonl"),
            tmux_conf: dir.join("hmux.tmux.conf"),
            event_log: dir.join("events.log"),
            usage: dir.join("usage.json"),
            statusline_backup: dir.join("statusline-backup.json"),
        }
    }

    /// Creates the data dir and (always) rewrites the bundled tmux config.
    pub fn ensure(&self) -> anyhow::Result<()> {
        std::fs::create_dir_all(&self.data_dir)
            .with_context(|| format!("creating {}", self.data_dir.display()))?;
        let conf = format!("{TMUX_CONF}{}", crate::tmux::guard_conf(&self.event_log));
        std::fs::write(&self.tmux_conf, conf)
            .with_context(|| format!("writing {}", self.tmux_conf.display()))?;
        Ok(())
    }
}

const LOGIN_PATH_TIMEOUT: Duration = Duration::from_secs(3);
/// Marks where `$PATH` starts so rc-file chatter on stdout is ignored.
const MARKER: &str = "__HMUX_PATH__=";
/// Marks where `$PATH` ends, so we can stop reading as soon as it arrives
/// (a background process started by a profile may hold stdout open forever).
const END_MARKER: &str = "__HMUX_END__";

/// The user's interactive login-shell `PATH` (apps launched from Finder only
/// get `/usr/bin:/bin:/usr/sbin:/sbin`). Interactive so entries added in
/// `~/.zshrc` (e.g. `~/.local/bin` for `claude`) are included. Computed once
/// per process; bounded by a 3 s timeout.
pub fn login_path() -> String {
    static CACHE: OnceLock<String> = OnceLock::new();
    CACHE
        .get_or_init(|| {
            let shell = std::env::var("SHELL")
                .ok()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "/bin/zsh".to_string());
            query_login_path_with(&shell, &[], LOGIN_PATH_TIMEOUT).unwrap_or_else(fallback_path)
        })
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

/// Extract the PATH between the last [`MARKER`] and the following [`END_MARKER`].
fn parse_marked(out: &str) -> Option<String> {
    let (_, rest) = out.rsplit_once(MARKER)?;
    let (path, _) = rest.split_once(END_MARKER)?;
    let path = path.trim();
    (!path.is_empty()).then(|| path.to_string())
}

/// Run `<shell> -l -i -c 'printf <marker>$PATH<end>'` and return the PATH.
/// Returns as soon as the end marker is read; never waits longer than
/// `timeout` (the shell is killed, the stdout reader abandoned).
fn query_login_path_with(
    shell: &str,
    envs: &[(&str, &std::ffi::OsStr)],
    timeout: Duration,
) -> Option<String> {
    let mut cmd = Command::new(shell);
    cmd.arg("-l")
        .arg("-i")
        .arg("-c")
        .arg(format!("printf '{MARKER}%s{END_MARKER}' \"$PATH\""))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    for (k, v) in envs {
        cmd.env(k, v);
    }
    let mut child = cmd.spawn().ok()?;

    // Read stdout on a thread; it reports the PATH as soon as the end marker
    // shows up (or whatever it has at EOF).
    let mut stdout = child.stdout.take()?;
    let (tx, rx) = std::sync::mpsc::channel::<Option<String>>();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            match stdout.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    buf.extend_from_slice(&chunk[..n]);
                    if let Some(p) = parse_marked(&String::from_utf8_lossy(&buf)) {
                        let _ = tx.send(Some(p));
                        return;
                    }
                }
            }
        }
        let _ = tx.send(parse_marked(&String::from_utf8_lossy(&buf)));
    });

    let deadline = Instant::now() + timeout;
    let got = rx
        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .ok()
        .flatten();
    // Reap the shell: done already in the normal case; killed otherwise.
    if !matches!(child.try_wait(), Ok(Some(_))) {
        let _ = child.kill();
        let _ = child.wait();
    }
    got
}

#[cfg(test)]
mod tests {
    #[test]
    fn tmux_socket_defaults_to_hmux() {
        assert_eq!(super::tmux_socket_name(None), "hmux");
        assert_eq!(super::tmux_socket_name(Some("".into())), "hmux");
        assert_eq!(super::tmux_socket_name(Some("  ".into())), "hmux");
        assert_eq!(
            super::tmux_socket_name(Some("hmux-e2e-42".into())),
            "hmux-e2e-42"
        );
    }

    #[test]
    fn tmux_socket_per_flavour() {
        use crate::flavor::Flavor;
        assert_eq!(super::tmux_socket_name_for(None, Flavor::Prod), "hmux");
        assert_eq!(super::tmux_socket_name_for(None, Flavor::Dev), "hmux-dev");
        assert_eq!(
            super::tmux_socket_name_for(Some(" ".into()), Flavor::Dev),
            "hmux-dev"
        );
        // The e2e override still wins in either flavour.
        assert_eq!(
            super::tmux_socket_name_for(Some("hmux-e2e-1".into()), Flavor::Dev),
            "hmux-e2e-1"
        );
    }

    #[test]
    fn data_dir_per_flavour() {
        use crate::flavor::Flavor;
        let base = Some(PathBuf::from("/Users/u/Library/Application Support"));
        let prod = Paths::resolve(None, base.clone(), Flavor::Prod).unwrap();
        assert_eq!(
            prod.data_dir,
            PathBuf::from("/Users/u/Library/Application Support/hmux")
        );
        let dev = Paths::resolve(None, base.clone(), Flavor::Dev).unwrap();
        assert_eq!(
            dev.data_dir,
            PathBuf::from("/Users/u/Library/Application Support/hmux-dev")
        );
        assert_ne!(prod.socket, dev.socket);
        assert_ne!(prod.spool, dev.spool);
        // An empty override is ignored; a real one wins in either flavour.
        let dev = Paths::resolve(Some("".into()), base.clone(), Flavor::Dev).unwrap();
        assert!(dev.data_dir.ends_with("hmux-dev"));
        let o = Paths::resolve(Some("/tmp/x".into()), base, Flavor::Dev).unwrap();
        assert_eq!(o.data_dir, PathBuf::from("/tmp/x"));
        assert!(Paths::resolve(None, None, Flavor::Dev).is_err());
    }

    use super::*;

    #[test]
    fn at_layout() {
        let p = Paths::at(Path::new("/x"));
        assert_eq!(p.data_dir, PathBuf::from("/x"));
        assert_eq!(p.socket, PathBuf::from("/x/hmux.sock"));
        assert_eq!(p.spool, PathBuf::from("/x/spool.jsonl"));
        assert_eq!(p.store, PathBuf::from("/x/store.json"));
        assert_eq!(p.settings, PathBuf::from("/x/settings.json"));
        assert_eq!(p.tmux_conf, PathBuf::from("/x/hmux.tmux.conf"));
        assert_eq!(p.event_log, PathBuf::from("/x/events.log"));
        assert_eq!(p.usage, PathBuf::from("/x/usage.json"));
        assert_eq!(
            p.statusline_backup,
            PathBuf::from("/x/statusline-backup.json")
        );
    }

    #[test]
    fn long_data_dir_gets_short_stable_socket() {
        let deep = PathBuf::from(format!("/private/tmp/{}/data", "d".repeat(120)));
        let a = Paths::at(&deep).socket;
        assert!(a.as_os_str().len() <= MAX_SOCKET_PATH, "{}", a.display());
        assert!(a.starts_with("/tmp"), "{}", a.display());
        assert_eq!(a, Paths::at(&deep).socket, "stable across calls");
        let other = PathBuf::from(format!("/private/tmp/{}/data", "e".repeat(120)));
        assert_ne!(
            a,
            Paths::at(&other).socket,
            "distinct dirs → distinct sockets"
        );
    }

    #[test]
    fn from_env_honours_override() {
        let tmp = tempfile::tempdir().unwrap();
        // Only this test touches HMUX_DATA_DIR.
        std::env::set_var("HMUX_DATA_DIR", tmp.path());
        let p = Paths::from_env().unwrap();
        std::env::remove_var("HMUX_DATA_DIR");
        assert_eq!(p.data_dir, tmp.path());
        assert_eq!(p.socket, tmp.path().join("hmux.sock"));
    }

    #[test]
    fn ensure_writes_conf() {
        let tmp = tempfile::tempdir().unwrap();
        let p = Paths::at(&tmp.path().join("nested").join("hmux"));
        p.ensure().unwrap();
        assert!(p.data_dir.is_dir());
        let conf = std::fs::read_to_string(&p.tmux_conf).unwrap();
        assert!(conf.contains("remain-on-exit on"));
        assert!(conf.contains("exit-empty off"));
        assert!(conf.contains("kill-server=run-shell"));
        // Always overwritten so config updates ship.
        std::fs::write(&p.tmux_conf, "stale").unwrap();
        p.ensure().unwrap();
        assert!(std::fs::read_to_string(&p.tmux_conf)
            .unwrap()
            .contains("remain-on-exit on"));
    }

    #[test]
    fn conf_sends_copies_to_the_system_clipboard() {
        // Mouse selections reach the macOS clipboard only via OSC 52: tmux
        // must have the mouse, forward copies (set-clipboard) and know the
        // outer terminal accepts them (clipboard feature).
        let lines: Vec<&str> = TMUX_CONF.lines().map(str::trim).collect();
        assert!(lines.contains(&"set -g mouse on"));
        assert!(lines.contains(&"set -g set-clipboard on"));
        assert!(lines.contains(&r#"set -as terminal-features ",xterm-256color:clipboard""#));
        // Keep tmux's copy-and-cancel mouse bindings (drag-release, double
        // and triple click): overriding them could leave panes in copy mode.
        assert!(!lines
            .iter()
            .any(|l| !l.starts_with('#') && l.contains("Click1Pane")));
        assert!(!lines
            .iter()
            .any(|l| !l.starts_with('#') && l.contains("MouseDragEnd1Pane")));
    }

    #[test]
    fn conf_passes_hyperlinks_through() {
        // Claude Code's OSC 8 links reach the hmux pane (which opens them on ⌘-click)
        // only if tmux knows the outer terminal takes them.
        let lines: Vec<&str> = TMUX_CONF.lines().map(str::trim).collect();
        assert!(lines.contains(&r#"set -as terminal-features ",xterm-256color:hyperlinks""#));
    }

    #[test]
    fn login_path_includes_interactive_rc_entries() {
        // PATH entries added only in ~/.zshrc (e.g. ~/.local/bin for claude)
        // must be found; a non-interactive login shell skips .zshrc.
        if !Path::new("/bin/zsh").is_file() {
            return;
        }
        let zdot = tempfile::tempdir().unwrap();
        std::fs::write(
            zdot.path().join(".zshrc"),
            "export PATH=\"/qa/zshrc/bin:$PATH\"\necho rc chatter\n",
        )
        .unwrap();
        let path = query_login_path_with(
            "/bin/zsh",
            &[("ZDOTDIR", zdot.path().as_os_str())],
            LOGIN_PATH_TIMEOUT,
        )
        .expect("login path");
        assert!(
            path.split(':').any(|d| d == "/qa/zshrc/bin"),
            "PATH was: {path}"
        );
    }

    #[test]
    fn login_path_not_blocked_by_background_child() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let sh = dir.path().join("fakeshell.sh");
        std::fs::write(
            &sh,
            "#!/bin/sh\nsleep 20 &\nprintf '__HMUX_PATH__=/fake/bin__HMUX_END__'\n",
        )
        .unwrap();
        std::fs::set_permissions(&sh, std::fs::Permissions::from_mode(0o755)).unwrap();
        let start = Instant::now();
        let got = query_login_path_with(sh.to_str().unwrap(), &[], LOGIN_PATH_TIMEOUT);
        assert!(
            start.elapsed() < Duration::from_secs(4),
            "took {:?}",
            start.elapsed()
        );
        assert_eq!(got.as_deref(), Some("/fake/bin"));
    }

    #[test]
    fn login_path_times_out_on_hung_shell() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let sh = dir.path().join("hang.sh");
        std::fs::write(&sh, "#!/bin/sh\nsleep 20\n").unwrap();
        std::fs::set_permissions(&sh, std::fs::Permissions::from_mode(0o755)).unwrap();
        let start = Instant::now();
        let got = query_login_path_with(sh.to_str().unwrap(), &[], Duration::from_millis(500));
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "took {:?}",
            start.elapsed()
        );
        assert_eq!(got, None);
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
