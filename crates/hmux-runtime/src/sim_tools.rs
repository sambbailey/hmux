//! `sim_open`, the agents' tool that shows a simulator beside their tab. It
//! arrives on the request socket from `hmux-hook mcp`: `acp.sim_open` from a
//! Claude chat, `tab.sim_open` from a Claude Code tab.
//!
//! Every call is checked here, whatever the caller's bridge was offered: who
//! it is, the owner's two switches, and the workspace's list of simulators.

use hmux_core::ids::{AgentId, WorkspaceId};
use hmux_core::ipc::{Request, Response};
use hmux_core::store::{AgentKind, SimTab};
use serde_json::{json, Value};

use crate::api::{open_simulator, OpenSimulatorArgs};
use crate::app_state::lock;
use crate::eventlog;
use crate::host::Host;
use crate::simctl::{SimDevice, SimState};
use crate::simulators;

type Refusal = (&'static str, String);

/// Answer `acp.sim_open` or `tab.sim_open`; `None` for any other op.
pub fn handle<H: Host>(host: &H, req: &Request) -> Option<Response> {
    let chat = match req.op.as_str() {
        "acp.sim_open" => true,
        "tab.sim_open" => false,
        _ => return None,
    };
    let arg = |key: &str| {
        let v = req.args.get(key).and_then(Value::as_str);
        v.unwrap_or_default().trim()
    };
    let done = check_caller(host, &req.agent_id, arg("token"), chat)
        .and_then(|ws| open(host, &ws, &req.agent_id, arg("name")));
    let mut r = match done {
        Ok(text) => Response::ok(0, json!({ "text": text })),
        Err((code, why)) => {
            eventlog::log(format!("sim_open refused for {}: {code}", req.agent_id));
            Response::err(0, code, why)
        }
    };
    r.id = req.id;
    Some(r)
}

/// The caller's own workspace, when it may use simulators.
fn check_caller<H: Host>(
    host: &H,
    agent: &str,
    token: &str,
    chat: bool,
) -> Result<WorkspaceId, Refusal> {
    let state = host.state();
    let acp = state.acp.get();
    let known = if chat {
        acp.is_some_and(|rt| rt.token_ok(agent, token))
    } else {
        let dir = crate::tab_mcp::config_dir(&state.paths.data_dir);
        crate::tab_mcp::token_ok(&dir, agent, token)
    };
    if !known {
        let why = "not this tab's simulator tools; restart the tab to use them";
        return Err(("unauthorized", why.into()));
    }
    let tab = lock(&state.store)
        .agent(&AgentId(agent.into()))
        .map(|a| (a.kind, a.workspace_id.clone()));
    let ws = match tab {
        Some((AgentKind::Acp, ws))
            if chat && acp.is_some_and(|rt| rt.may_use_simulators(agent)) =>
        {
            ws
        }
        Some((AgentKind::Claude, ws)) if !chat => ws,
        _ => return Err(("unsupported", "simulators are not available here".into())),
    };
    if !state.core.has_simulators() {
        return Err(("unsupported", "simulators are not available here".into()));
    }
    if !state.core.agents_get_simulators() {
        let why = "The user has turned simulators off for agents. Don't retry; ask them.";
        return Err(("off", why.into()));
    }
    Ok(ws)
}

fn label(d: &SimDevice) -> String {
    format!("{} ({})", d.name, d.os)
}

fn labels(devices: &[SimDevice]) -> String {
    devices.iter().map(label).collect::<Vec<_>>().join(", ")
}

fn open<H: Host>(host: &H, ws: &WorkspaceId, agent: &str, name: &str) -> Result<String, Refusal> {
    let fail = |why: String| ("simulator", why);
    let list = simulators::refresh(host);
    if let Some(why) = list.reason {
        return Err(fail(why));
    }
    let (usable, first, open_before) = {
        let store = lock(&host.state().store);
        let w = store
            .workspace(ws)
            .ok_or_else(|| fail("this workspace is gone".into()))?;
        let allowed = &w.sim_choice.allowed;
        let usable: Vec<SimDevice> = list
            .devices
            .into_iter()
            .map(|d| d.device)
            .filter(|d| allowed.is_empty() || allowed.iter().any(|r| r.udid == d.udid))
            .collect();
        let ids: Vec<String> = usable.iter().map(|d| d.udid.clone()).collect();
        let open: Vec<String> = w.sims.iter().map(|t| t.udid.clone()).collect();
        (usable, store.first_sim(ws, &ids), open)
    };
    let device = if name.is_empty() {
        usable.iter().find(|d| Some(&d.udid) == first.as_ref())
    } else {
        pick(&usable, name).map_err(fail)?
    };
    let Some(device) = device else {
        return Err(fail(if usable.is_empty() {
            "None of this workspace's simulators is installed. The user picks them in Settings › Simulators.".into()
        } else {
            format!(
                "No simulator \"{name}\" for this workspace. You can use: {}. The user picks them in Settings › Simulators.",
                labels(&usable)
            )
        }));
    };
    let args = OpenSimulatorArgs {
        workspace_id: ws.0.clone(),
        udid: Some(device.udid.clone()),
        beside_id: Some(agent.into()),
    };
    let tab = open_simulator(host, args).map_err(fail)?;
    host.state().machine.note_sim_user(&device.udid, agent);
    let place = if open_before.contains(&device.udid) {
        "is already open in this workspace"
    } else if share_a_split(host, ws, agent, &tab) {
        "is open beside your tab"
    } else {
        "is open in a tab of its own"
    };
    let udid = &device.udid;
    let mut text = format!(
        "{} {place}. Its ID is {udid}; use that with simctl to install and launch an app.",
        label(device)
    );
    if device.state != SimState::On {
        text.push_str(&format!(
            " It is still starting: run \"xcrun simctl bootstatus {udid}\" before you use it."
        ));
    }
    Ok(text)
}

/// The one called `name`: its ID, its label, or its name when no other has it.
fn pick<'a>(usable: &'a [SimDevice], name: &str) -> Result<Option<&'a SimDevice>, String> {
    let is = |s: &str| s.to_lowercase() == name.to_lowercase();
    if let Some(d) = usable.iter().find(|d| is(&d.udid)) {
        return Ok(Some(d));
    }
    for named in [label as fn(&SimDevice) -> String, |d| d.name.clone()] {
        let found: Vec<&SimDevice> = usable.iter().filter(|d| is(&named(d))).collect();
        match found[..] {
            [] => {}
            [one] => return Ok(Some(one)),
            _ => {
                // Same name and same iOS: only the ID tells them apart.
                let each: Vec<String> = found
                    .iter()
                    .map(|d| format!("{} [{}]", label(d), d.udid))
                    .collect();
                return Err(format!(
                    "More than one simulator is called \"{name}\". Pick one, by the ID in brackets: {}.",
                    each.join(", ")
                ));
            }
        }
    }
    Ok(None)
}

fn share_a_split<H: Host>(host: &H, ws: &WorkspaceId, agent: &str, tab: &SimTab) -> bool {
    let agent = AgentId(agent.into());
    lock(&host.state().store).workspace(ws).is_some_and(|w| {
        w.groups.iter().any(|g| {
            let leaves = g.tree.leaves();
            leaves.contains(&&agent) && leaves.contains(&&tab.id)
        })
    })
}
