//! The owner's side of linked terminals: which agent has one, who types in it,
//! and taking it over ([`crate::term_control`]).

use hmux_core::ids::AgentId;
use serde::Deserialize;

use super::NoArgs;
use crate::app_state::lock;
use crate::host::Host;
use crate::term_control::{self, TermUse};

fn msg(e: impl std::fmt::Display) -> String {
    format!("{e:#}")
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalArgs {
    pub terminal_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkTerminalArgs {
    pub terminal_id: String,
    pub agent_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalGuideArgs {
    pub terminal_id: String,
    pub guide: bool,
}

/// Link it, in Drive. In no split yet, it goes beside its agent if there is room.
pub fn link_terminal<H: Host>(host: &H, a: LinkTerminalArgs) -> Result<(), String> {
    let (term, agent) = (AgentId(a.terminal_id), AgentId(a.agent_id));
    term_control::link(host, &term, &agent).map_err(msg)?;
    let moved = {
        let mut store = lock(&host.state().store);
        let ws = store.agent(&term).map(|t| t.workspace_id.clone());
        let alone = ws.filter(|ws| {
            let w = store.workspace(ws);
            !w.is_some_and(|w| w.groups.iter().any(|g| g.tree.leaves().contains(&&term)))
        });
        let moved = alone.is_some_and(|ws| store.move_terminal_beside(&ws, &term, &agent));
        if moved {
            store.save().map_err(msg)?;
        }
        moved
    };
    if moved {
        host.emit("workspaces-changed", serde_json::json!({}));
    }
    Ok(())
}

pub fn unlink_terminal<H: Host>(host: &H, a: TerminalArgs) -> Result<(), String> {
    let done = term_control::unlink(host, &AgentId(a.terminal_id));
    done.map(drop).map_err(msg)
}

/// Guide (the owner types, the agent watches) or Drive.
pub fn set_terminal_guide<H: Host>(host: &H, a: TerminalGuideArgs) -> Result<(), String> {
    term_control::set_guide(host, &AgentId(a.terminal_id), a.guide).map_err(msg)
}

pub fn take_over_terminal<H: Host>(host: &H, a: TerminalArgs) -> Result<(), String> {
    term_control::take_over(host, &AgentId(a.terminal_id));
    Ok(())
}

pub fn hand_back_terminal<H: Host>(host: &H, a: TerminalArgs) -> Result<(), String> {
    term_control::hand_back(host, &AgentId(a.terminal_id));
    Ok(())
}

/// The question on its screen is not for a password.
pub fn terminal_not_a_password<H: Host>(host: &H, a: TerminalArgs) -> Result<(), String> {
    term_control::not_a_password(host, &AgentId(a.terminal_id));
    Ok(())
}

/// Those somebody holds, or that ask for a password; `terminals-changed` has the
/// same.
pub fn terminal_uses<H: Host>(host: &H, _: NoArgs) -> Result<Vec<TermUse>, String> {
    Ok(term_control::list(host))
}
