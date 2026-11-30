//! The app's side of the ACP runtime: Tauri events and the real launcher.

use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use hmux_core::flavor::Flavor;
use hmux_core::store::Status;
use serde::Serialize;
use tauri::{AppHandle, Emitter};

use super::launch::{adapter_spec, dev_override_for, LaunchInputs, ADAPTER_OVERRIDE_ENV};
use super::{AcpSink, AcpTabState, Launcher, Spawned};
use crate::eventlog;
use crate::hooks_runtime::{AppSink, EventSink};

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

/// Emits `acp-blocks`, `acp-state` and `agent-status`.
pub struct AppAcpSink(pub AppHandle);

impl AcpSink for AppAcpSink {
    fn blocks_changed(&self, agent_id: &str, from: usize) {
        if let Err(e) = self.0.emit("acp-blocks", AcpBlocksEvent { agent_id: agent_id.into(), from }) {
            eventlog::log(format!("emit acp-blocks failed: {e}"));
        }
    }
    fn state_changed(&self, agent_id: &str, state: &AcpTabState) {
        if let Err(e) = self.0.emit("acp-state", AcpStateEvent { agent_id: agent_id.into(), state: state.clone() }) {
            eventlog::log(format!("emit acp-state failed: {e}"));
        }
    }
    fn agent_status(&self, agent_id: &str, status: Status) {
        AppSink(self.0.clone()).agent_status(agent_id, status, false);
    }
}

/// Starts the bundled adapter (or the Dev/QA override) as a child process.
pub fn real_launcher(flavor: Flavor) -> Launcher {
    Arc::new(move |_agent_id: &str, cwd: &Path| {
        let exe = std::env::current_exe().map_err(|_| super::LaunchError::AdapterMissing("hmux executable".into()))?;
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
        let mut cmd: Command = spec.command();
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = cmd.spawn().map_err(|e| super::LaunchError::AdapterMissing(format!("{}: {e}", spec.program.display()).into()))?;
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
                let _ = c.kill();
                let _ = c.wait();
            }),
        })
    })
}
