//! Codex tabs: the user's own `codex`, driven by the bundled `codex-acp`
//! adapter (Apache-2.0). hmux never handles the login: it belongs to `codex`.
//!
//! `codex` may be on the `PATH`, but OpenAI's Mac apps also carry one. The
//! adapter needs a recent one, so each candidate's version is checked.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::agent_auth::{parse_status, AuthStatus};
use super::agent_models::{parse, AgentModel};
use super::launch::{is_executable, scrub_env, LaunchError, LaunchSpec, ADAPTER_NAME};
use super::model_probe::{self, ModelsError};
use crate::agent_setup::Presence;

/// [`ADAPTER_NAME`]'s argument for the Codex adapter.
const CODEX_ADAPTER: &str = "codex";

/// The oldest `codex` the bundled adapter works with (`minimumCodexVersion`
/// in its package.json; raise it with `scripts/build-acp-adapters.sh`).
pub const MIN_VERSION: (u32, u32, u32) = (0, 166, 0);

/// Where OpenAI's Mac apps keep their own `codex`, under an Applications folder.
const IN_APPS: [&str; 2] = [
    "ChatGPT.app/Contents/Resources/codex-cli/bin/codex",
    "Codex.app/Contents/Resources/codex",
];

const VERSION_TIMEOUT: Duration = Duration::from_secs(5);

/// The version in `codex --version` output (`codex-cli 0.180.0-alpha.5`).
fn parse_version(text: &str) -> Option<(u32, u32, u32)> {
    text.split_whitespace().find_map(|word| {
        let mut parts = word.split(['.', '-', '+']).map(str::parse::<u32>);
        match (parts.next(), parts.next(), parts.next()) {
            (Some(Ok(a)), Some(Ok(b)), Some(Ok(c))) => Some((a, b, c)),
            _ => None,
        }
    })
}

/// Run `bin --version`; `None` when it fails, says nothing usable or hangs.
fn version(bin: &Path, path_env: Option<&OsStr>) -> Option<(u32, u32, u32)> {
    let mut cmd = Command::new(bin);
    cmd.arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if let Some(p) = path_env {
        cmd.env("PATH", p);
    }
    let mut child = cmd.spawn().ok()?;
    let deadline = Instant::now() + VERSION_TIMEOUT;
    while child.try_wait().ok()?.is_none() {
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let out = child.wait_with_output().ok()?;
    parse_version(&String::from_utf8_lossy(&out.stdout))
}

/// The first new enough `codex`, else the first one that is too old.
fn presence_in(
    path_env: Option<&OsStr>,
    home: Option<&Path>,
    applications: &[PathBuf],
) -> Presence {
    let on_path = path_env
        .into_iter()
        .flat_map(std::env::split_paths)
        .map(|d| d.join("codex"));
    let in_home = home.into_iter().map(|h| h.join(".local/bin/codex"));
    let in_apps = applications
        .iter()
        .flat_map(|d| IN_APPS.iter().map(move |p| d.join(p)));
    let mut old = None;
    for p in on_path.chain(in_home).chain(in_apps) {
        if !is_executable(&p) {
            continue;
        }
        match version(&p, path_env) {
            Some(v) if v >= MIN_VERSION => return Presence::At(p),
            Some(_) => old = old.or(Some(p)),
            None => {}
        }
    }
    old.map_or(Presence::Missing, Presence::TooOld)
}

/// Whether this Mac has a `codex` hmux can use: the first one new enough on
/// `path_env`, then in `~/.local/bin`, then inside ChatGPT.app or Codex.app.
pub fn presence(path_env: Option<&OsStr>, home: Option<&Path>) -> Presence {
    let mut applications = vec![PathBuf::from("/Applications")];
    applications.extend(home.map(|h| h.join("Applications")));
    presence_in(path_env, home, &applications)
}

/// The `codex` of [`presence`], when it is new enough.
pub fn find(path_env: Option<&OsStr>, home: Option<&Path>) -> Option<PathBuf> {
    match presence(path_env, home) {
        Presence::At(p) => Some(p),
        _ => None,
    }
}

/// The Codex adapter from `exe_dir` in `cwd`, running the `codex` at `bin`.
fn spec_with(
    exe_dir: &Path,
    bin: &Path,
    cwd: &Path,
    base_env: Vec<(OsString, OsString)>,
    path_env: Option<&OsStr>,
) -> Result<LaunchSpec, LaunchError> {
    let program = exe_dir.join(ADAPTER_NAME);
    if !is_executable(&program) {
        return Err(LaunchError::AdapterMissing(program));
    }
    let mut env = scrub_env(base_env);
    env.retain(|(k, _)| k != "CODEX_PATH" && (path_env.is_none() || k != "PATH"));
    if let Some(p) = path_env {
        env.push(("PATH".into(), p.to_os_string()));
    }
    env.push(("CODEX_PATH".into(), bin.as_os_str().to_os_string()));
    Ok(LaunchSpec {
        program,
        args: vec![CODEX_ADAPTER.into()],
        cwd: cwd.to_path_buf(),
        env,
    })
}

/// How to start a Codex tab's adapter.
pub fn spec(
    exe_dir: &Path,
    cwd: &Path,
    base_env: Vec<(OsString, OsString)>,
    path_env: Option<&OsStr>,
    home: Option<&Path>,
) -> Result<LaunchSpec, LaunchError> {
    let bin = find(path_env, home).ok_or(LaunchError::CodexNotInstalled)?;
    spec_with(exe_dir, &bin, cwd, base_env, path_env)
}

/// Whether `codex` is logged in, from `codex login status`. `Err` when it
/// isn't installed or won't run.
pub fn auth_status(path_env: Option<&OsStr>, home: Option<&Path>) -> Result<AuthStatus, String> {
    let bin = find(path_env, home).ok_or("Codex isn't installed")?;
    let mut cmd = Command::new(bin);
    cmd.args(["login", "status"]).stdin(Stdio::null());
    if let Some(p) = path_env {
        cmd.env("PATH", p);
    }
    let out = cmd
        .output()
        .map_err(|e| format!("codex login status: {e}"))?;
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push('\n');
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    Ok(parse_status(&text))
}

/// The current model's id when the account's own list (`models.availableModels`)
/// lacks it, and the first one on that list. Codex starts on the model in its
/// config.toml, and the adapter then lists that model as a choice, even when
/// the account cannot use it. Ids there carry the effort: `gpt-6-luna[low]`.
fn unoffered(result: &Value) -> Option<(&str, &str)> {
    let base = |id: &'_ str| id.split('[').next().unwrap_or_default().len();
    let current = result["models"]["currentModelId"].as_str()?;
    let current = &current[..base(current)];
    let mut offered = result["models"]["availableModels"]
        .as_array()?
        .iter()
        .filter_map(|m| m["modelId"].as_str())
        .map(|id| &id[..base(id)]);
    let first = offered.next()?;
    (first != current && !offered.any(|id| id == current)).then_some((current, first))
}

/// The model a session should switch to because its account can't use the
/// current one. Only for a ChatGPT login: with an API key or another provider
/// a model missing from the list may still work.
pub(super) fn replacement_model(chatgpt: bool, result: &Value) -> Option<String> {
    unoffered(result)
        .filter(|_| chatgpt)
        .map(|(_, first)| first.to_string())
}

/// The models a new Codex session offers, read from a throwaway session.
pub fn models(
    exe_dir: &Path,
    path_env: Option<&OsStr>,
    home: Option<&Path>,
) -> Result<Vec<AgentModel>, ModelsError> {
    let spec = spec(
        exe_dir,
        &std::env::temp_dir(),
        std::env::vars_os().collect(),
        path_env,
        home,
    )
    .map_err(|e| match e {
        LaunchError::CodexNotInstalled => ModelsError::NotInstalled,
        _ => ModelsError::Failed,
    })?;
    let result = model_probe::new_session(spec.command())?;
    let mut models = parse(&result);
    if let Some((current, _)) = unoffered(&result) {
        // Codex's own configured model: "Auto" already stands for it.
        models.retain(|m| m.id != current);
    }
    if models.is_empty() {
        Err(ModelsError::Failed)
    } else {
        Ok(models)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exe(p: &Path, script: &str) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn parse_version_reads_releases_and_alphas() {
        assert_eq!(parse_version("codex-cli 0.166.0\n"), Some((0, 166, 0)));
        assert_eq!(
            parse_version("codex-cli 0.180.0-alpha.5.1"),
            Some((0, 180, 0))
        );
        assert_eq!(parse_version("codex"), None);
    }

    #[test]
    fn find_skips_a_too_old_codex_for_a_newer_one_in_an_app() {
        let d = tempfile::tempdir().unwrap();
        exe(&d.path().join("bin/codex"), "echo codex-cli 0.131.0");
        let apps = d.path().join("Applications");
        let new = apps.join(IN_APPS[0]);
        let path = d.path().join("bin").into_os_string();
        let look = || match presence_in(Some(&path), None, std::slice::from_ref(&apps)) {
            Presence::At(p) => Some(p),
            _ => None,
        };
        assert_eq!(look(), None, "only an old one");
        exe(&new, "echo codex-cli 0.180.0-alpha.5.1");
        assert_eq!(look(), Some(new));
        exe(&d.path().join("bin/codex"), "echo codex-cli 0.170.1");
        assert_eq!(
            look(),
            Some(d.path().join("bin/codex")),
            "the PATH comes first"
        );
    }

    #[test]
    fn presence_tells_a_too_old_codex_from_none() {
        let d = tempfile::tempdir().unwrap();
        let apps = d.path().join("Applications");
        let path = d.path().join("bin").into_os_string();
        let look = || presence_in(Some(&path), None, std::slice::from_ref(&apps));
        assert_eq!(look(), Presence::Missing);
        let old = d.path().join("bin/codex");
        exe(&old, "echo codex-cli 0.131.0");
        assert_eq!(look(), Presence::TooOld(old));
        let new = apps.join(IN_APPS[0]);
        exe(&new, "echo codex-cli 0.180.0");
        assert_eq!(look(), Presence::At(new));
    }

    #[test]
    fn a_codex_that_tells_no_version_is_not_too_old() {
        let d = tempfile::tempdir().unwrap();
        exe(&d.path().join("bin/codex"), "exit 1");
        let path = d.path().join("bin").into_os_string();
        assert_eq!(presence_in(Some(&path), None, &[]), Presence::Missing);
    }

    #[test]
    fn spec_runs_the_bundled_adapter_on_the_found_codex() {
        let d = tempfile::tempdir().unwrap();
        exe(&d.path().join(ADAPTER_NAME), "");
        let env = [
            ("PATH", "/old"),
            ("CODEX_PATH", "/stale"),
            ("CODEX_HOME", "/c"),
            ("HMUX_AGENT_ID", "a"),
        ]
        .map(|(k, v)| (k.into(), v.into()))
        .to_vec();
        let s = spec_with(
            d.path(),
            Path::new("/x/codex"),
            Path::new("/proj"),
            env,
            Some(OsStr::new("/login")),
        )
        .unwrap();
        assert_eq!(s.program, d.path().join(ADAPTER_NAME));
        assert_eq!(s.args, ["codex"]);
        assert_eq!(s.cwd, Path::new("/proj"));
        let want: Vec<(OsString, OsString)> = [
            ("CODEX_HOME", "/c"),
            ("PATH", "/login"),
            ("CODEX_PATH", "/x/codex"),
        ]
        .map(|(k, v)| (k.into(), v.into()))
        .to_vec();
        assert_eq!(s.env, want);
    }

    #[test]
    fn a_configured_model_the_chatgpt_account_lacks_is_replaced() {
        let r = |current: &str| {
            serde_json::json!({"models": {"currentModelId": current, "availableModels": [
                {"modelId": "gpt-6-luna[low]"}, {"modelId": "gpt-6-luna[high]"}, {"modelId": "gpt-5.6-luna[low]"}]}})
        };
        assert_eq!(
            replacement_model(true, &r("gpt-5.5[medium]")).as_deref(),
            Some("gpt-6-luna")
        );
        assert_eq!(replacement_model(false, &r("gpt-5.5[medium]")), None);
        assert_eq!(replacement_model(true, &r("gpt-5.6-luna[high]")), None);
        assert_eq!(replacement_model(true, &r("gpt-6-luna[xhigh]")), None);
        assert_eq!(replacement_model(true, &serde_json::json!({})), None);
    }

    #[test]
    fn a_missing_adapter_names_its_path() {
        let e = spec_with(
            Path::new("/nope"),
            Path::new("/x"),
            Path::new("/"),
            vec![],
            None,
        );
        assert_eq!(
            e.unwrap_err(),
            LaunchError::AdapterMissing("/nope/hmux-acp".into())
        );
    }
}
