//! tmux manager on the private `agmen` socket.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{anyhow, bail, Context};

use crate::paths::login_path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSpec {
    pub name: String,
    pub cwd: PathBuf,
    pub env: Vec<(String, String)>,
    pub command: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Tmux {
    socket_name: String,
    conf: PathBuf,
    bin: PathBuf,
}

const NOT_FOUND: &str = "tmux not found — install with: brew install tmux";

fn resolve_bin() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = login_path()
        .split(':')
        .filter(|d| !d.is_empty())
        .map(|d| Path::new(d).join("tmux"))
        .collect();
    for fixed in ["/opt/homebrew/bin/tmux", "/usr/local/bin/tmux", "/usr/bin/tmux"] {
        candidates.push(PathBuf::from(fixed));
    }
    candidates.into_iter().find(|p| p.is_file())
}

impl Tmux {
    pub fn new(socket_name: &str, conf: PathBuf) -> anyhow::Result<Tmux> {
        let bin = resolve_bin().ok_or_else(|| anyhow!(NOT_FOUND))?;
        Ok(Tmux { socket_name: socket_name.to_string(), conf, bin })
    }

    fn cmd(&self) -> Command {
        let mut c = Command::new(&self.bin);
        c.arg("-L").arg(&self.socket_name).arg("-f").arg(&self.conf);
        // Never inherit an outer tmux client context.
        c.env_remove("TMUX");
        c
    }

    fn run(&self, args: &[&str]) -> anyhow::Result<std::process::Output> {
        self.cmd()
            .args(args)
            .output()
            .with_context(|| format!("running tmux {}", args.join(" ")))
    }

    pub fn new_session(&self, s: &SessionSpec) -> anyhow::Result<()> {
        // tmux silently falls back to $HOME for a missing -c directory.
        if !s.cwd.is_dir() {
            bail!("workspace directory {} does not exist", s.cwd.display());
        }
        let mut c = self.cmd();
        c.args(["new-session", "-d", "-s", &s.name, "-c"])
            .arg(&s.cwd)
            .args(["-x", "200", "-y", "50"]);
        for (k, v) in &s.env {
            c.arg("-e").arg(format!("{k}={v}"));
        }
        c.arg("--").args(&s.command);
        let out = c.output().context("running tmux new-session")?;
        if !out.status.success() {
            bail!("tmux new-session failed: {}", String::from_utf8_lossy(&out.stderr).trim());
        }
        Ok(())
    }

    pub fn has_session(&self, name: &str) -> anyhow::Result<bool> {
        // `=` forces an exact name match (no prefix matching).
        let out = self.run(&["has-session", "-t", &format!("={name}")])?;
        if out.status.success() {
            return Ok(true);
        }
        let err = String::from_utf8_lossy(&out.stderr);
        if out.status.code() == Some(1)
            && (err.trim().is_empty() || err.contains("can't find session") || is_no_server(&err))
        {
            return Ok(false);
        }
        bail!("tmux has-session failed: {}", err.trim())
    }

    pub fn list_sessions(&self) -> anyhow::Result<Vec<String>> {
        let out = self.run(&["list-sessions", "-F", "#{session_name}"])?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            if is_no_server(&err) {
                return Ok(vec![]);
            }
            bail!("tmux list-sessions failed: {}", err.trim());
        }
        Ok(String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter(|l| !l.is_empty())
            .map(str::to_string)
            .collect())
    }

    /// Sessions with at least one pane whose process is still running.
    /// With `remain-on-exit on` a session whose process exited stays listed
    /// (so the dead pane remains visible) but is not live.
    pub fn live_sessions(&self) -> anyhow::Result<Vec<String>> {
        let out = self.run(&["list-panes", "-a", "-F", "#{pane_dead} #{session_name}"])?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            if is_no_server(&err) {
                return Ok(vec![]);
            }
            bail!("tmux list-panes failed: {}", err.trim());
        }
        let mut live: Vec<String> = Vec::new();
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            if let Some((dead, name)) = line.split_once(' ') {
                if dead == "0" && !live.iter().any(|l| l == name) {
                    live.push(name.to_string());
                }
            }
        }
        Ok(live)
    }

    pub fn kill_session(&self, name: &str) -> anyhow::Result<()> {
        let out = self.run(&["kill-session", "-t", &format!("={name}")])?;
        if !out.status.success() {
            bail!("tmux kill-session failed: {}", String::from_utf8_lossy(&out.stderr).trim());
        }
        Ok(())
    }

    pub fn attach_argv(&self, name: &str) -> Vec<String> {
        vec![
            self.bin.to_string_lossy().into_owned(),
            "-L".into(),
            self.socket_name.clone(),
            "-f".into(),
            self.conf.to_string_lossy().into_owned(),
            "attach-session".into(),
            "-t".into(),
            name.into(),
        ]
    }

    /// Kills the server on this socket. Succeeds if none is running.
    pub fn kill_server(&self) -> anyhow::Result<()> {
        let out = self.run(&["kill-server"])?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            if is_no_server(&err) {
                return Ok(());
            }
            bail!("tmux kill-server failed: {}", err.trim());
        }
        Ok(())
    }
}

fn is_no_server(stderr: &str) -> bool {
    stderr.contains("no server running") || stderr.contains("error connecting")
}

/// `[shell, "-l", "-i", "-c", "exec claude"]` — interactive login shell so
/// PATH entries from `~/.zshrc` (where `claude` often lives) apply.
pub fn agent_command(shell: &str) -> Vec<String> {
    vec![shell.into(), "-l".into(), "-i".into(), "-c".into(), "exec claude".into()]
}
