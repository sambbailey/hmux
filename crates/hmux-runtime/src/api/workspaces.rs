//! Workspace and agent commands.

use std::path::{Path, PathBuf};

use hmux_core::ids::{AgentId, WorkspaceId};
use hmux_core::job::Job;
use hmux_core::store::RunOn;
use hmux_core::store::{AgentKind, Group};
use serde::Deserialize;

use crate::app_state::lock;
use crate::dto::{restart_agent_for, workspace_dto, AgentDto, WorkspaceDto};
use crate::hooks_runtime::{AppSink, EventSink};
use crate::host::Host;
use crate::tickets::engine::AgentEvent;

fn msg(e: anyhow::Error) -> String {
    format!("{e:#}")
}

#[derive(Debug, Deserialize)]
pub struct CreateWorkspaceArgs {
    pub name: String,
    pub path: String,
}

/// Add a workspace for the folder `path` (empty `name` → the folder's base
/// name) and select it. A folder that already is a workspace returns (and
/// selects) the existing one. Emits `workspaces-changed`.
pub fn create_workspace<H: Host>(host: &H, a: CreateWorkspaceArgs) -> Result<WorkspaceDto, String> {
    let state = host.state();
    let id = state
        .create_workspace(&a.name, Path::new(&a.path), &mut AppSink(host.clone()))
        .map_err(msg)?;
    workspace_dto(state, &id)
}

/// `create_workspace` without the selecting, for a host that does that itself.
pub fn add_workspace<H: Host>(host: &H, a: CreateWorkspaceArgs) -> Result<WorkspaceDto, String> {
    let state = host.state();
    let id = state
        .add_workspace(&a.name, Path::new(&a.path))
        .map_err(msg)?;
    workspace_dto(state, &id)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenameWorkspaceArgs {
    pub workspace_id: String,
    pub name: String,
}

/// Rename (trimmed, 1–40 chars); emits `workspaces-changed`.
pub fn rename_workspace<H: Host>(host: &H, a: RenameWorkspaceArgs) -> Result<WorkspaceDto, String> {
    let state = host.state();
    state
        .rename_workspace(&a.workspace_id, &a.name, &mut AppSink(host.clone()))
        .map_err(msg)?;
    workspace_dto(state, &WorkspaceId(a.workspace_id))
}

/// Trust the workspace's folder: hmux may run git there and load its
/// settings. Emits `workspaces-changed`.
pub fn trust_workspace<H: Host>(host: &H, a: WorkspaceIdArgs) -> Result<WorkspaceDto, String> {
    let state = host.state();
    state
        .trust_workspace(&a.workspace_id, &mut AppSink(host.clone()))
        .map_err(msg)?;
    workspace_dto(state, &WorkspaceId(a.workspace_id))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetFavoriteArgs {
    pub workspace_id: String,
    pub favorite: bool,
}

/// Add the workspace to the favorites or take it out. Emits
/// `workspaces-changed`.
pub fn set_favorite<H: Host>(host: &H, a: SetFavoriteArgs) -> Result<(), String> {
    host.state()
        .set_favorite(&a.workspace_id, a.favorite, &mut AppSink(host.clone()))
        .map_err(msg)
}

#[derive(Debug, Deserialize)]
pub struct ReorderWorkspacesArgs {
    pub ids: Vec<String>,
}

/// Reorder the rail; `ids` must be a permutation of all workspace ids.
/// Emits `workspaces-changed`.
pub fn reorder_workspaces<H: Host>(host: &H, a: ReorderWorkspacesArgs) -> Result<(), String> {
    host.state()
        .reorder_workspaces(&a.ids, &mut AppSink(host.clone()))
        .map_err(msg)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetGroupsArgs {
    pub workspace_id: String,
    pub groups: Vec<Group>,
}

/// Replace the workspace's split groups; validated, persisted, and emits
/// `workspaces-changed`.
pub fn set_groups<H: Host>(host: &H, a: SetGroupsArgs) -> Result<(), String> {
    host.state()
        .set_groups(&a.workspace_id, a.groups, &mut AppSink(host.clone()))
        .map_err(msg)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceIdArgs {
    pub workspace_id: String,
}

fn folder<H: Host>(host: &H, id: &str) -> Result<PathBuf, String> {
    lock(&host.state().store)
        .workspace(&WorkspaceId(id.to_string()))
        .map(|w| w.path.clone())
        .ok_or_else(|| format!("unknown workspace {id}"))
}

pub(super) fn is_home<H: Host>(host: &H, id: &str) -> bool {
    lock(&host.state().store)
        .home_id()
        .is_some_and(|h| h.0 == id)
}

/// The workspace's folder, for the app to show.
pub fn workspace_path<H: Host>(host: &H, a: WorkspaceIdArgs) -> Result<PathBuf, String> {
    folder(host, &a.workspace_id)
}

/// The project's `.hmux/commands.json`, written with an example when it is
/// missing, for the Files view. Refused when a link leads it out of the project.
pub fn commands_file<H: Host>(host: &H, a: WorkspaceIdArgs) -> Result<PathBuf, String> {
    let root = folder(host, &a.workspace_id)?;
    crate::project_commands::ensure_file(&root).map_err(|e| e.to_string())
}

/// The same file for the app to open in the default editor: the home folder's
/// only, which is the owner's own, so their links are followed.
pub fn home_commands_file<H: Host>(host: &H, a: WorkspaceIdArgs) -> Result<PathBuf, String> {
    let root = folder(host, &a.workspace_id)?;
    if !is_home(host, &a.workspace_id) {
        return Err("not the home workspace".into());
    }
    crate::project_commands::write_if_missing(&root).map_err(|e| e.to_string())
}

/// Stop and kill all the workspace's agents, then delete it (files on disk
/// are untouched). Emits `agent-removed` per agent, `workspace-removed` and
/// `workspaces-changed`.
pub fn remove_workspace<H: Host>(host: &H, a: WorkspaceIdArgs) -> Result<(), String> {
    host.state()
        .remove_workspace(&a.workspace_id, &mut AppSink(host.clone()))
        .map_err(msg)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateAgentArgs {
    pub workspace_id: String,
    pub name: Option<String>,
    pub kind: Option<AgentKind>,
    pub acp_agent: Option<String>,
    /// The app whose Mac is to run this Claude chat.
    pub run_on: Option<RunOn>,
}

/// The longest name of a Mac kept for showing.
const MAC_NAME_CHARS: usize = 64;

/// What the client says of its Mac, fit to be stored and shown.
fn checked(run_on: RunOn) -> Result<RunOn, String> {
    let id = &run_on.app_id;
    let plain = !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'));
    if !plain {
        return Err("not a valid app id".into());
    }
    let name: String = run_on
        .name
        .chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .chars()
        .take(MAC_NAME_CHARS)
        .collect();
    if name.is_empty() {
        return Err("the Mac has no name".into());
    }
    Ok(RunOn {
        app_id: run_on.app_id,
        name,
    })
}

pub fn create_agent<H: Host>(host: &H, a: CreateAgentArgs) -> Result<AgentDto, String> {
    let state = host.state();
    let name = a.name.filter(|n| !n.trim().is_empty());
    let ws = WorkspaceId(a.workspace_id);
    let kind = a.kind.unwrap_or(AgentKind::Claude);
    let run_on = a.run_on.map(checked).transpose()?;
    // A chat that names no agent is Claude's.
    let acp_agent = a.acp_agent.as_deref().or(run_on.as_ref().map(|_| "claude"));
    if run_on.is_some() && (kind, acp_agent) != (AgentKind::Acp, Some("claude")) {
        return Err("only a Claude chat can run on another Mac".into());
    }
    let id = match (kind, acp_agent) {
        (AgentKind::Acp, Some(agent)) => {
            state.spawn_acp_agent_on(&ws, name.as_deref(), agent, run_on)
        }
        _ => state.spawn_agent_kind(&ws, name.as_deref(), kind, None),
    }
    .map_err(msg)?;
    let store = lock(&state.store);
    Ok(AgentDto::from(store.agent(&id).expect("just added")))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FocusedAgentArgs {
    pub agent_id: Option<String>,
}

/// Also remembers the agent as its workspace's last agent (persisted).
pub fn set_focused_agent<H: Host>(host: &H, a: FocusedAgentArgs) -> Result<(), String> {
    host.state()
        .set_focused_agent(a.agent_id, &mut AppSink(host.clone()));
    Ok(())
}

#[derive(Debug, Deserialize)]
pub struct OverlayArgs {
    pub open: bool,
}

/// The board, Settings or a full view covers (or stops covering) the tabs.
pub fn set_overlay_open<H: Host>(host: &H, a: OverlayArgs) -> Result<(), String> {
    host.state()
        .set_overlay_open(a.open, &mut AppSink(host.clone()));
    Ok(())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentIdArgs {
    pub agent_id: String,
}

pub fn stop_agent<H: Host>(host: &H, a: AgentIdArgs) -> Result<(), String> {
    host.state()
        .stop_agent(&a.agent_id, &mut AppSink(host.clone()))
        .map_err(msg)?;
    // A ticket's tab the owner stopped is no longer in progress.
    if let Some(e) = host.ticket_engine() {
        // Its board confirms (terminal tabs; chat tabs end theirs as the turn stops).
        e.cancel_confirms(&a.agent_id);
        e.on_agent_event(&a.agent_id, AgentEvent::OwnerStopped);
    }
    Ok(())
}

pub fn close_teammate<H: Host>(host: &H, a: AgentIdArgs) -> Result<(), String> {
    host.state()
        .close_teammate(&a.agent_id, &mut AppSink(host.clone()))
        .map_err(msg)
}

/// Kill the agent's session and delete it; emits `agent-removed`.
pub fn remove_agent<H: Host>(host: &H, a: AgentIdArgs) -> Result<(), String> {
    host.state()
        .remove_agent(&a.agent_id, &mut AppSink(host.clone()))
        .map_err(msg)?;
    // Closing a ticket's tab leaves it with no agent: block it (a no-op for other tabs).
    if let Some(e) = host.ticket_engine() {
        // A closed terminal tab's board confirms end with it.
        e.cancel_confirms(&a.agent_id);
        e.on_agent_event(
            &a.agent_id,
            AgentEvent::Exited {
                error: Some("tab closed".into()),
            },
        );
    }
    Ok(())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenameAgentArgs {
    pub agent_id: String,
    pub name: String,
}

/// Rename (trimmed, 1–40 chars); emits `agent-updated`. Returns the agent.
pub fn rename_agent<H: Host>(host: &H, a: RenameAgentArgs) -> Result<AgentDto, String> {
    let state = host.state();
    state
        .rename_agent(&a.agent_id, &a.name, &mut AppSink(host.clone()))
        .map_err(msg)?;
    let store = lock(&state.store);
    store
        .agent(&AgentId(a.agent_id.clone()))
        .map(AgentDto::from)
        .ok_or_else(|| format!("unknown agent {}", a.agent_id))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentJobArgs {
    pub agent_id: String,
    pub job: Option<Job>,
}

/// Record the owner's choice of a teammate's job (`null` clears it); emits
/// `agent-updated` and the lead's subagents-changed. Returns the agent.
pub fn set_agent_job<H: Host>(host: &H, a: AgentJobArgs) -> Result<AgentDto, String> {
    change_teammate(host, &a.agent_id, |info, _| info.owner_job = a.job)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentLookArgs {
    pub agent_id: String,
}

/// Give a teammate another random character, one nobody on its team has; emits
/// as `set_agent_job` does. Returns the agent.
pub fn new_agent_look<H: Host>(host: &H, a: AgentLookArgs) -> Result<AgentDto, String> {
    change_teammate(host, &a.agent_id, |info, taken| {
        info.look = Some(hmux_core::look::pick(taken));
    })
}

/// Change what is stored of a teammate, given the characters its team has.
fn change_teammate<H: Host>(
    host: &H,
    agent_id: &str,
    change: impl FnOnce(&mut hmux_core::store::AcpAgentInfo, &[String]),
) -> Result<AgentDto, String> {
    let (dto, lead) = {
        let mut store = lock(&host.state().store);
        let id = AgentId(agent_id.to_string());
        let lead = store
            .agent(&id)
            .and_then(|x| x.acp.as_ref())
            .filter(|i| i.teammate)
            .ok_or_else(|| format!("{agent_id} is not a teammate"))?
            .parent_id
            .clone();
        let taken = lead
            .as_deref()
            .map(|l| store.team_looks(l))
            .unwrap_or_default();
        if let Some(info) = store.agent_mut(&id).and_then(|x| x.acp.as_mut()) {
            change(info, &taken);
        }
        store.save().map_err(msg)?;
        let dto = store
            .agent(&id)
            .map(AgentDto::from)
            .ok_or_else(|| format!("unknown agent {agent_id}"))?;
        (dto, lead)
    };
    AppSink(host.clone()).agent_renamed(&dto.id, &dto.name);
    if let Some(lead) = lead {
        host.emit("acp-subagents", serde_json::json!({"agentId": lead}));
    }
    Ok(dto)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelChoiceArgs {
    pub agent_id: String,
    pub choice: Option<String>,
}

/// Record the user's model choice for the agent (the UI calls this as it
/// types `/model <choice>`; `null` or `"default"` = Claude Code's default).
/// Persists and emits `agent-model` with the new `modelChoice`.
pub fn set_model_choice<H: Host>(host: &H, a: ModelChoiceArgs) -> Result<(), String> {
    let ev = crate::agent_model::set_choice(host.state(), &a.agent_id, a.choice.as_deref())
        .map_err(msg)?;
    host.emit(
        "agent-model",
        serde_json::to_value(ev).map_err(|e| e.to_string())?,
    );
    Ok(())
}

/// Kill and relaunch the agent's session: Claude agents resume their Claude
/// session when known (`claude <flags> --resume <id>`, flags from Settings
/// plus `--model` for the agent's chosen model, else the default model);
/// shell agents get a login shell. Emits `agent-status` idle.
pub fn restart_agent<H: Host>(host: &H, a: AgentIdArgs) -> Result<(), String> {
    // The old Claude (and its board tools server) is going: so are its confirms.
    if let Some(e) = host.ticket_engine() {
        e.cancel_confirms(&a.agent_id);
    }
    restart_agent_for(host.state(), &a.agent_id, &mut AppSink(host.clone())).map_err(msg)
}
