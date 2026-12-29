//! Local tabs: OpenCode (`opencode acp`) on an Ollama model on this Mac.
//!
//! It gets a config folder of hmux's own, so the owner's OpenCode setup and
//! logins are neither read nor changed, and it runs inside a macOS sandbox
//! that reaches nothing beyond this Mac. What works there and what doesn't:
//! `docs/qa/local-agent-trial.md`.

use hmux_core::settings::LOCAL_MODES;
use std::ffi::{OsStr, OsString};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{json, Map, Value};

use super::auth::run_auth;
use super::launch::{cli_spec, is_executable, LaunchError, LaunchSpec};
use super::{lock, AcpError, AcpQueued, AcpRuntime, AcpTabState, Tab};
use crate::ollama;
use hmux_core::ids::AgentId;

/// How OpenCode names Ollama's models.
pub(super) const PROVIDER: &str = "ollama/";

fn is_image(path: &str) -> bool {
    let ext = Path::new(path).extension().and_then(|e| e.to_str());
    ext.is_some_and(|e| {
        ["png", "jpg", "jpeg", "gif", "webp"]
            .iter()
            .any(|i| e.eq_ignore_ascii_case(i))
    })
}

/// The context assumed until Ollama says what it gave the model: its own
/// default on a Mac with 24 to 48 GB. OpenCode would assume far more.
const ASSUMED_CONTEXT: u64 = 32_768;

/// OpenCode 2 or later: an older one doesn't read the permissions.
fn new_enough(bin: &Path) -> bool {
    run_auth(bin, &["--version"], Duration::from_secs(10)).is_ok_and(|out| {
        let said = String::from_utf8_lossy(&out.stdout);
        let major = said
            .split(|c: char| !c.is_ascii_digit())
            .find(|d| !d.is_empty())
            .and_then(|d| d.parse::<u32>().ok());
        major.is_some_and(|m| m >= 2)
    })
}

/// OpenCode: where its installer puts it, then `path_env`, then `~/.local/bin`.
pub fn find(path_env: Option<&OsStr>, home: Option<&Path>) -> Option<PathBuf> {
    let installed = home.map(|h| h.join(".opencode/bin/opencode"));
    let on_path = path_env
        .into_iter()
        .flat_map(std::env::split_paths)
        .map(|d| d.join("opencode"));
    let in_home = home.map(|h| h.join(".local/bin/opencode"));
    installed
        .into_iter()
        .chain(on_path)
        .chain(in_home)
        .find(|p| is_executable(p) && new_enough(p))
}

/// Ollama only, no updates or sharing, the chosen model for side jobs too.
/// Mode `ask` asks before edits and commands, `full` doesn't.
pub fn config(model: Option<&str>, mode: &str) -> Value {
    let rule =
        |action: &str, effect: &str| json!({"action": action, "resource": "*", "effect": effect});
    // The last matching rule wins.
    let mut permissions = if mode == "full" {
        vec![rule("*", "allow")]
    } else {
        vec![rule("edit", "ask"), rule("shell", "ask")]
    };
    // Its run-JavaScript tool, the web, and a question ACP can't carry.
    permissions.extend(["execute", "webfetch", "websearch", "question"].map(|a| rule(a, "deny")));
    let mut c = json!({
        "$schema": "https://opencode.ai/config.json",
        "update": "disable",
        "share": "disabled",
        "policies": [
            {"action": "provider.use", "resource": "*", "effect": "deny"},
            {"action": "provider.use", "resource": "ollama", "effect": "allow"},
            {"action": "websearch.use", "resource": "*", "effect": "deny"},
        ],
        "permissions": permissions,
    });
    if let Some(m) = model {
        let id = format!("ollama/{m}");
        c["model"] = json!(id);
        c["agents"] = json!({"title": {"model": id}, "compaction": {"model": id}});
    }
    c
}

/// Switch off Ollama's cloud models, and tell OpenCode the real context.
fn with_models(mut config: Value, base: &str, model: Option<&str>) -> Value {
    let mut models = Map::new();
    for cloud in ollama::cloud_models(base) {
        models.insert(cloud, json!({"disabled": true}));
    }
    if let Some(m) = model {
        let context = ollama::loaded_context(base, m).unwrap_or(ASSUMED_CONTEXT);
        models.insert(m.to_string(), json!({"limit": {"context": context}}));
    }
    config["providers"] = json!({"ollama": {"models": models}});
    config
}

/// Nothing leaves this Mac: no network but its own, and no asking another app
/// or a system service to do it. No unix sockets either (tmux, Docker).
pub fn sandbox_profile() -> &'static str {
    r#"(version 1)
(allow default)
(deny network*)
(allow network-bind network-inbound (local ip "localhost:*"))
(allow network-outbound (remote ip "localhost:*"))
(deny appleevent-send)
(deny lsopen)
(deny job-creation)
(deny mach-lookup (global-name "com.apple.nsurlsessiond"))
"#
}

/// Each mode and model has its own config folder: a running OpenCode may read
/// it again, and must not find another tab's permissions there.
fn config_home(own: &Path, mode: &str, model: Option<&str>) -> PathBuf {
    let dir = own.join("config").join(mode);
    let Some(model) = model else { return dir };
    let safe: String = model
        .bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' => (b as char).to_string(),
            _ => format!("_{b:02x}"),
        })
        .collect();
    dir.join(safe)
}

/// `opencode acp` in `cwd`, sandboxed, with its config and data under
/// `<data_dir>/local-agent`.
pub fn spec(
    cwd: &Path,
    data_dir: &Path,
    model: Option<&str>,
    mode: &str,
    base_env: Vec<(OsString, OsString)>,
    path_env: Option<&OsStr>,
    home: Option<&Path>,
) -> Result<LaunchSpec, LaunchError> {
    spec_on(
        ollama::BASE,
        cwd,
        data_dir,
        model,
        mode,
        base_env,
        path_env,
        home,
    )
}

#[allow(clippy::too_many_arguments)]
fn spec_on(
    base: &str,
    cwd: &Path,
    data_dir: &Path,
    model: Option<&str>,
    mode: &str,
    base_env: Vec<(OsString, OsString)>,
    path_env: Option<&OsStr>,
    home: Option<&Path>,
) -> Result<LaunchSpec, LaunchError> {
    let bin = find(path_env, home).ok_or(LaunchError::OpenCodeNotInstalled)?;
    // Without a model named, OpenCode picks its own for titles.
    let first = || Some(ollama::models(base).ok()?.into_iter().next()?.id);
    let model = model.map(String::from).or_else(first);
    let model = model.as_deref();
    let config = with_models(config(model, mode), base, model);

    let own = data_dir.join("local-agent");
    let folders = [
        ("XDG_CONFIG_HOME", config_home(&own, mode, model)),
        ("XDG_DATA_HOME", own.join("data")),
        ("XDG_STATE_HOME", own.join("state")),
        ("XDG_CACHE_HOME", own.join("cache")),
    ];
    let write = || -> std::io::Result<()> {
        let private = |p: &Path| {
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(p)
        };
        private(&own)?;
        std::fs::set_permissions(&own, std::fs::Permissions::from_mode(0o700))?;
        for (_, dir) in &folders {
            private(dir)?;
        }
        let dir = folders[0].1.join("opencode");
        private(&dir)?;
        std::fs::write(dir.join("opencode.json"), config.to_string())
    };
    write().map_err(|e| LaunchError::AdapterMissing(format!("{}: {e}", own.display()).into()))?;

    // Nothing that points OpenCode or Ollama elsewhere, or carries a key.
    let base_env = base_env
        .into_iter()
        .filter(|(k, _)| {
            let k = k.to_string_lossy();
            !["OPENCODE_", "XDG_", "OLLAMA_"]
                .iter()
                .any(|p| k.starts_with(p))
                && !k.to_ascii_lowercase().ends_with("_proxy")
        })
        .collect();
    let args = [
        OsString::from("-p"),
        sandbox_profile().into(),
        bin.into(),
        "acp".into(),
    ];
    let mut spec = cli_spec(
        PathBuf::from("/usr/bin/sandbox-exec"),
        &[],
        cwd,
        base_env,
        path_env,
    );
    spec.args = args.to_vec();
    for (k, v) in folders {
        spec.env.push((k.into(), v.into()));
    }
    for flag in [
        "AUTOUPDATE",
        "MODELS_FETCH",
        "FREE_MODELS",
        "PROJECT_CONFIG",
        "CLAUDE_CODE",
    ] {
        spec.env
            .push((format!("OPENCODE_DISABLE_{flag}").into(), "1".into()));
    }
    Ok(spec)
}

impl AcpRuntime {
    /// Ask this Ollama instead of the one on [`ollama::BASE`].
    pub fn set_ollama(&self, base: &str) {
        *lock(&self.0.ollama) = base.to_string();
    }

    /// Tests answer for whether this Mac has Ollama.
    #[cfg(test)]
    pub(super) fn set_ollama_installed(&self, installed: fn() -> bool) {
        *lock(&self.0.ollama_installed) = installed;
    }

    pub(super) fn is_local(&self, agent_id: &str) -> bool {
        lock(&self.0.core.store)
            .agent(&AgentId(agent_id.to_string()))
            .and_then(|a| a.acp.as_ref())
            .is_some_and(|i| i.agent == "local")
    }

    /// The model a Local tab is on: its own, else the default for new ones.
    pub(super) fn local_model(&self, agent_id: &str) -> Option<String> {
        let own = lock(&self.0.core.store)
            .agent(&AgentId(agent_id.to_string()))
            .and_then(|a| a.acp.as_ref())
            .and_then(|i| i.model.clone());
        own.or_else(|| self.0.core.settings().local_model)
    }

    pub(super) fn local_models(&self) -> Result<Vec<ollama::LocalModel>, AcpError> {
        let base = lock(&self.0.ollama).clone();
        let installed = *lock(&self.0.ollama_installed);
        ollama::models_with(&base, installed()).map_err(|e| match e {
            ollama::OllamaError::NotInstalled => AcpError::OllamaNotInstalled,
            ollama::OllamaError::NotRunning => AcpError::OllamaNotRunning,
            ollama::OllamaError::Failed(_) => AcpError::Io(e.to_string()),
        })
    }

    fn keep_model(&self, agent_id: &str, model: &str) {
        let changed = self.with_info(agent_id, |i| {
            i.model.replace(model.to_string()).as_deref() != Some(model)
        });
        if changed == Some(true) {
            // The tab's row carries its model: the view reads the workspaces again.
            self.0.sink.limit_waits_changed();
        }
    }

    /// The mode a Local tab is in: its own, else the default for new ones.
    pub(super) fn local_mode(&self, agent_id: &str) -> String {
        let own = lock(&self.0.core.store)
            .agent(&AgentId(agent_id.to_string()))
            .and_then(|a| a.acp.as_ref())
            .and_then(|i| i.mode.clone());
        own.unwrap_or_else(|| self.0.core.settings().local_mode)
    }

    /// The owner picked a tab's mode. OpenCode reads it when it starts, so a
    /// running one is ended here and the next message starts it in the new mode.
    pub(super) fn pick_local_mode(&self, agent_id: &str, mode: &str) -> Result<(), AcpError> {
        if !LOCAL_MODES.contains(&mode) {
            return Err(AcpError::Io(format!("unknown mode {mode}")));
        }
        if self.local_mode(agent_id) == mode {
            return Ok(());
        }
        self.change_local(agent_id, |i| i.mode = Some(mode.to_string()))
    }

    /// What the launcher gets for a Local tab: `local:<mode>:<model>`.
    pub(super) fn local_launch(&self, agent_id: &str) -> String {
        let mode = self.local_mode(agent_id);
        let model = self.local_model(agent_id).unwrap_or_default();
        format!("local:{mode}:{model}")
    }

    /// A new mode or model: OpenCode takes both when it starts, so an idle one
    /// is ended and the next message starts another. Refused mid-turn.
    fn change_local(
        &self,
        agent_id: &str,
        change: impl FnOnce(&mut hmux_core::store::AcpAgentInfo),
    ) -> Result<(), AcpError> {
        let mut tabs = self.tabs();
        // Also a tab hmux hasn't reconnected yet: its host still runs the old one.
        let tab = tabs.entry(agent_id.to_string()).or_default();
        if Self::local_busy(tab) {
            return Err(AcpError::Busy);
        }
        self.end_local(agent_id, tab);
        self.with_info(agent_id, change);
        drop(tabs);
        // The tab's row carries both: the view reads the workspaces again.
        self.0.sink.limit_waits_changed();
        Ok(())
    }

    fn local_busy(tab: &Tab) -> bool {
        tab.launching.is_some()
            || tab.quiet
            || tab.reattaching
            || matches!(
                tab.state(),
                AcpTabState::Starting
                    | AcpTabState::Running
                    | AcpTabState::Permission { .. }
                    | AcpTabState::Question { .. }
            )
    }

    fn end_local(&self, agent_id: &str, tab: &mut Tab) {
        self.end_host(agent_id, tab);
        self.set_state(agent_id, tab, AcpTabState::NotStarted);
    }

    /// Before a message: an idle OpenCode started for another mode or model
    /// (or by an earlier hmux, so unknown) is ended.
    pub(super) fn end_stale_local(&self, agent_id: &str, tab: &mut Tab) {
        if tab.conn.is_some()
            && !Self::local_busy(tab)
            && tab.local_launched.as_deref() != Some(self.local_launch(agent_id).as_str())
        {
            self.end_local(agent_id, tab);
        }
    }

    /// OpenCode's current model is the tab's: else it could answer from another,
    /// so the message waits. `true`: held, not to be sent.
    pub(super) fn hold_for_model(
        &self,
        agent_id: &str,
        tab: &mut Tab,
        text: &str,
        files: &[String],
    ) -> bool {
        let model = self.local_model(agent_id).unwrap_or_default();
        let current = tab
            .config
            .iter()
            .find(|o| o.category.as_deref() == Some("model"))
            .and_then(|o| o.current.strip_prefix(PROVIDER));
        if current == Some(model.as_str()) {
            return false;
        }
        tab.next_queued_id += 1;
        let held = AcpQueued {
            id: tab.next_queued_id,
            text: text.to_string(),
            files: files.to_vec(),
            origin: tab.next_origin.take().unwrap_or_default(),
            sent: false,
            request: None,
            why: None,
        };
        tab.queue.push_front(held);
        tab.hold_queue = true;
        self.announce_queue(agent_id, tab);
        self.0.sink.config_error(
            agent_id,
            &format!("OpenCode didn't take {model}. Pick another model."),
        );
        true
    }

    /// Before a prompt: the tab's model is in Ollama and takes what is sent.
    /// Never another one in its place; a tab with none yet takes the first.
    pub(super) fn check_local(&self, agent_id: &str, files: &[String]) -> Result<(), AcpError> {
        let models = self.local_models()?;
        let want = self.local_model(agent_id);
        let found = match &want {
            Some(w) => models.iter().find(|m| m.id == *w),
            None => models.first(),
        };
        let Some(m) = found else {
            return Err(AcpError::LocalModelGone(want.unwrap_or_default()));
        };
        if !m.vision && files.iter().any(|f| is_image(f)) {
            return Err(AcpError::NoVision(m.id.clone()));
        }
        self.keep_model(agent_id, &m.id);
        Ok(())
    }

    /// The owner picked `value` (`ollama/<model>`): only a model on this Mac.
    pub(super) fn pick_local(&self, agent_id: &str, value: &str) -> Result<(), AcpError> {
        let id = value.strip_prefix(PROVIDER).unwrap_or(value);
        if !self.local_models()?.iter().any(|m| m.id == id) {
            return Err(AcpError::LocalModelGone(id.to_string()));
        }
        self.change_local(agent_id, |i| i.model = Some(id.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn exe(p: &Path, version: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, format!("#!/bin/sh\necho 'opencode v{version}'\n")).unwrap();
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn finds_only_an_opencode_new_enough_to_read_the_config() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path().join("home");
        let other = d.path().join("bin/opencode");
        let path = d.path().join("bin").into_os_string();
        let look = || find(Some(&path), Some(&home));
        assert_eq!(look(), None);
        exe(&other, "1.3.0");
        assert_eq!(look(), None, "v1 ignores the permissions");
        exe(&home.join(".opencode/bin/opencode"), "2.7.0");
        assert_eq!(look(), Some(home.join(".opencode/bin/opencode")));
    }

    #[test]
    fn spec_runs_opencode_in_the_sandbox() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path().join("home");
        let bin = home.join(".opencode/bin/opencode");
        let spec_at = |env| {
            spec_on(
                "http://127.0.0.1:1",
                Path::new("/p"),
                &d.path().join("data"),
                Some("gemma4:26b"),
                "ask",
                env,
                Some(OsStr::new("/login")),
                Some(&home),
            )
        };
        assert_eq!(
            spec_at(vec![]).unwrap_err(),
            LaunchError::OpenCodeNotInstalled
        );
        exe(&bin, "2.7.0");
        let env = [
            "HMUX_AGENT_ID",
            "ANTHROPIC_API_KEY",
            "OPENCODE_CONFIG",
            "XDG_CONFIG_HOME",
            "OLLAMA_HOST",
            "https_proxy",
            "KEEP",
        ]
        .map(|k| (k.into(), "old".into()))
        .to_vec();
        let s = spec_at(env).unwrap();
        assert_eq!(s.program, Path::new("/usr/bin/sandbox-exec"));
        assert_eq!(s.args[0], "-p");
        assert_eq!(s.args[1], sandbox_profile());
        assert_eq!(s.args[2..], [bin.into_os_string(), "acp".into()]);
        assert_eq!(s.cwd, Path::new("/p"));
        let value = |k: &str| {
            s.env
                .iter()
                .find(|(n, _)| n == k)
                .map(|(_, v)| v.to_string_lossy().into_owned())
        };
        for gone in [
            "HMUX_AGENT_ID",
            "ANTHROPIC_API_KEY",
            "OPENCODE_CONFIG",
            "OLLAMA_HOST",
            "https_proxy",
        ] {
            assert_eq!(value(gone), None, "{gone}");
        }
        assert_eq!(value("KEEP").as_deref(), Some("old"));
        assert_eq!(value("PATH").as_deref(), Some("/login"));
        assert_eq!(
            value("OPENCODE_DISABLE_PROJECT_CONFIG").as_deref(),
            Some("1")
        );
    }

    #[test]
    fn spec_uses_hmuxs_own_folders() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path().join("home");
        exe(&home.join(".opencode/bin/opencode"), "2.7.0");
        let data = d.path().join("data");
        let s = spec_on(
            "http://127.0.0.1:1",
            Path::new("/p"),
            &data,
            None,
            "ask",
            vec![],
            None,
            Some(&home),
        )
        .unwrap();
        let own = data.join("local-agent");
        for k in [
            "XDG_CONFIG_HOME",
            "XDG_DATA_HOME",
            "XDG_STATE_HOME",
            "XDG_CACHE_HOME",
        ] {
            let (_, v) = s.env.iter().find(|(n, _)| n == k).unwrap();
            assert!(Path::new(v).starts_with(&own), "{k}");
        }
        assert_eq!(
            std::fs::metadata(&own).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert!(own.join("config/ask/opencode/opencode.json").is_file());
    }

    #[test]
    fn tabs_that_differ_do_not_share_a_config() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path().join("home");
        exe(&home.join(".opencode/bin/opencode"), "2.7.0");
        let config_home = |model, mode| {
            let s = spec_on(
                "http://127.0.0.1:1",
                Path::new("/p"),
                &d.path().join("data"),
                Some(model),
                mode,
                vec![],
                None,
                Some(&home),
            )
            .unwrap();
            let (_, v) = s.env.iter().find(|(n, _)| n == "XDG_CONFIG_HOME").unwrap();
            PathBuf::from(v)
        };
        let ask = config_home("gemma4:26b", "ask");
        assert_ne!(ask, config_home("gemma4:26b", "full"));
        assert_ne!(ask, config_home("hf.co/a/b:q4", "ask"));
        // What the first was started with is still what it reads.
        let kept = std::fs::read_to_string(ask.join("opencode/opencode.json")).unwrap();
        assert!(kept.contains("ollama/gemma4:26b") && kept.contains("\"ask\""));
    }

    #[test]
    fn config_allows_only_ollama() {
        let c = config(Some("gemma4:26b"), "ask");
        assert_eq!(c["model"], "ollama/gemma4:26b");
        assert_eq!(c["agents"]["title"]["model"], "ollama/gemma4:26b");
        assert_eq!(c["agents"]["compaction"]["model"], "ollama/gemma4:26b");
        assert_eq!(
            (&c["update"], &c["share"]),
            (&json!("disable"), &json!("disabled"))
        );
        assert_eq!(
            c["policies"],
            json!([
                {"action": "provider.use", "resource": "*", "effect": "deny"},
                {"action": "provider.use", "resource": "ollama", "effect": "allow"},
                {"action": "websearch.use", "resource": "*", "effect": "deny"},
            ])
        );
        let effect = |c: &Value, action: &str| {
            // The last matching rule wins.
            c["permissions"]
                .as_array()
                .unwrap()
                .iter()
                .rfind(|r| r["action"] == action || r["action"] == "*")
                .map(|r| r["effect"].as_str().unwrap().to_string())
        };
        let full = config(None, "full");
        assert!(full.get("model").is_none() && full.get("agents").is_none());
        for (c, run) in [(&c, "ask"), (&full, "allow")] {
            for a in ["edit", "shell"] {
                assert_eq!(effect(c, a).as_deref(), Some(run), "{a}");
            }
            for a in ["execute", "webfetch", "websearch", "question"] {
                assert_eq!(effect(c, a).as_deref(), Some("deny"), "{a}");
            }
        }
    }

    #[test]
    fn cloud_models_are_disabled_and_the_context_is_the_real_one() {
        let base = crate::ollama::tests::fake(|path, _| match path {
            "/api/tags" => {
                json!({"models": [{"name": "big:cloud", "remote_host": "h"}]}).to_string()
            }
            _ => json!({"models": [{"name": "gemma4:26b", "context_length": 65536}]}).to_string(),
        });
        let c = with_models(config(Some("gemma4:26b"), "ask"), &base, Some("gemma4:26b"));
        let m = &c["providers"]["ollama"]["models"];
        assert_eq!(m["big:cloud"]["disabled"], true);
        assert_eq!(m["gemma4:26b"]["limit"]["context"], 65536);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_sandbox_blocks_the_internet() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port().to_string();
        let nc = |host: &str, port: &str| {
            std::process::Command::new("/usr/bin/sandbox-exec")
                .args([
                    "-p",
                    sandbox_profile(),
                    "/usr/bin/nc",
                    "-v",
                    "-z",
                    "-G",
                    "5",
                    host,
                    port,
                ])
                .output()
                .unwrap()
        };
        assert!(nc("127.0.0.1", &port).status.success());
        let out = nc("192.0.2.1", "80");
        assert!(!out.status.success());
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(said.contains("Operation not permitted"), "{said}");
    }
}
