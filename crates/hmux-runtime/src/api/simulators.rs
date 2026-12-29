//! Simulator tabs, and starting and stopping the devices they show.

use hmux_core::ids::{AgentId, WorkspaceId};
use hmux_core::store::{SimChoice, SimTab};
use serde::Deserialize;

use super::NoArgs;
use crate::app_state::lock;
use crate::hooks_runtime::{AppSink, EventSink};
use crate::host::Host;
use crate::sim_control;
use crate::simulators::{self, SimListDto};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenSimulatorArgs {
    pub workspace_id: String,
    /// None: the one that opens first in the workspace.
    #[serde(default)]
    pub udid: Option<String>,
    /// The tab it opens at the right of.
    #[serde(default)]
    pub beside_id: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwitchSimulatorArgs {
    pub tab_id: String,
    pub udid: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SimTabArgs {
    pub tab_id: String,
}

#[derive(Debug, Deserialize)]
pub struct SimulatorArgs {
    pub udid: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SimulatorChoiceArgs {
    pub workspace_id: String,
    pub choice: SimChoice,
}

fn msg(e: anyhow::Error) -> String {
    format!("{e:#}")
}

/// Change the store, save it and emit `workspaces-changed`.
fn change<H: Host, T>(
    host: &H,
    f: impl FnOnce(&mut hmux_core::store::Store) -> anyhow::Result<T>,
) -> Result<T, String> {
    let out = {
        let mut store = lock(&host.state().store);
        let out = f(&mut store).map_err(msg)?;
        store.save().map_err(msg)?;
        out
    };
    AppSink(host.clone()).workspaces_changed();
    Ok(out)
}

/// Looks anew; also why there are none.
pub fn list_simulators<H: Host>(host: &H, _: NoArgs) -> Result<SimListDto, String> {
    Ok(simulators::refresh(host))
}

/// Open the device's tab, or find it, and start the device if it is off.
/// Answers before it has started.
pub fn open_simulator<H: Host>(host: &H, a: OpenSimulatorArgs) -> Result<SimTab, String> {
    let ws = WorkspaceId(a.workspace_id);
    let udid = match a.udid {
        Some(u) => u,
        None => {
            let list = simulators::refresh(host);
            if let Some(why) = list.reason {
                return Err(why);
            }
            let ids: Vec<String> = list.devices.into_iter().map(|d| d.device.udid).collect();
            lock(&host.state().store)
                .first_sim(&ws, &ids)
                .ok_or("none of this workspace's simulators is installed")?
        }
    };
    let device = simulators::device(host, &udid)?;
    let beside = a.beside_id.map(AgentId);
    let tab = change(host, |s| {
        s.open_sim(&ws, &device.udid, &device.name, beside.as_ref())
    })?;
    simulators::boot(host, &device)?;
    Ok(tab)
}

/// Move an open simulator's tab beside `beside`, if there is room.
pub(crate) fn move_simulator<H: Host>(
    host: &H,
    ws: &WorkspaceId,
    tab: &AgentId,
    beside: &AgentId,
) -> Result<bool, String> {
    change(host, |s| Ok(s.move_sim_beside(ws, tab, beside)))
}

/// Show another device in a tab, and start it if it is off.
pub fn switch_simulator<H: Host>(host: &H, a: SwitchSimulatorArgs) -> Result<(), String> {
    let device = simulators::device(host, &a.udid)?;
    change(host, |s| {
        s.set_sim_tab(&AgentId(a.tab_id), &device.udid, &device.name)
    })?;
    simulators::boot(host, &device)
}

/// Close the tab; the device keeps running.
pub fn close_simulator<H: Host>(host: &H, a: SimTabArgs) -> Result<(), String> {
    change(host, |s| {
        s.close_sim(&AgentId(a.tab_id));
        Ok(())
    })
}

/// Take the device from the agent that holds it.
pub fn take_over_simulator<H: Host>(host: &H, a: SimulatorArgs) -> Result<(), String> {
    sim_control::take_over(host, &a.udid);
    Ok(())
}

/// Let agents use it again.
pub fn hand_back_simulator<H: Host>(host: &H, a: SimulatorArgs) -> Result<(), String> {
    sim_control::hand_back(host, &a.udid);
    Ok(())
}

pub fn boot_simulator<H: Host>(host: &H, a: SimulatorArgs) -> Result<(), String> {
    let device = simulators::device(host, &a.udid)?;
    simulators::boot(host, &device)
}

pub fn shutdown_simulator<H: Host>(host: &H, a: SimulatorArgs) -> Result<(), String> {
    simulators::shutdown(host, &a.udid)
}

pub fn repair_simulator<H: Host>(host: &H, a: SimulatorArgs) -> Result<(), String> {
    simulators::repair(host, &a.udid)
}

/// Saves a PNG to the Desktop; answers its path.
pub fn simulator_screenshot<H: Host>(host: &H, a: SimulatorArgs) -> Result<String, String> {
    simulators::screenshot(host, &a.udid).map(|p| p.to_string_lossy().into_owned())
}

pub fn set_simulator_choice<H: Host>(host: &H, a: SimulatorChoiceArgs) -> Result<(), String> {
    change(host, |s| {
        s.set_sim_choice(&WorkspaceId(a.workspace_id), a.choice)
    })
}
