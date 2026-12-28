//! A project's saved commands (`.hmux/commands.json`, `.zed/tasks.json`, `.vscode/tasks.json`).

use hmux_core::ids::WorkspaceId;
use serde::{Deserialize, Serialize};

use super::WorkspaceIdArgs;
use crate::app_state::lock;
use crate::dto::{restart_agent_for, AgentDto};
use crate::hooks_runtime::AppSink;
use crate::host::Host;
use crate::project_commands::{self as pc, Loaded};

fn msg(e: impl std::fmt::Display) -> String {
    format!("{e:#}")
}

fn project_path<H: Host>(host: &H, ws: &str) -> Result<std::path::PathBuf, String> {
    lock(&host.state().store)
        .workspace(&WorkspaceId(ws.to_string()))
        .map(|w| w.path.clone())
        .ok_or_else(|| format!("unknown workspace {ws}"))
}

/// The project's commands (both files merged) and the files that failed to parse.
pub fn list_commands<H: Host>(host: &H, a: WorkspaceIdArgs) -> Result<Loaded, String> {
    Ok(pc::load(&project_path(host, &a.workspace_id)?))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunCommandArgs {
    pub workspace_id: String,
    pub name: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunCommandDto {
    pub agent: AgentDto,
    /// False when the command's tab was already open.
    pub created: bool,
    /// That open tab's command had finished and runs again.
    pub restarted: bool,
}

/// Run the command in a Terminal tab named after it. Its open tab is reused: a
/// finished command runs again there, a running one is left alone.
pub fn run_command<H: Host>(host: &H, a: RunCommandArgs) -> Result<RunCommandDto, String> {
    let state = host.state();
    let (id, created) = state
        .run_project_command(&WorkspaceId(a.workspace_id), &a.name)
        .map_err(msg)?;
    let restarted = !created && state.refresh_ended_command(&id).map_err(msg)?;
    if restarted {
        restart_agent_for(state, &id.0, &mut AppSink(host.clone())).map_err(msg)?;
    }
    let store = lock(&state.store);
    let agent = AgentDto::from(store.agent(&id).ok_or("the command's tab is gone")?);
    Ok(RunCommandDto {
        agent,
        created,
        restarted,
    })
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddCommandArgs {
    pub workspace_id: String,
    pub name: String,
    pub command: String,
    pub cwd: Option<String>,
    #[serde(default)]
    pub env: Vec<(String, String)>,
}

/// Append a command to the project's `.hmux/commands.json`.
pub fn add_command<H: Host>(host: &H, a: AddCommandArgs) -> Result<(), String> {
    let root = project_path(host, &a.workspace_id)?;
    // The home folder's links are the owner's own, as in `home_commands_file`.
    if !super::workspaces::is_home(host, &a.workspace_id) {
        pc::check_inside(&root).map_err(msg)?;
    }
    pc::add(&root, &a.name, &a.command, a.cwd.as_deref(), &a.env).map_err(msg)
}
