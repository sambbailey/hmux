//! The app's side of the ACP runtime: Tauri events and the real launcher.

use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use hmux_core::flavor::Flavor;
use hmux_core::store::Status;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use super::launch::{adapter_spec, dev_override_for, LaunchInputs, ADAPTER_OVERRIDE_ENV};
use super::{AcpCommand, AcpConfigOption, AcpQueued, AcpSink, AcpTabState, Launcher, Spawned};
use crate::eventlog;
use crate::hooks_runtime::{AppSink, EventSink};
use crate::tickets::engine::{AgentEvent, TicketEngine};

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

/// Emits `acp-blocks`, `acp-state`, `acp-commands`, `acp-config` and `agent-status`.
pub struct AppAcpSink(pub AppHandle);

impl AppAcpSink {
    /// Tell the ticket board (if running) about a tab event; it ignores tabs without a run.
    fn ticket_event(&self, agent_id: &str, ev: AgentEvent) {
        if let Some(engine) = self.0.try_state::<TicketEngine>() {
            engine.on_agent_event(agent_id, ev);
        }
    }

    /// The tab's turn was stopped or the tab is gone: its board confirms end.
    fn cancel_confirms(&self, agent_id: &str) {
        if let Some(engine) = self.0.try_state::<TicketEngine>() {
            engine.cancel_confirms(agent_id);
        }
    }
}

impl AcpSink for AppAcpSink {
    fn blocks_changed(&self, agent_id: &str, from: usize) {
        if let Err(e) = self.0.emit(
            "acp-blocks",
            AcpBlocksEvent {
                agent_id: agent_id.into(),
                from,
            },
        ) {
            eventlog::log(format!("emit acp-blocks failed: {e}"));
        }
    }
    fn state_changed(&self, agent_id: &str, state: &AcpTabState) {
        if let Err(e) = self.0.emit(
            "acp-state",
            AcpStateEvent {
                agent_id: agent_id.into(),
                state: state.clone(),
            },
        ) {
            eventlog::log(format!("emit acp-state failed: {e}"));
        }
    }
    fn commands_changed(&self, agent_id: &str, commands: &[AcpCommand]) {
        if let Err(e) = self.0.emit(
            "acp-commands",
            AcpCommandsEvent {
                agent_id: agent_id.into(),
                commands: commands.to_vec(),
            },
        ) {
            eventlog::log(format!("emit acp-commands failed: {e}"));
        }
    }
    fn config_changed(&self, agent_id: &str, options: &[AcpConfigOption]) {
        if let Err(e) = self.0.emit(
            "acp-config",
            AcpConfigEvent {
                agent_id: agent_id.into(),
                options: options.to_vec(),
            },
        ) {
            eventlog::log(format!("emit acp-config failed: {e}"));
        }
    }
    fn config_error(&self, agent_id: &str, message: &str) {
        if let Err(e) = self.0.emit(
            "acp-config-error",
            AcpConfigErrorEvent {
                agent_id: agent_id.into(),
                message: message.into(),
            },
        ) {
            eventlog::log(format!("emit acp-config-error failed: {e}"));
        }
    }
    fn notice(&self, agent_id: &str, message: &str) {
        if let Err(e) = self.0.emit(
            "acp-notice",
            AcpConfigErrorEvent {
                agent_id: agent_id.into(),
                message: message.into(),
            },
        ) {
            eventlog::log(format!("emit acp-notice failed: {e}"));
        }
    }
    fn context_changed(&self, ev: crate::agent_model::AgentModelEvent) {
        if let Err(e) = self.0.emit("agent-model", ev) {
            eventlog::log(format!("emit agent-model failed: {e}"));
        }
    }
    fn agent_status(&self, agent_id: &str, status: Status) {
        AppSink(self.0.clone()).agent_status(agent_id, status, false);
    }
    fn queue_changed(&self, agent_id: &str, queue: &[AcpQueued]) {
        if let Err(e) = self.0.emit(
            "acp-queue",
            AcpQueueEvent {
                agent_id: agent_id.into(),
                queue: queue.to_vec(),
            },
        ) {
            eventlog::log(format!("emit acp-queue failed: {e}"));
        }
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
        if let Err(e) = self.0.emit(
            "acp-subagents",
            AcpSubagentsEvent {
                agent_id: lead_id.into(),
            },
        ) {
            eventlog::log(format!("emit acp-subagents failed: {e}"));
        }
    }
    fn bg_tasks_changed(&self, agent_id: &str) {
        if let Err(e) = self.0.emit(
            "acp-bg-tasks",
            AcpSubagentsEvent {
                agent_id: agent_id.into(),
            },
        ) {
            eventlog::log(format!("emit acp-bg-tasks failed: {e}"));
        }
    }
    fn settings_changed(&self, settings: &hmux_core::settings::Settings) {
        if let Err(e) = self.0.emit("settings-changed", settings.clone()) {
            eventlog::log(format!("emit settings-changed failed: {e}"));
        }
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

/// How to start the bundled adapter (or the Dev/QA override) in `cwd`.
pub fn build_spec(
    flavor: Flavor,
    cwd: &Path,
) -> Result<super::launch::LaunchSpec, super::LaunchError> {
    let exe = std::env::current_exe()
        .map_err(|_| super::LaunchError::AdapterMissing("hmux executable".into()))?;
    let exe_dir = exe.parent().map(Path::to_path_buf).unwrap_or_default();
    let dev = dev_override_for(flavor, std::env::var_os(ADAPTER_OVERRIDE_ENV));
    let path = hmux_core::paths::login_path();
    let home = dirs::home_dir();
    adapter_spec(&LaunchInputs {
        exe_dir: &exe_dir,
        dev_override: dev.as_deref(),
        cwd,
        base_env: std::env::vars_os().collect(),
        path_env: Some(std::ffi::OsStr::new(&path)),
        home: home.as_deref(),
    })
}

/// How to start the tab's agent in `cwd`: the bundled Claude adapter, or the
/// user's own `cursor-agent acp`.
pub fn spec_for(
    flavor: Flavor,
    cwd: &Path,
    acp_agent: &str,
) -> Result<super::launch::LaunchSpec, super::LaunchError> {
    if acp_agent == "cursor" {
        let path = hmux_core::paths::login_path();
        let home = dirs::home_dir();
        return super::launch::cursor_spec(
            cwd,
            std::env::vars_os().collect(),
            Some(std::ffi::OsStr::new(&path)),
            home.as_deref(),
        );
    }
    build_spec(flavor, cwd)
}

/// Starts the bundled adapter (or the Dev/QA override) as a child process.
pub fn real_launcher(flavor: Flavor) -> Launcher {
    Arc::new(move |_agent_id: &str, cwd: &Path, acp_agent: &str| {
        let spec = spec_for(flavor, cwd, acp_agent)?;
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
