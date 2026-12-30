//! The app's side of the ACP runtime: Tauri events and the real launcher.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use crate::host::Host;
use hmux_core::flavor::Flavor;
use hmux_core::store::Status;
use serde::Serialize;

use super::launch::{adapter_spec, dev_override_for, LaunchInputs, ADAPTER_OVERRIDE_ENV};
use super::{AcpCommand, AcpConfigOption, AcpQueued, AcpSink, AcpTabState, Launcher, Spawned};
use crate::eventlog;
use crate::hooks_runtime::{handle_usage, AppSink, EventSink};
use crate::tickets::engine::AgentEvent;

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpBlocksEvent {
    pub agent_id: String,
    pub from: usize,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpStateEvent {
    pub agent_id: String,
    pub state: AcpTabState,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpCommandsEvent {
    pub agent_id: String,
    pub commands: Vec<AcpCommand>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpQueueEvent {
    pub agent_id: String,
    pub queue: Vec<AcpQueued>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpSubagentsEvent {
    pub agent_id: String,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpConfigErrorEvent {
    pub agent_id: String,
    pub message: String,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpConfigEvent {
    pub agent_id: String,
    pub options: Vec<AcpConfigOption>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClaudeWantedEvent {
    pub app_id: String,
    pub agent_id: String,
}

/// Emits `claude-wanted`, `acp-blocks`, `acp-state`, `acp-commands`, `acp-config` and `agent-status`.
pub struct AppAcpSink<H: Host>(pub H);

impl<H: Host> AppAcpSink<H> {
    fn emit<S: Serialize>(&self, event: &str, payload: S) {
        match serde_json::to_value(payload) {
            Ok(v) => self.0.emit(event, v),
            Err(e) => eventlog::log(format!("emit {event} failed: {e}")),
        }
    }

    /// Tell the ticket board (if running) about a tab event; it ignores tabs without a run.
    fn ticket_event(&self, agent_id: &str, ev: AgentEvent) {
        if let Some(engine) = self.0.ticket_engine() {
            engine.on_agent_event(agent_id, ev);
        }
    }

    /// The tab's turn was stopped or the tab is gone: its board confirms end.
    fn cancel_confirms(&self, agent_id: &str) {
        if let Some(engine) = self.0.ticket_engine() {
            engine.cancel_confirms(agent_id);
        }
    }
}

impl<H: Host> AcpSink for AppAcpSink<H> {
    fn blocks_changed(&self, agent_id: &str, from: usize) {
        self.emit(
            "acp-blocks",
            AcpBlocksEvent {
                agent_id: agent_id.into(),
                from,
            },
        );
    }
    fn claude_wanted(&self, app_id: &str, agent_id: &str) {
        self.emit(
            "claude-wanted",
            ClaudeWantedEvent {
                app_id: app_id.into(),
                agent_id: agent_id.into(),
            },
        );
    }
    fn state_changed(&self, agent_id: &str, state: &AcpTabState) {
        self.emit(
            "acp-state",
            AcpStateEvent {
                agent_id: agent_id.into(),
                state: state.clone(),
            },
        );
    }
    fn commands_changed(&self, agent_id: &str, commands: &[AcpCommand]) {
        self.emit(
            "acp-commands",
            AcpCommandsEvent {
                agent_id: agent_id.into(),
                commands: commands.to_vec(),
            },
        );
    }
    fn config_changed(&self, agent_id: &str, options: &[AcpConfigOption]) {
        self.emit(
            "acp-config",
            AcpConfigEvent {
                agent_id: agent_id.into(),
                options: options.to_vec(),
            },
        );
    }
    fn config_error(&self, agent_id: &str, message: &str) {
        self.emit(
            "acp-config-error",
            AcpConfigErrorEvent {
                agent_id: agent_id.into(),
                message: message.into(),
            },
        );
    }
    fn notice(&self, agent_id: &str, message: &str) {
        self.emit(
            "acp-notice",
            AcpConfigErrorEvent {
                agent_id: agent_id.into(),
                message: message.into(),
            },
        );
    }
    fn context_changed(&self, ev: crate::agent_model::AgentModelEvent) {
        self.emit("agent-model", ev);
    }
    fn agent_renamed(&self, agent_id: &str, name: &str) {
        AppSink(self.0.clone()).agent_renamed(agent_id, name);
    }
    fn agent_status(&self, agent_id: &str, status: Status) {
        AppSink(self.0.clone()).agent_status(agent_id, status, false);
    }
    fn queue_changed(&self, agent_id: &str, queue: &[AcpQueued]) {
        self.emit(
            "acp-queue",
            AcpQueueEvent {
                agent_id: agent_id.into(),
                queue: queue.to_vec(),
            },
        );
    }
    fn agent_toast(&self, event: crate::hooks_runtime::AgentToastEvent) {
        AppSink(self.0.clone()).agent_toast(event);
    }
    fn refresh_view(&self, core: &crate::app_state::CoreState) {
        crate::hooks_runtime::refresh_app_active(&self.0, core);
    }
    fn turn_ended(&self, agent_id: &str, cancelled: bool) {
        // A turn the owner stopped is not the agent finishing: nothing to nudge.
        if cancelled {
            self.cancel_confirms(agent_id);
            if let Some(engine) = self.0.ticket_engine() {
                engine.on_planner_cancelled(agent_id);
            }
        } else {
            self.ticket_event(agent_id, AgentEvent::TurnEnded);
        }
    }
    fn permission_opened(&self, agent_id: &str) {
        self.ticket_event(agent_id, AgentEvent::PermissionOpened);
    }
    fn permission_closed(&self, agent_id: &str) {
        self.ticket_event(agent_id, AgentEvent::PermissionClosed);
    }
    fn work_lost(&self, agent_id: &str) {
        self.ticket_event(agent_id, AgentEvent::WorkLost);
    }
    fn tab_exited(&self, agent_id: &str, error: Option<&str>) {
        self.cancel_confirms(agent_id);
        self.ticket_event(
            agent_id,
            AgentEvent::Exited {
                error: error.map(String::from),
            },
        );
    }
    fn subagents_changed(&self, lead_id: &str) {
        self.emit(
            "acp-subagents",
            AcpSubagentsEvent {
                agent_id: lead_id.into(),
            },
        );
    }
    fn bg_tasks_changed(&self, agent_id: &str) {
        self.emit(
            "acp-bg-tasks",
            AcpSubagentsEvent {
                agent_id: agent_id.into(),
            },
        );
    }
    fn restart_wait_changed(&self, agent_id: &str) {
        self.emit(
            "acp-restart-wait",
            AcpSubagentsEvent {
                agent_id: agent_id.into(),
            },
        );
    }
    fn limit_waits_changed(&self) {
        self.emit("workspaces-changed", serde_json::json!({}));
    }
    fn plan_usage(&self, usage: hmux_core::usage::Usage) {
        let state = self.0.state();
        handle_usage(&state.core, usage, &mut AppSink(self.0.clone()));
    }
    fn settings_changed(&self, settings: &hmux_core::settings::Settings) {
        self.emit("settings-changed", settings);
    }
}

/// Start `cmd` piped, in its own process group, so that killing it also
/// ends what it started (`claude`, and the tools `claude` runs): SIGTERM to
/// the group, a short grace, then SIGKILL; then reap.
pub fn spawn_adapter(mut cmd: Command) -> std::io::Result<Spawned> {
    use std::os::unix::process::CommandExt;
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    let mut child = cmd.spawn()?;
    let pgid = child.id() as i32;
    let stdin = child.stdin.take().expect("piped");
    let stdout = child.stdout.take().expect("piped");
    let stderr = child.stderr.take().expect("piped");
    let child = Arc::new(Mutex::new(child));
    Ok(Spawned {
        stdin: Box::new(stdin),
        stdout: Box::new(stdout),
        stderr: Box::new(stderr),
        kill: Box::new(move || {
            let mut c = crate::app_state::lock(&child);
            // SAFETY: plain syscall; pgid is the group this child leads.
            unsafe { libc::killpg(pgid, libc::SIGTERM) };
            let deadline = std::time::Instant::now() + std::time::Duration::from_millis(500);
            while std::time::Instant::now() < deadline && matches!(c.try_wait(), Ok(None)) {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            // SAFETY: as above; whatever ignored SIGTERM goes now.
            unsafe { libc::killpg(pgid, libc::SIGKILL) };
            let _ = c.wait();
        }),
        persistent: false,
        host_pid: 0,
    })
}

/// What the launch specs need to know about this machine.
struct Machine {
    exe_dir: PathBuf,
    base_env: Vec<(OsString, OsString)>,
    /// The `PATH` agents are found on and get.
    path: OsString,
    home: Option<PathBuf>,
}

impl Machine {
    /// This one, with the login `PATH`.
    fn this() -> Result<Machine, super::LaunchError> {
        let exe = crate::app_state::own_exe()
            .map_err(|_| super::LaunchError::AdapterMissing("hmux executable".into()))?;
        Ok(Machine {
            exe_dir: exe.parent().map(Path::to_path_buf).unwrap_or_default(),
            base_env: std::env::vars_os().collect(),
            path: hmux_core::paths::login_path().into(),
            home: dirs::home_dir(),
        })
    }
}

fn claude_spec(
    flavor: Flavor,
    m: &Machine,
    cwd: &Path,
    data_dir: Option<&Path>,
) -> Result<super::launch::LaunchSpec, super::LaunchError> {
    // Read at each launch: a changed setting applies to the next process.
    let compact_env = data_dir
        .map(|d| hmux_core::settings::Settings::load(&hmux_core::paths::Paths::at(d).settings))
        .map(|s| hmux_core::claude_window::launch_env(&s))
        .unwrap_or_default();
    let dev = dev_override_for(flavor, std::env::var_os(ADAPTER_OVERRIDE_ENV));
    adapter_spec(&LaunchInputs {
        exe_dir: &m.exe_dir,
        dev_override: dev.as_deref(),
        cwd,
        base_env: m.base_env.clone(),
        path_env: Some(&m.path),
        home: m.home.as_deref(),
        compact_env,
    })
}

/// How to start the bundled adapter (or the Dev/QA override) in `cwd`, for
/// asking it about itself; a tab's agent starts with [`spec_for`].
pub fn build_spec(
    flavor: Flavor,
    cwd: &Path,
) -> Result<super::launch::LaunchSpec, super::LaunchError> {
    let data_dir = hmux_core::paths::Paths::from_env_for(flavor).map(|p| p.data_dir);
    claude_spec(flavor, &Machine::this()?, cwd, data_dir.as_deref().ok())
}

/// How to start the tab's agent in `cwd`: the bundled Claude adapter, the
/// user's own `grok agent stdio`, the bundled Codex adapter, or OpenCode on a
/// local model. The agent finds `data_dir`'s `hmux` first on its `PATH`.
pub fn spec_for(
    flavor: Flavor,
    data_dir: &Path,
    cwd: &Path,
    acp_agent: &str,
) -> Result<super::launch::LaunchSpec, super::LaunchError> {
    spec_on(Machine::this()?, flavor, data_dir, cwd, acp_agent)
}

fn spec_on(
    mut m: Machine,
    flavor: Flavor,
    data_dir: &Path,
    cwd: &Path,
    acp_agent: &str,
) -> Result<super::launch::LaunchSpec, super::LaunchError> {
    // Chat agents get their environment from here, not from `agent_env`.
    m.path = crate::app_state::session_path(
        &m.path.to_string_lossy(),
        Some(&crate::cli_link::bin_dir(data_dir)),
    )
    .into();
    let home = m.home.as_deref();
    if acp_agent == "grok" {
        return super::grok::spec(cwd, m.base_env, Some(&m.path), home);
    }
    if acp_agent == "codex" {
        return super::codex::spec(&m.exe_dir, cwd, m.base_env, Some(&m.path), home);
    }
    // `local`, or `local:<mode>:<model>` for the tab's own (the model may be empty).
    if acp_agent == "local" || acp_agent.starts_with("local:") {
        let settings =
            hmux_core::settings::Settings::load(&hmux_core::paths::Paths::at(data_dir).settings);
        let own = acp_agent
            .strip_prefix("local:")
            .and_then(|r| r.split_once(':'));
        let mode = own.map(|(mode, _)| mode.to_string());
        let model = own
            .map(|(_, model)| model.to_string())
            .filter(|m| !m.is_empty());
        return super::local::spec(
            cwd,
            data_dir,
            model.or(settings.local_model).as_deref(),
            mode.as_deref().unwrap_or(&settings.local_mode),
            m.base_env,
            Some(&m.path),
            home,
        );
    }
    if !matches!(acp_agent, "claude" | "") {
        // A saved tab of an agent hmux no longer runs must not start as Claude.
        return Err(super::LaunchError::AdapterMissing(acp_agent.into()));
    }
    claude_spec(flavor, &m, cwd, Some(data_dir))
}

/// Starts the bundled adapter (or the Dev/QA override) as a child process.
pub fn real_launcher(flavor: Flavor, data_dir: PathBuf) -> Launcher {
    Arc::new(move |_agent_id: &str, cwd: &Path, acp_agent: &str| {
        let spec = spec_for(flavor, &data_dir, cwd, acp_agent)?;
        spawn_adapter(spec.command()).map_err(|e| {
            super::LaunchError::AdapterMissing(format!("{}: {e}", spec.program.display()).into())
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alive(pid: i32) -> bool {
        std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .status()
            .is_ok_and(|s| s.success())
    }

    #[test]
    fn an_agent_hmux_no_longer_runs_does_not_start_as_claude() {
        assert_eq!(
            spec_for(Flavor::Prod, Path::new("/d"), Path::new("/"), "cursor").unwrap_err(),
            crate::acp_runtime::LaunchError::AdapterMissing("cursor".into())
        );
    }

    #[test]
    fn every_chat_agent_has_hmux_first_on_its_path() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let bin = d.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        for (name, says) in [
            ("claude", "2.0.0"),
            ("codex", "codex-cli 999.0.0"),
            ("grok", "1.0.0"),
            ("opencode", "2.0.0"),
            (super::super::launch::ADAPTER_NAME, "1.0.0"),
        ] {
            let p = bin.join(name);
            std::fs::write(&p, format!("#!/bin/sh\necho '{says}'\n")).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let data = d.path().join("data");
        let want = crate::cli_link::bin_dir(&data);
        for agent in ["claude", "codex", "grok", "local:ask:some-model"] {
            let machine = Machine {
                exe_dir: bin.clone(),
                base_env: vec![("PATH".into(), "/inherited".into())],
                path: bin.clone().into(),
                home: Some(d.path().to_path_buf()),
            };
            let spec = spec_on(machine, Flavor::Prod, &data, d.path(), agent)
                .unwrap_or_else(|e| panic!("{agent}: {e}"));
            let paths: Vec<_> = spec.env.iter().filter(|(k, _)| k == "PATH").collect();
            assert_eq!(paths.len(), 1, "{agent}");
            let dirs: Vec<_> = std::env::split_paths(&paths[0].1).collect();
            assert_eq!(dirs, [want.clone(), bin.clone()], "{agent}");
        }
    }

    #[test]
    fn a_claude_tab_starts_with_the_window_picked_in_its_data_dir() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        for name in ["claude", super::super::launch::ADAPTER_NAME] {
            let p = d.path().join(name);
            std::fs::write(&p, "#!/bin/sh\n").unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let data = d.path().join("data");
        std::fs::create_dir(&data).unwrap();
        std::fs::write(
            hmux_core::paths::Paths::at(&data).settings,
            r#"{"contextWindow":400000}"#,
        )
        .unwrap();
        let machine = Machine {
            exe_dir: d.path().to_path_buf(),
            base_env: vec![],
            path: d.path().into(),
            home: None,
        };
        let spec = spec_on(machine, Flavor::Prod, &data, d.path(), "claude").unwrap();
        assert!(spec
            .env
            .contains(&("CLAUDE_CODE_AUTO_COMPACT_WINDOW".into(), "400000".into())));
    }

    /// Stop must end what the adapter started too (claude, its tools), not
    /// just the adapter process.
    #[test]
    fn kill_ends_the_whole_process_group() {
        let d = tempfile::tempdir().unwrap();
        let pidfile = d.path().join("grandchild.pid");
        let mut cmd = Command::new("/bin/sh");
        cmd.arg("-c")
            .arg(format!("sleep 300 & echo $! > {}; wait", pidfile.display()));
        let mut sp = spawn_adapter(cmd).unwrap();
        let start = std::time::Instant::now();
        let pid = loop {
            if let Some(p) = std::fs::read_to_string(&pidfile)
                .ok()
                .and_then(|s| s.trim().parse::<i32>().ok())
            {
                break p;
            }
            assert!(start.elapsed().as_secs() < 5, "no grandchild pid");
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        assert!(alive(pid));
        (sp.kill)();
        let start = std::time::Instant::now();
        while alive(pid) {
            assert!(
                start.elapsed().as_secs() < 5,
                "grandchild {pid} survived the kill"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
}
