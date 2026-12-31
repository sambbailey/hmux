//! Saved servers: the list, their connections, and terminals on them.

use hmux_core::ids::WorkspaceId;
use hmux_core::status::Status;
use serde::{Deserialize, Serialize};

use super::{remove_agent, stop_agent, AgentIdArgs, NoArgs};
use crate::app_state::lock;
use crate::dto::AgentDto;
use crate::eventlog;
use crate::host::Host;
use crate::servers::{Server, ServerInput, Servers, State};

fn servers<H: Host>(host: &H) -> Result<&Servers, String> {
    let servers = host.state().servers.get();
    servers.ok_or_else(|| "Servers are not available here.".to_string())
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerDto {
    #[serde(flatten)]
    pub server: Server,
    pub state: State,
    /// Shells running there, in every workspace.
    pub open_tabs: usize,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServersDto {
    pub servers: Vec<ServerDto>,
    /// Hosts in the owner's ssh config that are not saved yet.
    pub available: Vec<String>,
}

/// The tabs on server `id`, and whether each one's shell runs.
fn tabs_on<H: Host>(host: &H, id: &str) -> Vec<(String, bool)> {
    let store = lock(&host.state().store);
    let agents = store.workspaces.iter().flat_map(|w| &w.agents);
    agents
        .filter(|a| a.server.as_ref().is_some_and(|s| s.id == id))
        .map(|a| (a.id.0.clone(), a.status != Status::Stopped))
        .collect()
}

pub(crate) fn not_saved(hosts: Vec<String>, saved: &[Server]) -> Vec<String> {
    let mut hosts = hosts;
    hosts.retain(|h| !saved.iter().any(|s| s.host == *h));
    hosts
}

/// Nothing on a machine without the feature.
pub fn servers_list<H: Host>(host: &H, _: NoArgs) -> Result<ServersDto, String> {
    let Ok(servers) = servers(host) else {
        return Ok(ServersDto::default());
    };
    let saved = servers.list().all();
    // Not the developer's own hosts in tests.
    let config = dirs::home_dir().filter(|_| !cfg!(test));
    let hosts = config.map(|h| hmux_remotes::remotes::config_hosts(&h.join(".ssh/config")));
    Ok(ServersDto {
        available: not_saved(hosts.unwrap_or_default(), &saved),
        servers: saved
            .into_iter()
            .map(|s| ServerDto {
                state: servers.state(&s.id),
                open_tabs: tabs_on(host, &s.id)
                    .iter()
                    .filter(|(_, runs)| *runs)
                    .count(),
                server: s,
            })
            .collect(),
    })
}

#[derive(Debug, Deserialize)]
pub struct ServerAddArgs {
    pub input: ServerInput,
}

pub fn servers_add<H: Host>(host: &H, a: ServerAddArgs) -> Result<Server, String> {
    servers(host)?.add(a.input)
}

#[derive(Debug, Deserialize)]
pub struct ServerEditArgs {
    pub id: String,
    pub input: ServerInput,
}

/// Save the change. With another address, its shells end: none may go on on
/// the old machine under the server's name. Their tabs stay.
pub fn servers_edit<H: Host>(host: &H, a: ServerEditArgs) -> Result<Server, String> {
    let (server, moved) = servers(host)?.edit(&a.id, a.input)?;
    if moved {
        for (agent_id, runs) in tabs_on(host, &a.id) {
            if !runs {
                continue;
            }
            // The change is saved: one that fails must not spare the others.
            if let Err(e) = stop_agent(host, AgentIdArgs { agent_id }) {
                eventlog::log(format!("shell of moved server {} not ended: {e}", a.id));
            }
        }
    }
    Ok(server)
}

#[derive(Debug, Deserialize)]
pub struct ServerArgs {
    pub id: String,
}

/// Forget the server, end its connection and close its tabs.
pub fn servers_remove<H: Host>(host: &H, a: ServerArgs) -> Result<(), String> {
    servers(host)?.remove(&a.id)?;
    for (agent_id, _) in tabs_on(host, &a.id) {
        if let Err(e) = remove_agent(host, AgentIdArgs { agent_id }) {
            eventlog::log(format!("tab of removed server {} not closed: {e}", a.id));
        }
    }
    Ok(())
}

pub fn servers_try_again<H: Host>(host: &H, a: ServerArgs) -> Result<(), String> {
    servers(host)?.try_again(&a.id);
    Ok(())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerOpenArgs {
    pub workspace_id: String,
    pub id: String,
}

/// Open a shell there in a new Terminal tab. Where a sign-in is needed, ssh
/// asks for it in that terminal.
pub fn servers_open<H: Host>(host: &H, a: ServerOpenArgs) -> Result<AgentDto, String> {
    let state = host.state();
    let id = state
        .open_server(&WorkspaceId(a.workspace_id), &a.id)
        .map_err(|e| format!("{e:#}"))?;
    let store = lock(&state.store);
    let agent = store.agent(&id).ok_or("the tab is gone")?;
    Ok(AgentDto::from(agent))
}
