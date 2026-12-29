//! Settings › Agents: add, install and remove Claude, Codex and Grok Build.

use hmux_core::settings::AGENT_IDS;
use serde::Deserialize;

use super::NoArgs;
use crate::agent_setup::{self, AgentSetupDto};
use crate::host::Host;

#[derive(Debug, Deserialize)]
pub struct AgentSetupArgs {
    pub id: String,
}

impl AgentSetupArgs {
    fn known(&self) -> Result<&str, String> {
        let id = self.id.as_str();
        AGENT_IDS
            .contains(&id)
            .then_some(id)
            .ok_or_else(|| format!("unknown agent {id:?}"))
    }
}

/// Every agent and its state. Blocks while it runs their login checks.
pub fn agents_setup<H: Host>(host: &H, _: NoArgs) -> Result<Vec<AgentSetupDto>, String> {
    Ok(agent_setup::check(host))
}

/// Offer an agent that is on this Mac: at once when it is signed in, else as
/// soon as a later check finds it is.
pub fn agent_add<H: Host>(host: &H, a: AgentSetupArgs) -> Result<Vec<AgentSetupDto>, String> {
    let id = a.known()?;
    host.state().core.agent_setup.installs.want(id);
    Ok(agent_setup::check(host))
}

/// Start the vendor's installer and return. `agents-setup-changed` tells when
/// it starts and ends.
pub fn agent_install<H: Host>(host: &H, a: AgentSetupArgs) -> Result<(), String> {
    agent_setup::start_install(host, a.known()?)
}

pub fn agent_install_cancel<H: Host>(host: &H, a: AgentSetupArgs) -> Result<(), String> {
    host.state().core.agent_setup.installs.cancel(a.known()?);
    Ok(())
}

/// Stop offering an agent. Its program, login and settings stay.
pub fn agent_remove<H: Host>(host: &H, a: AgentSetupArgs) -> Result<Vec<AgentSetupDto>, String> {
    let id = a.known()?;
    agent_setup::ensure_filled(host);
    host.state().core.agent_setup.installs.clear(id);
    agent_setup::set_added(host, id, false)?;
    Ok(agent_setup::check(host))
}
