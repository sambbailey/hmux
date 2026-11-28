//! `#[tauri::command]` handlers. Names are exact — the UI relies on them.

use std::path::Path;

use agmen_core::ids::{AgentId, WorkspaceId};
use agmen_core::status::Status;
use agmen_core::tmux::restart_command;
use agmen_core::store::{Agent, Store, Workspace};
use serde::Serialize;
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::app_state::{default_shell, lock, AppState};
use crate::eventlog;
use crate::hooks_runtime::{AgentIdEvent, AppSink};

type CmdResult<T> = Result<T, String>;

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AgentDto {
    pub id: String,
    pub name: String,
    pub status: Status,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceDto {
    pub id: String,
    pub name: String,
    pub path: String,
    pub agents: Vec<AgentDto>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StateDto {
    pub workspaces: Vec<WorkspaceDto>,
}

impl From<&Agent> for AgentDto {
    fn from(a: &Agent) -> Self {
        AgentDto {
            id: a.id.0.clone(),
            name: a.name.clone(),
            status: a.status,
        }
    }
}

impl From<&Workspace> for WorkspaceDto {
    fn from(w: &Workspace) -> Self {
        WorkspaceDto {
            id: w.id.0.clone(),
            name: w.name.clone(),
            path: w.path.to_string_lossy().into_owned(),
            agents: w.agents.iter().map(AgentDto::from).collect(),
        }
    }
}

pub fn state_dto(store: &Store) -> StateDto {
    StateDto {
        workspaces: store.workspaces.iter().map(WorkspaceDto::from).collect(),
    }
}

#[tauri::command]
pub fn get_state(state: State<'_, AppState>) -> StateDto {
    state_dto(&lock(&state.store))
}

#[tauri::command]
pub fn create_workspace(
    state: State<'_, AppState>,
    name: String,
    path: String,
) -> CmdResult<WorkspaceDto> {
    let mut store = lock(&state.store);
    let (id, _created) = store.add_workspace(&name, Path::new(&path)).map_err(err)?;
    store.save().map_err(err)?;
    eventlog::log(format!("workspace created {id} {name:?} {path}"));
    Ok(WorkspaceDto::from(
        store.workspace(&id).expect("just added"),
    ))
}

#[tauri::command]
pub fn create_agent(
    state: State<'_, AppState>,
    workspace_id: String,
    name: Option<String>,
) -> CmdResult<AgentDto> {
    let name = name.filter(|n| !n.trim().is_empty());
    let id = state
        .spawn_agent(&WorkspaceId(workspace_id), name.as_deref(), None)
        .map_err(|e| format!("{e:#}"))?;
    let store = lock(&state.store);
    Ok(AgentDto::from(store.agent(&id).expect("just added")))
}

/// Attach a `tmux attach` client for the agent, streaming output over
/// `on_data`. Returns the attach generation, which the pane passes back to
/// `detach_pane` so a late detach from a replaced pane is ignored.
#[tauri::command]
pub fn attach_pane(
    app: AppHandle,
    state: State<'_, AppState>,
    agent_id: String,
    cols: u16,
    rows: u16,
    on_data: Channel<InvokeResponseBody>,
) -> CmdResult<u64> {
    let session = lock(&state.store)
        .agent(&AgentId(agent_id.clone()))
        .map(|a| a.session.clone())
        .ok_or_else(|| format!("unknown agent {agent_id}"))?;
    let argv = state.tmux.attach_argv(&session);
    let exit_id = agent_id.clone();
    let gen = state
        .attach_pane_with(
            &agent_id,
            &argv,
            cols,
            rows,
            move |bytes| {
                let _ = on_data.send(InvokeResponseBody::Raw(bytes.to_vec()));
            },
            move || {
                eventlog::log(format!("pane exited {exit_id}"));
                let _ = app.emit("pane-exited", AgentIdEvent { agent_id: exit_id });
                // The session may have been killed externally: update status now.
                if let Some(state) = app.try_state::<AppState>() {
                    state.reconcile_sessions(&mut AppSink(app.clone()));
                }
            },
        )
        .map_err(|e| format!("{e:#}"))?;
    eventlog::log(format!("attach {agent_id} gen {gen} {cols}x{rows}"));
    Ok(gen)
}

#[tauri::command]
pub fn write_pane(state: State<'_, AppState>, agent_id: String, data: String) -> CmdResult<()> {
    let ptys = lock(&state.ptys);
    let p = ptys
        .get(&agent_id)
        .ok_or_else(|| format!("pane {agent_id} not attached"))?;
    p.pty.write(data.as_bytes()).map_err(err)
}

#[tauri::command]
pub fn resize_pane(
    state: State<'_, AppState>,
    agent_id: String,
    cols: u16,
    rows: u16,
) -> CmdResult<()> {
    let ptys = lock(&state.ptys);
    let p = ptys
        .get(&agent_id)
        .ok_or_else(|| format!("pane {agent_id} not attached"))?;
    p.pty.resize(cols.max(1), rows.max(1)).map_err(err)
}

/// Close the agent's attach if it is still generation `gen` (from
/// `attach_pane`); a stale generation is a no-op.
#[tauri::command]
pub fn detach_pane(state: State<'_, AppState>, agent_id: String, gen: u64) {
    if state.detach_gen(&agent_id, gen) {
        eventlog::log(format!("detach {agent_id} gen {gen}"));
    } else {
        eventlog::log(format!("detach {agent_id} gen {gen} ignored (stale)"));
    }
}

#[tauri::command]
pub fn set_focused_agent(app: AppHandle, state: State<'_, AppState>, agent_id: Option<String>) {
    state.set_focused_agent(agent_id, &mut AppSink(app));
}

#[tauri::command]
pub fn stop_agent(app: AppHandle, state: State<'_, AppState>, agent_id: String) -> CmdResult<()> {
    state
        .stop_agent(&agent_id, &mut AppSink(app))
        .map_err(|e| format!("{e:#}"))
}

/// Kill the agent's session and delete it; emits `agent-removed`.
#[tauri::command]
pub fn remove_agent(app: AppHandle, state: State<'_, AppState>, agent_id: String) -> CmdResult<()> {
    state
        .remove_agent(&agent_id, &mut AppSink(app))
        .map_err(|e| format!("{e:#}"))
}

/// Rename (trimmed, 1–40 chars); emits `agent-updated`. Returns the agent.
#[tauri::command]
pub fn rename_agent(
    app: AppHandle,
    state: State<'_, AppState>,
    agent_id: String,
    name: String,
) -> CmdResult<AgentDto> {
    state
        .rename_agent(&agent_id, &name, &mut AppSink(app))
        .map_err(|e| format!("{e:#}"))?;
    let store = lock(&state.store);
    store
        .agent(&AgentId(agent_id.clone()))
        .map(AgentDto::from)
        .ok_or_else(|| format!("unknown agent {agent_id}"))
}

/// Kill and relaunch the agent's session: Claude agents resume their Claude
/// session when known (`claude --resume <id>`), shell agents get a login
/// shell. Emits `agent-status` idle.
#[tauri::command]
pub fn restart_agent(app: AppHandle, state: State<'_, AppState>, agent_id: String) -> CmdResult<()> {
    state
        .restart_agent(
            &agent_id,
            |kind, resume| restart_command(kind, &default_shell(), resume),
            &mut AppSink(app),
        )
        .map_err(|e| format!("{e:#}"))
}

/// `"<version> · <git sha>"`, or just the version when the sha is unknown.
pub fn version_string(version: &str, sha: Option<&str>) -> String {
    match sha.filter(|s| !s.is_empty()) {
        Some(sha) => format!("{version} · {sha}"),
        None => version.to_string(),
    }
}

/// App version plus the git commit it was built from (set by build.rs).
#[tauri::command]
pub fn app_version() -> String {
    version_string(env!("CARGO_PKG_VERSION"), option_env!("AGMEN_GIT_SHA"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dto_is_camel_case() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::load(&dir.path().join("store.json")).unwrap();
        let ws = store.add_workspace("Scran", dir.path()).unwrap().0;
        store
            .add_agent(&ws, None, agmen_core::store::AgentKind::Claude)
            .unwrap();
        let v = serde_json::to_value(state_dto(&store)).unwrap();
        let w = &v["workspaces"][0];
        assert_eq!(w["name"], "Scran");
        assert!(w["path"].is_string());
        assert_eq!(w["agents"][0]["name"], "agent 1");
        assert_eq!(w["agents"][0]["status"], "idle");
        assert!(w["agents"][0]["id"].as_str().unwrap().starts_with('a'));
    }

    #[test]
    fn version_string_with_and_without_sha() {
        assert_eq!(super::version_string("0.1.0", Some("abc1234")), "0.1.0 · abc1234");
        assert_eq!(super::version_string("0.1.0", None), "0.1.0");
        assert_eq!(super::version_string("0.1.0", Some("")), "0.1.0");
    }
}
