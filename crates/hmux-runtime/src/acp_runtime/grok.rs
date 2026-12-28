//! Grok Build tabs: the user's own `grok`, which speaks ACP itself
//! (`grok agent stdio`). hmux never handles the login: it belongs to `grok`.
//!
//! It differs from the other agents in three ways: a session needs an
//! `authenticate` call first, what runs without asking is a session `_meta`
//! flag rather than a mode, and context use comes as a token count beside
//! each update.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{json, Value};

use super::cursor_auth::AuthStatus;
use super::cursor_models::{parse, CursorModel};
use super::launch::{cli_spec, is_executable, LaunchError, LaunchSpec};
use super::model_probe::{self, ModelsError};

/// The user's `grok`: where xAI's installer puts it, then the first on
/// `path_env`, then `~/.local/bin`. The installer's own comes first because
/// other tools are called `grok` too.
pub fn find(path_env: Option<&OsStr>, home: Option<&Path>) -> Option<PathBuf> {
    let installed = home.map(|h| h.join(".grok/bin/grok"));
    let on_path = path_env
        .into_iter()
        .flat_map(std::env::split_paths)
        .map(|d| d.join("grok"));
    let in_home = home.map(|h| h.join(".local/bin/grok"));
    installed
        .into_iter()
        .chain(on_path)
        .chain(in_home)
        .find(|p| is_executable(p))
}

/// `grok agent stdio` in `cwd`: a process of its own (`--no-leader`), so that
/// closing the tab ends it.
pub fn spec(
    cwd: &Path,
    base_env: Vec<(OsString, OsString)>,
    path_env: Option<&OsStr>,
    home: Option<&Path>,
) -> Result<LaunchSpec, LaunchError> {
    let bin = find(path_env, home).ok_or(LaunchError::GrokNotInstalled)?;
    let args = ["--no-auto-update", "agent", "--no-leader", "stdio"];
    Ok(cli_spec(bin, &args, cwd, base_env, path_env))
}

/// The login to name in `authenticate`, from an `initialize` result; `None`
/// when logged out, and for agents that need no such call. Never an
/// interactive one: that would open a browser.
pub(super) fn auth_method(init: &Value) -> Option<&str> {
    init.pointer("/_meta/defaultAuthMethodId")?.as_str()
}

/// The `_meta` of a session in the saved mode (one of `GROK_MODES`).
pub(super) fn session_meta(mode: &str) -> Value {
    json!({"autoMode": mode == "auto", "yoloMode": mode == "always-approve"})
}

/// Each model's context window in tokens, from a session's result.
pub(super) fn windows(result: &Value) -> HashMap<String, f64> {
    result["models"]["availableModels"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| {
            let size = m.pointer("/_meta/totalContextTokens")?.as_f64()?;
            Some((m["modelId"].as_str()?.to_string(), size))
        })
        .collect()
}

fn parse_whoami(text: &str) -> AuthStatus {
    let text = text.trim().to_ascii_lowercase();
    if text.is_empty() || text.contains("not logged in") || text.contains("not authenticated") {
        AuthStatus::LoggedOut
    } else {
        AuthStatus::LoggedIn
    }
}

/// Whether `grok` is logged in, from `grok whoami`. `Err` when it isn't
/// installed or won't run.
pub fn auth_status(path_env: Option<&OsStr>, home: Option<&Path>) -> Result<AuthStatus, String> {
    let bin = find(path_env, home).ok_or("Grok Build isn't installed")?;
    let mut cmd = Command::new(bin);
    cmd.args(["--no-auto-update", "whoami"])
        .stdin(Stdio::null());
    if let Some(p) = path_env {
        cmd.env("PATH", p);
    }
    let out = cmd.output().map_err(|e| format!("grok whoami: {e}"))?;
    if !out.status.success() {
        return Ok(AuthStatus::LoggedOut);
    }
    Ok(parse_whoami(&String::from_utf8_lossy(&out.stdout)))
}

/// The models a new Grok session offers, read from a throwaway session.
pub fn models(
    path_env: Option<&OsStr>,
    home: Option<&Path>,
) -> Result<Vec<CursorModel>, ModelsError> {
    let spec = spec(
        &std::env::temp_dir(),
        std::env::vars_os().collect(),
        path_env,
        home,
    )
    .map_err(|_| ModelsError::NotInstalled)?;
    let mut models = parse(&model_probe::new_session(spec.command())?);
    // Grok's own Auto row: hmux's "Auto" already stands for it.
    models.retain(|m| m.id != "default");
    if models.is_empty() {
        Err(ModelsError::Failed)
    } else {
        Ok(models)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exe(p: &Path) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn find_prefers_the_installers_grok_over_another_on_the_path() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path().join("home");
        let other = d.path().join("bin/grok");
        let path = d.path().join("bin").into_os_string();
        let look = || find(Some(&path), Some(&home));
        assert_eq!(look(), None);
        exe(&home.join(".local/bin/grok"));
        assert_eq!(look(), Some(home.join(".local/bin/grok")));
        exe(&other);
        assert_eq!(look(), Some(other));
        exe(&home.join(".grok/bin/grok"));
        assert_eq!(look(), Some(home.join(".grok/bin/grok")));
    }

    #[test]
    fn spec_runs_the_agent_in_cwd_or_says_it_is_missing() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path();
        let missing = spec(Path::new("/p"), vec![], None, Some(home));
        assert_eq!(missing.unwrap_err(), LaunchError::GrokNotInstalled);
        exe(&home.join(".grok/bin/grok"));
        let env = [
            ("HMUX_AGENT_ID", "a"),
            ("PATH", "/old"),
            ("GROK_HOME", "/g"),
        ]
        .map(|(k, v)| (k.into(), v.into()))
        .to_vec();
        let s = spec(Path::new("/p"), env, Some(OsStr::new("/login")), Some(home)).unwrap();
        assert_eq!(
            s.args,
            ["--no-auto-update", "agent", "--no-leader", "stdio"]
        );
        assert_eq!(s.cwd, Path::new("/p"));
        let want: Vec<(OsString, OsString)> = [("GROK_HOME", "/g"), ("PATH", "/login")]
            .map(|(k, v)| (k.into(), v.into()))
            .to_vec();
        assert_eq!(s.env, want);
    }

    #[test]
    fn only_a_stored_login_is_used_to_authenticate() {
        // As recorded from grok 2.0.25, logged out.
        let out =
            json!({"authMethods": [{"id": "grok.com"}], "_meta": {"defaultAuthMethodId": null}});
        assert_eq!(auth_method(&out), None);
        let stored = json!({"_meta": {"defaultAuthMethodId": "cached_token"}});
        assert_eq!(auth_method(&stored), Some("cached_token"));
        assert_eq!(auth_method(&json!({})), None, "other agents");
    }

    #[test]
    fn modes_are_session_flags() {
        let flags = |m| {
            let v = session_meta(m);
            (v["autoMode"] == true, v["yoloMode"] == true)
        };
        assert_eq!(flags("manual"), (false, false));
        assert_eq!(flags("auto"), (true, false));
        assert_eq!(flags("always-approve"), (false, true));
    }

    #[test]
    fn whoami_tells_logged_in_from_out() {
        assert_eq!(parse_whoami("\nNot logged in\n"), AuthStatus::LoggedOut);
        assert_eq!(parse_whoami(""), AuthStatus::LoggedOut);
        assert_eq!(parse_whoami("someone@example.com"), AuthStatus::LoggedIn);
    }
}
