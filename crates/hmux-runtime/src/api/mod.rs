//! The command API: one plain function per command, called by the desktop
//! app's `#[tauri::command]` wrappers and, by name, through [`dispatch`] by
//! the daemon. Each takes the [`Host`] and a deserialisable args struct
//! (camelCase fields, as the UI sends them) and returns `Result<T, String>`.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::app_state::lock;
use crate::dto::{fill_subagents, fill_teammates, state_dto, StateDto};
use crate::hooks_runtime::AppSink;
use crate::host::Host;

mod settings;
mod workspaces;
pub use settings::*;
pub use workspaces::*;

#[cfg(test)]
mod tests;

/// What a failed call returns over the wire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiError {
    /// `not_found` (no such method), `invalid_args`, or `failed` (the command
    /// ran and returned an error; `message` is its text).
    pub code: String,
    pub message: String,
}

impl ApiError {
    fn new(code: &str, message: impl Into<String>) -> ApiError {
        ApiError {
            code: code.into(),
            message: message.into(),
        }
    }
}

pub type ApiResult = Result<Value, ApiError>;

/// Args of a command that takes none.
#[derive(Debug, Deserialize)]
pub struct NoArgs {}

fn call<H, A, R>(host: &H, args: Value, f: fn(&H, A) -> Result<R, String>) -> ApiResult
where
    H: Host,
    A: DeserializeOwned,
    R: Serialize,
{
    let args: A =
        serde_json::from_value(args).map_err(|e| ApiError::new("invalid_args", e.to_string()))?;
    let out = f(host, args).map_err(|m| ApiError::new("failed", m))?;
    serde_json::to_value(out).map_err(|e| ApiError::new("failed", e.to_string()))
}

/// Declares the dispatch table: `name(ArgsType) => function;`. The name is
/// the command's name as the UI invokes it.
macro_rules! rpc_commands {
    ($($name:ident($args:ty) => $f:path;)*) => {
        /// Every method [`dispatch`] answers.
        pub const METHODS: &[&str] = &[$(stringify!($name)),*];

        /// Run the command `method` with JSON `args`.
        pub fn dispatch<H: Host>(host: &H, method: &str, args: Value) -> ApiResult {
            match method {
                $(stringify!($name) => call(host, args, $f),)*
                other => Err(ApiError::new("not_found", format!("no such method: {other}"))),
            }
        }
    };
}

rpc_commands! {
    get_state(NoArgs) => get_state;
    select_workspace(SelectWorkspaceArgs) => select_workspace;
    create_workspace(CreateWorkspaceArgs) => create_workspace;
    rename_workspace(RenameWorkspaceArgs) => rename_workspace;
    reorder_workspaces(ReorderWorkspacesArgs) => reorder_workspaces;
    set_groups(SetGroupsArgs) => set_groups;
    remove_workspace(WorkspaceIdArgs) => remove_workspace;
    create_agent(CreateAgentArgs) => create_agent;
    set_focused_agent(FocusedAgentArgs) => set_focused_agent;
    set_overlay_open(OverlayArgs) => set_overlay_open;
    stop_agent(AgentIdArgs) => stop_agent;
    remove_agent(AgentIdArgs) => remove_agent;
    rename_agent(RenameAgentArgs) => rename_agent;
    set_model_choice(ModelChoiceArgs) => set_model_choice;
    restart_agent(AgentIdArgs) => restart_agent;
    get_usage(NoArgs) => get_usage;
    get_usage_history(UsageHistoryArgs) => get_usage_history;
    get_usage_status(NoArgs) => get_usage_status;
    refresh_usage(NoArgs) => refresh_usage;
    set_usage_card_open(CardOpenArgs) => set_usage_card_open;
    get_settings(NoArgs) => get_settings;
    update_settings(UpdateSettingsArgs) => update_settings;
    set_system_dark(DarkArgs) => set_system_dark;
    hooks_status(NoArgs) => hooks_status;
    reinstall_hooks(NoArgs) => reinstall_hooks;
}

pub fn get_state<H: Host>(host: &H, _: NoArgs) -> Result<StateDto, String> {
    let state = host.state();
    let mut dto = state_dto(&lock(&state.store));
    fill_teammates(&mut dto, &lock(&state.teammates));
    fill_subagents(&mut dto, &lock(&state.subagents));
    Ok(dto)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectWorkspaceArgs {
    pub workspace_id: String,
}

/// Select a workspace (persisted) and focus its last agent. Emits
/// `workspaces-changed`.
pub fn select_workspace<H: Host>(host: &H, a: SelectWorkspaceArgs) -> Result<(), String> {
    host.state()
        .select_workspace(&a.workspace_id, &mut AppSink(host.clone()))
        .map_err(|e| format!("{e:#}"))
}
