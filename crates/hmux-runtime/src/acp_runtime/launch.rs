//! Where the ACP adapter is, where the user's Claude Code is, and the
//! environment the adapter runs with.
//!
//! The adapter (`claude-agent-acp`, Apache-2.0) ships inside the app as a
//! sidecar next to the hmux executable. Its own copy of `claude` is not
//! shipped (Claude Code is proprietary): the adapter runs the user's
//! installed Claude Code through `CLAUDE_CODE_EXECUTABLE`, so it also uses
//! the user's own login. hmux never handles that login.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use hmux_core::flavor::Flavor;

/// The adapter's file name next to the hmux executable.
pub const ADAPTER_NAME: &str = "claude-agent-acp";

/// Dev and QA builds only: run this adapter instead of the bundled one.
pub const ADAPTER_OVERRIDE_ENV: &str = "HMUX_ACP_ADAPTER";

/// Why a Claude tab cannot start its adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchError {
    /// The bundled adapter is not where it should be.
    AdapterMissing(PathBuf),
    /// No Claude Code install was found.
    ClaudeNotInstalled,
    /// No `cursor-agent` install was found.
    CursorNotInstalled,
    /// No `codex` install new enough for the adapter was found.
    CodexNotInstalled,
    /// No `grok` install was found.
    GrokNotInstalled,
}

impl std::fmt::Display for LaunchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LaunchError::AdapterMissing(p) => {
                write!(f, "the agent adapter is missing: {}", p.display())
            }
            LaunchError::ClaudeNotInstalled => write!(f, "Claude Code isn't installed"),
            LaunchError::CursorNotInstalled => write!(f, "cursor-agent isn't installed"),
            LaunchError::CodexNotInstalled => write!(f, "no recent enough Codex is installed"),
            LaunchError::GrokNotInstalled => write!(f, "Grok Build isn't installed"),
        }
    }
}

impl std::error::Error for LaunchError {}

/// What [`adapter_spec`] needs to know about the machine.
pub struct LaunchInputs<'a> {
    /// Directory of the hmux executable (the bundled adapter is there).
    pub exe_dir: &'a Path,
    /// [`dev_override_for`]'s answer.
    pub dev_override: Option<&'a Path>,
    /// The project folder the session works in.
    pub cwd: &'a Path,
    /// hmux's own environment.
    pub base_env: Vec<(OsString, OsString)>,
    /// The user's login-shell `PATH` (GUI apps start with a minimal one).
    pub path_env: Option<&'a OsStr>,
    pub home: Option<&'a Path>,
}

/// How to start the adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchSpec {
    pub program: PathBuf,
    /// Arguments after the program (`["acp"]` for cursor-agent).
    pub args: Vec<OsString>,
    pub cwd: PathBuf,
    /// The complete environment (the child gets nothing else).
    pub env: Vec<(OsString, OsString)>,
}

impl LaunchSpec {
    pub fn command(&self) -> std::process::Command {
        let mut c = std::process::Command::new(&self.program);
        c.args(&self.args)
            .current_dir(&self.cwd)
            .env_clear()
            .envs(self.env.iter().map(|(k, v)| (k, v)));
        c
    }
}

/// `env` without anything that would tie the adapter to hmux, tmux or a
/// parent Claude session: keys starting `CLAUDE`, `ANTHROPIC`, `HMUX_`,
/// `TMUX`.
pub fn scrub_env(
    vars: impl IntoIterator<Item = (OsString, OsString)>,
) -> Vec<(OsString, OsString)> {
    vars.into_iter()
        .filter(|(k, _)| {
            let k = k.to_string_lossy();
            !["CLAUDE", "ANTHROPIC", "HMUX_", "TMUX"]
                .iter()
                .any(|p| k.starts_with(p))
        })
        .collect()
}

pub(super) fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// The user's installed Claude Code: the first `claude` on `path_env`, then
/// `~/.local/bin/claude`, then `~/.claude/local/claude`.
pub fn find_claude(path_env: Option<&OsStr>, home: Option<&Path>) -> Option<PathBuf> {
    let on_path = path_env
        .into_iter()
        .flat_map(std::env::split_paths)
        .map(|d| d.join("claude"));
    let in_home = home
        .into_iter()
        .flat_map(|h| [h.join(".local/bin/claude"), h.join(".claude/local/claude")]);
    on_path.chain(in_home).find(|p| is_executable(p))
}

/// The adapter override from [`ADAPTER_OVERRIDE_ENV`], honoured in Dev and
/// QA builds only.
pub fn dev_override_for(flavor: Flavor, value: Option<OsString>) -> Option<PathBuf> {
    if flavor == Flavor::Prod {
        return None;
    }
    value.filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// The adapter to run, in `cwd`, with a scrubbed environment plus the login
/// `PATH` and `CLAUDE_CODE_EXECUTABLE`.
pub fn adapter_spec(i: &LaunchInputs<'_>) -> Result<LaunchSpec, LaunchError> {
    let program = match i.dev_override {
        Some(p) => p.to_path_buf(),
        None => i.exe_dir.join(ADAPTER_NAME),
    };
    if !is_executable(&program) {
        return Err(LaunchError::AdapterMissing(program));
    }
    let claude = find_claude(i.path_env, i.home).ok_or(LaunchError::ClaudeNotInstalled)?;
    let mut env: Vec<_> = scrub_env(i.base_env.iter().cloned())
        .into_iter()
        .filter(|(k, _)| k != "PATH")
        .collect();
    if let Some(p) = i.path_env {
        env.push(("PATH".into(), p.to_os_string()));
    }
    env.push(("CLAUDE_CODE_EXECUTABLE".into(), claude.into_os_string()));
    // At a usage limit Claude Code waits for the reset inside the turn instead
    // of failing it, and looks every 10 minutes whether it was lifted early.
    env.push(("CLAUDE_CODE_RETRY_WATCHDOG".into(), "1".into()));
    env.push((
        "CLAUDE_CODE_RETRY_WATCHDOG_USAGE_LIMIT_RECHECK_MS".into(),
        "600000".into(),
    ));
    Ok(LaunchSpec {
        program,
        args: vec![],
        cwd: i.cwd.to_path_buf(),
        env,
    })
}

/// `hmux-hook acp-bridge`, standing in for the adapter of a tab whose Claude
/// runs on the app's Mac; `dir` is the tab's folder, where it listens.
pub fn bridge_spec(hook: &Path, dir: &Path, cwd: &Path) -> LaunchSpec {
    LaunchSpec {
        program: hook.to_path_buf(),
        args: vec!["acp-bridge".into(), "--dir".into(), dir.into()],
        cwd: cwd.to_path_buf(),
        env: scrub_env(std::env::vars_os()),
    }
}

/// The user's installed `cursor-agent`: the first on `path_env`, then
/// `~/.local/bin/cursor-agent`. Never `agent`: that name belongs to other
/// tools. Nor the `cursor-agent` that Grok Build's installer links to itself.
pub fn find_cursor_agent(path_env: Option<&OsStr>, home: Option<&Path>) -> Option<PathBuf> {
    let on_path = path_env
        .into_iter()
        .flat_map(std::env::split_paths)
        .map(|d| d.join("cursor-agent"));
    let in_home = home.into_iter().map(|h| h.join(".local/bin/cursor-agent"));
    let is_grok = |p: &Path| {
        let real = std::fs::canonicalize(p).unwrap_or_default();
        real.components().any(|c| c.as_os_str() == ".grok")
    };
    on_path
        .chain(in_home)
        .find(|p| is_executable(p) && !is_grok(p))
}

/// An agent's own command line `program` in `cwd`, with a scrubbed environment
/// plus the login `PATH`.
pub(crate) fn cli_spec(
    program: PathBuf,
    args: &[&str],
    cwd: &Path,
    base_env: Vec<(OsString, OsString)>,
    path_env: Option<&OsStr>,
) -> LaunchSpec {
    let mut env: Vec<_> = scrub_env(base_env)
        .into_iter()
        .filter(|(k, _)| k != "PATH")
        .collect();
    if let Some(p) = path_env {
        env.push(("PATH".into(), p.to_os_string()));
    }
    LaunchSpec {
        program,
        args: args.iter().map(OsString::from).collect(),
        cwd: cwd.to_path_buf(),
        env,
    }
}

/// `cursor-agent acp` in `cwd`, with a scrubbed environment plus the login
/// `PATH`. The user's own Cursor login is used; hmux never handles it.
pub fn cursor_spec(
    cwd: &Path,
    base_env: Vec<(OsString, OsString)>,
    path_env: Option<&OsStr>,
    home: Option<&Path>,
) -> Result<LaunchSpec, LaunchError> {
    let program = find_cursor_agent(path_env, home).ok_or(LaunchError::CursorNotInstalled)?;
    Ok(cli_spec(program, &["acp"], cwd, base_env, path_env))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
        pairs
            .iter()
            .map(|(k, v)| (OsString::from(k), OsString::from(v)))
            .collect()
    }

    fn keys(v: &[(OsString, OsString)]) -> Vec<String> {
        v.iter()
            .map(|(k, _)| k.to_string_lossy().into_owned())
            .collect()
    }

    fn exe(dir: &Path, name: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let p = dir.join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    #[test]
    fn scrub_env_drops_claude_anthropic_hmux_tmux() {
        let kept = scrub_env(env(&[
            ("PATH", "/bin"),
            ("HOME", "/Users/x"),
            ("LANG", "en_GB.UTF-8"),
            ("CLAUDE_CODE_SESSION_ID", "s"),
            ("CLAUDECODE", "1"),
            ("ANTHROPIC_API_KEY", "k"),
            ("HMUX_AGENT_ID", "a"),
            ("TMUX", "/tmp/t"),
            ("TMUX_PANE", "%0"),
        ]));
        assert_eq!(keys(&kept), ["PATH", "HOME", "LANG"]);
    }

    #[test]
    fn find_claude_prefers_path_then_local_bin() {
        let d = tempfile::tempdir().unwrap();
        let on_path = exe(&d.path().join("p"), "claude");
        let home = d.path().join("home");
        let local = exe(&home, ".local/bin/claude");
        let path = OsString::from(format!("/nonexistent:{}", d.path().join("p").display()));
        assert_eq!(find_claude(Some(&path), Some(&home)), Some(on_path));
        assert_eq!(
            find_claude(Some(OsStr::new("/nonexistent")), Some(&home)),
            Some(local.clone())
        );
        std::fs::remove_file(&local).unwrap();
        let old = exe(&home, ".claude/local/claude");
        assert_eq!(find_claude(None, Some(&home)), Some(old));
    }

    #[test]
    fn no_claude_is_claude_not_installed() {
        let d = tempfile::tempdir().unwrap();
        let adapter = exe(d.path(), ADAPTER_NAME);
        let r = adapter_spec(&LaunchInputs {
            exe_dir: d.path(),
            dev_override: None,
            cwd: d.path(),
            base_env: env(&[("HOME", "/nowhere")]),
            path_env: Some(OsStr::new("/nonexistent")),
            home: Some(Path::new("/nowhere")),
        });
        assert_eq!(r.unwrap_err(), LaunchError::ClaudeNotInstalled);
        let _ = adapter;
    }

    #[test]
    fn adapter_command_uses_bundle_and_cwd() {
        let d = tempfile::tempdir().unwrap();
        let adapter = exe(d.path(), ADAPTER_NAME);
        let claude = exe(&d.path().join("bin"), "claude");
        let proj = d.path().join("proj");
        let path = d.path().join("bin").into_os_string();
        let spec = adapter_spec(&LaunchInputs {
            exe_dir: d.path(),
            dev_override: None,
            cwd: &proj,
            base_env: env(&[("HOME", "/Users/x"), ("HMUX_AGENT_ID", "a")]),
            path_env: Some(&path),
            home: None,
        })
        .unwrap();
        assert_eq!(spec.program, adapter);
        assert_eq!(spec.cwd, proj);
        assert!(!keys(&spec.env).contains(&"HMUX_AGENT_ID".to_string()));
        let get = |k: &str| {
            spec.env
                .iter()
                .find(|(kk, _)| kk == k)
                .map(|(_, v)| v.clone())
        };
        assert_eq!(
            get("CLAUDE_CODE_EXECUTABLE"),
            Some(claude.into_os_string()),
            "adapter_env_sets_claude_code_executable"
        );
        assert_eq!(
            get("PATH"),
            Some(path),
            "the login PATH the claude was found on"
        );
    }

    #[test]
    fn missing_bundle_is_a_clear_error() {
        let d = tempfile::tempdir().unwrap();
        exe(&d.path().join("bin"), "claude");
        let path = d.path().join("bin").into_os_string();
        let e = adapter_spec(&LaunchInputs {
            exe_dir: &d.path().join("MacOS"),
            dev_override: None,
            cwd: d.path(),
            base_env: vec![],
            path_env: Some(&path),
            home: None,
        })
        .unwrap_err();
        assert_eq!(
            e,
            LaunchError::AdapterMissing(d.path().join("MacOS").join(ADAPTER_NAME))
        );
        assert!(
            e.to_string()
                .contains(&d.path().join("MacOS").display().to_string()),
            "{e}"
        );
    }

    #[test]
    fn dev_override_ignored_in_prod_flavor() {
        let v = Some(OsString::from("/x/claude-agent-acp"));
        assert_eq!(dev_override_for(Flavor::Prod, v.clone()), None);
        assert_eq!(
            dev_override_for(Flavor::Dev, v.clone()),
            Some(PathBuf::from("/x/claude-agent-acp"))
        );
        assert_eq!(
            dev_override_for(Flavor::Qa, v),
            Some(PathBuf::from("/x/claude-agent-acp"))
        );
        assert_eq!(dev_override_for(Flavor::Dev, Some(OsString::new())), None);
    }

    #[test]
    fn dev_override_wins_over_bundle() {
        let d = tempfile::tempdir().unwrap();
        let other = exe(&d.path().join("o"), "adapter");
        exe(&d.path().join("bin"), "claude");
        let path = d.path().join("bin").into_os_string();
        let spec = adapter_spec(&LaunchInputs {
            exe_dir: &d.path().join("MacOS"),
            dev_override: Some(&other),
            cwd: d.path(),
            base_env: vec![],
            path_env: Some(&path),
            home: None,
        })
        .unwrap();
        assert_eq!(spec.program, other);
    }

    #[test]
    fn find_cursor_agent_prefers_path_then_local_bin() {
        let d = tempfile::tempdir().unwrap();
        let on_path = exe(&d.path().join("p"), "cursor-agent");
        let home = d.path().join("home");
        let local = exe(&home, ".local/bin/cursor-agent");
        let path = OsString::from(format!("/nonexistent:{}", d.path().join("p").display()));
        assert_eq!(find_cursor_agent(Some(&path), Some(&home)), Some(on_path));
        assert_eq!(
            find_cursor_agent(Some(OsStr::new("/nonexistent")), Some(&home)),
            Some(local)
        );
    }

    /// Grok Build's installer takes the name when no Cursor has it.
    #[test]
    fn groks_cursor_agent_is_not_cursor() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path().join("home");
        let grok = exe(&home, ".grok/bin/agent-host");
        std::fs::create_dir_all(home.join(".local/bin")).unwrap();
        let link = home.join(".local/bin/cursor-agent");
        std::os::unix::fs::symlink(grok, link).unwrap();
        assert_eq!(find_cursor_agent(None, Some(&home)), None);
    }

    #[test]
    fn agent_binary_is_never_used() {
        let d = tempfile::tempdir().unwrap();
        exe(&d.path().join("p"), "agent");
        let home = d.path().join("home");
        exe(&home, ".local/bin/agent");
        let path = d.path().join("p").into_os_string();
        assert_eq!(find_cursor_agent(Some(&path), Some(&home)), None);
    }

    #[test]
    fn adapter_waits_out_usage_limits() {
        let d = tempfile::tempdir().unwrap();
        exe(d.path(), ADAPTER_NAME);
        exe(&d.path().join("bin"), "claude");
        let path = d.path().join("bin").into_os_string();
        let spec = adapter_spec(&LaunchInputs {
            exe_dir: d.path(),
            dev_override: None,
            cwd: d.path(),
            base_env: env(&[("CLAUDE_CODE_RETRY_WATCHDOG", "0")]),
            path_env: Some(&path),
            home: None,
        })
        .unwrap();
        let all = |k: &str| {
            spec.env
                .iter()
                .filter(|(kk, _)| kk == k)
                .map(|(_, v)| v.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(all("CLAUDE_CODE_RETRY_WATCHDOG"), ["1"]);
        assert_eq!(
            all("CLAUDE_CODE_RETRY_WATCHDOG_USAGE_LIMIT_RECHECK_MS"),
            ["600000"]
        );
    }

    #[test]
    fn cursor_gets_no_watchdog() {
        let d = tempfile::tempdir().unwrap();
        exe(&d.path().join("p"), "cursor-agent");
        let path = d.path().join("p").into_os_string();
        let spec = cursor_spec(
            d.path(),
            env(&[("CLAUDE_CODE_RETRY_WATCHDOG", "1")]),
            Some(&path),
            None,
        )
        .unwrap();
        assert!(!keys(&spec.env)
            .iter()
            .any(|k| k.starts_with("CLAUDE_CODE_RETRY_WATCHDOG")));
    }

    #[test]
    fn no_cursor_is_cursor_not_installed() {
        let r = cursor_spec(
            Path::new("/tmp"),
            env(&[("HOME", "/nowhere")]),
            Some(OsStr::new("/nonexistent")),
            Some(Path::new("/nowhere")),
        );
        assert_eq!(r.unwrap_err(), LaunchError::CursorNotInstalled);
    }

    #[test]
    fn cursor_spec_runs_acp_in_cwd_with_login_path() {
        let d = tempfile::tempdir().unwrap();
        let bin = exe(&d.path().join("p"), "cursor-agent");
        let path = d.path().join("p").into_os_string();
        let spec = cursor_spec(
            d.path(),
            env(&[("PATH", "/usr/bin"), ("HOME", "/h")]),
            Some(&path),
            None,
        )
        .unwrap();
        assert_eq!(spec.program, bin);
        assert_eq!(spec.args, vec![OsString::from("acp")]);
        assert_eq!(spec.cwd, d.path());
        let paths: Vec<_> = spec.env.iter().filter(|(k, _)| k == "PATH").collect();
        assert_eq!(paths.len(), 1);
        assert_eq!(paths[0].1, path);
        let cmd = spec.command();
        assert_eq!(cmd.get_args().collect::<Vec<_>>(), ["acp"]);
    }

    #[test]
    fn scrub_env_still_drops_claude_vars_for_cursor() {
        let d = tempfile::tempdir().unwrap();
        exe(&d.path().join("p"), "cursor-agent");
        let path = d.path().join("p").into_os_string();
        let spec = cursor_spec(
            d.path(),
            env(&[
                ("CLAUDECODE", "1"),
                ("ANTHROPIC_API_KEY", "k"),
                ("HMUX_X", "1"),
                ("TMUX", "t"),
                ("LANG", "C"),
            ]),
            Some(&path),
            None,
        )
        .unwrap();
        assert_eq!(keys(&spec.env), ["LANG", "PATH"]);
    }
}
